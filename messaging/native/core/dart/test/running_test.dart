import 'dart:convert';
import 'dart:typed_data';

import 'package:fake_async/fake_async.dart';
import 'package:test/test.dart';
import 'package:uplink_core/uplink_core.dart';

/// A core that is running, asked as the app asks it, by the first thing that lives in one: the rail's order.
class _Seat implements Host {
  final kept = {'rail_order': '', 'rail_order_sync': ''}, sent = <Uint8List>[];
  final key = Uint8List(32);
  final me = 'ab' * 16;
  Object? trouble;
  int opened = 0;
  late final core = Core(this)
    ..add(
      CorePart(
        kept: kept,
        keep: (name, value) => kept[name] = value,
        begin: (core) {
          opened++;
          if (trouble != null) {
            core.netBegin(me: me, device: 'cd' * 16, replacedAt: 0);
            core.netKeys(true, [(who: me, key: key)]);
            core.routeIs((
              id: 'hub', link: null, up: true, maxPacket: 61440, maxParts: 1, metered: false,
              live: false, answerWithin: 4000, links: false, wakes: true, named: false,
            ));
          }
          core.railBegin();
          core.railSay();
        },
      ),
    );

  @override
  Future<List<RouteTo>> routeReaches(String who) async => [(id: 'hub', linked: false)];

  @override
  Future<RouteTook> routeSend({required String route, required String to, required Uint8List packet, required RouteBy by, required int line}) async {
    if (trouble != null) throw trouble!;
    sent.add(packet);
    return (how: RouteHow.held, why: '');
  }

  /// Nothing else is asked here.
  @override
  dynamic noSuchMethod(Invocation asked) => throw UnsupportedError('${asked.memberName}');
}

const _both = ['c:a', 'c:b'];

void main() {
  test('a watch has what changed before the turn that changed it is answered, and nothing where nothing did', () async {
    final seat = _Seat(), seen = <String>[];
    seat.core.rail().listen((rail) => seen.add(rail));
    expect(await seat.core.railCombine(present: _both, key: 'c:b', onto: 'c:c'), isNull);
    expect(seen, ['[]']);
    await seat.core.railPlace(present: _both, id: 'c:a');
    expect(seen, ['[]', '["c:b","c:a"]']);
    expect(seat.kept['rail_order'], '["c:b","c:a"]');
    await seat.core.signedIn('me');
    expect(seen, hasLength(2));
  });

  test('a watch nobody looks at any more is over, and two of the same are apart', () async {
    final seat = _Seat(), first = <String>[], second = <String>[];
    final one = seat.core.rail().listen(first.add);
    seat.core.rail().listen(second.add);
    await seat.core.signedIn('me');
    await one.cancel();
    await seat.core.railPlace(present: _both, id: 'c:a');
    expect((first.length, second.length), (1, 2));
  });

  test('after a turn that failed it is opened again from what was kept, and its watches go on', () async {
    final seat = _Seat(), seen = <String>[];
    seat.core.rail().listen((rail) => seen.add(rail));
    await seat.core.railPlace(present: _both, id: 'c:a');
    await expectLater(seat.core.debugFail(), throwsA(isA<CoreFault>()));
    expect(seat.opened, 2);
    await seat.core.railMove(present: _both, id: 'c:a', by: -1);
    expect(seen.last, '["c:a","c:b"]');
  });

  test('a watch that comes right behind a turn that fails is shown once it is opened again', () async {
    final seat = _Seat(), seen = <String>[];
    final failed = expectLater(seat.core.debugFail(), throwsA(isA<CoreFault>()));
    seat.core.rail().listen((rail) => seen.add(rail));
    await failed;
    await seat.core.railPlace(present: _both, id: 'c:a');
    expect(seen, ['[]', '["c:b","c:a"]']);
  });

  test('a watch that comes while it is not open is shown once it is', () {
    debugCoreInline = true;
    addTearDown(() => debugCoreInline = false);
    fakeAsync((async) {
      final seat = _Seat(), seen = <String>[], failed = <Object>[];
      for (var i = 0; i < 2; i++) {
        seat.core.debugFail().catchError(failed.add);
        async.flushMicrotasks();
      }
      seat.core.rail().listen((rail) => seen.add(rail), onError: failed.add);
      async.flushMicrotasks();
      expect(seen, isEmpty);
      async.elapse(const Duration(seconds: 1));
      expect(seen, ['[]']);
      expect(failed, hasLength(2));
    });
  });

  test('one that has ended keeps and shows nothing more', () async {
    final seat = _Seat(), seen = <String>[];
    seat.core.rail().listen((rail) => seen.add(rail));
    await seat.core.railPlace(present: _both, id: 'c:a');
    final kept = {...seat.kept};
    await seat.core.end();
    await seat.core.railPlace(present: _both, id: 'c:c');
    expect(seat.kept, kept);
    expect((seen.length, seat.opened), (2, 1));
  });

  test('it wakes when it asked to, and asks again for what could not be done', () {
    debugCoreInline = true;
    addTearDown(() => debugCoreInline = false);
    fakeAsync((async) {
      final seat = _Seat()..trouble = Exception('no network');
      seat.core.railPlace(present: _both, id: 'c:a');
      async.elapse(const Duration(seconds: 3));
      expect(seat.sent, isEmpty);
      seat.trouble = null;
      async.elapse(const Duration(seconds: 5));
      final packet = seat.sent.single;
      expect(packet[0], 17);
      final clear = unseal(key: seat.key, bound: utf8.encode('ghost-net-v1'), sealed: packet.sublist(17))!;
      final envelope = jsonDecode(utf8.decode(clear)) as Map;
      expect(envelope['k'], 'rail-mine');
      expect(envelope.containsKey('n'), isFalse, reason: 'the order is kept for the other devices');
      expect(envelope['b']['at'], isPositive);
      expect(envelope['b']['order'], '["c:b","c:a"]');
      expect(async.nonPeriodicTimerCount, 0);
    });
  });
}
