import 'dart:async';

import 'package:flutter/material.dart';

import '../di/injector.dart';
import '../metadata/logo_tone.dart';
import '../metadata/title_logo_service.dart';

/// Keeps a title logo readable over the app's dark artwork.
///
/// Wraps the widget that draws the logo at [url] (a `CachedNetworkImage`,
/// usually). [TitleLogoService] measures the logo once — how dark its
/// visible pixels are — and caches the answer; a logo too dark to read on a
/// dark background (black title art, like "Your Lie in April"'s) is drawn
/// recoloured to white, keeping its shape and transparency. Light logos,
/// and ones that could not be measured, are drawn as they are.
///
/// Until a never-seen logo has been measured it is kept invisible (but laid
/// out), so a black logo never flashes before turning white. The measure
/// uses the same disk-cached file the image downloads, so this adds no wait
/// of its own.
class ReadableTitleLogo extends StatefulWidget {
  const ReadableTitleLogo({super.key, required this.url, required this.child});

  /// The logo image url being drawn by [child].
  final String url;

  /// The widget drawing the logo (and its own text fallback on error).
  final Widget child;

  /// The colour filter a dark logo is drawn through: every visible pixel
  /// becomes white, transparent ones stay transparent.
  static const ColorFilter whiten = ColorFilter.mode(
    Colors.white,
    BlendMode.srcIn,
  );

  @override
  State<ReadableTitleLogo> createState() => _ReadableTitleLogoState();
}

class _ReadableTitleLogoState extends State<ReadableTitleLogo> {
  /// The logo's tone; null while it is being measured.
  LogoTone? _tone;

  @override
  void initState() {
    super.initState();
    _resolve();
  }

  @override
  void didUpdateWidget(ReadableTitleLogo old) {
    super.didUpdateWidget(old);
    if (old.url != widget.url) _resolve();
  }

  /// Reads the cached tone at once, or starts measuring and repaints when
  /// the answer arrives. Anything going wrong means "draw it as it is".
  void _resolve() {
    final url = widget.url;
    if (!sl.isRegistered<TitleLogoService>()) {
      _tone = LogoTone.unknown;
      return;
    }
    final TitleLogoService service;
    try {
      service = sl<TitleLogoService>();
      final cached = service.cachedToneFor(url);
      if (cached != null) {
        _tone = cached;
        return;
      }
      _tone = null;
      unawaited(
        service
            .toneFor(url)
            .then((tone) => _apply(url, tone))
            .catchError((Object _) => _apply(url, LogoTone.unknown)),
      );
    } catch (_) {
      // A stand-in service (tests) without tone support: draw as is.
      _tone = LogoTone.unknown;
    }
  }

  /// Applies a measured [tone] if [url] is still the logo on screen.
  void _apply(String url, LogoTone tone) {
    if (!mounted || widget.url != url || _tone == tone) return;
    setState(() => _tone = tone);
  }

  @override
  Widget build(BuildContext context) {
    return switch (_tone) {
      null => Opacity(opacity: 0, child: widget.child),
      LogoTone.dark => ColorFiltered(
        colorFilter: ReadableTitleLogo.whiten,
        child: widget.child,
      ),
      _ => widget.child,
    };
  }
}
