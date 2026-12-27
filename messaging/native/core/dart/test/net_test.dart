import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:test/test.dart';
import 'package:uplink_core/uplink_core.dart';

final _me = 'a1' * 16, _her = 'b2' * 16, _room = 'c3' * 16;
const _url = 'wss://relay.test/hub';

/// An app with one link, whose relay the test speaks for.
class _Seat implements Host {
  final kept = <String, String>{}, said = <Object?>[], lines = <int>[], news = <RoomNews>[], came = <NetCame>[], sent = <NetWent>[];
  int opened = 0;
  late final core = Core(this)
    ..add(
      CorePart(
        kept: kept,
        under: const ['hub_room_at|', 'fs_', 'seen_env'],
        keep: (name, value) => kept[name] = value,
        begin: (core) {
          opened++;
          core
            ..netBegin(me: _me, device: '11' * 16, replacedAt: 0).ignore()
            ..netUnlock('').ignore()
            ..netKeys(true, [(who: _her, key: Uint8List(32))]).ignore()
            ..linkMake((link: 1, url: _url, id: _me, key: Uint8List(33), device: '11' * 16, keeps: true, pace: null)).ignore()
            ..routeIs(_hub).ignore()
            ..linkJoin(1, (room: _room, token: 't', ro: null, circle: null, recover: false, own: false)).ignore()
            ..linkStart(1).ignore();
        },
      ),
    );

  static const RouteIs _hub = (
    id: 'hub',
    link: 1,
    up: true,
    maxPacket: 61440,
    maxParts: 1,
    metered: false,
    live: true,
    answerWithin: 4000,
    links: false,
    wakes: true,
    named: false,
  );

  Future<void> hears(Object? words) => core.linkHeard(link: 1, line: lines.last, all: [(words: true, what: utf8.encode(jsonEncode(words)))]);

  /// Whatever was asked until now is done: turns are taken one after another.
  Future<void> settled() async {
    await pumpEventQueue();
    await core.netSave();
  }

  /// The relay lets it in.
  Future<void> signIn() async {
    await core.linkOpened(link: 1, line: lines.last);
    await hears({'hello': 'ab' * 32, 'v2': true});
    await settled();
    await hears({'ok': true, 'held': 0, 'shared': ''});
  }

  @override
  void linkDial({required int link, required int line, required String url}) => lines.add(line);

  @override
  void linkSay({required int link, required int line, required String words}) => said.add(jsonDecode(words));

  @override
  void linkSayBytes({required int link, required int line, required Uint8List bytes}) => said.add(bytes);

  @override
  Future<Uint8List> linkSign(int link, Uint8List message) async => Uint8List(64);

  @override
  Future<bool> keepSecret(String name, String value) async => true;

  @override
  void linkRoomNews({required int link, required String room, required RoomNews news}) => this.news.add(news);

  @override
  void netSent(int number, NetWent how) => sent.add(how);

  /// Nothing else is asked here.
  @override
  dynamic noSuchMethod(Invocation asked) => throw UnsupportedError('${asked.memberName}');
}

void main() {
  test('a link signs in, a room goes on from what was taken in after the core failed, and a word goes to someone', () async {
    final seat = _Seat(), seen = <LinkNow>[];
    addTearDown(seat.core.end);
    seat.core.links().listen(seen.addAll);
    Map<Object?, Object?> join() => seat.said.whereType<Map<Object?, Object?>>().lastWhere((it) => it.containsKey('join'));
    await seat.settled();
    await seat.signIn();
    expect(seen.last.phase, LinkPhase.up);
    expect(join()['after'], 0);

    final now = DateTime.now().millisecondsSinceEpoch;
    final replay = join()['replay']! as int;
    await seat.hears({'room': _room, 'ok': true, 'replay': replay, 'members': [_her], 'at': now, 'count': 0});
    final end = Uint8List.fromList([10, for (var i = 0; i < 16; i++) 0xc3, ...(ByteData(4)..setUint32(0, replay)).buffer.asUint8List()]);
    await seat.core.linkHeard(link: 1, line: seat.lines.last, all: [(words: false, what: end)]);
    expect([for (final it in seat.news) it.what], [RoomWord.joined, RoomWord.caughtUp]);
    await seat.core.linkRoomKept(link: 1, room: _room, tag: seat.news.last.tag);
    expect(seat.kept.keys.where((it) => it.startsWith('hub_room_at|')), hasLength(1));

    await expectLater(seat.core.debugFail(), throwsA(isA<CoreFault>()));
    await seat.settled();
    expect((seat.opened, seat.lines.length, seen.last.phase), (2, 2, LinkPhase.connecting));
    await seat.signIn();
    expect(join()['after'], greaterThan(0));

    final envelope = utf8.encode(jsonEncode({'i': 'm1', 'k': 'text', 'a': now, 'b': {'t': 'hello'}}));
    await seat.core.netSend((
      number: 1,
      to: _her,
      key: Uint8List(32),
      envelope: envelope,
      sealed: true,
      metered: false,
      urgent: false,
      only: null,
      linksOnly: false,
      quiet: false,
      answers: null,
      line: 0,
    ));
    await seat.settled();
    final packet = seat.said.whereType<Uint8List>().last;
    await seat.hears({'ack': ByteData.sublistView(packet).getUint32(1), 'here': false});
    expect((seat.sent.single.via, seat.sent.single.held), ('hub', true));
    expect(await seat.core.netUnanswered(_her, 'm1'), isNotNull);
  });
}
