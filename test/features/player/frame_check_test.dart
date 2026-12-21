import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/features/player/frame_check.dart';

// A read that counts, with the given counters, taken at second [sec] of
// normal-speed playback (so the position moves with the clock).
FrameSample _read(
  int sec, {
  int drops = 0,
  int dec = 0,
  int late = 0,
  bool waiting = false,
  double? cache = 20,
  bool counting = true,
  Duration? position,
}) => FrameSample(
  counting: counting,
  frameDrops: drops,
  decoderDrops: dec,
  lateFrames: late,
  waitingForCache: waiting,
  cacheSeconds: cache,
  position: position ?? Duration(seconds: 100 + sec),
);

void main() {
  final t0 = DateTime(2026, 12, 3, 12);
  DateTime at(int sec) => t0.add(Duration(seconds: sec));

  // Feeds reads every 5 s from [from] to [to] seconds and gathers the lines.
  List<String> run(
    FrameCheck c,
    int from,
    int to,
    FrameSample Function(int sec) make,
  ) {
    final out = <String>[];
    for (var s = from; s <= to; s += 5) {
      out.addAll(c.add(make(s), at(s)));
    }
    return out;
  }

  test('healthy playback logs nothing, even after many minutes', () {
    final c = FrameCheck();
    final lines = run(c, 0, 600, (s) => _read(s, drops: 7, dec: 2, late: 1));
    expect(lines, isEmpty);
    expect(c.flush(at(605)), isNull);
  });

  test('drops and late frames give one summary per minute', () {
    final c = FrameCheck();
    // Counters start high (from before): only growth counts.
    final lines = run(
      c,
      0,
      125,
      (s) => _read(s, drops: 100 + s ~/ 5, dec: 50 + s ~/ 30, late: 10),
    );
    expect(lines, hasLength(2));
    expect(
      lines.first,
      '[frames] last 60s: 14 dropped (decoder 2), 0 late, '
      'cache waits 0, cache 20.0-20.0s',
    );
  });

  test('a stall logs straight away once, and shows in the summary', () {
    final c = FrameCheck();
    final lines = run(c, 0, 60, (s) {
      // Stalls at 10-15 s and again at 30 s.
      final stalled = s == 10 || s == 15 || s == 30;
      return _read(s, waiting: stalled, cache: stalled ? 0.3 : 18.0);
    });
    expect(lines, [
      '[frames] waiting for the stream (cache 0.3s)',
      '[frames] last 60s: 0 dropped (decoder 0), 0 late, '
          'cache waits 2, cache 0.3-18.0s',
    ]);
  });

  test('a low buffer alone is reported', () {
    final c = FrameCheck();
    final lines = run(c, 0, 60, (s) => _read(s, cache: s == 20 ? 1.4 : 9.0));
    expect(lines, [
      '[frames] last 60s: 0 dropped (decoder 0), 0 late, '
          'cache waits 0, cache 1.4-9.0s',
    ]);
  });

  test('reads while paused or not started are not counted', () {
    final c = FrameCheck();
    // Drops pile up while not counting, then nothing changes once it counts.
    final lines = run(c, 0, 120, (s) {
      if (s < 30) return _read(s, drops: s, waiting: true, counting: false);
      return _read(s, drops: 30);
    });
    expect(lines, isEmpty);
  });

  test('a stall already going on while paused is not a new stall', () {
    final c = FrameCheck();
    c.add(_read(0, waiting: true, counting: false), at(0));
    final lines = c.add(_read(5, waiting: true), at(5));
    expect(lines, isEmpty);
  });

  test('a seek between reads is not blamed on playback', () {
    final c = FrameCheck();
    c.add(_read(0, drops: 0), at(0));
    // Jumped 5 minutes ahead and mpv dropped frames catching up.
    final jumped = _read(5, drops: 40, position: const Duration(seconds: 405));
    expect(c.add(jumped, at(5)), isEmpty);
    // Going backwards is a seek too.
    final back = _read(10, drops: 80, position: const Duration(seconds: 10));
    expect(c.add(back, at(10)), isEmpty);
    expect(c.flush(at(15)), isNull);
  });

  test('a frozen position (a stall) still counts', () {
    final c = FrameCheck();
    const frozen = Duration(seconds: 100);
    c.add(_read(0, position: frozen), at(0));
    c.add(_read(5, drops: 3, position: frozen), at(5));
    expect(c.flush(at(5)), startsWith('[frames] last 5s: 3 dropped'));
  });

  test('a counter that starts over (new file) is not a huge drop', () {
    final c = FrameCheck();
    c.add(_read(0, drops: 500), at(0));
    c.add(_read(5, drops: 2), at(5));
    expect(c.flush(at(10)), isNull);
  });

  test('flush gives the unsent summary, reset forgets everything', () {
    final c = FrameCheck();
    c.add(_read(0), at(0));
    c.add(_read(5, late: 4), at(5));
    expect(
      c.flush(at(5)),
      '[frames] last 5s: 0 dropped (decoder 0), 4 late, '
      'cache waits 0, cache 20.0-20.0s',
    );
    // Nothing left after a flush.
    expect(c.flush(at(6)), isNull);
    c.add(_read(10, late: 9), at(10));
    c.reset();
    // After a reset the next read is only a starting point.
    c.add(_read(15, late: 20), at(15));
    expect(c.flush(at(15)), isNull);
  });

  test('missing counters count as nothing and cache shows unknown', () {
    final c = FrameCheck();
    c.add(
      const FrameSample(counting: true, frameDrops: 1, cacheSeconds: null),
      at(0),
    );
    c.add(
      const FrameSample(
        counting: true,
        frameDrops: 3,
        waitingForCache: true,
        cacheSeconds: null,
      ),
      at(5),
    );
    expect(
      c.flush(at(5)),
      '[frames] last 5s: 2 dropped (decoder 0), 0 late, '
      'cache waits 1, cache unknown',
    );
  });
}
