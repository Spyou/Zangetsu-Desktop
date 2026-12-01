import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:image/image.dart' as img;

/// How readable a title logo is on the app's near-black backgrounds.
///
/// TMDB often has the same title art twice — once in black for light posters
/// and once in white — and nothing in its metadata says which is which. A
/// black logo drawn over the dark hero is invisible ("Your Lie in April"
/// showed no title at all), so every logo is measured once from its pixels.
enum LogoTone {
  /// Bright enough to read on a dark background as it is.
  light,

  /// Too dark to read on a dark background; draw it recoloured to white.
  dark,

  /// Could not be loaded or decoded; drawn as it is.
  unknown;

  /// The value saved in the logo cache for this tone.
  String get storageName => name;

  /// Reads a tone saved by [storageName]; null for anything else.
  static LogoTone? fromStorage(String? value) {
    for (final tone in LogoTone.values) {
      if (tone.name == value) return tone;
    }
    return null;
  }
}

/// The app's background luminance (AppColors.bg, #0B0B0F, is ~0.004): the
/// colour a logo has to stand out against.
const double _backgroundLuminance = 0.004;

/// The contrast a logo needs against [_backgroundLuminance] to count as
/// readable. 3:1 is WCAG's minimum for large text, which a title logo is.
/// A pure red logo (5.2:1) passes, black (1.1:1) and dark grey fail.
const double minReadableContrast = 3.0;

/// Pixels more transparent than this are the logo's empty canvas, not ink,
/// and are left out of the average.
const double _inkAlpha = 0.1;

/// Most pixels sampled per logo. A w500 logo is ~500×120; sampling a grid of
/// at most this many keeps the measurement well under a millisecond.
const int _maxSamples = 20000;

/// Linearises one sRGB channel (0..1) for WCAG relative luminance.
double _linear(double c) =>
    c <= 0.03928 ? c / 12.92 : math.pow((c + 0.055) / 1.055, 2.4).toDouble();

/// Alpha-weighted mean relative luminance (0 = black, 1 = white) of the
/// opaque pixels of [image], or null when it has no visible pixels at all.
///
/// Transparent pixels are ignored and semi-transparent ones count by their
/// alpha, so a black word on a transparent canvas measures 0 (dark) and a
/// white one 1 (light), however much empty canvas surrounds the letters.
double? logoLuminance(img.Image image) {
  final w = image.width;
  final h = image.height;
  if (w == 0 || h == 0) return null;
  // Sample a regular grid rather than every pixel on big logos.
  final step = math.max(1, math.sqrt(w * h / _maxSamples).ceil());
  var sum = 0.0;
  var weight = 0.0;
  for (var y = 0; y < h; y += step) {
    for (var x = 0; x < w; x += step) {
      final p = image.getPixel(x, y);
      final a = p.aNormalized.toDouble();
      if (a < _inkAlpha) continue;
      final l =
          0.2126 * _linear(p.rNormalized.toDouble()) +
          0.7152 * _linear(p.gNormalized.toDouble()) +
          0.0722 * _linear(p.bNormalized.toDouble());
      sum += l * a;
      weight += a;
    }
  }
  return weight == 0 ? null : sum / weight;
}

/// WCAG contrast ratio of a logo with [luminance] against the dark app
/// background.
double contrastOnDark(double luminance) =>
    (luminance + 0.05) / (_backgroundLuminance + 0.05);

/// Tone of a logo with mean [luminance] (see [logoLuminance]).
LogoTone toneForLuminance(double? luminance) {
  if (luminance == null) return LogoTone.unknown;
  return contrastOnDark(luminance) < minReadableContrast
      ? LogoTone.dark
      : LogoTone.light;
}

/// Decodes encoded logo [bytes] (PNG, JPEG, WebP…) and measures their tone.
/// Pure and synchronous: run it through [measureLogoTone] to keep it off the
/// UI thread.
LogoTone logoToneOfBytes(Uint8List bytes) {
  try {
    final image = img.decodeImage(bytes);
    if (image == null) return LogoTone.unknown;
    return toneForLuminance(logoLuminance(image));
  } catch (_) {
    // A broken or unsupported file (e.g. an SVG) is simply "unknown".
    return LogoTone.unknown;
  }
}

/// Measures [bytes] on a background isolate, so decoding a logo never costs
/// the UI a frame.
Future<LogoTone> measureLogoTone(Uint8List bytes) =>
    compute(logoToneOfBytes, bytes);
