import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:image/image.dart' as img;
import 'package:watch_app/core/metadata/logo_tone.dart';

/// A 60×20 PNG logo: a transparent canvas with a [ink] coloured bar in the
/// middle — the shape of a title word on a transparent logo.
Uint8List _logo(img.ColorRgba8 ink) {
  final image = img.Image(width: 60, height: 20, numChannels: 4);
  img.fill(image, color: img.ColorRgba8(0, 0, 0, 0));
  img.fillRect(image, x1: 10, y1: 6, x2: 50, y2: 14, color: ink);
  return Uint8List.fromList(img.encodePng(image));
}

void main() {
  test('a black title on a transparent canvas is dark', () {
    expect(logoToneOfBytes(_logo(img.ColorRgba8(0, 0, 0, 255))), LogoTone.dark);
  });

  test('a white title on a transparent canvas is light', () {
    expect(
      logoToneOfBytes(_logo(img.ColorRgba8(255, 255, 255, 255))),
      LogoTone.light,
    );
  });

  test('a dark grey title is still too dark to read', () {
    expect(
      logoToneOfBytes(_logo(img.ColorRgba8(60, 60, 60, 255))),
      LogoTone.dark,
    );
  });

  test('a saturated red title reads on black and is kept', () {
    expect(
      logoToneOfBytes(_logo(img.ColorRgba8(255, 0, 0, 255))),
      LogoTone.light,
    );
  });

  test('transparent canvas is ignored, not counted as black', () {
    final image = img.Image(width: 200, height: 50, numChannels: 4);
    img.fill(image, color: img.ColorRgba8(0, 0, 0, 0));
    // A tiny white mark on a big empty canvas.
    img.fillRect(
      image,
      x1: 0,
      y1: 0,
      x2: 3,
      y2: 3,
      color: img.ColorRgba8(255, 255, 255, 255),
    );
    expect(logoLuminance(image), closeTo(1.0, 0.001));
  });

  test('a fully transparent or broken file is unknown', () {
    expect(
      logoToneOfBytes(_logo(img.ColorRgba8(0, 0, 0, 0))),
      LogoTone.unknown,
    );
    expect(logoToneOfBytes(Uint8List.fromList([1, 2, 3])), LogoTone.unknown);
  });

  test('measuring off the UI thread gives the same answer', () async {
    expect(
      await measureLogoTone(_logo(img.ColorRgba8(0, 0, 0, 255))),
      LogoTone.dark,
    );
  });

  test('tones survive a round trip through the cache', () {
    for (final tone in LogoTone.values) {
      expect(LogoTone.fromStorage(tone.storageName), tone);
    }
    expect(LogoTone.fromStorage('nonsense'), isNull);
  });
}
