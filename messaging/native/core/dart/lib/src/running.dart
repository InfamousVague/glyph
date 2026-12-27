part of '../uplink_core.dart';

/// A core that is running (src/running.rs): it keeps what it knows from one turn to the next, wakes when it
/// has something to do, and tells its watches what changed. What can be asked of it is in [Turns].
///
/// A turn that fails takes with it all the core knew. It is opened again at once from what was kept, and its watches go on.
/// Where it fails again right after, it is given a moment first, and what is asked of it until then fails.
class Core {
  /// A test may give it a clock and timers of its own.
  Core(this._host, {DateTime Function() now = DateTime.now, Timer Function(Duration, void Function()) timer = Timer.new}) : _clock = now, _after = timer {
    _start();
  }

  final Host _host;
  final DateTime Function() _clock;
  final Timer Function(Duration, void Function()) _after;
  final _parts = <CorePart>[];

  /// Adds a part of it.
  void add(CorePart part) {
    _parts.add(part);
    _tell(part);
  }

  /// Takes a part away: nothing more is kept for it.
  void remove(CorePart part) => _parts.remove(part);

  /// A choice shared by another device while its part is already running.
  Future<void> changed(CorePart part, String name, String value) async {
    if (!_parts.contains(part) || !part._has(name) || part._kept[name] == value) return;
    part._kept[name] = value;
    await _know([(name: name, value: value)], const []);
  }

  void _tell(CorePart part) {
    final kept = [for (final MapEntry(:key, :value) in part._kept.entries) (name: key, value: value)];
    final blocks = [for (final MapEntry(:key, :value) in part._blocks.entries) (name: key, bytes: value)];
    unawaited(_know(kept, blocks).catchError(_failed));
    part._begin(this);
  }

  /// A turn that failed has told whoever asked for it.
  static void _failed(Object _) {}
  static bool _behind(Object fault) => fault is CoreFault && fault.behind;

  final _id = Random.secure().nextInt(0x100000000);
  final _watches = <int, _Watch>{};
  int _watched = 0;

  int _opened = 0;

  /// Since it was last opened after a turn that failed, and what opens it where that is not to be at once.
  Stopwatch? _sinceFailed;
  Timer? _again;

  Timer? _timer;
  int? _wakes;

  void _start() {
    _again?.cancel();
    _again = null;
    _opened++;
    unawaited(_begin().catchError(_failed));
    _parts.forEach(_tell);
    _watches.forEach(_show);
  }

  Future<T> _turn<T>(int number, void Function(Out) write, T Function(In) read) async {
    final opened = _opened;
    try {
      return await _door.turn(number, (o) {
        o.u32(_id);
        o.i64(_now);
        write(o);
      }, read, (i) {
        if (opened == _opened) _take(i);
      });
    } on CoreFault catch (fault) {
      if (opened != _opened || _again != null) throw CoreFault(fault.where, behind: true);
      const moment = Duration(seconds: 1);
      final since = _sinceFailed?.elapsed ?? moment;
      _sinceFailed = Stopwatch()..start();
      if (since < moment) {
        _again = Timer(moment, _start);
      } else {
        _start();
      }
      rethrow;
    }
  }

  /// The last time the core was woken for. It is never earlier than that, though a test's timers don't go by the clock on the wall.
  int _due = 0;
  int get _now => max(_clock().millisecondsSinceEpoch, _due);

  Stream<T> _watch<T>(int number, void Function(Out) write, T Function(In) read) {
    final id = _watched++;
    final to = StreamController<T>(sync: true);
    to
      ..onListen = () {
        _show(id, _watches[id] = (number: number, write: write, show: (i) => to.add(read(i)), fail: to.addError));
      }
      ..onCancel = () {
        if (_watches.remove(id) != null) unawaited(_unwatch(id).catchError(_failed, test: _behind));
      };
    return to.stream;
  }

  void _show(int id, _Watch watch) {
    if (_again != null) return; // It is shown when the core is opened again.
    unawaited(
      _turn(watch.number, (o) {
        o.u32(id);
        watch.write(o);
      }, (_) {}).catchError((Object fault) {
        if (!_behind(fault) && _watches.remove(id) != null) watch.fail(fault);
      }),
    );
  }

  /// Is done once all that was asked of it so far is.
  Future<void> get settled => _unwatch(0xffffffff).catchError(_failed);

  /// Ends it. The files it had open are let go once this is done, and nothing is kept or shown from now on.
  Future<void> end() {
    final ended = _end();
    _opened++;
    _timer?.cancel();
    _again?.cancel();
    _watches.clear();
    return ended;
  }

  /// A turn that fails, for a test of what comes after.
  Future<void> debugFail() => _fail();

  /// Takes in what a turn changed (`Parcel` in running.rs): every watch has it before anything that was waiting for the turn.
  void _take(In i) {
    for (final (name, value) in i.list(() => (i.text(), i.text()))) {
      for (final part in _parts.where((part) => part._has(name))) {
        part._kept[name] = value;
        part._keep(name, value);
      }
    }
    for (final (name, bytes) in i.list(() => (i.text(), i.maybe(i.bytes)))) {
      for (final part in _parts.where((part) => part._keepBlock != null)) {
        bytes == null ? part._blocks.remove(name) : part._blocks[name] = bytes;
        part._keepBlock!(name, bytes);
      }
    }
    final seen = i.list(() => (i.u32(), i.bytes())), asked = i.list(() => (i.u32(), i.u32(), i.bytes()));
    _wakeAt(i.maybe(i.i64));
    for (final (watch, what) in seen) {
      _watches[watch]?.show(In(what));
    }
    for (final (ticket, question, given) in asked) {
      unawaited(_answer(ticket, question, given));
    }
  }

  void _wakeAt(int? time) {
    if (time == _wakes) return;
    _timer?.cancel();
    _wakes = time;
    if (time == null) return;
    _timer = _after(Duration(milliseconds: max(0, time - _now)), () {
      _wakes = null;
      _due = time;
      unawaited(_wake().catchError(_failed, test: _behind));
    });
  }

  Future<void> _answer(int ticket, int question, Uint8List given) async {
    final opened = _opened, said = Memory();
    var done = true;
    try {
      await _ask(_host, question, In(given), said);
    } catch (error, at) {
      done = false;
      // A mistake in the app is said as any other, but nobody waits for the answer meanwhile.
      if (error is Error) Zone.current.handleUncaughtError(error, at);
    }
    if (ticket != 0 && opened == _opened) await _said(ticket, done ? said.written : null).catchError(_failed, test: _behind);
  }
}

/// A part of a core that begins with something of its own: the rail, the conversations.
class CorePart {
  /// [kept] is what was kept last time under each name the part has, empty where nothing was. A new value is given to
  /// [keep]. [begin] is run each time the core is opened, to begin the part and tell it what is not kept.
  ///
  /// A name that begins with one of [under] is the part's too, though nothing was kept under it yet: one for each room, or
  /// for each person.
  ///
  /// In a browser, which has no database, the larger things are kept as [blocks]. A changed one is given to [keepBlock], and
  /// null for one that is to go.
  CorePart({
    Map<String, String> kept = const {},
    List<String> under = const [],
    void Function(String name, String value) keep = _nowhere,
    Map<String, Uint8List> blocks = const {},
    void Function(String name, Uint8List? bytes)? keepBlock,
    required void Function(Core) begin,
  }) : _kept = {...kept},
      _under = under,
      _keep = keep,
      _blocks = {...blocks},
      _keepBlock = keepBlock,
      _begin = begin;

  final Map<String, String> _kept;
  final List<String> _under;
  bool _has(String name) => _kept.containsKey(name) || _under.any(name.startsWith);

  final void Function(String name, String value) _keep;
  final Map<String, Uint8List> _blocks;
  final void Function(String name, Uint8List? bytes)? _keepBlock;
  final void Function(Core) _begin;

  static void _nowhere(String _, String _) {}
}

typedef _Watch = ({int number, void Function(Out) write, void Function(In) show, void Function(Object) fail});
