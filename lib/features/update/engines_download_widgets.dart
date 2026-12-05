// "Download engines": the button shown where the extension engine or FFmpeg
// is missing, and the status row in Settings > About. Both follow
// EnginesDownloader.instance, so a download started in one place shows its
// progress everywhere.

import 'dart:async';

import 'package:flutter/material.dart';

import '../../core/cache/media_cache.dart';
import '../../core/desktop/desktop_engine_files.dart';
import '../../core/theme/app_colors.dart';
import '../../core/theme/app_text.dart';
import '../../core/ui/settings_widgets.dart';
import '../../core/update/engines_downloader.dart';
import '../../l10n/l10n.dart';

/// "Download engines (210 MB)" with progress and Cancel while it runs, and
/// the reason under it when the last try failed. Once the engines are
/// installed it shows a short "Engines installed" line instead.
class EnginesDownloadButton extends StatefulWidget {
  const EnginesDownloadButton({super.key, this.downloader});

  /// The downloader to follow (tests); the app's one by default.
  final EnginesDownloader? downloader;

  @override
  State<EnginesDownloadButton> createState() => _EnginesDownloadButtonState();
}

class _EnginesDownloadButtonState extends State<EnginesDownloadButton> {
  EnginesDownloader get _downloader =>
      widget.downloader ?? EnginesDownloader.instance;

  @override
  void initState() {
    super.initState();
    // Fetch the size for the label (once per app session).
    unawaited(_downloader.lookUpQuietly());
  }

  @override
  Widget build(BuildContext context) => ValueListenableBuilder<EnginesState>(
    valueListenable: _downloader.state,
    builder: (context, s, _) {
      final l10n = context.l10n;
      if (s.busy) return _EnginesProgress(state: s, downloader: _downloader);
      if (s.phase == EnginesPhase.idle && DesktopEngineFiles.allInstalled) {
        return Row(
          key: const ValueKey('engines-installed'),
          mainAxisSize: MainAxisSize.min,
          children: [
            const Icon(
              Icons.check_circle_rounded,
              size: 16,
              color: AppColors.textSecondary,
            ),
            const SizedBox(width: 6),
            Text(l10n.enginesReady, style: AppText.caption),
          ],
        );
      }
      return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          FilledButton.icon(
            key: const ValueKey('engines-download'),
            onPressed: () => unawaited(_downloader.downloadAndInstall()),
            icon: const Icon(Icons.download_rounded, size: 18),
            label: Text(
              s.size > 0
                  ? l10n.enginesDownloadSize(MediaCache.formatBytes(s.size))
                  : l10n.enginesDownload,
            ),
          ),
          if (s.phase == EnginesPhase.failed && s.error != null) ...[
            const SizedBox(height: 6),
            Text(
              s.error!,
              key: const ValueKey('engines-error'),
              style: AppText.caption.copyWith(color: AppColors.accent),
            ),
          ],
        ],
      );
    },
  );
}

/// Progress bar, "Downloading engines… 42%" (or "Installing engines…") and
/// a Cancel button while the download runs.
class _EnginesProgress extends StatelessWidget {
  const _EnginesProgress({required this.state, required this.downloader});

  final EnginesState state;
  final EnginesDownloader downloader;

  @override
  Widget build(BuildContext context) {
    final downloading = state.phase == EnginesPhase.downloading;
    return ConstrainedBox(
      key: const ValueKey('engines-progress'),
      constraints: const BoxConstraints(maxWidth: 320),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  enginesProgressText(context, state),
                  style: AppText.caption.copyWith(color: AppColors.textPrimary),
                ),
              ),
              // Only the download can be stopped; unpacking finishes.
              if (downloading)
                TextButton(
                  key: const ValueKey('engines-cancel'),
                  onPressed: downloader.cancel,
                  child: Text(context.l10n.cancel),
                ),
            ],
          ),
          const SizedBox(height: 4),
          ClipRRect(
            borderRadius: BorderRadius.circular(4),
            child: LinearProgressIndicator(
              value: downloading ? state.progress : null,
              minHeight: 4,
            ),
          ),
        ],
      ),
    );
  }
}

/// One line describing a running engines download, e.g.
/// "Downloading engines… 42% · 88.0 MB of 210.0 MB".
String enginesProgressText(BuildContext context, EnginesState s) {
  final l10n = context.l10n;
  switch (s.phase) {
    case EnginesPhase.downloading:
      final progress = s.progress;
      final percent = progress == null ? 0 : (progress * 100).floor();
      final amounts = s.total > 0
          ? ' · ${MediaCache.formatBytes(s.received)} / '
                '${MediaCache.formatBytes(s.total)}'
          : '';
      return '${l10n.enginesDownloadingPercent('$percent')}$amounts';
    case EnginesPhase.installing:
      return l10n.enginesInstalling;
    case EnginesPhase.checking:
      return l10n.enginesDownload;
    case EnginesPhase.idle:
    case EnginesPhase.failed:
      return '';
  }
}

/// The Settings row: "Extension engines and FFmpeg" with Installed /
/// Included with the app / Not installed / progress, and a Download (or
/// Download again) button. Engines that ship with the app cannot be
/// replaced by a download (the app folder always wins), so that case has
/// no button.
class EnginesSettingsTile extends StatefulWidget {
  const EnginesSettingsTile({super.key, this.downloader});

  /// The downloader to follow (tests); the app's one by default.
  final EnginesDownloader? downloader;

  @override
  State<EnginesSettingsTile> createState() => _EnginesSettingsTileState();
}

class _EnginesSettingsTileState extends State<EnginesSettingsTile> {
  EnginesDownloader get _downloader =>
      widget.downloader ?? EnginesDownloader.instance;

  @override
  void initState() {
    super.initState();
    // Re-read the disk each time the page opens (files may have been added
    // or removed by hand), then fetch the size for the button.
    DesktopEngineFiles.refresh();
    if (!DesktopEngineFiles.allInstalled) {
      unawaited(_downloader.lookUpQuietly());
    }
  }

  @override
  Widget build(BuildContext context) => ValueListenableBuilder<EnginesState>(
    valueListenable: _downloader.state,
    builder: (context, s, _) {
      final l10n = context.l10n;
      final installed = DesktopEngineFiles.allInstalled;
      final downloaded = DesktopEngineFiles.usesDownloadedCopy;
      final info = installed && downloaded ? _downloader.installInfo() : null;
      final String subtitle;
      if (s.busy) {
        subtitle = enginesProgressText(context, s);
      } else if (s.phase == EnginesPhase.failed && s.error != null) {
        subtitle = s.error!;
      } else if (!installed) {
        subtitle = l10n.enginesNotInstalled;
      } else if (!downloaded) {
        subtitle = l10n.enginesIncludedWithApp;
      } else {
        subtitle = info == null || info.tag.isEmpty
            ? l10n.enginesInstalled
            : '${l10n.enginesInstalled} · ${info.tag}';
      }
      Widget? trailing;
      if (s.phase == EnginesPhase.downloading) {
        trailing = TextButton(
          key: const ValueKey('engines-settings-cancel'),
          onPressed: _downloader.cancel,
          child: Text(l10n.cancel),
        );
      } else if (s.busy) {
        trailing = const SizedBox.square(
          dimension: 18,
          child: CircularProgressIndicator(strokeWidth: 2),
        );
      } else if (!installed || downloaded) {
        final label = installed
            ? l10n.enginesDownloadAgain
            : s.size > 0
            ? l10n.enginesDownloadSize(MediaCache.formatBytes(s.size))
            : l10n.enginesDownload;
        trailing = installed
            ? OutlinedButton(
                key: const ValueKey('engines-settings-download'),
                onPressed: () => unawaited(_download()),
                child: Text(label),
              )
            : FilledButton(
                key: const ValueKey('engines-settings-download'),
                onPressed: () => unawaited(_download()),
                child: Text(label),
              );
      }
      return SettingsTile(
        key: const ValueKey('settings-engines'),
        icon: Icons.memory_rounded,
        title: l10n.enginesTitle,
        subtitle: subtitle,
        subtitleMaxLines: 2,
        trailing: trailing,
      );
    },
  );

  /// Starts the download and refreshes the row when it ends.
  Future<void> _download() async {
    await _downloader.downloadAndInstall();
    if (mounted) setState(() {});
  }
}
