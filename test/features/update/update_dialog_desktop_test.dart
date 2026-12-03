import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/update/windows_updater.dart';
import 'package:watch_app/features/update/update_dialog.dart';
import 'package:watch_app/features/update/update_rail_button.dart';
import 'package:watch_app/l10n/app_localizations.dart';

/// The release the tests offer.
const _release = WindowsRelease(
  tag: 'v2.3.7-beta4',
  notes: '## New\n- Faster search',
  isPrerelease: true,
  asset: WindowsUpdateAsset(
    name: 'Zangetsu-PC-beta4-setup.exe',
    url: 'https://example.com/setup.exe',
    size: 200 * 1024 * 1024,
  ),
);

/// Updater with no network or files: records what the UI asked for and
/// moves its state the way the real one would.
class _FakeUpdater extends WindowsUpdater {
  _FakeUpdater({this.found, this.fails = false})
    : super(currentTag: 'v2.3.7-beta3', appDir: '.');

  final WindowsRelease? found;
  final bool fails;
  int downloads = 0, restarts = 0, cancels = 0;
  String? skipped;

  @override
  Future<WindowsRelease?> check({bool respectSkip = false}) async {
    if (fails) throw Exception('offline');
    if (found != null) {
      state.value = WindowsUpdateState(
        phase: WindowsUpdatePhase.available,
        release: found,
      );
    }
    return found;
  }

  @override
  Future<void> download() async {
    downloads++;
    state.value = WindowsUpdateState(
      phase: WindowsUpdatePhase.downloading,
      release: state.value.release,
      received: 50 * 1024 * 1024,
      total: 200 * 1024 * 1024,
    );
  }

  @override
  Future<void> skip(String tag) async {
    skipped = tag;
    state.value = const WindowsUpdateState();
  }

  @override
  void cancelDownload() {
    cancels++;
    state.value = const WindowsUpdateState();
  }

  @override
  Future<void> applyAndRestart() async => restarts++;
}

void main() {
  /// A window with a check button and the rail update icon.
  Future<void> pump(
    WidgetTester tester,
    _FakeUpdater u, {
    bool manual = false,
  }) async {
    tester.view.physicalSize = const Size(1600, 1000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: Builder(
          builder: (context) => Scaffold(
            body: Row(
              children: [
                SizedBox(width: 72, child: DesktopUpdateRailButton(updater: u)),
                TextButton(
                  onPressed: () => maybeShowUpdateDialog(
                    context,
                    manual: manual,
                    updater: u,
                  ),
                  child: const Text('Check'),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  group('Windows updates', () {
    testWidgets('asks first, then downloads with the icon under Downloads', (
      tester,
    ) async {
      final u = _FakeUpdater(found: _release);
      await pump(tester, u);
      // No icon before the user agrees to download.
      expect(find.byKey(const ValueKey('desktop-update-rail')), findsNothing);
      await tester.tap(find.text('Check'));
      await tester.pumpAndSettle();
      expect(find.text('Beta 4 (2.3.7) · 200.0 MB'), findsOneWidget);
      expect(find.text('Faster search'), findsOneWidget);
      expect(u.downloads, 0);
      await tester.tap(find.byKey(const ValueKey('update-download')));
      await tester.pumpAndSettle();
      expect(u.downloads, 1);
      expect(find.byType(Dialog), findsNothing);
      // The rail icon shows the download; clicking it shows the progress.
      expect(find.byKey(const ValueKey('desktop-update-rail')), findsOneWidget);
      await tester.tap(find.byKey(const ValueKey('desktop-update-rail')));
      await tester.pumpAndSettle();
      expect(find.text('Downloading update'), findsOneWidget);
      expect(find.text('50.0 MB of 200.0 MB · 25%'), findsOneWidget);
    }, variant: _windows);

    testWidgets('Not now and Skip download nothing', (tester) async {
      final u = _FakeUpdater(found: _release);
      await pump(tester, u);
      await tester.tap(find.text('Check'));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('update-not-now')));
      await tester.pumpAndSettle();
      expect(find.byType(Dialog), findsNothing);
      await tester.tap(find.text('Check'));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('update-skip')));
      await tester.pumpAndSettle();
      expect(u.skipped, 'v2.3.7-beta4');
      expect(u.downloads, 0);
      expect(find.byKey(const ValueKey('desktop-update-rail')), findsNothing);
    }, variant: _windows);

    testWidgets('finished download asks to restart; Restart now applies it', (
      tester,
    ) async {
      final u = _FakeUpdater(found: _release);
      await pump(tester, u);
      await tester.tap(find.text('Check'));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('update-download')));
      await tester.pumpAndSettle();
      // Download finishes: the "Restart to update" question opens by itself.
      u.state.value = const WindowsUpdateState(
        phase: WindowsUpdatePhase.ready,
        release: _release,
        received: 10,
        total: 10,
      );
      await tester.pumpAndSettle();
      expect(find.text('Update ready'), findsOneWidget);
      expect(find.byKey(const ValueKey('desktop-update-dot')), findsOneWidget);
      await tester.tap(find.byKey(const ValueKey('update-restart')));
      await tester.pump();
      expect(u.restarts, 1);
    }, variant: _windows);

    testWidgets('cancel hides the icon and closes the progress', (
      tester,
    ) async {
      final u = _FakeUpdater(found: _release);
      await pump(tester, u);
      await tester.tap(find.text('Check'));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('update-download')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('desktop-update-rail')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('update-cancel')));
      await tester.pumpAndSettle();
      expect(u.cancels, 1);
      expect(find.byType(Dialog), findsNothing);
      expect(find.byKey(const ValueKey('desktop-update-rail')), findsNothing);
    }, variant: _windows);

    testWidgets('start-up check is silent when nothing is new or offline', (
      tester,
    ) async {
      await pump(tester, _FakeUpdater());
      await tester.tap(find.text('Check'));
      await tester.pumpAndSettle();
      expect(find.byType(Dialog), findsNothing);
      expect(find.byType(SnackBar), findsNothing);
      await pump(tester, _FakeUpdater(fails: true));
      await tester.tap(find.text('Check'));
      await tester.pumpAndSettle();
      expect(find.byType(SnackBar), findsNothing);
    }, variant: _windows);

    testWidgets('manual check says when you are up to date', (tester) async {
      await pump(tester, _FakeUpdater(), manual: true);
      await tester.tap(find.text('Check'));
      await tester.pumpAndSettle();
      expect(
        find.text("You're on the latest version (Beta 3 (2.3.7))."),
        findsOneWidget,
      );
    }, variant: _windows);

    testWidgets('Esc and X close the offer', (tester) async {
      await pump(tester, _FakeUpdater(found: _release));
      await tester.tap(find.text('Check'));
      await tester.pumpAndSettle();
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await tester.pumpAndSettle();
      expect(find.byType(Dialog), findsNothing);
      await tester.tap(find.text('Check'));
      await tester.pumpAndSettle();
      await tester.tap(find.byTooltip('Close'));
      await tester.pumpAndSettle();
      expect(find.byType(Dialog), findsNothing);
    }, variant: _windows);
  });
}

/// Runs a test as the Windows target (resets the override afterwards).
final _windows = TargetPlatformVariant.only(TargetPlatform.windows);
