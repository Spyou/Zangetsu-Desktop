import 'package:flutter/material.dart';

import '../theme/app_colors.dart';
import '../theme/app_text.dart';
import 'desktop_focusable.dart';

/// One action in a [AppAlertDialog].
class AppAlertAction {
  const AppAlertAction({
    required this.label,
    required this.onTap,
    this.primary = false,
    this.autofocus = false,
  });

  final String label;
  final VoidCallback onTap;

  /// Accent fill (OK / confirm). Secondary actions stay surface-tinted.
  final bool primary;

  /// Land keyboard focus here when the dialog opens. Set on the default
  /// action so focus cannot wander onto the route underneath.
  final bool autofocus;
}

/// App alert chrome — same look as the playback load-error popup.
///
/// [AlertDialog] + [TextButton] leave keyboard focus on the screen below and
/// do not handle Enter the way [DesktopFocusable] does. Use this (or
/// [showAppAlertDialog]) for any blocking confirm / result dialog.
class AppAlertDialog extends StatefulWidget {
  const AppAlertDialog({
    super.key,
    required this.title,
    required this.body,
    required this.actions,
  });

  final String title;

  /// Dialog copy. Wrapped in the shared body style, so a [Text] or [Column]
  /// of [Text]s is enough.
  final Widget body;

  final List<AppAlertAction> actions;

  @override
  State<AppAlertDialog> createState() => _AppAlertDialogState();
}

class _AppAlertDialogState extends State<AppAlertDialog> {
  final FocusScopeNode _scope = FocusScopeNode(debugLabel: 'app-alert-scope');
  late final List<FocusNode> _actionNodes;

  @override
  void initState() {
    super.initState();
    _actionNodes = [
      for (final action in widget.actions)
        FocusNode(debugLabel: 'app-alert-${action.label}'),
    ];
  }

  @override
  void dispose() {
    _scope.dispose();
    for (final n in _actionNodes) {
      n.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    // Wide windows get the large chrome and focusable buttons; narrow ones
    // (mini mode, small windows) get the compact layout.
    final wide = MediaQuery.sizeOf(context).width >= 600;
    return Dialog(
      backgroundColor: AppColors.surface,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
      insetPadding: wide
          ? const EdgeInsets.symmetric(horizontal: 96, vertical: 64)
          : const EdgeInsets.symmetric(horizontal: 24, vertical: 24),
      child: FocusScope(
        node: _scope,
        child: ConstrainedBox(
          constraints: BoxConstraints(
            minWidth: wide ? 560 : 0,
            maxWidth: wide ? 680 : 400,
            maxHeight: MediaQuery.sizeOf(context).height * 0.75,
          ),
          child: Padding(
            padding: wide
                ? const EdgeInsets.fromLTRB(40, 36, 40, 28)
                : const EdgeInsets.fromLTRB(24, 24, 24, 20),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  widget.title,
                  style: wide
                      ? AppText.largeTitle.copyWith(fontSize: 28)
                      : AppText.title,
                ),
                const SizedBox(height: 16),
                Flexible(
                  child: SingleChildScrollView(
                    child: DefaultTextStyle.merge(
                      style: AppText.body.copyWith(
                        fontSize: wide ? 18 : 15,
                        height: 1.45,
                        color: AppColors.textSecondary,
                      ),
                      child: widget.body,
                    ),
                  ),
                ),
                const SizedBox(height: 32),
                Align(
                  alignment: AlignmentDirectional.centerEnd,
                  child: Wrap(
                    alignment: WrapAlignment.end,
                    spacing: 12,
                    runSpacing: 12,
                    children: [
                      for (var i = 0; i < widget.actions.length; i++)
                        _AppAlertButton(
                          action: widget.actions[i],
                          wide: wide,
                          focusNode: _actionNodes[i],
                        ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// [showDialog] wrapper that always dims the barrier like the player popups.
///
/// Pushed on the **root** navigator: a dialog on a nested navigator stays in
/// that navigator's focus scope, so autofocus is ignored (a tile already holds
/// focus) and the keyboard keeps walking the screen underneath.
Future<T?> showAppAlertDialog<T>(
  BuildContext context, {
  required String title,
  required Widget body,
  required List<AppAlertAction> actions,
  bool barrierDismissible = true,
}) {
  return showDialog<T>(
    context: context,
    barrierColor: Colors.black54,
    barrierDismissible: barrierDismissible,
    useRootNavigator: true,
    requestFocus: true,
    traversalEdgeBehavior: TraversalEdgeBehavior.closedLoop,
    builder: (_) => AppAlertDialog(title: title, body: body, actions: actions),
  );
}

/// Shared by the button fill and the [DesktopFocusable] outline so the ring hugs
/// the chrome instead of painting a tighter pill on top.
const _kActionRadius = 24.0;

class _AppAlertButton extends StatelessWidget {
  const _AppAlertButton({
    required this.action,
    required this.wide,
    required this.focusNode,
  });

  final AppAlertAction action;
  final bool wide;
  final FocusNode focusNode;

  @override
  Widget build(BuildContext context) {
    final pad = EdgeInsets.symmetric(
      horizontal: wide
          ? (action.primary ? 36 : 28)
          : (action.primary ? 24 : 20),
      vertical: wide ? 14 : 12,
    );
    final Color bg = action.primary ? AppColors.accent : AppColors.surface2;
    final Color fg = Colors.white;

    Widget chrome(bool focused) {
      // Outline only — the box variant also tints and drop-shadows, which
      // reads as a wash over these filled pills.
      final borderColor = focused
          ? Colors.white
          : (action.primary ? Colors.transparent : AppColors.hairline);
      return DecoratedBox(
        decoration: BoxDecoration(
          color: bg,
          borderRadius: BorderRadius.circular(_kActionRadius),
          border: Border.all(color: borderColor, width: 2.5),
        ),
        child: Padding(
          padding: pad,
          child: Text(
            action.label,
            style: AppText.headline.copyWith(
              fontSize: wide ? 18 : 16,
              color: fg,
            ),
          ),
        ),
      );
    }

    if (!wide) {
      return GestureDetector(onTap: action.onTap, child: chrome(false));
    }
    return DesktopFocusable(
      focusNode: focusNode,
      autofocus: action.autofocus,
      variant: DesktopFocusVariant.none,
      onTap: action.onTap,
      semanticLabel: action.label,
      builder: chrome,
    );
  }
}
