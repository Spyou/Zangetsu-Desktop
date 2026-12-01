import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'activate_keys.dart';
import 'route_pop_focus_guard.dart';

/// Visual style of the keyboard focus highlight.
enum DesktopFocusVariant {
  /// White outline + translucent tint box — the default focus for buttons and
  /// rows. Premium, no accent glow.
  box,

  /// No focus highlight (the child paints its own focused state via
  /// [DesktopFocusable.builder]).
  none,
}

/// Wraps any tappable so it is keyboard focusable: highlights while focused,
/// scrolls itself into view, and invokes [onTap] on Enter (see
/// [activateKeys]), a mouse click or an accessibility tap.
///
/// When [onLongPress] is set, Enter is held to distinguish tap vs long-press
/// (KeyDown is no longer treated as an instant tap). Controls without a
/// long-press handler stay immediate on KeyDown, unless [waitForKeyUp] is
/// true (use that when onTap pushes a route whose first child is autofocused).
class DesktopFocusable extends StatefulWidget {
  const DesktopFocusable({
    super.key,
    this.child,
    this.builder,
    required this.onTap,
    this.onLongPress,
    this.waitForKeyUp = false,
    this.requireKeyDown = false,
    this.autofocus = false,
    this.scale = 1.08,
    this.variant = DesktopFocusVariant.box,
    this.focusNode,
    this.semanticLabel,
    this.isButton = true,
    this.borderRadius = 10,
    this.focusScrollAlignment = 0.5,
  }) : assert(
         child != null || builder != null,
         'DesktopFocusable needs either child or builder',
       );

  /// Optional external focus node, so a parent can programmatically move focus
  /// here.
  final FocusNode? focusNode;

  /// Static child. Ignored when [builder] is supplied.
  final Widget? child;

  /// Focus-aware child builder. Gets whether this is focused, so callers can
  /// restyle their own content (e.g. with [DesktopFocusVariant.none]).
  final Widget Function(bool focused)? builder;

  final VoidCallback onTap;

  /// Optional long-press. From the keyboard this is a held Enter (same
  /// timeout as a mouse long-press). Null keeps the snappy KeyDown tap.
  final VoidCallback? onLongPress;

  /// If true, Enter activates on KeyUp even without [onLongPress]. Needed when
  /// [onTap] pushes a screen that autofocuses another [DesktopFocusable] —
  /// otherwise KeyDown opens the route and KeyUp activates the new first item.
  final bool waitForKeyUp;

  /// Accept a key release only if this control received the press as well.
  /// Use for controls that gain focus while the opening Enter is still held.
  /// Mouse and accessibility clicks remain independent of key state.
  final bool requireKeyDown;

  final bool autofocus;

  /// Grow factor while focused (box variant). 1.0 keeps the size fixed and
  /// paints the highlight over the child instead of behind it.
  final double scale;

  final DesktopFocusVariant variant;

  /// Accessible name for screen readers. Null means no name yet (fine — call
  /// sites add these incrementally).
  final String? semanticLabel;

  /// Whether this reads as a "button" to screen readers. Almost everything
  /// wrapped in DesktopFocusable is tap-to-activate, so this defaults on.
  final bool isButton;

  /// Corner radius of the focus chrome. Match the child's decoration so the
  /// outline hugs it. Defaults to 10 (card language).
  final double borderRadius;

  /// Where this control lands in its scroll viewport when focused.
  final double focusScrollAlignment;

  @override
  State<DesktopFocusable> createState() => _DesktopFocusableState();
}

class _DesktopFocusableState extends State<DesktopFocusable> {
  bool _focused = false;
  int _lastActivateMs = 0;
  Timer? _longPressTimer;
  bool _okHeld = false;
  bool _longPressFired = false;

  @override
  void dispose() {
    _cancelLongPressTimer();
    super.dispose();
  }

  void _cancelLongPressTimer() {
    _longPressTimer?.cancel();
    _longPressTimer = null;
  }

  // Single activation path for the activate key, the mouse and the
  // accessibility "click" (Semantics.onTap), deduped within a short window so
  // a press that arrives on two channels only fires onTap once.
  void _activate() {
    if (RoutePopFocusGuard.suppressActivate) return;
    final now = DateTime.now().millisecondsSinceEpoch;
    if (now - _lastActivateMs < 250) return;
    _lastActivateMs = now;
    widget.onTap();
  }

  void _fireLongPress() {
    final cb = widget.onLongPress;
    if (cb == null) return;
    cb();
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    // Deliberately NOT gated on accessibleNavigation: _activate dedupes if a
    // real screen reader delivers the click on both channels.
    if (!activateKeys.contains(event.logicalKey)) return KeyEventResult.ignored;

    final longPress = widget.onLongPress;
    final waitForUp =
        longPress != null || widget.waitForKeyUp || widget.requireKeyDown;

    if (event is KeyDownEvent) {
      if (!waitForUp) {
        _activate();
        return KeyEventResult.handled;
      }
      // Wait for hold vs release so a held Enter can become a long-press.
      _okHeld = true;
      _longPressFired = false;
      _cancelLongPressTimer();
      if (longPress != null) {
        _longPressTimer = Timer(kLongPressTimeout, () {
          if (!mounted || !_okHeld) return;
          _longPressFired = true;
          _fireLongPress();
        });
      }
      return KeyEventResult.handled;
    }

    if (!waitForUp) return KeyEventResult.ignored;

    if (event is KeyRepeatEvent) {
      // Swallow repeats so they cannot be treated as extra taps.
      return KeyEventResult.handled;
    }

    if (event is KeyUpEvent) {
      final receivedPress = _okHeld;
      _okHeld = false;
      _cancelLongPressTimer();
      if (widget.requireKeyDown && !receivedPress) {
        return KeyEventResult.handled;
      }
      if (!_longPressFired) _activate();
      return KeyEventResult.handled;
    }

    return KeyEventResult.ignored;
  }

  Widget _content() => widget.builder?.call(_focused) ?? widget.child!;

  @override
  Widget build(BuildContext context) {
    final Widget inner = _content();

    final Widget box;
    switch (widget.variant) {
      case DesktopFocusVariant.none:
        box = inner;
        break;
      case DesktopFocusVariant.box:
        // Premium neutral focus: a clean WHITE outline + a faint white fill and
        // a soft black shadow (no accent tint).
        final bool useForeground = widget.scale == 1.0;
        box = AnimatedScale(
          scale: _focused ? widget.scale : 1.0,
          duration: const Duration(milliseconds: 120),
          child: DecoratedBox(
            position: useForeground
                ? DecorationPosition.foreground
                : DecorationPosition.background,
            decoration: BoxDecoration(
              color: _focused ? Colors.white.withValues(alpha: 0.08) : null,
              border: Border.all(
                color: _focused ? Colors.white : Colors.transparent,
                width: 2.5,
              ),
              borderRadius: BorderRadius.circular(widget.borderRadius),
              boxShadow: _focused
                  ? [
                      BoxShadow(
                        color: Colors.black.withValues(alpha: 0.5),
                        blurRadius: 14,
                        offset: const Offset(0, 6),
                      ),
                    ]
                  : null,
            ),
            child: inner,
          ),
        );
    }

    // MergeSemantics collapses the whole focusable into ONE accessibility node
    // so the label, button role and tap action land together on the node that
    // actually receives keyboard/screen-reader focus. Without it, the inner
    // Focus + GestureDetector form a separate, unlabeled node. The visible
    // label Text is ExcludeSemantics'd at the call sites, so only
    // [semanticLabel] (or, when it's null, the child's own text) names the
    // merged node.
    return MergeSemantics(
      child: Semantics(
        container: true,
        label: widget.semanticLabel,
        button: widget.isButton,
        focused: _focused,
        onTap: _activate,
        onLongPress: widget.onLongPress,
        // No ActivateIntent action here: the wrapper would let the default
        // Space -> ActivateIntent shortcut open or toggle a focused row.
        child: Focus(
            focusNode: widget.focusNode,
            // Only autofocus on the top route. Flutter's autofocus checks only
            // that the scope has no focused child, never whether a dialog or
            // sheet sits on top, so a late-mounting button used to take
            // focus away from a start-up prompt. isCurrentOf rebuilds this
            // when the route becomes current again; Focus then applies the
            // (still unused) autofocus.
            autofocus:
                widget.autofocus && (ModalRoute.isCurrentOf(context) ?? true),
            onKeyEvent: _onKey,
            onFocusChange: (f) {
              setState(() => _focused = f);
              if (f) {
                Scrollable.ensureVisible(
                  context,
                  alignment: widget.focusScrollAlignment,
                  duration: const Duration(milliseconds: 200),
                );
              } else {
                _okHeld = false;
                _cancelLongPressTimer();
              }
            },
            // Mouse/touch: a click fires the same single, deduped action as
            // Enter (via [_activate]). A scroll drag beats the tap in the
            // gesture arena, so lists still scroll. excludeFromSemantics: the
            // outer Semantics already exposes the tap, so this must not add a
            // second, unlabeled node.
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              excludeFromSemantics: true,
              onTap: _activate,
              onLongPress: widget.onLongPress,
              child: box,
            ),
          ),
      ),
    );
  }
}
