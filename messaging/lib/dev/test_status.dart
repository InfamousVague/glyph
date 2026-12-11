/// The tests' last results, as tool/test_status.dart wrote them into assets/dev/test_status.json and the build bundled
/// them, for Settings › E2E & Unit Tests in developer mode (lib/ui/test_status_pane.dart; Matt, 2026-12-11: "as you're
/// writing them I want to maintain a section in the app when developer is enabled that says "E2E & Unit Tests" and it
/// shows the status of every test in segmented progress bars"). A phone or a Mac can't run the tests, so what is shown
/// is the last run of each suite: the unit tests (test/) and the live end-to-end suite (test/live, on Uplink's own
/// relays and Monad's testnet).
///
/// Test names, file paths and areas are data, never translated.
library;

import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// What came of one test.
enum TestOutcome { passed, failed, skipped }

/// How many tests passed, failed and were skipped, and each one's outcome in the order they ran: what a bar draws.
class TestTally {
  TestTally(this.outcomes)
      : passed = outcomes.where((o) => o == TestOutcome.passed).length,
        failed = outcomes.where((o) => o == TestOutcome.failed).length,
        skipped = outcomes.where((o) => o == TestOutcome.skipped).length;

  final List<TestOutcome> outcomes;
  final int passed, failed, skipped;
  int get total => outcomes.length;
}

/// One test: its name (with its groups' names before it, as the runner gives it), what came of it, how long it took,
/// and a failing one's first error.
class TestCase {
  const TestCase(this.name, this.outcome, this.ms, [this.error]);
  final String name;
  final TestOutcome outcome;
  final int ms;
  final String? error;
}

/// One test file and its tests, in the order they ran.
class TestFile {
  TestFile(this.path, this.area, this.tests) : tally = TestTally([for (final t in tests) t.outcome]);
  final String path;
  final String area;
  final List<TestCase> tests;
  final TestTally tally;

  /// The file's own name, without its folders.
  String get name => path.split('/').last;
}

/// The files of one area (net, circles, files…), what is failing first; its bar runs through them in that order.
class TestArea {
  TestArea(this.name, List<TestFile> files) : files = _failingFirst(files, (f) => f.tally.failed, (f) => f.path) {
    tally = TestTally([for (final f in this.files) ...f.tally.outcomes]);
  }
  final String name;
  final List<TestFile> files;
  late final TestTally tally;
}

/// [items] with those that have failures first, each lot in [key]'s order.
List<T> _failingFirst<T>(List<T> items, int Function(T) failed, String Function(T) key) =>
    [...items]..sort((a, b) => (failed(a) > 0) != (failed(b) > 0) ? (failed(a) > 0 ? -1 : 1) : key(a).compareTo(key(b)));

/// One suite's last run: when, on which commit and version of the app, how long it took, and every file's tests.
class TestSuite {
  TestSuite({required this.id, required this.at, required this.commit, required this.dirty, required this.version, required this.ms, required this.files}) {
    final byArea = <String, List<TestFile>>{};
    for (final f in files) {
      byArea.putIfAbsent(f.area, () => []).add(f);
    }
    areas = _failingFirst([for (final e in byArea.entries) TestArea(e.key, e.value)], (a) => a.tally.failed, (a) => a.name);
    // The suite's bar runs through its areas as they are listed under it.
    tally = TestTally([for (final a in areas) ...a.tally.outcomes]);
  }

  /// `unit` or `e2e`.
  final String id;
  final DateTime at;
  final String commit;

  /// Run with changes not yet committed.
  final bool dirty;
  final String version;
  final int ms;
  final List<TestFile> files;
  late final TestTally tally;
  late final List<TestArea> areas;

  static TestSuite? fromJson(String id, Object? json) {
    if (json is! Map) return null;
    final files = <TestFile>[];
    for (final f in (json['files'] as List?) ?? const []) {
      if (f is! Map) continue;
      final tests = <TestCase>[];
      for (final t in (f['tests'] as List?) ?? const []) {
        if (t is! List || t.length < 3) continue;
        final outcome = switch (t[1]) { 'p' => TestOutcome.passed, 's' => TestOutcome.skipped, _ => TestOutcome.failed };
        tests.add(TestCase('${t[0]}', outcome, (t[2] as num?)?.toInt() ?? 0, t.length > 3 ? '${t[3]}' : null));
      }
      files.add(TestFile('${f['path']}', '${f['area'] ?? 'app'}', tests));
    }
    return TestSuite(
      id: id,
      at: DateTime.tryParse('${json['at']}')?.toLocal() ?? DateTime.fromMillisecondsSinceEpoch(0),
      commit: '${json['commit'] ?? ''}',
      dirty: json['dirty'] == true,
      version: '${json['version'] ?? ''}',
      ms: (json['ms'] as num?)?.toInt() ?? 0,
      files: files,
    );
  }
}

/// Both suites as the build has them; either may not have been run yet.
class TestStatus {
  const TestStatus({this.e2e, this.unit});
  final TestSuite? e2e, unit;

  static const none = TestStatus();

  /// The file as tool/test_status.dart writes it; anything it can't read is no results.
  static TestStatus parse(String text) {
    try {
      final json = jsonDecode(text);
      if (json is! Map) return none;
      return TestStatus(e2e: TestSuite.fromJson('e2e', json['e2e']), unit: TestSuite.fromJson('unit', json['unit']));
    } on FormatException {
      return none;
    }
  }
}

/// The bundled results, read once when first asked for.
class TestStatusStore extends ChangeNotifier {
  TestStatusStore._();
  static final instance = TestStatusStore._();

  /// Where the build keeps them (pubspec.yaml).
  static const asset = 'assets/dev/test_status.json';

  /// What was read; null until it has been.
  TestStatus? get status => _status;
  TestStatus? _status;
  Future<void>? _loading;

  /// Reads the results from the app's assets, once; a build without them has none.
  Future<void> load({AssetBundle? bundle}) => _loading ??= (bundle ?? rootBundle).loadString(asset, cache: false).then(TestStatus.parse, onError: (Object _) => TestStatus.none).then((s) {
        _status = s;
        notifyListeners();
      });

  /// [status] as if read from the build (tests).
  @visibleForTesting
  void seed(TestStatus? status) {
    _status = status;
    _loading = status == null ? null : Future<void>.value();
    notifyListeners();
  }
}
