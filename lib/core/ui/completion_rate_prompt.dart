import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../l10n/l10n.dart';
import '../desktop/desktop_chrome_colors.dart';
import '../di/injector.dart';
import '../models/media_item.dart';
import '../models/provider_info.dart';
import '../models/watch_status.dart';
import '../playback/list_status_store.dart';
import '../playback/my_list.dart';
import '../theme/app_colors.dart';
import '../theme/app_text.dart';
import '../tracker/tracker_binding_store.dart';
import '../tracker/tracker_hub.dart';
import 'app_toast.dart';
import 'desktop_docked_panel.dart';
import 'list_status_sheet.dart' show resolveTrackerTarget;

/// Whether the "rate it?" question should be shown for a show that was just
/// completed.
///
/// The app keeps no score of its own, so a score can only be saved on a
/// connected tracker: with none connected ([trackerConnected] false) there is
/// nowhere to save it and the question is skipped. It is also skipped when
/// any tracker already holds a score for the show ([existingScores], on the
/// trackers' shared 0 to 10 scale, where 0 or null means not rated).
bool shouldAskToRate({
  required bool trackerConnected,
  required Iterable<double?> existingScores,
}) {
  if (!trackerConnected) return false;
  return !existingScores.any((s) => s != null && s > 0);
}

/// A completed show waiting for its "rate it?" question, with the ids the
/// caller already knew (any left null are looked up when the score is sent).
class _PendingRate {
  _PendingRate(
    this.item, {
    this.malId,
    this.tmdbId,
    this.tmdbIsTv = false,
    this.imdbId,
  });

  final MediaItem item;
  final int? malId;
  final int? tmdbId;
  final bool tmdbIsTv;
  final String? imdbId;
}

/// Asks once, after a show becomes Completed, whether to rate it, and sends
/// the score to every connected tracker.
///
/// A completion only lines the question up ([queue]); a screen that has a
/// context shows it ([showPending]). This keeps it off the player: finishing
/// the finale queues it, and the show page asks once the player closes. Each
/// completion is asked about at most once, because [showPending] takes the
/// entry out of the queue before asking.
class CompletionRatePrompt {
  CompletionRatePrompt._();

  /// A fresh, empty prompt queue for tests.
  @visibleForTesting
  CompletionRatePrompt.forTest();

  static final CompletionRatePrompt instance = CompletionRatePrompt._();

  /// Completed shows waiting to be asked about, by show page URL.
  final Map<String, _PendingRate> _pending = {};

  /// Shows whose question is on screen (or being prepared) right now, so a
  /// second trigger for the same show cannot open a second dialog.
  final Set<String> _asking = {};

  /// Lines up the question for [item], which has just become Completed.
  /// [showUrl] is the show page URL the page will ask with. Queuing the same
  /// show again before it was asked keeps a single question.
  void queue(
    String showUrl,
    MediaItem item, {
    int? malId,
    int? tmdbId,
    bool tmdbIsTv = false,
    String? imdbId,
  }) {
    if (showUrl.isEmpty) return;
    _pending[showUrl] = _PendingRate(
      item,
      malId: malId,
      tmdbId: tmdbId,
      tmdbIsTv: tmdbIsTv,
      imdbId: imdbId,
    );
  }

  /// Whether a question is waiting for [showUrl].
  bool isPending(String showUrl) => _pending.containsKey(showUrl);

  /// Drops a waiting question for [item] (its completion was undone).
  void cancelFor(MediaItem item) =>
      _pending.removeWhere((url, p) => url == item.url || p.item == item);

  /// Asks about the show at [showUrl] if a question is waiting for it, then
  /// saves the picked score to the connected trackers. Skipping, closing, or
  /// any of the reasons in [shouldAskToRate] leaves everything unchanged.
  /// [after], when given, is a tracker write that must land before the score
  /// (the Completed status itself), so the score goes to an existing entry.
  Future<void> showPending(
    BuildContext context,
    String showUrl, {
    Future<void>? after,
  }) async {
    if (_asking.contains(showUrl)) return;
    final pending = _pending.remove(showUrl);
    if (pending == null) return;
    if (!sl.isRegistered<TrackerHub>()) return;
    _asking.add(showUrl);
    try {
      await _ask(context, pending, after);
    } catch (e) {
      debugPrint('[rate-prompt] $e');
    } finally {
      _asking.remove(showUrl);
    }
  }

  Future<void> _ask(
    BuildContext context,
    _PendingRate pending,
    Future<void>? after,
  ) async {
    final item = pending.item;
    final hub = sl<TrackerHub>();
    // The show was moved off Completed again before we got to ask (on the
    // list with another status now): the question no longer fits.
    if (_movedOffCompleted(item)) return;
    // No tracker connected: there is nowhere to save a score (the app keeps
    // none of its own), so don't even look the show up.
    if (!hub.anyConnected) return;

    final reading =
        item.type == ProviderType.manga || item.type == ProviderType.novel;
    final target = await resolveTrackerTarget(
      item,
      pending.malId,
      pending.tmdbId,
      pending.tmdbIsTv,
      pending.imdbId,
      item.type == ProviderType.anime,
      reading: reading,
    );
    // Use the user's own tracker match for this show, if they fixed one.
    final pins = sl.isRegistered<TrackerBindingStore>()
        ? sl<TrackerBindingStore>().get(
            TrackerBindingStore.keyOf(item.sourceId, item.url),
          )
        : const <String, String>{};

    // Already rated on a tracker: don't ask. A slow or failed lookup counts
    // as "not rated" rather than holding the question back for long.
    var scores = const <double?>[];
    try {
      final entries = await hub
          .fetchEntries(
            malId: target.malId,
            title: target.title,
            tmdbId: target.tmdbId,
            tmdbIsTv: target.tmdbIsTv,
            imdbId: target.imdbId,
            pinnedIds: pins.isEmpty ? null : pins,
            kind: target.kind,
            novel: item.type == ProviderType.novel,
          )
          .timeout(const Duration(seconds: 6));
      scores = [for (final e in entries) e.score];
    } catch (_) {
      // Leave it unrated.
    }
    if (!shouldAskToRate(
      trackerConnected: hub.anyConnected,
      existingScores: scores,
    )) {
      return;
    }
    if (!context.mounted) return;

    final score = await showDialog<int>(
      context: context,
      // Same rule as the other Windows dialogs: stay in the nearest
      // navigator.
      useRootNavigator: false,
      builder: (_) => RateTitleDialog(title: item.title),
    );
    if (score == null) return; // skipped

    // Let the Completed status reach the trackers first.
    if (after != null) {
      try {
        await after;
      } catch (_) {
        // The status write reports its own problems; still send the score.
      }
    }
    await hub.updateEntry(
      malId: target.malId,
      title: target.title,
      tmdbId: target.tmdbId,
      tmdbIsTv: target.tmdbIsTv,
      imdbId: target.imdbId,
      pinnedIds: pins.isEmpty ? null : pins,
      score: score.toDouble(),
      kind: target.kind,
    );
    if (context.mounted) showAppToast(context, context.l10n.ratingSaved);
  }

  /// True when [item] is on My List with a status other than Completed.
  static bool _movedOffCompleted(MediaItem item) {
    if (!sl.isRegistered<MyListStore>() ||
        !sl.isRegistered<ListStatusStore>()) {
      return false;
    }
    if (!sl<MyListStore>().contains(item)) return false;
    final status = sl<ListStatusStore>().statusOf(item);
    return status != null && status != WatchStatus.completed;
  }
}

/// The small "Rate <title>?" dialog in the Windows graphite style (the same
/// frame as the app's confirm dialogs). Pops the picked score, 1 to 10, or
/// null when skipped. Esc skips; Enter saves once a score is picked.
class RateTitleDialog extends StatefulWidget {
  const RateTitleDialog({super.key, required this.title});

  /// The show's name, shown in the question.
  final String title;

  @override
  State<RateTitleDialog> createState() => _RateTitleDialogState();
}

class _RateTitleDialogState extends State<RateTitleDialog> {
  /// The score picked so far, or null before one is picked.
  int? _score;

  void _skip() => Navigator.of(context).pop();

  void _save() {
    final s = _score;
    if (s != null) Navigator.of(context).pop(s);
  }

  @override
  Widget build(BuildContext context) {
    final l10n = context.l10n;
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.escape): _skip,
        const SingleActivator(LogicalKeyboardKey.enter): _save,
        const SingleActivator(LogicalKeyboardKey.numpadEnter): _save,
      },
      child: Focus(
        autofocus: true,
        child: Dialog(
          // The graphite frame the Windows confirm dialogs use.
          backgroundColor: DesktopPanelColors.surface,
          surfaceTintColor: Colors.transparent,
          insetPadding: const EdgeInsets.all(24),
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(20),
            side: BorderSide(color: DesktopPanelColors.edge),
          ),
          clipBehavior: Clip.antiAlias,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 460),
            child: Padding(
              padding: const EdgeInsets.fromLTRB(22, 18, 22, 18),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    l10n.rateTitleQuestion(widget.title),
                    style: AppText.headline.copyWith(
                      fontSize: 20,
                      color: AppColors.textPrimary,
                    ),
                  ),
                  const SizedBox(height: 10),
                  Text(
                    l10n.rateTitleMessage,
                    style: AppText.body.copyWith(
                      color: AppColors.textSecondary,
                      height: 1.45,
                    ),
                  ),
                  const SizedBox(height: 16),
                  // One button per score, 1 to 10; the picked one is filled
                  // with the accent colour.
                  Wrap(
                    spacing: 6,
                    runSpacing: 6,
                    children: [for (var s = 1; s <= 10; s++) _scoreButton(s)],
                  ),
                  const SizedBox(height: 20),
                  OverflowBar(
                    alignment: MainAxisAlignment.end,
                    overflowAlignment: OverflowBarAlignment.end,
                    spacing: 8,
                    overflowSpacing: 8,
                    children: [
                      TextButton(
                        onPressed: _skip,
                        style: TextButton.styleFrom(
                          foregroundColor: AppColors.textSecondary,
                        ),
                        child: Text(l10n.skip),
                      ),
                      FilledButton(
                        // Nothing to save until a score is picked.
                        onPressed: _score == null ? null : _save,
                        style: FilledButton.styleFrom(
                          backgroundColor: AppColors.accent,
                          foregroundColor: DesktopChrome.onAccent(
                            AppColors.accent,
                          ),
                        ),
                        child: Text(l10n.save),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  /// One square score button.
  Widget _scoreButton(int s) {
    final picked = _score == s;
    return SizedBox(
      width: 36,
      height: 36,
      child: TextButton(
        key: ValueKey('rate-score-$s'),
        onPressed: () => setState(() => _score = s),
        style: TextButton.styleFrom(
          padding: EdgeInsets.zero,
          backgroundColor: picked ? AppColors.accent : DesktopChrome.field,
          foregroundColor: picked
              ? DesktopChrome.onAccent(AppColors.accent)
              : AppColors.textPrimary,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(10),
            side: BorderSide(
              color: picked ? AppColors.accent : DesktopPanelColors.edge,
            ),
          ),
        ),
        child: Text(
          '$s',
          style: AppText.body.copyWith(
            fontWeight: picked ? FontWeight.w700 : FontWeight.w500,
            color: picked
                ? DesktopChrome.onAccent(AppColors.accent)
                : AppColors.textPrimary,
          ),
        ),
      ),
    );
  }
}
