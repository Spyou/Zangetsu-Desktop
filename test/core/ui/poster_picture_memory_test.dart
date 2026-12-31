import 'dart:async';
import 'dart:ui' as ui;

import 'package:cached_network_image/src/image_provider/multi_image_stream_completer.dart';
import 'package:flutter/painting.dart';
import 'package:flutter_test/flutter_test.dart';

/// Hands out real pictures, but takes a moment per decode like a real poster,
/// and remembers every picture so the test can see which were never freed.
class _SlowCodec implements ui.Codec {
  _SlowCodec({this.frameCount = 1});

  @override
  final int frameCount;

  @override
  int get repetitionCount => frameCount == 1 ? 0 : -1;

  final List<ui.Image> pictures = [];
  bool disposed = false;

  int get leftBehind => pictures.where((p) => !p.debugDisposed).length;

  @override
  Future<ui.FrameInfo> getNextFrame() async {
    await Future<void>.delayed(const Duration(milliseconds: 4));
    final recorder = ui.PictureRecorder();
    ui.Canvas(recorder).drawColor(const ui.Color(0xFF336699), BlendMode.src);
    final drawing = recorder.endRecording();
    final image = await drawing.toImage(4, 6);
    drawing.dispose();
    pictures.add(image);
    return _Frame(image);
  }

  @override
  void dispose() => disposed = true;
}

class _Frame implements ui.FrameInfo {
  _Frame(this.image);

  @override
  final ui.Image image;

  @override
  Duration get duration => const Duration(milliseconds: 10);
}

Future<void> _wait(int ms) => Future<void>.delayed(Duration(milliseconds: ms));

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  /// One poster kept by the image cache while its card scrolls in and out of
  /// view 50 times, each time for [seen] milliseconds.
  Future<_SlowCodec> scrollPast(int seen) async {
    final codec = _SlowCodec();
    final completer = MultiImageStreamCompleter(
      codec: Stream.value(codec),
      scale: 1,
    );
    final kept = completer.keepAlive();
    final first = Completer<void>();
    final loading = ImageStreamListener((info, _) {
      info.dispose();
      if (!first.isCompleted) first.complete();
    });
    completer.addListener(loading);
    await first.future;
    completer.removeListener(loading);
    for (var i = 0; i < 50; i++) {
      final card = ImageStreamListener((info, _) => info.dispose());
      completer.addListener(card);
      await _wait(seen);
      completer.removeListener(card);
      await _wait(8);
    }
    kept.dispose();
    await _wait(30);
    return codec;
  }

  test('a poster in memory is not decoded again when it scrolls back', () async {
    final codec = await scrollPast(12);
    expect(codec.pictures, hasLength(1));
    expect(codec.leftBehind, 0);
    expect(codec.disposed, isTrue);
  });

  test('scrolling past quickly leaves no picture behind', () async {
    final codec = await scrollPast(1);
    expect(
      codec.leftBehind,
      0,
      reason: '${codec.pictures.length} pictures decoded',
    );
  });

  test('a card gone before its first decode ends leaves nothing', () async {
    final codec = _SlowCodec();
    final completer = MultiImageStreamCompleter(
      codec: Stream.value(codec),
      scale: 1,
    );
    final card = ImageStreamListener((info, _) => info.dispose());
    completer.addListener(card);
    await _wait(1);
    completer.removeListener(card);
    await _wait(20);
    expect(codec.leftBehind, 0);
  });

  test('an animated picture frees every frame it showed', () async {
    final binding = TestWidgetsFlutterBinding.instance;
    final codec = _SlowCodec(frameCount: 3);
    final completer = MultiImageStreamCompleter(
      codec: Stream.value(codec),
      scale: 1,
    );
    final kept = completer.keepAlive();
    var shown = 0, clock = 0;
    for (var visit = 0; visit < 3; visit++) {
      // Every second frame the card leaves right as the frame is handed out.
      late ImageStreamListener card;
      card = ImageStreamListener((info, sync) {
        expect(info.image.debugDisposed, isFalse);
        info.dispose();
        if (!sync && (++shown).isEven) completer.removeListener(card);
      });
      completer.addListener(card);
      for (var i = 0; i < 6; i++) {
        await _wait(12);
        binding.handleBeginFrame(Duration(milliseconds: clock += 40));
        binding.handleDrawFrame();
      }
      completer.removeListener(card);
    }
    expect(shown, greaterThan(2));
    kept.dispose();
    await _wait(20);
    expect(codec.leftBehind, 0);
    expect(codec.disposed, isTrue);
  });
}
