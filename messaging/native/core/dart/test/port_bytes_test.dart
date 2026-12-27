import 'dart:typed_data';

import 'package:test/test.dart';
import 'package:uplink_core/src/bytes.dart';

void main() {
  test('the core port field consumes two little-endian bytes, even after a flag', () {
    final input = In(Uint8List.fromList([1, 0xbb, 1, 0xff, 0xff, 7]));
    expect(input.flag(), isTrue);
    expect(input.u16(), 443);
    expect(input.u16(), 65535);
    expect(input.u8(), 7);
    expect(input.u16, throwsRangeError);
  });
}
