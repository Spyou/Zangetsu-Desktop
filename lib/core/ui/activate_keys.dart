import 'package:flutter/services.dart';

/// Keys that activate a focused [DesktopFocusable] (Enter, plus the Select
/// and game-pad A keys, which Windows also delivers as "confirm").
///
/// NOTE: this is `final`, not `const`, on purpose. `LogicalKeyboardKey`
/// overrides `==`/`hashCode`, so it lacks "primitive equality" and cannot be a
/// `const` set element (Dart error `const_set_element_not_primitive_equality`).
/// Do not "fix" this to `const` — it will not compile.
final Set<LogicalKeyboardKey> activateKeys = {
  LogicalKeyboardKey.select,
  LogicalKeyboardKey.enter,
  LogicalKeyboardKey.gameButtonA,
};
