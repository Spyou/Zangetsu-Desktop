import 'dart:async';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/widgets.dart';

import '../desktop/cloudstream_runtime.dart';
import '../desktop/desktop_process_memory.dart';
import '../desktop/extension_runtime.dart';
import 'app_logger.dart';
import 'open_players.dart';

/// One look at the app's memory. All sizes are in bytes.
class MemorySample {
  const MemorySample({
    required this.app,
    this.programs = const {},
    this.imageBytes = 0,
    this.images = 0,
    this.liveImages = 0,
    this.loadingImages = 0,
  });

  /// The app itself, without the programs it started.
  final int app;

  /// Engines and other programs the app started, by name.
  final Map<String, int> programs;

  /// Decoded pictures in the picture cache: their size and number.
  final int imageBytes, images;

  /// Pictures something still holds on to. These are NOT limited by the
  /// cache size, so this climbing means pages or rows keep them alive.
  final int liveImages;
  final int loadingImages;
}

/// Decides which samples are worth a line, and writes them.
class MemoryMoves {
  /// Smallest rise or fall that is written down.
  static const smallestMove = 10 << 20;

  /// Without any move, a line is still written this often.
  static const quietLine = Duration(minutes: 1);

  MemorySample? _last;
  Duration _lastAt = Duration.zero;

  /// The sample the next line is compared with.
  MemorySample? get last => _last;

  /// Whether [now] moved enough since the last line. The step grows with the
  /// total (2%), so a 5 GB leak does not push its own start out of the log.
  bool shouldWrite(MemorySample now, Duration at) {
    final last = _last;
    if (last == null || at - _lastAt >= quietLine) return true;
    if (_moved(last.app, now.app)) return true;
    for (final name in {...last.programs.keys, ...now.programs.keys}) {
      final before = last.programs[name], after = now.programs[name];
      // Started or stopped, or a real change in size.
      if (before == null || after == null || _moved(before, after)) {
        return true;
      }
    }
    return false;
  }

  static bool _moved(int before, int after) =>
      (after - before).abs() >= math.max(smallestMove, before ~/ 50);

  /// The line for [now], with every change since the previous line.
  String line(
    MemorySample now,
    Duration at, {
    List<(String, int?)> players = const [],
    String place = '',
    String after = '',
  }) {
    final last = _last;
    final names = {...?last?.programs.keys, ...now.programs.keys}.toList()
      ..sort();
    final programs = [
      for (final name in names)
        now.programs[name] == null
            ? '$name stopped (-${_mb(last!.programs[name]!)})'
            : '$name ${_mb(now.programs[name]!)} MB'
                  '${last != null && last.programs[name] == null ? ' started' : _change(last?.programs[name], now.programs[name]!)}',
    ];
    final live = last == null ? 0 : now.liveImages - last.liveImages;
    final parts = [
      'app ${_mb(now.app)} MB${_change(last?.app, now.app)}',
      'pictures ${_mb(now.imageBytes)} MB'
          '${_change(last?.imageBytes, now.imageBytes)}'
          ' ${now.images} cached, ${now.liveImages} in use'
          '${live == 0 ? '' : ' (${_signed(live)})'}'
          '${now.loadingImages == 0 ? '' : ', ${now.loadingImages} loading'}',
      players.isEmpty
          ? 'players 0'
          : 'players ${players.length}: ${[
              for (final (label, bytes) in players)
                bytes == null ? label : '$label ${_mb(bytes)} MB',
            ].join(', ')}',
      programs.isEmpty ? 'engines none' : programs.join(', '),
      if (place.isNotEmpty) place,
      if (after.isNotEmpty) 'after: $after',
    ];
    _last = now;
    _lastAt = at;
    return '[memory] ${parts.join(' · ')}';
  }

  static int _mb(int bytes) => (bytes / (1 << 20)).round();

  static String _signed(int value) => value < 0 ? '$value' : '+$value';

  static String _change(int? before, int now) {
    if (before == null) return '';
    final change = _mb(now) - _mb(before);
    return change == 0 ? '' : ' (${_signed(change)})';
  }
}

/// Windows: writes every real rise and fall of the app's memory to its own
/// log, with what was open and what the app had just done. That log is sent
/// and exported together with the normal one.
class MemoryWatch {
  MemoryWatch._();

  /// How often memory is looked at. Reading it takes well under a
  /// millisecond and writes nothing unless it moved.
  static const every = Duration(seconds: 2);

  static Timer? _timer;
  static bool _busy = false;
  static final _moves = MemoryMoves();
  static final _clock = Stopwatch();

  /// The dock tab in front and how many pages are open on top of each other;
  /// filled in by the shell and the navigator.
  static String tab = '';
  static int pages = 0;

  /// Starts watching; does nothing in tests or away from Windows.
  static Future<void> start() async {
    if (_timer != null ||
        !Platform.isWindows ||
        Platform.environment['FLUTTER_TEST'] == 'true') {
      return;
    }
    _clock.start();
    _timer = Timer.periodic(every, (_) => unawaited(_look()));
    await AppLogger.memory.init();
    AppLogger.memory.log('[memory] ---- app started ----');
  }

  static Future<void> _look() async {
    if (_busy) return;
    _busy = true;
    try {
      final now = _sample();
      final at = _clock.elapsed;
      if (!_moves.shouldWrite(now, at)) return;
      final after = AppLogger.instance.lastLine;
      AppLogger.memory.log(
        _moves.line(
          now,
          at,
          players: await OpenPlayers.read(),
          place: [if (tab.isNotEmpty) 'tab $tab', 'pages $pages'].join(' '),
          after: after.length > 110 ? after.substring(0, 110) : after,
        ),
      );
    } catch (_) {
      // Measuring must never disturb the app.
    } finally {
      _busy = false;
    }
  }

  static MemorySample _sample() {
    final cache = PaintingBinding.instance.imageCache;
    final windows = DesktopProcessMemory.instance;
    final programs = <String, int>{};
    for (final child in windows?.children() ?? const <ChildProcess>[]) {
      final name = child.pid == DesktopCloudStream.instance.enginePid
          ? 'CloudStream engine'
          : child.pid == DesktopExtensionRuntime.instance.enginePid
          ? 'Aniyomi/Mihon engine'
          : child.name;
      programs[name] = (programs[name] ?? 0) + child.bytes;
    }
    return MemorySample(
      app: windows?.self() ?? ProcessInfo.currentRss,
      programs: programs,
      imageBytes: cache.currentSizeBytes,
      images: cache.currentSize,
      liveImages: cache.liveImageCount,
      loadingImages: cache.pendingImageCount,
    );
  }
}

/// Counts the pages open on top of each other for [MemoryWatch].
class MemoryPageObserver extends NavigatorObserver {
  @override
  void didPush(Route<dynamic> route, Route<dynamic>? previousRoute) =>
      MemoryWatch.pages++;

  @override
  void didPop(Route<dynamic> route, Route<dynamic>? previousRoute) =>
      MemoryWatch.pages--;

  @override
  void didRemove(Route<dynamic> route, Route<dynamic>? previousRoute) =>
      MemoryWatch.pages--;
}
