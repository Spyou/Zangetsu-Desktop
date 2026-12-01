import 'package:flutter/widgets.dart';

/// Suppresses stray [DesktopFocusable] activations right after a route is
/// popped.
///
/// A key that closes a route on KeyDown (Enter on a dialog button, Escape)
/// still delivers its KeyUp to the screen below, where a control that waits
/// for KeyUp would re-trigger — e.g. a detail page closes and immediately
/// re-opens. Ignoring activations for a short window after each pop stops
/// that.
class RoutePopFocusGuard {
  RoutePopFocusGuard._();

  static int _suppressActivateUntilMs = 0;

  /// True while [DesktopFocusable] should ignore key/tap activations.
  static bool get suppressActivate {
    return DateTime.now().millisecondsSinceEpoch < _suppressActivateUntilMs;
  }

  /// Call when any route is popped so the screen underneath ignores ghost keys.
  static void markPopped({Duration window = const Duration(milliseconds: 400)}) {
    _suppressActivateUntilMs =
        DateTime.now().millisecondsSinceEpoch + window.inMilliseconds;
  }
}

/// Marks [RoutePopFocusGuard] whenever a route is popped off the stack.
class RoutePopFocusObserver extends NavigatorObserver {
  @override
  void didPop(Route<dynamic> route, Route<dynamic>? previousRoute) {
    RoutePopFocusGuard.markPopped();
  }
}
