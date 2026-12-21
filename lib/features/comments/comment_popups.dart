import 'package:flutter/material.dart';

import '../../core/theme/app_colors.dart';
import '../../core/theme/app_text.dart';

/// Shows [builder] in a centred dialog on the app's surface colour, at most
/// [maxWidth] wide, scrolling when the content is taller than the window.
///
/// The desktop stand-in for the phone's bottom sheets: profile cards, the
/// username picker, the rules and the verify step all open this way.
Future<T?> showCommentDialog<T>(
  BuildContext context, {
  required WidgetBuilder builder,
  double maxWidth = 420,
  EdgeInsetsGeometry padding = EdgeInsets.zero,
  bool useRootNavigator = true,
}) => showDialog<T>(
  context: context,
  useRootNavigator: useRootNavigator,
  builder: (c) => Dialog(
    backgroundColor: AppColors.surface,
    insetPadding: const EdgeInsets.symmetric(horizontal: 24, vertical: 24),
    shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
    clipBehavior: Clip.antiAlias,
    child: ConstrainedBox(
      constraints: BoxConstraints(maxWidth: maxWidth),
      child: SingleChildScrollView(
        padding: padding,
        child: Builder(builder: builder),
      ),
    ),
  ),
);

/// One row of a comment popup menu: an icon and a label, returning [value].
PopupMenuItem<T> commentMenuItem<T>(T value, IconData icon, String label) =>
    PopupMenuItem<T>(
      value: value,
      height: 40,
      child: Row(
        children: [
          Icon(icon, size: 18, color: AppColors.textSecondary),
          const SizedBox(width: 12),
          Text(
            label,
            style: AppText.body.copyWith(color: AppColors.textPrimary),
          ),
        ],
      ),
    );

/// Opens a popup menu of [items] with its top-left corner at [position]
/// (the ⋮ button or the right-click point, in screen coordinates).
Future<T?> showCommentMenu<T>(
  BuildContext context, {
  required Offset position,
  required List<PopupMenuEntry<T>> items,
}) {
  final overlay = Overlay.of(context).context.findRenderObject()! as RenderBox;
  return showMenu<T>(
    context: context,
    color: AppColors.surface,
    shape: RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(12),
      side: BorderSide(color: AppColors.hairline),
    ),
    position: RelativeRect.fromRect(
      position & const Size(1, 1),
      Offset.zero & overlay.size,
    ),
    items: items,
  );
}
