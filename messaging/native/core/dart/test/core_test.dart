// The way between an app and the core (lib/src and ../src/door.rs): what is asked arrives as it was, and what
// is answered comes back as it was, at once or from the core's own threads.
import 'dart:io';
import 'dart:isolate';
import 'dart:typed_data';

import 'package:test/test.dart';
import 'package:uplink_core/uplink_core.dart' as core;

String _hex(List<int> bytes) => [for (final byte in bytes) byte.toRadixString(16).padLeft(2, '0')].join();

void main() {
  test('texts go there and back as they were', () {
    for (final said in ['', 'plain', 'é', 'plain, then é and 🚀', '\ufeff\ufeffmarked', '\ufeff', '\u0000', 'a' * 5000, '🚀' * 5000]) {
      final [[piece]] = core.recapPieces([(text: said, room: 1 << 20)]);
      // The piece has its gaps made one space and none at its ends, and U+FEFF is a gap.
      expect(piece.text, said.replaceAll('\ufeff', ''));
      expect(piece.letters, said.length);
    }
    // Half of a pair is no letter.
    expect(core.recapPieces([(text: 'a\ud800', room: 9)]).single.single.text, 'a\ufffd');
  });

  test('a mark at the start of an answer is kept', () {
    final [folder] = core.railFolders('[{"id":"f:1","name":"\ufeff\ufeffx","items":[]}]');
    expect(folder.name, '\ufeff\ufeffx');
  });

  test('numbers of every size, and lists of them', () {
    const times = [5, -9007199254740991, 9007199254740991, 0, -1, 4294967296, -4294967297];
    expect(core.oldestFirst(times), [1, 6, 4, 3, 0, 5, 2]);
    expect(core.oldestFirst(const []), isEmpty);
  });

  test('bytes large and small', () async {
    final path = '${(await Directory.systemTemp.createTemp('core')).path}/plain';
    addTearDown(() => File(path).parent.delete(recursive: true));
    for (final size in [0, 1, 255, 256, 257, 100000, 3 << 20]) {
      final plain = Uint8List.fromList([for (var i = 0; i < size; i++) i * 7]);
      File(path).writeAsBytesSync(plain);
      final file = (key: Uint8List(32), prefix: Uint8List(8), id: 'ff', size: size, chunk: 4 << 20);
      final sealed = (await core.sealPiece(file: file, path: path, first: 0, count: 1))!;
      expect(sealed.bytes.length, size + 16);
      expect(sealed.sha, _hex(core.sha256(sealed.bytes)));
      expect(await core.openChunks(file: file, first: 0, sealed: sealed.bytes), plain);
      expect(await core.openChunks(file: file, first: 1, sealed: sealed.bytes), isNull);
    }
  });

  test('a fault in one request is told by its place, and the next is answered', () {
    expect(
      () => core.checksumOf(after: (sha: null, read: 1, state: Uint8List(1)), bytes: Uint8List(1), last: true),
      throwsA(isA<core.CoreFault>().having((fault) => fault.where, 'where', startsWith('src/files.rs:'))),
    );
    expect(core.sha256(Uint8List(0)).take(4), [0xe3, 0xb0, 0xc4, 0x42]);
  });

  test('many asked at once are each answered with their own', () async {
    final folder = await Directory.systemTemp.createTemp('core');
    addTearDown(() => folder.delete(recursive: true));
    final files = [for (var i = 0; i < 40; i++) File('${folder.path}/$i')..writeAsStringSync('$i' * (i * 999))];
    final said = await Future.wait([for (final file in files) core.checksum(path: file.path, most: 1 << 30)]);
    expect([for (final one in said) one.sha], [for (final file in files) _hex(core.sha256(file.readAsBytesSync()))]);
  });

  test('a file that is not there is refused without its name', () async {
    await expectLater(
      core.waveform(path: '/nowhere/of anyone', header: 0, step: 1),
      throwsA(isA<core.CoreRefusal>().having((refusal) => refusal.why, 'why', isNot(contains('anyone')))),
    );
  });

  test('another isolate asks for itself', () async {
    final said = await Isolate.run(() async {
      final mine = Uint8List(32)..[31] = 1;
      return (await core.routeKeys(mine, [Uint8List(33)]), core.sha256(Uint8List(0)));
    });
    expect(said.$1, [null]);
    expect(said.$2.take(4), [0xe3, 0xb0, 0xc4, 0x42]);
  });

  test('a test that never waits for a thread is answered in place', () async {
    core.debugCoreInline = true;
    addTearDown(() => core.debugCoreInline = false);
    core.Checksum? sum;
    core.checksum(path: Platform.resolvedExecutable, most: 1).then((it) => sum = it);
    await Future.microtask(() {});
    expect(sum?.read, 1);
  });
}
