import 'dart:typed_data';

import 'package:flutter/painting.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:image/image.dart' as img;
import 'package:watch_app/features/profiles/profile_image_crop_math.dart';

/// Unit tests for the profile cropper's frame/zoom/offset -> source rect
/// maths and the pure crop renderer.
void main() {
  /// Rects compared with a small tolerance (floating-point maths).
  void expectRect(Rect actual, Rect expected) {
    expect(actual.left, closeTo(expected.left, 1e-6));
    expect(actual.top, closeTo(expected.top, 1e-6));
    expect(actual.width, closeTo(expected.width, 1e-6));
    expect(actual.height, closeTo(expected.height, 1e-6));
  }

  group('ProfileCropGeometry', () {
    // 2000x1000 picture under a 200x200 avatar frame: height limits, so
    // zoom 1 shows the middle 1000x1000.
    const square = ProfileCropGeometry(
      frame: Size(200, 200),
      image: Size(2000, 1000),
    );

    test('zoom 1 covers the frame and shows the centre', () {
      expect(square.baseScale, closeTo(0.2, 1e-9));
      expectRect(
        square.sourceRect(Offset.zero, 1),
        const Rect.fromLTWH(500, 0, 1000, 1000),
      );
    });

    test('zoom 2 halves the visible area around the centre', () {
      expectRect(
        square.sourceRect(Offset.zero, 2),
        const Rect.fromLTWH(750, 250, 500, 500),
      );
    });

    test('panning right shows more of the left of the picture', () {
      // +50 screen px at scale 0.2 = 250 source px.
      expectRect(
        square.sourceRect(const Offset(50, 0), 1),
        const Rect.fromLTWH(250, 0, 1000, 1000),
      );
    });

    test('offset is clamped so no empty edge shows', () {
      // At zoom 1 the picture is 400x200 on screen: 100 px spare each side
      // horizontally, none vertically.
      expect(
        square.clampOffset(const Offset(500, 80), 1),
        const Offset(100, 0),
      );
      expectRect(
        square.sourceRect(const Offset(-999, 999), 1),
        const Rect.fromLTWH(1000, 0, 1000, 1000),
      );
    });

    test('zoom is clamped to 1..6', () {
      expect(ProfileCropGeometry.clampZoom(0.2), 1);
      expect(ProfileCropGeometry.clampZoom(40), 6);
      expectRect(
        square.sourceRect(Offset.zero, 99),
        square.sourceRect(Offset.zero, 6),
      );
    });

    test('zoomAround keeps the point under the cursor still', () {
      const focal = Offset(60, -40);
      const before = Offset(10, 0);
      final after = square.zoomAround(
        offset: before,
        fromZoom: 1,
        toZoom: 3,
        focal: focal,
      );
      // Source point under the focal before and after must match.
      Offset sourceAt(Offset offset, double zoom) {
        final r = square.sourceRect(offset, zoom);
        final s = square.scaleFor(zoom);
        return r.topLeft + (focal + const Offset(100, 100)) / s;
      }

      final a = sourceAt(before, 1);
      final b = sourceAt(after, 3);
      expect(b.dx, closeTo(a.dx, 1e-6));
      expect(b.dy, closeTo(a.dy, 1e-6));
    });

    test('banner frame keeps its aspect ratio in source pixels', () {
      const banner = ProfileCropGeometry(
        frame: Size(540, 200),
        image: Size(1000, 1000),
      );
      final r = banner.sourceRect(Offset.zero, 1);
      expect(r.width / r.height, closeTo(2.7, 1e-9));
      expect(r.width, closeTo(1000, 1e-6));
      final n = banner.normalizedSourceRect(Offset.zero, 1);
      expect(n.left, closeTo(0, 1e-9));
      expect(n.right, closeTo(1, 1e-9));
    });
  });

  group('ProfileImageCropKind', () {
    test('output sizes', () {
      expect(ProfileImageCropKind.avatar.outputWidth, 512);
      expect(ProfileImageCropKind.avatar.outputHeight, 512);
      expect(ProfileImageCropKind.banner.outputWidth, 1500);
      expect(ProfileImageCropKind.banner.outputHeight, 556);
    });
  });

  group('renderProfileCrop', () {
    test('cuts the asked part and scales it to the output size', () {
      // Left half red, right half blue.
      final source = img.Image(width: 400, height: 200);
      for (var y = 0; y < 200; y++) {
        for (var x = 0; x < 400; x++) {
          source.setPixelRgb(x, y, x < 200 ? 255 : 0, 0, x < 200 ? 0 : 255);
        }
      }
      final out = renderProfileCrop((
        bytes: Uint8List.fromList(img.encodePng(source)),
        left: 0.5,
        top: 0,
        right: 1,
        bottom: 1,
        outputWidth: 64,
        outputHeight: 64,
        png: true,
      ));
      expect(out, isNotNull);
      final decoded = img.decodePng(out!)!;
      expect(decoded.width, 64);
      expect(decoded.height, 64);
      final p = decoded.getPixel(32, 32);
      expect(p.b, greaterThan(200));
      expect(p.r, lessThan(50));
    });

    test('returns null for bytes that are not a picture', () {
      expect(
        renderProfileCrop((
          bytes: Uint8List.fromList([1, 2, 3, 4]),
          left: 0,
          top: 0,
          right: 1,
          bottom: 1,
          outputWidth: 10,
          outputHeight: 10,
          png: false,
        )),
        isNull,
      );
    });
  });

  test('isGifBytes spots the GIF signature', () {
    expect(isGifBytes(Uint8List.fromList('GIF89a'.codeUnits)), isTrue);
    expect(isGifBytes(Uint8List.fromList([0x89, 0x50, 0x4E, 0x47])), isFalse);
  });
}
