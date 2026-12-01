import 'package:flutter/material.dart';

import '../../core/playback/list_idle_runner.dart';
import '../../core/playback/list_idle_status.dart';
import '../../l10n/l10n.dart';
import 'desktop_settings_slider.dart';

/// One of the two idle day sliders on Settings > Interface > My List:
/// "Move to Paused after" ([dropStage] false) or "Move to Dropped after"
/// ([dropStage] true). The shared graphite slider row (value, unit and the
/// default in the subtitle); it saves on release through [ListIdleRunner],
/// then calls [onSaved] so the page can redraw.
class ListIdleDaysSlider extends StatelessWidget {
  /// Creates the Paused ([dropStage] false) or Dropped stage slider.
  const ListIdleDaysSlider({
    super.key,
    required this.dropStage,
    this.onSaved,
  });

  /// True for the Dropped stage, false for the Paused stage.
  final bool dropStage;

  /// Called after the new day count is stored.
  final VoidCallback? onSaved;

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    final idle = ListIdleRunner.instance;
    // Keys kept from the old Playback rows so existing finders still match.
    final key = dropStage ? 'list-idle-drop-days' : 'list-idle-pause-days';
    return DesktopSettingsSlider(
      key: ValueKey(key),
      sliderKey: ValueKey('$key-slider'),
      icon: Icons.schedule_rounded,
      title: dropStage ? l10n.listIdleDropAfter : l10n.listIdlePauseAfter,
      value: (dropStage ? idle.dropDays : idle.pauseDays).toDouble(),
      min: ListIdleRule.minDays.toDouble(),
      max: ListIdleRule.maxDays.toDouble(),
      divisions: ListIdleRule.maxDays - ListIdleRule.minDays,
      format: (v) => '${v.round()}',
      unit: (_) =>
          dropStage ? l10n.listIdleDropUnit : l10n.listIdlePauseUnit,
      defaultValue: (dropStage
              ? ListIdleRule.defaultDropDays
              : ListIdleRule.defaultPauseDays)
          .toDouble(),
      onChangeEnd: (v) async {
        if (dropStage) {
          await idle.setDropDays(v.round());
        } else {
          await idle.setPauseDays(v.round());
        }
        onSaved?.call();
      },
    );
  }
}
