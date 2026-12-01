import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/desktop/desktop_chrome_colors.dart';
import '../../core/theme/app_colors.dart';
import '../../core/theme/app_text.dart';
import '../../core/ui/desktop_docked_panel.dart';
import '../../l10n/l10n.dart';
import 'profile_image_crop_math.dart';

/// Lets the user zoom, pan and crop a freshly picked profile picture before
/// it is uploaded, and returns the bytes to upload.
///
/// - GIF files skip the cropper and come back unchanged, so an animated
///   avatar keeps its animation (the uploader still optimizes it).
/// - Bytes Flutter cannot decode also come back unchanged; the uploader
///   then reports its usual "couldn't upload" error.
/// - Returns null when the user cancels.
Future<Uint8List?> cropProfileImageForUpload(
  BuildContext context,
  Uint8List bytes,
  ProfileImageCropKind kind,
) async {
  if (isGifBytes(bytes)) return bytes;
  final picture = await decodeProfileCropPreview(bytes);
  if (picture == null) return bytes;
  if (!context.mounted) {
    picture.dispose();
    return null;
  }
  try {
    return await showDialog<Uint8List>(
      context: context,
      useRootNavigator: false,
      builder: (_) =>
          ProfileImageCropperDialog(bytes: bytes, picture: picture, kind: kind),
    );
  } finally {
    picture.dispose();
  }
}

/// Decodes [bytes] for the on-screen preview, scaled down so the longest
/// side is at most 2048 px (the saved crop is cut from the full original).
/// Returns null when the bytes are not a picture Flutter can show.
Future<ui.Image?> decodeProfileCropPreview(Uint8List bytes) async {
  try {
    final buffer = await ui.ImmutableBuffer.fromUint8List(bytes);
    final codec = await ui.instantiateImageCodecWithSize(
      buffer,
      getTargetSize: (w, h) {
        final longest = math.max(w, h);
        if (longest <= 2048) return ui.TargetImageSize(width: w, height: h);
        final s = 2048 / longest;
        return ui.TargetImageSize(
          width: math.max(1, (w * s).round()),
          height: math.max(1, (h * s).round()),
        );
      },
    );
    final frame = await codec.getNextFrame();
    codec.dispose();
    return frame.image;
  } catch (_) {
    return null;
  }
}

/// Windows graphite dialog: the picture under a fixed crop frame (circle for
/// the avatar, the 2.7:1 strip for the cover). Drag to pan; mouse wheel,
/// the slider or Ctrl+= / Ctrl+- to zoom; Reset; Enter saves, Esc cancels.
/// Pops with the cropped bytes on Save, null on Cancel.
class ProfileImageCropperDialog extends StatefulWidget {
  /// Dialog for the original file [bytes], previewed with [picture].
  const ProfileImageCropperDialog({
    super.key,
    required this.bytes,
    required this.picture,
    required this.kind,
  });

  /// The original file, which the saved crop is cut from.
  final Uint8List bytes;

  /// The decoded (maybe scaled-down) preview of [bytes]. Owned by the caller.
  final ui.Image picture;

  /// Avatar or banner: frame shape and output size.
  final ProfileImageCropKind kind;

  @override
  State<ProfileImageCropperDialog> createState() =>
      _ProfileImageCropperDialogState();
}

class _ProfileImageCropperDialogState extends State<ProfileImageCropperDialog> {
  /// Current zoom, [ProfileCropGeometry.minZoom]..[ProfileCropGeometry.maxZoom].
  double _zoom = ProfileCropGeometry.minZoom;

  /// Picture centre minus frame centre, in screen pixels.
  Offset _offset = Offset.zero;

  /// Zoom when the current drag/pinch began.
  double _gestureStartZoom = ProfileCropGeometry.minZoom;

  /// True while the crop is being encoded after Save.
  bool _saving = false;

  /// True while the mouse button is down on the picture (grabbing cursor).
  bool _dragging = false;

  /// Geometry from the last layout, used by keys, slider and Save.
  ProfileCropGeometry? _geometry;

  /// Size of the preview picture in pixels.
  Size get _imageSize => Size(
    widget.picture.width.toDouble(),
    widget.picture.height.toDouble(),
  );

  /// Zooms to [zoom] keeping the picture point under [focal] (relative to
  /// the frame centre) still.
  void _zoomTo(double zoom, {Offset focal = Offset.zero}) {
    final g = _geometry;
    if (g == null) return;
    final next = ProfileCropGeometry.clampZoom(zoom);
    setState(() {
      _offset = g.zoomAround(
        offset: _offset,
        fromZoom: _zoom,
        toZoom: next,
        focal: focal,
      );
      _zoom = next;
    });
  }

  /// One keyboard zoom step in or out.
  void _stepZoom(bool zoomIn) => _zoomTo(zoomIn ? _zoom * 1.2 : _zoom / 1.2);

  /// Back to the whole picture covering the frame, centred.
  void _reset() => setState(() {
    _zoom = ProfileCropGeometry.minZoom;
    _offset = Offset.zero;
  });

  void _cancel() {
    if (!_saving) Navigator.of(context).pop();
  }

  /// Cuts the framed part out of the original bytes in a background isolate
  /// and pops with it.
  Future<void> _save() async {
    final g = _geometry;
    if (g == null || _saving) return;
    final r = g.normalizedSourceRect(_offset, _zoom);
    final kind = widget.kind;
    setState(() => _saving = true);
    Uint8List? out;
    try {
      out = await compute<ProfileCropJob, Uint8List?>(
        renderProfileCrop,
        (
          bytes: widget.bytes,
          left: r.left,
          top: r.top,
          right: r.right,
          bottom: r.bottom,
          outputWidth: kind.outputWidth,
          outputHeight: kind.outputHeight,
          png: kind.png,
        ),
        debugLabel: 'crop profile image',
      );
    } catch (_) {
      out = null;
    }
    if (!mounted) return;
    if (out == null) {
      // Leave the dialog open; the user can retry or cancel.
      setState(() => _saving = false);
      return;
    }
    Navigator.of(context).pop(out);
  }

  /// Mouse wheel zooms at the cursor (one notch is about 1.16x).
  void _onPointerSignal(PointerSignalEvent event, Offset frameCentre) {
    if (event is! PointerScrollEvent) return;
    GestureBinding.instance.pointerSignalResolver.register(event, (e) {
      final scroll = e as PointerScrollEvent;
      final factor = math.pow(1.0015, -scroll.scrollDelta.dy).toDouble();
      _zoomTo(_zoom * factor, focal: scroll.localPosition - frameCentre);
    });
  }

  /// Frame size inside a viewport of [viewport]: the avatar circle or the
  /// banner strip, with a margin so the picture outside it stays visible.
  Size _frameSize(Size viewport) {
    if (widget.kind.circle) {
      final side = math.min(viewport.width, viewport.height) - 48;
      return Size.square(math.max(40, side));
    }
    final width = math.max(80.0, viewport.width - 48);
    final height = width / widget.kind.aspectRatio;
    if (height <= viewport.height - 48) return Size(width, height);
    final h = math.max(30.0, viewport.height - 48);
    return Size(h * widget.kind.aspectRatio, h);
  }

  @override
  Widget build(BuildContext context) {
    final ctrl = {
      const SingleActivator(LogicalKeyboardKey.equal, control: true): () =>
          _stepZoom(true),
      const SingleActivator(LogicalKeyboardKey.add, control: true): () =>
          _stepZoom(true),
      const SingleActivator(LogicalKeyboardKey.numpadAdd, control: true): () =>
          _stepZoom(true),
      const CharacterActivator('+', control: true): () => _stepZoom(true),
      const SingleActivator(LogicalKeyboardKey.minus, control: true): () =>
          _stepZoom(false),
      const SingleActivator(LogicalKeyboardKey.numpadSubtract, control: true):
          () => _stepZoom(false),
      const SingleActivator(LogicalKeyboardKey.digit0, control: true): _reset,
      const SingleActivator(LogicalKeyboardKey.enter): _save,
      const SingleActivator(LogicalKeyboardKey.numpadEnter): _save,
      const SingleActivator(LogicalKeyboardKey.escape): _cancel,
    };
    return CallbackShortcuts(
      bindings: ctrl,
      child: Focus(
        autofocus: true,
        child: Dialog(
          backgroundColor: DesktopPanelColors.surface,
          surfaceTintColor: Colors.transparent,
          insetPadding: const EdgeInsets.all(24),
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(20),
            side: BorderSide(color: DesktopPanelColors.edge),
          ),
          clipBehavior: Clip.antiAlias,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 640),
            child: Padding(
              padding: const EdgeInsets.fromLTRB(22, 18, 22, 18),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    // TODO(l10n): move to app_en.arb.
                    widget.kind.circle ? 'Adjust avatar' : 'Adjust cover',
                    style: AppText.headline.copyWith(
                      fontSize: 20,
                      color: AppColors.textPrimary,
                    ),
                  ),
                  const SizedBox(height: 6),
                  Text(
                    // TODO(l10n): move to app_en.arb.
                    'Drag to move, scroll to zoom. Only the part inside the '
                    'frame is saved.',
                    style: AppText.caption.copyWith(
                      color: AppColors.textSecondary,
                    ),
                  ),
                  const SizedBox(height: 14),
                  _viewport(),
                  const SizedBox(height: 12),
                  _zoomRow(context),
                  const SizedBox(height: 14),
                  _buttons(context),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  /// The picture, the dimmed area outside the frame, and the frame outline.
  Widget _viewport() => ClipRRect(
    borderRadius: BorderRadius.circular(14),
    child: SizedBox(
      height: widget.kind.circle ? 360 : 300,
      child: LayoutBuilder(
        builder: (context, box) {
          final viewport = Size(box.maxWidth, box.maxHeight);
          final frame = _frameSize(viewport);
          final g = ProfileCropGeometry(frame: frame, image: _imageSize);
          _geometry = g;
          final offset = g.clampOffset(_offset, _zoom);
          final centre = viewport.center(Offset.zero);
          final shown = g.displaySize(_zoom);
          final frameRect = Rect.fromCenter(
            center: centre,
            width: frame.width,
            height: frame.height,
          );
          return Listener(
            onPointerSignal: (e) => _onPointerSignal(e, centre),
            child: MouseRegion(
              cursor: _dragging
                  ? SystemMouseCursors.grabbing
                  : SystemMouseCursors.grab,
              child: GestureDetector(
                key: const ValueKey('profile-crop-viewport'),
                behavior: HitTestBehavior.opaque,
                onScaleStart: (_) {
                  _gestureStartZoom = _zoom;
                  setState(() => _dragging = true);
                },
                onScaleUpdate: (d) {
                  // Pinch (trackpad / touch) zooms about the fingers; a
                  // plain mouse drag only pans.
                  if (d.scale != 1) {
                    _zoomTo(
                      _gestureStartZoom * d.scale,
                      focal: d.localFocalPoint - centre,
                    );
                  }
                  setState(
                    () => _offset = g.clampOffset(
                      _offset + d.focalPointDelta,
                      _zoom,
                    ),
                  );
                },
                onScaleEnd: (_) => setState(() => _dragging = false),
                child: Stack(
                  children: [
                    const Positioned.fill(
                      child: ColoredBox(color: Color(0xFF0A0A0D)),
                    ),
                    Positioned(
                      left: centre.dx + offset.dx - shown.width / 2,
                      top: centre.dy + offset.dy - shown.height / 2,
                      width: shown.width,
                      height: shown.height,
                      child: RawImage(
                        image: widget.picture,
                        fit: BoxFit.fill,
                        filterQuality: FilterQuality.medium,
                      ),
                    ),
                    Positioned.fill(
                      child: IgnorePointer(
                        child: CustomPaint(
                          painter: _CropMaskPainter(
                            frame: frameRect,
                            circle: widget.kind.circle,
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          );
        },
      ),
    ),
  );

  /// Zoom out / slider / zoom in, plus Reset.
  Widget _zoomRow(BuildContext context) => Row(
    children: [
      IconButton(
        // TODO(l10n): move to app_en.arb.
        tooltip: 'Zoom out (Ctrl+-)',
        onPressed: _zoom > ProfileCropGeometry.minZoom
            ? () => _stepZoom(false)
            : null,
        icon: const Icon(Icons.zoom_out_rounded),
        color: AppColors.textSecondary,
      ),
      Expanded(
        child: Slider(
          key: const ValueKey('profile-crop-zoom'),
          value: _zoom,
          min: ProfileCropGeometry.minZoom,
          max: ProfileCropGeometry.maxZoom,
          activeColor: AppColors.accent,
          inactiveColor: DesktopPanelColors.edge,
          onChanged: _zoomTo,
        ),
      ),
      IconButton(
        // TODO(l10n): move to app_en.arb.
        tooltip: 'Zoom in (Ctrl+=)',
        onPressed: _zoom < ProfileCropGeometry.maxZoom
            ? () => _stepZoom(true)
            : null,
        icon: const Icon(Icons.zoom_in_rounded),
        color: AppColors.textSecondary,
      ),
      const SizedBox(width: 6),
      TextButton.icon(
        key: const ValueKey('profile-crop-reset'),
        onPressed: _reset,
        style: TextButton.styleFrom(foregroundColor: AppColors.textSecondary),
        icon: const Icon(Icons.restart_alt_rounded, size: 18),
        label: Text(context.l10n.reset),
      ),
    ],
  );

  /// Cancel and the accent Save button (spinner while encoding).
  Widget _buttons(BuildContext context) => Row(
    mainAxisAlignment: MainAxisAlignment.end,
    children: [
      TextButton(
        key: const ValueKey('profile-crop-cancel'),
        onPressed: _saving ? null : _cancel,
        style: TextButton.styleFrom(foregroundColor: AppColors.textSecondary),
        child: Text(context.l10n.cancel),
      ),
      const SizedBox(width: 8),
      FilledButton(
        key: const ValueKey('profile-crop-save'),
        onPressed: _saving ? null : _save,
        style: FilledButton.styleFrom(
          backgroundColor: AppColors.accent,
          foregroundColor: DesktopChrome.onAccent(AppColors.accent),
        ),
        child: _saving
            ? SizedBox.square(
                dimension: 16,
                child: CircularProgressIndicator(
                  strokeWidth: 2,
                  color: DesktopChrome.onAccent(AppColors.accent),
                ),
              )
            : Text(context.l10n.save),
      ),
    ],
  );
}

/// Darkens everything outside the crop [frame] and outlines it (a circle
/// for the avatar, a rounded strip for the banner).
class _CropMaskPainter extends CustomPainter {
  /// Mask around [frame]; [circle] draws the frame round.
  const _CropMaskPainter({required this.frame, required this.circle});

  /// The crop frame in viewport coordinates.
  final Rect frame;

  /// True for the round avatar frame.
  final bool circle;

  @override
  void paint(Canvas canvas, Size size) {
    final hole = Path();
    if (circle) {
      hole.addOval(frame);
    } else {
      hole.addRRect(RRect.fromRectAndRadius(frame, const Radius.circular(6)));
    }
    final mask = Path.combine(
      PathOperation.difference,
      Path()..addRect(Offset.zero & size),
      hole,
    );
    canvas.drawPath(mask, Paint()..color = const Color(0xA6000000));
    canvas.drawPath(
      hole,
      Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2
        ..color = const Color(0xE6FFFFFF),
    );
  }

  @override
  bool shouldRepaint(_CropMaskPainter old) =>
      old.frame != frame || old.circle != circle;
}
