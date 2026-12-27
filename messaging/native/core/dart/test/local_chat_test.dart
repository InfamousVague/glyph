import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:test/test.dart';
import 'package:uplink_core/uplink_core.dart' as core;

import '../example/local_chat.dart' as chat;

String _hex(Iterable<int> bytes) => bytes.map((n) => n.toRadixString(16).padLeft(2, '0')).join();

Uint8List _signIn(String url, String hello, String reply) {
  final challenge = core.peekFrame(url, hello);
  final answer = jsonDecode(reply) as Map<String, dynamic>;
  expect(challenge.step, core.PeekStep.sign);
  expect(answer['v'], 2);
  expect(answer['host'], Uri.parse(url).authority);
  final key = base64Decode(answer['key'] as String);
  expect(key, hasLength(33));
  final id = core.sha256(key).sublist(0, 16);
  expect(answer['id'], _hex(id));
  expect(core.verify(by: key, message: challenge.sign, signature: base64Decode(answer['sig'] as String)), isTrue);
  return id;
}

void main() {
  test('the local chat example signs two people in and carries sealed messages both ways', () async {
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    final url = 'ws://127.0.0.1:${server.port}/hub';
    final sockets = <WebSocket>[];
    final people = <String, WebSocket>{};
    final sent = <String>{};
    addTearDown(() async {
      await server.close(force: true);
      for (final socket in sockets) {
        await socket.close();
      }
    });

    server.listen((request) async {
      expect(request.uri.path, '/hub');
      final socket = await WebSocketTransformer.upgrade(request);
      sockets.add(socket);
      final hello = jsonEncode({'hello': _hex(core.randomBytes(32)), 'peek': true, 'v2': true, 'quiet': true});
      socket.add(hello);
      Uint8List? sender;
      await for (final data in socket) {
        if (sender == null) {
          sender = _signIn(url, hello, data as String);
          final id = _hex(sender);
          expect(people.containsKey(id), isFalse);
          people[id] = socket;
          socket.add(jsonEncode({'ok': true, 'held': 0}));
          continue;
        }
        if (data is String) continue;

        // Replace the sequence number and destination with the signed-in sender.
        final bytes = data as Uint8List;
        expect(bytes.first, anyOf(1, 8));
        final to = _hex(bytes.sublist(5, 21));
        final packet = Uint8List.sublistView(bytes, 21);
        expect(packet.first & 0xf1, 0x11, reason: 'A sealed version 1 packet');
        expect(packet.sublist(1, 17), sender);
        expect(to, isNot(_hex(sender)));
        people[to]!.add([1, ...sender, ...packet]);
        sent.add(_hex(sender));
        socket.add(jsonEncode({'ack': ByteData.sublistView(bytes).getUint32(1), 'here': true}));
      }
    });

    final output = <String>[];
    await runZoned(
      () => chat.main([url]),
      zoneSpecification: ZoneSpecification(print: (_, _, _, line) => output.add(line)),
    );
    expect(people, hasLength(2));
    expect(sent, unorderedEquals(people.keys));
    expect(output, ['Sam: Hello, Jo!']);
  });
}
