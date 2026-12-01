import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter/painting.dart';
import 'package:image/image.dart' as img;

/// The two profile pictures the cropper can make, with the frame shape and
/// the size of the picture it hands to the uploader.
enum ProfileImageCropKind {
  /// Round profile avatar: square crop, shown as a circle, 512x512 PNG.
  avatar(aspectRatio: 1, outputWidth: 512, circle: true, png: true),

  /// Profile cover banner: the 2.7:1 strip the profile editor previews it
  /// at, 1500 wide, JPEG (the cover upload re-encodes to JPEG anyway).
  banner(aspectRatio: 2.7, outputWidth: 1500, circle: false, png: false);

  const ProfileImageCropKind({
    required this.aspectRatio,
    required this.outputWidth,
    required this.circle,
    required this.png,
  });

  /// Frame width divided by frame height.
  final double aspectRatio;

  /// Width in pixels of the saved picture.
  final int outputWidth;

  /// Height in pixels of the saved picture, from [aspectRatio].
  int get outputHeight => (outputWidth / aspectRatio).round();

  /// True when the frame is drawn as a circle (the saved picture is still
  /// square; the app clips avatars round when it shows them).
  final bool circle;

  /// True to save as PNG (keeps transparency), false for JPEG.
  final bool png;
}

/// Pure maths behind the cropper: where the picture sits under the fixed
/// frame for a zoom and pan, and which part of the source picture that is.
///
/// Coordinates: [offset] is how far the picture's centre is moved from the
/// frame's centre, in frame (screen) pixels. Zoom 1 means the picture just
/// covers the frame (no empty edge); [maxZoom] is the closest zoom allowed.
class ProfileCropGeometry {
  /// Geometry for a [frame] of on-screen size over a picture of [image]
  /// pixels.
  const ProfileCropGeometry({required this.frame, required this.image});

  /// Size of the crop frame on screen.
  final Size frame;

  /// Size of the source picture in pixels.
  final Size image;

  /// Smallest zoom: the picture exactly covers the frame.
  static const double minZoom = 1;

  /// Largest zoom, relative to [minZoom].
  static const double maxZoom = 6;

  /// Keeps [zoom] inside [minZoom]..[maxZoom].
  static double clampZoom(double zoom) =>
      zoom.isNaN ? minZoom : zoom.clamp(minZoom, maxZoom).toDouble();

  /// Screen pixels per source pixel at zoom 1 ("cover" fit).
  double get baseScale =>
      math.max(frame.width / image.width, frame.height / image.height);

  /// Screen pixels per source pixel at [zoom].
  double scaleFor(double zoom) => baseScale * clampZoom(zoom);

  /// On-screen size of the whole picture at [zoom].
  Size displaySize(double zoom) {
    final s = scaleFor(zoom);
    return Size(image.width * s, image.height * s);
  }

  /// Limits [offset] so the picture still covers the whole frame at [zoom].
  Offset clampOffset(Offset offset, double zoom) {
    final shown = displaySize(zoom);
    final maxX = math.max(0.0, (shown.width - frame.width) / 2);
    final maxY = math.max(0.0, (shown.height - frame.height) / 2);
    return Offset(
      offset.dx.clamp(-maxX, maxX).toDouble(),
      offset.dy.clamp(-maxY, maxY).toDouble(),
    );
  }

  /// The offset after zooming from [fromZoom] to [toZoom] so the picture
  /// point under [focal] (relative to the frame centre) stays under it,
  /// as a mouse-wheel zoom at the cursor should. Clamped like
  /// [clampOffset].
  Offset zoomAround({
    required Offset offset,
    required double fromZoom,
    required double toZoom,
    Offset focal = Offset.zero,
  }) {
    final ratio = clampZoom(toZoom) / clampZoom(fromZoom);
    return clampOffset(focal - (focal - offset) * ratio, toZoom);
  }

  /// The part of the source picture inside the frame, in source pixels.
  Rect sourceRect(Offset offset, double zoom) {
    final s = scaleFor(zoom);
    final o = clampOffset(offset, zoom);
    final width = frame.width / s;
    final height = frame.height / s;
    final left = image.width / 2 + (-frame.width / 2 - o.dx) / s;
    final top = image.height / 2 + (-frame.height / 2 - o.dy) / s;
    return Rect.fromLTWH(left, top, width, height);
  }

  /// [sourceRect] as fractions (0..1) of the picture's width and height, so
  /// it fits the picture whatever decoder measured it.
  Rect normalizedSourceRect(Offset offset, double zoom) {
    final r = sourceRect(offset, zoom);
    return Rect.fromLTRB(
      (r.left / image.width).clamp(0.0, 1.0),
      (r.top / image.height).clamp(0.0, 1.0),
      (r.right / image.width).clamp(0.0, 1.0),
      (r.bottom / image.height).clamp(0.0, 1.0),
    );
  }
}

/// True for GIF bytes (by the "GIF8" signature). GIFs skip the cropper so an
/// animated avatar stays animated.
bool isGifBytes(Uint8List bytes) =>
    bytes.length >= 4 &&
    bytes[0] == 0x47 &&
    bytes[1] == 0x49 &&
    bytes[2] == 0x46 &&
    bytes[3] == 0x38;

/// Input for [renderProfileCrop]: the original file bytes, the part to keep
/// as 0..1 fractions, and the output size and format.
typedef ProfileCropJob = ({
  Uint8List bytes,
  double left,
  double top,
  double right,
  double bottom,
  int outputWidth,
  int outputHeight,
  bool png,
});

/// Cuts the job's rectangle out of the picture, scales it to the output size
/// and encodes it (PNG or JPEG 92). Returns null when the bytes don't decode.
/// Top-level and pure so it can run in a background isolate via `compute`.
Uint8List? renderProfileCrop(ProfileCropJob job) {
  img.Image? decoded;
  try {
    // The image package can throw (not just return null) on junk bytes.
    decoded = img.decodeImage(job.bytes);
  } catch (_) {
    decoded = null;
  }
  if (decoded == null || decoded.width < 1 || decoded.height < 1) return null;
  // Same upright picture the screen showed (phone photos carry EXIF turns).
  final source = img.bakeOrientation(decoded);
  final x = (job.left * source.width).round().clamp(0, source.width - 1);
  final y = (job.top * source.height).round().clamp(0, source.height - 1);
  final w = ((job.right - job.left) * source.width).round().clamp(
    1,
    source.width - x,
  );
  final h = ((job.bottom - job.top) * source.height).round().clamp(
    1,
    source.height - y,
  );
  final cropped = img.copyCrop(source, x: x, y: y, width: w, height: h);
  final sized = img.copyResize(
    cropped,
    width: job.outputWidth,
    height: job.outputHeight,
    // Averaging when shrinking avoids jagged edges; cubic when enlarging.
    interpolation: w > job.outputWidth
        ? img.Interpolation.average
        : img.Interpolation.cubic,
  );
  return job.png
      ? img.encodePng(sized, level: 6)
      : img.encodeJpg(sized, quality: 92);
}
