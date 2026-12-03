import 'package:flutter/material.dart';
import 'package:flutter_svg/flutter_svg.dart';

import '../../core/desktop/desktop_chrome_colors.dart';
import '../../core/theme/app_colors.dart';
import '../../core/ui/desktop_hover.dart';
import '../../core/ui/desktop_svg.dart';
import '../../core/update/windows_updater.dart';
import 'update_dialog.dart';

/// Windows sidebar icon just below Downloads that shows an app update.
///
/// Hidden until the user chooses to download an update. While it downloads,
/// a ring around the icon fills with the progress; once it is downloaded a
/// dot marks it and the "Restart to update" question opens by itself (once).
/// A failed download shows a red dot. Clicking it opens the progress dialog.
class DesktopUpdateRailButton extends StatefulWidget {
  const DesktopUpdateRailButton({super.key, this.updater});

  /// The updater to show (the app's one when null; tests pass their own).
  final WindowsUpdater? updater;

  @override
  State<DesktopUpdateRailButton> createState() =>
      _DesktopUpdateRailButtonState();
}

class _DesktopUpdateRailButtonState extends State<DesktopUpdateRailButton> {
  WindowsUpdater get _updater => widget.updater ?? WindowsUpdater.instance;

  /// Phase seen last, so the "ready" question opens only when a download
  /// has just finished (not again on every rebuild).
  WindowsUpdatePhase? _lastPhase;

  @override
  void initState() {
    super.initState();
    _lastPhase = _updater.state.value.phase;
    _updater.state.addListener(_onState);
  }

  @override
  void dispose() {
    _updater.state.removeListener(_onState);
    super.dispose();
  }

  /// Download finished → ask "Restart to update" right away.
  void _onState() {
    final phase = _updater.state.value.phase;
    final justReady =
        phase == WindowsUpdatePhase.ready &&
        _lastPhase == WindowsUpdatePhase.downloading;
    _lastPhase = phase;
    if (justReady && mounted) {
      showUpdateProgressDialog(context, updater: _updater);
    }
  }

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder<WindowsUpdateState>(
      valueListenable: _updater.state,
      builder: (context, s, _) {
        if (!s.showsInSidebar) return const SizedBox.shrink();
        final name = s.release?.name ?? 'update';
        final failed = s.phase == WindowsUpdatePhase.failed;
        final ready = s.phase == WindowsUpdatePhase.ready;
        final tooltip = switch (s.phase) {
          WindowsUpdatePhase.ready => '$name is ready. Restart to update',
          WindowsUpdatePhase.failed => 'Update failed. Click for details',
          _ =>
            'Downloading $name'
                '${s.progress != null ? ' · ${(s.progress! * 100).round()}%' : ''}',
        };
        final icon = SvgPicture.asset(
          'assets/icons/lucide/${ready ? 'rotate-cw' : 'download'}.svg',
          width: 18,
          height: 18,
          renderingStrategy: desktopSvgStrategy,
          colorFilter: ColorFilter.mode(AppColors.accent, BlendMode.srcIn),
        );
        return Padding(
          // Same spacing as the other rail buttons.
          padding: const EdgeInsets.fromLTRB(8, 0, 8, 12),
          child: Tooltip(
            message: tooltip,
            excludeFromSemantics: true,
            child: Semantics(
              button: true,
              label: tooltip,
              child: Material(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(12),
                child: InkWell(
                  key: const ValueKey('desktop-update-rail'),
                  onTap: () =>
                      showUpdateProgressDialog(context, updater: _updater),
                  borderRadius: BorderRadius.circular(12),
                  hoverColor: AppColors.accent.withValues(alpha: .08),
                  focusColor: AppColors.accent.withValues(alpha: .16),
                  hoverDuration: desktopInkHoverDuration,
                  child: SizedBox(
                    height: 50,
                    child: Center(
                      child: SizedBox(
                        width: 34,
                        height: 34,
                        child: Stack(
                          alignment: Alignment.center,
                          children: [
                            // Progress ring (full when ready, empty on failure).
                            CircularProgressIndicator(
                              key: const ValueKey('desktop-update-ring'),
                              value: ready ? 1 : (failed ? 0 : s.progress),
                              strokeWidth: 2.5,
                              color: AppColors.accent,
                              backgroundColor: DesktopChrome.hairline,
                            ),
                            icon,
                            // Dot: accent when ready, red when it failed.
                            if (ready || failed)
                              Positioned(
                                top: 0,
                                right: 0,
                                child: Container(
                                  key: const ValueKey('desktop-update-dot'),
                                  width: 9,
                                  height: 9,
                                  decoration: BoxDecoration(
                                    color: failed
                                        ? Colors.redAccent
                                        : AppColors.accent,
                                    shape: BoxShape.circle,
                                    border: Border.all(
                                      color: DesktopChrome.frame,
                                      width: 1.5,
                                    ),
                                  ),
                                ),
                              ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}
