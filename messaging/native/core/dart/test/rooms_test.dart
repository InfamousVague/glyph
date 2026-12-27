import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:test/test.dart';
import 'package:uplink_core/uplink_core.dart';

String _hex(Uint8List bytes) => [for (final byte in bytes) byte.toRadixString(16).padLeft(2, '0')].join();

/// Somebody's device in one space, as an app has it.
class _Seat implements Host {
  _Seat(int own, this.owner, this.file) : _own = Uint8List(32)..[31] = own;

  final Uint8List _own;
  final String owner, file;
  final kept = <int>[], done = <(int, bool)>[];
  RoomSent sends = RoomSent.gone;

  /// What went to the relay, and what is on the screen.
  final said = <String>[], screen = <String, String>{};
  RoomState? state;
  int opened = 0;

  Uint8List get key => publicKey(_own)!;
  String get id => _hex(sha256(key)).substring(0, 32);

  late final core = Core(this)
    ..add(
      CorePart(
        begin: (core) {
          core.chatsBegin(file: file, base: 0, again: opened++ > 0).ignore();
          core.roomsBegin(file).ignore();
          core.roomBegin(
            room: 7,
            seat: (me: id, key: key, keeps: true),
            space: (room: 'ab' * 16, owner: owner, files: false, blend: false, web: RoomWeb.never),
            facts: (
              open: true, but: [], removed: [], admins: [], moderators: [], changedBy: '', automod: null, paid: false, canPay: false, //
              circles: [], host: '', tag: null, outOfBlend: false,
            ),
            who: (name: 'Somebody', username: null, inCall: false, music: '', camera: false, screen: false, status: '', picture: '', game: null, worn: null),
          ).ignore();
          core.roomOpen(7).ignore();
        },
      ),
    )
    ..room(7).listen((news) {
      if (news.whole) screen.clear();
      state = news.state ?? state;
      for (final message in news.messages) {
        screen[message.id] = message.text;
      }
      news.gone.forEach(screen.remove);
    });

  Future<void> hears(_Seat other) => core.roomHeard(7, [
    for (final said in other.said) (from: other.id, said: said, key: RoomKey.space, reaction: false, member: false),
  ]);

  @override
  Future<Uint8List> roomSign({required int room, required String by, required Uint8List words}) async => sign(_own, words)!;
  @override
  Future<List<String>> roomJoin(int room, bool all) async => const [];
  @override
  Future<RoomSent> roomSend({required int room, required String packet, required RoomKey key, String? to, required RoomWay way}) async {
    if (way != RoomWay.passing && sends == RoomSent.gone) said.add(packet);
    return sends;
  }

  @override
  void roomKept({required int room, required int mark, required bool all}) => all ? kept.add(mark) : null;
  @override
  void roomDone({required int room, required int task, required bool went}) => done.add((task, went));

  /// Nothing else is asked of it here.
  @override
  dynamic noSuchMethod(Invocation asked) => super.noSuchMethod(asked);
}

void main() {
  test('what somebody says in a space is heard, kept, and there again after the core failed', () async {
    final folder = await Directory.systemTemp.createTemp('rooms');
    addTearDown(() => folder.delete(recursive: true));
    final owner = _hex(publicKey(Uint8List(32)..[31] = 1)!);
    final ada = _Seat(1, owner, '${folder.path}/ada'), ben = _Seat(2, owner, '${folder.path}/ben');
    addTearDown(ada.core.end);
    addTearDown(ben.core.end);
    // There, and so much has gone to the relay.
    Future<void> settled(_Seat seat, [int gone = 0]) async {
      while (seat.state?.reached != true || seat.said.length < gone) {
        await Future<void>.delayed(const Duration(milliseconds: 5));
      }
    }

    await settled(ada);
    expect(await ada.core.roomSay(7, jsonEncode({'x': 'hello 🚀'})), isTrue);
    await ada.core.roomSetAbout(room: 7, task: 3, words: 'For everyone');
    await settled(ada, 2);
    expect(ada.done, [(3, true)]);
    expect((ada.state!.about, ada.said.length), ('For everyone', 2));

    await settled(ben);
    await ben.hears(ada);
    await ben.core.roomCaughtUp(7, 12);
    expect((ben.screen.values.single, ben.state!.about, ben.kept.single), ('hello 🚀', 'For everyone', 12));

    ben.sends = RoomSent.away;
    await ben.core.roomSay(7, jsonEncode({'x': 'hi'}));
    expect(ben.said, isEmpty);
    ben.sends = RoomSent.gone;
    await expectLater(ben.core.debugFail(), throwsA(isA<CoreFault>()));
    await settled(ben, 1);
    expect(ben.screen.values, ['hello 🚀', 'hi']);
    expect((ben.opened, ben.state!.about), (2, 'For everyone'));
    await ada.hears(ben);
    expect(ada.screen.values, ['hello 🚀', 'hi']);
  });
}
