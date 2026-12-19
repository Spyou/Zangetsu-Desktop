import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:path/path.dart' as p;
import 'package:watch_app/core/desktop/desktop_engine_files.dart';

// Where the app looks for the extension engine and FFmpeg: the app folder
// first, then the folder "Download engines" unpacks into.

void main() {
  group('downloadedRootFor', () {
    test('lives under LOCALAPPDATA, next to the app data', () {
      expect(
        DesktopEngineFiles.downloadedRootFor({
          'LOCALAPPDATA': r'C:\Users\me\AppData\Local',
        }),
        p.join(
          r'C:\Users\me\AppData\Local',
          'com.spyou',
          'Zangetsu',
          'engine-pack',
        ),
      );
    });

    test('is null when Windows gives no local app data folder', () {
      expect(DesktopEngineFiles.downloadedRootFor({}), isNull);
      expect(
        DesktopEngineFiles.downloadedRootFor({'LOCALAPPDATA': '  '}),
        isNull,
      );
    });
  });

  group('resolve', () {
    const app = r'C:\Program Files\Zangetsu';
    const dl = r'C:\Users\me\AppData\Local\com.spyou\Zangetsu\engine-pack';

    String resolveWith(Set<String> files) => DesktopEngineFiles.resolve(
      roots: const [app, dl],
      folder: DesktopEngineFiles.extensionEngineFolder,
      required: DesktopEngineFiles.extensionEngineFiles,
      exists: (path) => files.contains(p.normalize(path)),
    );

    String engineFile(String root, String file) => p.normalize(
      p.join(root, DesktopEngineFiles.extensionEngineFolder, file),
    );

    test('a complete copy in the app folder wins', () {
      final files = {
        for (final root in [app, dl])
          for (final f in DesktopEngineFiles.extensionEngineFiles)
            engineFile(root, f),
      };
      expect(resolveWith(files), p.join(app, 'extension-engine'));
    });

    test('the downloaded copy is used when the app folder has none', () {
      final files = {
        for (final f in DesktopEngineFiles.extensionEngineFiles)
          engineFile(dl, f),
      };
      expect(resolveWith(files), p.join(dl, 'extension-engine'));
    });

    test('a half copy in the app folder does not count', () {
      final files = {
        engineFile(app, 'miwayomi-all.jar'), // no Java runtime
        for (final f in DesktopEngineFiles.extensionEngineFiles)
          engineFile(dl, f),
      };
      expect(resolveWith(files), p.join(dl, 'extension-engine'));
    });

    test('nothing anywhere keeps pointing at the app folder', () {
      expect(resolveWith({}), p.join(app, 'extension-engine'));
    });

    test('FFmpeg needs both ffmpeg.exe and ffprobe.exe', () {
      final ff = p.join(dl, 'engines', 'ffmpeg');
      final resolved = DesktopEngineFiles.resolve(
        roots: const [app, dl],
        folder: DesktopEngineFiles.ffmpegFolder,
        required: DesktopEngineFiles.ffmpegFiles,
        exists: (path) => p.normalize(path) == p.join(ff, 'ffmpeg.exe'),
      );
      expect(resolved, p.join(app, 'engines', 'ffmpeg'));
    });
  });

  group('real folders', () {
    late Directory temp;

    setUp(() {
      temp = Directory.systemTemp.createTempSync('engine-files-');
      DesktopEngineFiles.debugAppDirectory = p.join(temp.path, 'app');
      DesktopEngineFiles.debugDownloadedRoot = p.join(temp.path, 'download');
      DesktopEngineFiles.refresh();
    });

    tearDown(() {
      DesktopEngineFiles.debugAppDirectory = null;
      DesktopEngineFiles.debugDownloadedRoot = null;
      DesktopEngineFiles.refresh();
      temp.deleteSync(recursive: true);
    });

    void touch(String root, String folder, String file) =>
        File(p.join(temp.path, root, folder, file))
          ..createSync(recursive: true)
          ..writeAsStringSync('x');

    test('finds downloaded engines after refresh, no restart', () {
      expect(DesktopEngineFiles.allInstalled, isFalse);
      expect(DesktopEngineFiles.usesDownloadedCopy, isFalse);
      for (final f in DesktopEngineFiles.extensionEngineFiles) {
        touch('download', 'extension-engine', f);
      }
      for (final f in DesktopEngineFiles.ffmpegFiles) {
        touch('download', p.join('engines', 'ffmpeg'), f);
      }
      // Remembered until refreshed.
      expect(DesktopEngineFiles.allInstalled, isFalse);
      DesktopEngineFiles.refresh();
      expect(DesktopEngineFiles.allInstalled, isTrue);
      expect(DesktopEngineFiles.usesDownloadedCopy, isTrue);
      expect(
        DesktopEngineFiles.ffmpegExe,
        p.join(temp.path, 'download', 'engines', 'ffmpeg', 'ffmpeg.exe'),
      );
    });

    test('engines in the app folder are not a downloaded copy', () {
      for (final f in DesktopEngineFiles.extensionEngineFiles) {
        touch('app', 'extension-engine', f);
      }
      for (final f in DesktopEngineFiles.ffmpegFiles) {
        touch('app', p.join('engines', 'ffmpeg'), f);
      }
      DesktopEngineFiles.refresh();
      expect(DesktopEngineFiles.allInstalled, isTrue);
      expect(DesktopEngineFiles.usesDownloadedCopy, isFalse);
      expect(
        DesktopEngineFiles.extensionEngineDirectory,
        p.join(temp.path, 'app', 'extension-engine'),
      );
    });
  });
}
