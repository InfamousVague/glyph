// Two temporary accounts, each with the other's public key as a known friend.
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:uplink_core/uplink_core.dart' as u;

Future<void> main(List<String> args) async {
  final url = Uri.parse(args.single);
  if (url.scheme != 'ws' || url.host != '127.0.0.1' || url.path != '/hub') {
    throw ArgumentError('Use ws://127.0.0.1:PORT/hub');
  }
  await u.open();
  final jo = _Person('jo'), sam = _Person('sam');
  try {
    await Future.wait([jo.join(url, sam.card), sam.join(url, jo.card)]).timeout(_limit);
    final question = sam.incoming();
    await jo.send('Hello, Sam!');
    if (await question != 'Hello, Sam!') throw StateError('Unexpected message');
    final reply = jo.incoming();
    await sam.send('Hello, Jo!');
    print('Sam: ${await reply}');
  } finally {
    await Future.wait([jo.close(), sam.close()]);
  }
}

const _limit = Duration(seconds: 15);
typedef _Card = ({String name, String id, Uint8List key});
String _hex(Iterable<int> bytes) => bytes.map((n) => n.toRadixString(16).padLeft(2, '0')).join();

class _Person implements u.Host {
  _Person(this.name);
  final String name;
  final _private = u.newKey();
  late final _public = u.publicKey(_private)!;
  late final _Card card = (name: name, id: _hex(u.sha256(_public).take(16)), key: _public);
  late final core = u.Core(this);
  late final _Card friend;
  final _secrets = <String, String>{};
  WebSocket? _socket;
  int? _line;
  bool _closing = false;

  Future<void> join(Uri url, _Card other) async {
    friend = other;
    final device = _hex(u.randomBytes(16));
    final shared = (await u.routeKeys(_private, [other.key])).single!;
    await core.signedIn(card.id);
    await core.netBegin(me: card.id, device: device, replacedAt: 0);
    await core.netUnlock('');
    await core.netKeys(true, [(who: other.id, key: shared)]);
    await core.linkMake((link: 1, url: url.toString(), id: card.id, key: card.key, device: device, keeps: false, pace: null));
    await core.linkStart(1);
    final link = await core.links().expand((links) => links)
        .firstWhere((l) => l.phase == u.LinkPhase.up || l.phase == u.LinkPhase.down);
    if (link.phase != u.LinkPhase.up) throw StateError('Could not sign in to the relay');
    await core.routeIs((
      id: 'hub', link: 1, up: true, live: true, maxPacket: 61440, maxParts: 1,
      metered: false, answerWithin: 4000, links: false, wakes: true, named: false,
    ));
    await core.chatsBegin(base: 0, again: false);
    await core.chatsFriends([other.name], [other.name]);
    await core.friendsBegin(false, (up: true, relay: url.toString(), device: null));
    await core.friends().firstWhere((f) => f.people.any((p) => p.installs.contains(other.id)));
  }

  Future<void> send(String words) => core.friendSend(ticket: 1, address: '@${friend.name}', words: words);

  // Watch before sending. A delivery receipt or our own outgoing row is not a reply.
  Future<String> incoming() => core.chats()
      .expand((page) => page.chats)
      .firstWhere((c) => c.address == '@${friend.name}' && c.last?.out == false)
      .then((c) => c.last!.body)
      .timeout(_limit);

  @override
  Future<u.FriendRecords> friendRecords() async => (
    all: [(address: '@${friend.name}', on: true, stands: u.Stands.yes, id: friend.id, others: <String>[])],
    listed: [friend.id], blocked: <String>[],
  );

  @override
  Future<bool> keepSecret(String name, String value) async {
    _secrets[name] = value;
    return true;
  }

  @override
  Future<Uint8List> linkSign(int link, Uint8List message) async => u.sign(_private, message)!;

  @override
  void linkDial({required int link, required int line, required String url}) async {
    if (_closing) return;
    _line = line;
    final WebSocket socket;
    try {
      socket = await WebSocket.connect(url);
    } on IOException {
      if (_line == line && !_closing) await core.linkFailed(link: link, line: line, why: 'Could not connect');
      return;
    }
    if (_closing || _line != line) {
      await socket.close();
      return;
    }
    _socket = socket;
    await core.linkOpened(link: link, line: line);
    try {
      await for (final data in socket) {
        if (_closing || _line != line) break;
        final bytes = data is String ? utf8.encode(data) : data as Uint8List;
        await core.linkHeard(link: link, line: line, all: [(words: data is String, what: bytes)]);
      }
    } finally {
      if (_line == line && !_closing) await core.linkClosed(link: link, line: line, code: socket.closeCode);
    }
  }

  WebSocket? _open(int line) => _line == line && _socket?.readyState == WebSocket.open ? _socket : null;

  @override
  void linkSay({required int link, required int line, required String words}) => _open(line)?.add(words);
  @override
  void linkSayBytes({required int link, required int line, required Uint8List bytes}) => _open(line)?.add(bytes);
  @override
  void linkClose(int link, int line) {
    if (_line != line) return;
    _line = null;
    if (!_closing) unawaited(_socket?.close());
  }

  @override
  void friendsDid({required int ticket, required bool went, String? said}) {
    if (!went) throw StateError(said ?? 'Could not send');
  }
  @override
  void friendNotice({required int thread, required String words, String? tune}) {}
  @override
  void friendSound() {}

  Future<void> close() async {
    _closing = true;
    // Finish the turn that received the reply before closing its socket.
    await core.linkStop(1);
    await _socket?.close();
    await core.end();
  }

  // Surface any unexpected request in this small example.
  @override
  dynamic noSuchMethod(Invocation call) => throw UnsupportedError('${call.memberName}');
}
