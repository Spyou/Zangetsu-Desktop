import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/update/windows_release.dart';
import 'package:watch_app/core/update/windows_updater.dart';

/// A GitHub release entry as the API returns it.
Map<String, dynamic> _release(
  String tag, {
  bool draft = false,
  bool prerelease = true,
  List<String> files = const ['Zangetsu-PC-x-setup.exe', 'Zangetsu-PC-x.zip'],
}) => {
  'tag_name': tag,
  'draft': draft,
  'prerelease': prerelease,
  'body': 'notes for $tag',
  'assets': [
    for (final f in files)
      {
        'name': f,
        'browser_download_url': 'https://example.com/$f',
        'size': 100,
        'digest': 'sha256:ABCDEF',
      },
  ],
};

void main() {
  group('pickRelease', () {
    test('picks the newest release above this build', () {
      final r = WindowsUpdater.pickRelease(
        [
          _release('v2.3.7-beta4'),
          _release('v2.3.7-beta5'),
          _release('v2.3.7-beta2'),
        ],
        'v2.3.7-beta3',
        installed: true,
      );
      expect(r?.tag, 'v2.3.7-beta5');
      expect(r?.notes, 'notes for v2.3.7-beta5');
    });

    test('nothing newer, drafts and the skipped version give null', () {
      expect(
        WindowsUpdater.pickRelease(
          [_release('v2.3.7-beta3'), _release('v2.3.7-beta9', draft: true)],
          'v2.3.7-beta3',
          installed: true,
        ),
        isNull,
      );
      expect(
        WindowsUpdater.pickRelease(
          [_release('v2.3.7-beta4')],
          'v2.3.7-beta3',
          installed: true,
          skippedTag: 'v2.3.7-beta4',
        ),
        isNull,
      );
    });

    test('a final release outranks its betas', () {
      final r = WindowsUpdater.pickRelease(
        [_release('v2.3.7-beta9'), _release('v2.3.7', prerelease: false)],
        'v2.3.7-beta3',
        installed: false,
      );
      expect(r?.tag, 'v2.3.7');
      expect(r?.isPrerelease, isFalse);
    });

    test('a release without a usable file is passed over', () {
      final r = WindowsUpdater.pickRelease(
        [
          _release('v2.3.7-beta5', files: ['notes.txt']),
          _release('v2.3.7-beta4'),
        ],
        'v2.3.7-beta3',
        installed: true,
      );
      expect(r?.tag, 'v2.3.7-beta4');
    });
  });

  group('pickAsset', () {
    final assets = [
      {'name': 'Zangetsu-engines.zip', 'browser_download_url': 'u1', 'size': 1},
      {
        'name': 'Zangetsu-PC-beta4.zip',
        'browser_download_url': 'u2',
        'size': 2,
      },
      {
        'name': 'Zangetsu-PC-beta4-setup.exe',
        'browser_download_url': 'u3',
        'size': 3,
        'digest': 'sha256:ABC123',
      },
    ];

    test('installed copies get the installer with its sha256', () {
      final a = WindowsUpdater.pickAsset(assets, installed: true);
      expect(a?.name, 'Zangetsu-PC-beta4-setup.exe');
      expect(a?.isSetup, isTrue);
      expect(a?.sha256, 'abc123');
    });

    test('portable copies get the app zip, never the engines zip', () {
      final a = WindowsUpdater.pickAsset(assets, installed: false);
      expect(a?.name, 'Zangetsu-PC-beta4.zip');
      expect(a?.isSetup, isFalse);
      expect(a?.sha256, isNull);
    });
  });

  test('friendly names', () {
    expect(friendlyReleaseName('v2.3.7-beta4'), 'Beta 4 (2.3.7)');
    expect(friendlyReleaseName('v2.4.0'), '2.4.0');
  });

  test('helper arguments carry the id, file and folders as they are', () {
    expect(
      WindowsUpdater.helperArgs(
        pid: 4242,
        updateFile: r'C:\u\Zangetsu-PC-beta4.zip',
        appDir: r'D:\My Apps\Zangetsu',
        workDir: r'C:\u',
      ),
      [
        '--pid',
        '4242',
        '--file',
        r'C:\u\Zangetsu-PC-beta4.zip',
        '--app',
        r'D:\My Apps\Zangetsu',
        '--work',
        r'C:\u',
      ],
    );
  });

  group('applyPendingOnStart', () {
    late Directory work;
    setUp(() => work = Directory.systemTemp.createTempSync('zg-upd-'));
    tearDown(() {
      if (work.existsSync()) work.deleteSync(recursive: true);
    });

    WindowsUpdater updater() => WindowsUpdater(
      currentTag: 'v2.3.7-beta4',
      appDir: work.path,
      workDir: () async => work,
    );

    void writePending(String tag, {bool attempted = false}) {
      final file = File('${work.path}${Platform.pathSeparator}x-setup.exe')
        ..writeAsStringSync('x');
      File(
        '${work.path}${Platform.pathSeparator}pending.json',
      ).writeAsStringSync(
        jsonEncode({
          'tag': tag,
          'file': file.path,
          'name': 'x-setup.exe',
          'attempted': attempted,
        }),
      );
    }

    test('nothing pending: starts normally', () async {
      expect(await updater().applyPendingOnStart(), isFalse);
    });

    test('update already installed: cleans up and starts normally', () async {
      writePending('v2.3.7-beta4');
      final u = updater();
      expect(await u.applyPendingOnStart(), isFalse);
      expect(work.listSync(), isEmpty);
      expect(u.state.value.phase, WindowsUpdatePhase.idle);
    });

    test(
      'tried before and still old: offers it in the sidebar, no loop',
      () async {
        writePending('v2.3.7-beta5', attempted: true);
        final u = updater();
        expect(await u.applyPendingOnStart(), isFalse);
        expect(u.state.value.phase, WindowsUpdatePhase.ready);
        expect(u.state.value.release?.tag, 'v2.3.7-beta5');
        expect(u.state.value.showsInSidebar, isTrue);
      },
    );

    test(
      'Restart now without the update helper stays open and says why',
      () async {
        writePending('v2.3.7-beta5');
        final u = updater();
        await u.applyAndRestart();
        expect(u.state.value.phase, WindowsUpdatePhase.failed);
        expect(u.state.value.error, contains('missing its update helper'));
      },
    );
  });
}
