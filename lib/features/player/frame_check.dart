/// Frame check: notices when playback stutters and says so in the app log.
///
/// The player reads a few of mpv's own counters every few seconds while a
/// video plays (dropped frames, late frames, "waiting for the stream", how
/// many seconds are buffered) and hands each read to [FrameCheck.add]. This
/// class works out what changed since the read before and only produces a
/// log line when something went wrong. When playback is healthy it stays
/// silent.
///
/// It never talks to mpv or the logger itself, so it can be tested on its
/// own. The player controller does the reading and writes the lines it gets
/// back.
library;

/// One read of mpv's counters, taken by the player.
class FrameSample {
  const FrameSample({
    required this.counting,
    this.frameDrops,
    this.decoderDrops,
    this.lateFrames,
    this.waitingForCache = false,
    this.cacheSeconds,
    this.position,
    this.rate = 1.0,
  });

  /// True when this read should count: the video has shown its first frame,
  /// it is playing (not paused by the user) and mpv is not seeking. When
  /// false, the read only becomes the new starting point for the next one.
  final bool counting;

  /// mpv `frame-drop-count`: frames the video output threw away so far.
  /// Null when mpv could not say.
  final int? frameDrops;

  /// mpv `decoder-frame-drop-count`: frames the decoder threw away so far.
  final int? decoderDrops;

  /// mpv `vo-delayed-frame-count`: frames that were shown late so far.
  final int? lateFrames;

  /// mpv `paused-for-cache`: true while mpv holds playback to wait for more
  /// of the stream to arrive.
  final bool waitingForCache;

  /// mpv `demuxer-cache-duration`: seconds of video buffered ahead. Null when
  /// unknown or not worth judging (a local file, or the last moments of the
  /// video, where the buffer runs out on purpose).
  final double? cacheSeconds;

  /// Where playback was at this read. Used to spot a seek that happened
  /// between two reads (a jump the counters should not be blamed for).
  final Duration? position;

  /// Playback speed at this read (1.0 is normal).
  final double rate;
}

/// Counts stutters between reads and turns them into a few log lines.
///
/// Two kinds of line come out of [add]:
/// * at the start of a stall, straight away:
///   `[frames] waiting for the stream (cache 0.3s)` (at most one of these
///   per summary window, further stalls are only counted);
/// * once a window (60 s by default) has passed and something went wrong in
///   it, one summary:
///   `[frames] last 60s: 12 dropped (decoder 3), 4 late, cache waits 2, cache 1.4-18.0s`
///
/// "dropped" is the video output drops plus the decoder drops, and the
/// number in brackets is the decoder part alone.
class FrameCheck {
  FrameCheck({
    this.window = const Duration(seconds: 60),
    this.lowCacheSeconds = 2.0,
  });

  /// How long one summary covers.
  final Duration window;

  /// Buffered seconds under which the stream counts as running low.
  final double lowCacheSeconds;

  // The previous read: its counters are the starting point for the next
  // one's differences. Null before the first read and after a reset.
  int? _lastFrameDrops;
  int? _lastDecoderDrops;
  int? _lastLateFrames;
  Duration? _lastPosition;
  DateTime? _lastAt;
  bool _haveLast = false;

  // Whether the previous read counted. Differences are only taken between
  // two counting reads, so frames dropped while paused, seeking or before
  // the first frame never leak into the next counting read.
  bool _lastCounted = false;

  // Whether the previous read was already waiting for the stream, so one
  // long stall is counted once, not on every read.
  bool _wasWaiting = false;

  // What the current window has collected so far.
  DateTime? _windowStart;
  int _frameDrops = 0;
  int _decoderDrops = 0;
  int _lateFrames = 0;
  int _cacheWaits = 0;
  int _lowCacheReads = 0;
  double? _cacheMin;
  double? _cacheMax;
  bool _stallLineThisWindow = false;

  /// Takes one read [s] made at [now] and returns the log lines to write
  /// (usually none).
  List<String> add(FrameSample s, DateTime now) {
    final lines = <String>[];
    final counts = s.counting && !_jumpedSinceLast(s, now);
    if (counts) {
      // The window begins at the read before this one when that one counted,
      // since the differences below cover the time since then.
      _windowStart ??= _lastCounted ? (_lastAt ?? now) : now;
      if (_lastCounted) {
        _frameDrops += _grew(_lastFrameDrops, s.frameDrops);
        _decoderDrops += _grew(_lastDecoderDrops, s.decoderDrops);
        _lateFrames += _grew(_lastLateFrames, s.lateFrames);
      }
      if (s.waitingForCache && !_wasWaiting) {
        // A new stall just began.
        _cacheWaits++;
        if (!_stallLineThisWindow) {
          _stallLineThisWindow = true;
          lines.add(
            '[frames] waiting for the stream '
            '(cache ${_secs(s.cacheSeconds)})',
          );
        }
      }
      final cache = s.cacheSeconds;
      if (cache != null) {
        _cacheMin = _cacheMin == null || cache < _cacheMin! ? cache : _cacheMin;
        _cacheMax = _cacheMax == null || cache > _cacheMax! ? cache : _cacheMax;
        // A stall already counts on its own; this is for "about to stall".
        if (cache < lowCacheSeconds && !s.waitingForCache) _lowCacheReads++;
      }
    }
    // Paused, seeking or a jump: an ongoing wait is not a new stall later.
    _wasWaiting = s.waitingForCache;
    _remember(s, now);
    _lastCounted = counts;
    final start = _windowStart;
    if (start != null && now.difference(start) >= window) {
      final summary = _summary(now);
      if (summary != null) lines.add(summary);
      _clearWindow();
    }
    return lines;
  }

  /// Ends the current window early (the video is closing or another one is
  /// opening) and returns its summary, or null when nothing went wrong.
  String? flush(DateTime now) {
    final summary = _summary(now);
    _clearWindow();
    return summary;
  }

  /// Forgets everything, for a new video. Any unsent summary is dropped, so
  /// call [flush] first to keep it.
  void reset() {
    _clearWindow();
    _haveLast = false;
    _lastFrameDrops = null;
    _lastDecoderDrops = null;
    _lastLateFrames = null;
    _lastPosition = null;
    _lastAt = null;
    _lastCounted = false;
    _wasWaiting = false;
  }

  /// True when anything went wrong in the current window.
  bool get hasTrouble =>
      _frameDrops > 0 ||
      _decoderDrops > 0 ||
      _lateFrames > 0 ||
      _cacheWaits > 0 ||
      _lowCacheReads > 0;

  // The summary line for the current window, or null when it was healthy.
  String? _summary(DateTime now) {
    final start = _windowStart;
    if (start == null || !hasTrouble) return null;
    final secs = (now.difference(start).inMilliseconds / 1000).round();
    final cache = _cacheMin == null
        ? 'cache unknown'
        : 'cache ${_cacheMin!.toStringAsFixed(1)}-'
              '${_cacheMax!.toStringAsFixed(1)}s';
    return '[frames] last ${secs}s: ${_frameDrops + _decoderDrops} dropped '
        '(decoder $_decoderDrops), $_lateFrames late, '
        'cache waits $_cacheWaits, $cache';
  }

  void _clearWindow() {
    _windowStart = null;
    _frameDrops = 0;
    _decoderDrops = 0;
    _lateFrames = 0;
    _cacheWaits = 0;
    _lowCacheReads = 0;
    _cacheMin = null;
    _cacheMax = null;
    _stallLineThisWindow = false;
  }

  void _remember(FrameSample s, DateTime now) {
    _haveLast = true;
    _lastFrameDrops = s.frameDrops;
    _lastDecoderDrops = s.decoderDrops;
    _lastLateFrames = s.lateFrames;
    _lastPosition = s.position;
    _lastAt = now;
  }

  // True when playback jumped between the previous read and this one: it
  // went backwards, or forwards clearly further than playing could have
  // taken it. That is a seek, so this read is not counted. Falling behind
  // (a stall) is not a jump.
  bool _jumpedSinceLast(FrameSample s, DateTime now) {
    final before = _lastPosition;
    final at = _lastAt;
    final pos = s.position;
    if (!_haveLast || before == null || at == null || pos == null) {
      return false;
    }
    final movedMs = (pos - before).inMilliseconds;
    if (movedMs < -1000) return true;
    final rate = s.rate > 0 ? s.rate : 1.0;
    final expectedMs = now.difference(at).inMilliseconds * rate;
    return movedMs > expectedMs + 2000;
  }

  // How much a counter grew between two reads. Zero when either read is
  // missing, and when the counter went down (mpv starts it over for a new
  // file), so a restart is never counted as a huge drop.
  static int _grew(int? before, int? after) {
    if (before == null || after == null) return 0;
    final d = after - before;
    return d > 0 ? d : 0;
  }

  static String _secs(double? v) =>
      v == null ? 'unknown' : '${v.toStringAsFixed(1)}s';
}
