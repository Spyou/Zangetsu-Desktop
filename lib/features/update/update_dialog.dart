import 'dart:async';

import 'package:flutter/material.dart';

import '../../core/theme/app_colors.dart';
import '../../core/theme/app_text.dart';
import '../../core/update/windows_release.dart';
import '../../core/update/windows_updater.dart';
import '../../l10n/l10n.dart';

/// Graphite dialog surface and edge on Windows (matches the desktop settings
/// dialogs).
const Color _kDesktopSurface = Color(0xFF1A1B20);
const Color _kDesktopEdge = Color(0xFF36373E);

/// The "check for updates" entry point (start-up check and manual check).
///
/// Asks GitHub for a newer Windows release; when there is one it asks the
/// user whether to download it ([showUpdateDialog]). The start-up check
/// ([manual] false) stays silent when there is nothing new, when GitHub can't
/// be reached and for a version the user skipped. A manual check says the
/// result in a short message. While an update is downloading or ready, a
/// manual check opens its progress instead.
Future<void> maybeShowUpdateDialog(
  BuildContext context, {
  bool manual = false,
  WindowsUpdater? updater,
}) async {
  final u = updater ?? WindowsUpdater.instance;
  if (u.state.value.showsInSidebar) {
    if (manual) await showUpdateProgressDialog(context, updater: u);
    return;
  }
  WindowsRelease? found;
  try {
    found = await u.check(respectSkip: !manual);
  } catch (_) {
    if (manual && context.mounted) {
      _snack(
        context,
        "Couldn't check for updates. Check your internet and try again.",
      );
    }
    return;
  }
  if (!context.mounted) return;
  if (found == null) {
    if (manual) {
      _snack(
        context,
        "You're on the latest version (${friendlyReleaseName(u.currentTag)}).",
      );
    }
    return;
  }
  await showUpdateDialog(context, release: found, updater: u);
}

/// "Update available — download it?" for a known [release].
Future<void> showUpdateDialog(
  BuildContext context, {
  required WindowsRelease release,
  WindowsUpdater? updater,
}) {
  return showDialog<void>(
    context: context,
    useRootNavigator: true,
    // Darker barrier like the other desktop dialogs.
    barrierColor: Colors.black.withValues(alpha: 0.6),
    builder: (_) => _UpdateAvailableDialog(
      release: release,
      updater: updater ?? WindowsUpdater.instance,
    ),
  );
}

/// The download's progress, the "Restart to update" question once it is
/// downloaded, or what went wrong. Opened from the sidebar update icon.
Future<void> showUpdateProgressDialog(
  BuildContext context, {
  WindowsUpdater? updater,
}) {
  return showDialog<void>(
    context: context,
    useRootNavigator: true,
    barrierColor: Colors.black.withValues(alpha: 0.6),
    builder: (_) =>
        _UpdateProgressDialog(updater: updater ?? WindowsUpdater.instance),
  );
}

/// Short message at the bottom of the window; does nothing without a
/// messenger (tests, early start-up).
void _snack(BuildContext context, String message) {
  ScaffoldMessenger.maybeOf(context)
    ?..hideCurrentSnackBar()
    ..showSnackBar(
      SnackBar(content: Text(message), duration: const Duration(seconds: 4)),
    );
}

/// "123.4 MB" for a byte count.
String _mb(int bytes) => '${(bytes / (1024 * 1024)).toStringAsFixed(1)} MB';

/// Shared Windows dialog frame: icon, title and subtitle with a close button,
/// an optional scrolling [body], then [footer] (text and buttons).
class _UpdateCard extends StatelessWidget {
  const _UpdateCard({
    required this.icon,
    required this.title,
    required this.subtitle,
    required this.footer,
    this.body,
  });

  final IconData icon;
  final String title, subtitle;
  final Widget? body;
  final Widget footer;

  @override
  Widget build(BuildContext context) {
    return Dialog(
      backgroundColor: _kDesktopSurface,
      surfaceTintColor: Colors.transparent,
      insetPadding: const EdgeInsets.all(32),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(20),
        side: const BorderSide(color: _kDesktopEdge),
      ),
      clipBehavior: Clip.antiAlias,
      child: ConstrainedBox(
        constraints: BoxConstraints(
          maxWidth: 520,
          maxHeight: MediaQuery.sizeOf(context).height * 0.85,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            // Header: accent icon tile, title, subtitle, close button.
            Padding(
              padding: const EdgeInsets.fromLTRB(24, 18, 14, 14),
              child: Row(
                children: [
                  Container(
                    padding: const EdgeInsets.all(9),
                    decoration: BoxDecoration(
                      color: AppColors.accent.withValues(alpha: 0.14),
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: Icon(icon, color: AppColors.accent, size: 22),
                  ),
                  const SizedBox(width: 14),
                  Expanded(
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          title,
                          style: AppText.headline.copyWith(
                            fontSize: 20,
                            color: AppColors.textPrimary,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                        const SizedBox(height: 2),
                        Text(
                          subtitle,
                          style: AppText.caption.copyWith(
                            color: AppColors.accent,
                          ),
                        ),
                      ],
                    ),
                  ),
                  IconButton(
                    tooltip: MaterialLocalizations.of(
                      context,
                    ).closeButtonTooltip,
                    onPressed: () => Navigator.of(context).pop(),
                    icon: const Icon(Icons.close_rounded),
                    color: AppColors.textSecondary,
                  ),
                ],
              ),
            ),
            const Divider(height: 1, color: _kDesktopEdge),
            if (body != null)
              Flexible(
                child: SingleChildScrollView(
                  padding: const EdgeInsets.fromLTRB(24, 16, 24, 4),
                  child: body,
                ),
              ),
            Padding(
              padding: const EdgeInsets.fromLTRB(24, 14, 24, 20),
              child: footer,
            ),
          ],
        ),
      ),
    );
  }
}

/// Grey caption text used under the dialogs' bodies.
Widget _caption(String text) => Text(
  text,
  style: AppText.caption.copyWith(color: AppColors.textSecondary, height: 1.4),
);

/// Right-aligned row of dialog buttons.
Widget _buttons(List<Widget> children) => Wrap(
  alignment: WrapAlignment.end,
  spacing: 8,
  runSpacing: 8,
  crossAxisAlignment: WrapCrossAlignment.center,
  children: children,
);

/// Shape shared by the dialog buttons.
final _buttonShape = RoundedRectangleBorder(
  borderRadius: BorderRadius.circular(10),
);

/// Quiet text button (Skip, Cancel download).
Widget _quietButton(String label, VoidCallback onPressed, {Key? key}) =>
    TextButton(
      key: key,
      style: TextButton.styleFrom(shape: _buttonShape),
      onPressed: onPressed,
      child: Text(
        label,
        style: AppText.button.copyWith(color: AppColors.textTertiary),
      ),
    );

/// Outlined button (Not now, Later, Hide).
Widget _outlineButton(String label, VoidCallback onPressed, {Key? key}) =>
    OutlinedButton(
      key: key,
      style: OutlinedButton.styleFrom(
        shape: _buttonShape,
        foregroundColor: AppColors.textPrimary,
        side: const BorderSide(color: _kDesktopEdge),
      ),
      onPressed: onPressed,
      child: Text(label),
    );

/// Accent main button (Download, Restart now, Try again).
Widget _mainButton(
  String label,
  IconData icon,
  VoidCallback onPressed, {
  Key? key,
}) => FilledButton.icon(
  key: key,
  autofocus: true,
  style: FilledButton.styleFrom(
    backgroundColor: AppColors.accent,
    foregroundColor: Colors.white,
    shape: _buttonShape,
  ),
  onPressed: onPressed,
  icon: Icon(icon, size: 18),
  label: Text(label),
);

/// Asks whether to download [release]. Download starts it in the background
/// and closes the dialog; the sidebar icon under Downloads takes over.
class _UpdateAvailableDialog extends StatelessWidget {
  const _UpdateAvailableDialog({required this.release, required this.updater});

  final WindowsRelease release;
  final WindowsUpdater updater;

  @override
  Widget build(BuildContext context) {
    final notes = release.notes.trim();
    final size = release.asset.size > 0 ? ' · ${_mb(release.asset.size)}' : '';
    return _UpdateCard(
      icon: Icons.system_update_rounded,
      title: release.isPrerelease
          ? context.l10n.betaUpdateAvailable
          : context.l10n.updateAvailable,
      subtitle: '${release.name}$size',
      body: notes.isEmpty
          ? null
          : Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(context.l10n.whatSNew, style: AppText.caption),
                const SizedBox(height: 6),
                _ReleaseNotes(notes),
              ],
            ),
      footer: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _caption(
            'Do you want to download it? It downloads in the background, so '
            'you can keep using Zangetsu. An icon under Downloads shows the '
            'progress.',
          ),
          const SizedBox(height: 14),
          _buttons([
            _quietButton(context.l10n.skip, () async {
              await updater.skip(release.tag);
              if (context.mounted) Navigator.of(context).pop();
            }, key: const ValueKey('update-skip')),
            _outlineButton(
              'Not now',
              () => Navigator.of(context).pop(),
              key: const ValueKey('update-not-now'),
            ),
            _mainButton('Download', Icons.download_rounded, () {
              unawaited(updater.download());
              Navigator.of(context).pop();
              _snack(
                context,
                'Downloading ${release.name}. Click the icon under '
                'Downloads to see the progress.',
              );
            }, key: const ValueKey('update-download')),
          ]),
        ],
      ),
    );
  }
}

/// Live view of the update: download progress, "Restart to update" once it
/// is downloaded, or the reason it failed. Closes itself if the update goes
/// away (cancelled or dismissed).
class _UpdateProgressDialog extends StatelessWidget {
  const _UpdateProgressDialog({required this.updater});

  final WindowsUpdater updater;

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder<WindowsUpdateState>(
      valueListenable: updater.state,
      builder: (context, s, _) {
        final release = s.release;
        if (release == null || !s.showsInSidebar) {
          // Nothing left to show: close on the next frame.
          WidgetsBinding.instance.addPostFrameCallback((_) {
            if (context.mounted) Navigator.of(context).maybePop();
          });
          return const SizedBox.shrink();
        }
        return switch (s.phase) {
          WindowsUpdatePhase.ready => _ready(context, release),
          WindowsUpdatePhase.failed => _failed(context, release, s),
          _ => _downloading(context, release, s),
        };
      },
    );
  }

  /// Progress bar, size and percentage, with Cancel / Hide.
  Widget _downloading(
    BuildContext context,
    WindowsRelease release,
    WindowsUpdateState s,
  ) {
    final p = s.progress;
    final amount = s.total > 0
        ? '${_mb(s.received)} of ${_mb(s.total)} · ${((p ?? 0) * 100).round()}%'
        : _mb(s.received);
    return _UpdateCard(
      icon: Icons.downloading_rounded,
      title: 'Downloading update',
      subtitle: release.name,
      body: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ClipRRect(
            borderRadius: BorderRadius.circular(6),
            child: LinearProgressIndicator(
              key: const ValueKey('update-progress'),
              value: p,
              minHeight: 8,
              color: AppColors.accent,
              backgroundColor: _kDesktopEdge,
            ),
          ),
          const SizedBox(height: 8),
          Text(amount, style: AppText.caption),
          if (release.notes.trim().isNotEmpty) ...[
            const SizedBox(height: 16),
            Text(context.l10n.whatSNew, style: AppText.caption),
            const SizedBox(height: 6),
            _ReleaseNotes(release.notes.trim()),
          ],
        ],
      ),
      footer: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _caption(
            "You can keep using Zangetsu. We'll ask you to restart when it's "
            'downloaded.',
          ),
          const SizedBox(height: 14),
          _buttons([
            _quietButton(
              'Cancel download',
              updater.cancelDownload,
              key: const ValueKey('update-cancel'),
            ),
            _outlineButton(
              'Hide',
              () => Navigator.of(context).pop(),
              key: const ValueKey('update-hide'),
            ),
          ]),
        ],
      ),
    );
  }

  /// "Restart to update" with Later / Restart now.
  Widget _ready(BuildContext context, WindowsRelease release) {
    final installer = release.asset.isSetup;
    return _UpdateCard(
      icon: Icons.restart_alt_rounded,
      title: 'Update ready',
      subtitle: release.name,
      footer: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _caption(
            'Restart Zangetsu to finish updating. It closes, updates and opens '
            'again on the new version.'
            '${installer ? ' Windows may ask for permission first.' : ''}'
            ' If you choose Later, the update is done the next time you open '
            'Zangetsu.',
          ),
          const SizedBox(height: 14),
          _buttons([
            _outlineButton(
              context.l10n.later,
              () => Navigator.of(context).pop(),
              key: const ValueKey('update-later'),
            ),
            _mainButton(
              'Restart now',
              Icons.restart_alt_rounded,
              () => unawaited(updater.applyAndRestart()),
              key: const ValueKey('update-restart'),
            ),
          ]),
        ],
      ),
    );
  }

  /// What went wrong, with Dismiss / Try again.
  Widget _failed(
    BuildContext context,
    WindowsRelease release,
    WindowsUpdateState s,
  ) {
    return _UpdateCard(
      icon: Icons.error_outline_rounded,
      title: 'Update failed',
      subtitle: release.name,
      footer: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _caption(s.error ?? "Couldn't download the update."),
          const SizedBox(height: 14),
          _buttons([
            _outlineButton(
              'Dismiss',
              updater.dismiss,
              key: const ValueKey('update-dismiss'),
            ),
            _mainButton(
              'Try again',
              Icons.refresh_rounded,
              () => unawaited(updater.download()),
              key: const ValueKey('update-retry'),
            ),
          ]),
        ],
      ),
    );
  }
}

/// Renders GitHub release notes (markdown) as clean styled text — no markdown
/// package needed. Handles the common changelog subset: `#`/`##`/`###` headers,
/// `-`/`*`/`+` bullets, `**bold**`/`__bold__`, `*italic*`/`_italic_`,
/// `` `code` ``, `[text](url)` links (shown as their text), `---` rules, and
/// blank-line spacing. Soft-wrapped lines inside a paragraph/bullet are merged
/// first, so an inline span (e.g. `**bold**`) that wraps across a source newline
/// still renders. Anything it doesn't recognise falls through as plain text.
class _ReleaseNotes extends StatelessWidget {
  const _ReleaseNotes(this.source);

  final String source;

  @override
  Widget build(BuildContext context) {
    final base = AppText.body.copyWith(
      color: AppColors.textSecondary,
      height: 1.4,
    );
    final widgets = <Widget>[];
    for (final b in _blocks(source)) {
      switch (b.type) {
        case 'blank':
          widgets.add(const SizedBox(height: 8));
        case 'hr':
          widgets.add(
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 6),
              child: Divider(
                color: AppColors.textTertiary.withValues(alpha: 0.3),
                height: 1,
              ),
            ),
          );
        case 'header':
          widgets.add(
            Padding(
              padding: const EdgeInsets.only(top: 4, bottom: 2),
              child: Text.rich(
                _inline(
                  b.text,
                  base.copyWith(
                    color: Colors.white,
                    fontWeight: FontWeight.w700,
                    fontSize: b.level <= 1 ? 16 : (b.level == 2 ? 15 : 14),
                  ),
                ),
              ),
            ),
          );
        case 'bullet':
          widgets.add(
            Padding(
              padding: const EdgeInsets.only(bottom: 3),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text('•  ', style: base),
                  Expanded(child: Text.rich(_inline(b.text, base))),
                ],
              ),
            ),
          );
        default:
          widgets.add(
            Padding(
              padding: const EdgeInsets.only(bottom: 3),
              child: Text.rich(_inline(b.text, base)),
            ),
          );
      }
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      mainAxisSize: MainAxisSize.min,
      children: widgets,
    );
  }

  /// Group the markdown into logical blocks, merging soft-wrapped continuation
  /// lines into the preceding paragraph/bullet so inline spans that wrap across
  /// source newlines aren't split (which would leak literal `**` markers).
  List<_Blk> _blocks(String src) {
    final out = <_Blk>[];
    for (final raw in src.replaceAll('\r\n', '\n').split('\n')) {
      final line = raw.trim();
      if (line.isEmpty) {
        out.add(_Blk('blank'));
      } else if (RegExp(r'^([-*_])\1{2,}$').hasMatch(line)) {
        out.add(_Blk('hr'));
      } else if (RegExp(r'^(#{1,6})\s+(.*)$').firstMatch(line) case final h?) {
        out.add(_Blk('header', h.group(2)!, h.group(1)!.length));
      } else if (RegExp(r'^[-*+]\s+(.*)$').firstMatch(line) case final b?) {
        out.add(_Blk('bullet', b.group(1)!));
      } else if (out.isNotEmpty &&
          (out.last.type == 'bullet' || out.last.type == 'p')) {
        out.last.text = '${out.last.text} $line'; // soft-wrap continuation
      } else {
        out.add(_Blk('p', line));
      }
    }
    return out;
  }

  /// Inline markdown → styled spans: `**bold**`/`__bold__`, `*italic*`/`_italic_`,
  /// `` `code` ``, and `[text](url)` links collapsed to their text.
  TextSpan _inline(String text, TextStyle style) {
    final delinked = text.replaceAllMapped(
      RegExp(r'\[([^\]]+)\]\(([^)]+)\)'),
      (m) => m.group(1) ?? '',
    );
    final spans = <TextSpan>[];
    final pattern = RegExp(r'(\*\*|__)(.+?)\1|(\*|_)(.+?)\3|`([^`]+)`');
    var i = 0;
    for (final m in pattern.allMatches(delinked)) {
      if (m.start > i) {
        spans.add(TextSpan(text: delinked.substring(i, m.start), style: style));
      }
      if (m.group(2) != null) {
        spans.add(
          TextSpan(
            text: m.group(2),
            style: style.copyWith(
              color: Colors.white,
              fontWeight: FontWeight.w700,
            ),
          ),
        );
      } else if (m.group(4) != null) {
        spans.add(
          TextSpan(
            text: m.group(4),
            style: style.copyWith(fontStyle: FontStyle.italic),
          ),
        );
      } else if (m.group(5) != null) {
        spans.add(
          TextSpan(
            text: m.group(5),
            style: style.copyWith(fontFamily: 'monospace', color: Colors.white),
          ),
        );
      }
      i = m.end;
    }
    if (i < delinked.length) {
      spans.add(TextSpan(text: delinked.substring(i), style: style));
    }
    return TextSpan(children: spans, style: style);
  }
}

/// One logical markdown block: type ∈ {blank, hr, header, bullet, p}.
class _Blk {
  _Blk(this.type, [this.text = '', this.level = 0]);
  final String type;
  String text;
  final int level;
}
