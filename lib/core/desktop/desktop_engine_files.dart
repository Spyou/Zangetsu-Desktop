import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:path/path.dart' as p;

/// Where the Windows app finds its "engines": the Java extension engine
/// (Aniyomi / Mihon, whose Java runtime CloudStream shares) and FFmpeg
/// (download merging, DASH saving, thumbnails).
///
/// They used to ship only inside the app folder. A smaller app download can
/// now leave them out and fetch them later with the "Download engines"
/// button, which unpacks them into a per-user folder ([downloadedRoot]).
/// Both places use the same layout, so the engines zip can also simply be
/// extracted into the app folder by hand:
///
/// ```text
/// <app folder or downloaded folder>
///   extension-engine\miwayomi-all.jar
///   extension-engine\runtime\bin\javaw.exe   (plus the rest of the runtime)
///   engines\ffmpeg\ffmpeg.exe
///   engines\ffmpeg\ffprobe.exe
/// ```
///
/// A complete copy next to Zangetsu.exe always wins, so builds that still
/// carry the engines behave exactly as before.
abstract final class DesktopEngineFiles {
  /// Folder name of the Java extension engine (relative to a root).
  static const String extensionEngineFolder = 'extension-engine';

  /// Files that must all exist for the extension engine to be usable,
  /// relative to [extensionEngineFolder].
  static const List<String> extensionEngineFiles = [
    'miwayomi-all.jar',
    'runtime/bin/javaw.exe',
  ];

  /// Folder of FFmpeg (relative to a root).
  static const String ffmpegFolder = 'engines/ffmpeg';

  /// Files that must all exist for FFmpeg to be usable, relative to
  /// [ffmpegFolder].
  static const List<String> ffmpegFiles = ['ffmpeg.exe', 'ffprobe.exe'];

  /// Name of the folder (inside the user's local app data) that the
  /// "Download engines" button unpacks into.
  static const String downloadedFolderName = 'engine-pack';

  /// Test hook: pretends the app folder is somewhere else.
  @visibleForTesting
  static String? debugAppDirectory;

  /// Test hook: pretends the downloaded engines live somewhere else.
  @visibleForTesting
  static String? debugDownloadedRoot;

  /// The folder Zangetsu.exe runs from.
  static String get appDirectory =>
      debugAppDirectory ?? p.dirname(Platform.resolvedExecutable);

  /// The per-user folder downloaded engines are unpacked into, or null when
  /// Windows did not say where local app data lives.
  static String? get downloadedRoot =>
      debugDownloadedRoot ?? downloadedRootFor(Platform.environment);

  /// [downloadedRoot] for the given environment: under LOCALAPPDATA (not the
  /// roaming AppData the settings use), because the engines are several
  /// hundred megabytes and must not travel with a roaming profile. The
  /// `com.spyou\Zangetsu` part matches the app's company and product name,
  /// and the folder is always writable, even for a copy installed in
  /// Program Files.
  @visibleForTesting
  static String? downloadedRootFor(Map<String, String> environment) {
    final local = environment['LOCALAPPDATA']?.trim() ?? '';
    if (local.isEmpty) return null;
    return p.join(local, 'com.spyou', 'Zangetsu', downloadedFolderName);
  }

  /// Every root that is searched, best first: the app folder, then the
  /// downloaded folder.
  static List<String> get searchRoots => [appDirectory, ?downloadedRoot];

  /// Picks the folder to use for one engine. [roots] are tried in order and
  /// the first one whose [folder] holds every file in [required] wins. When
  /// none is complete, the first root's folder is returned, so error
  /// messages and old behaviour keep pointing at the app folder. [exists]
  /// is the file check (tests pass a fake).
  @visibleForTesting
  static String resolve({
    required List<String> roots,
    required String folder,
    required List<String> required,
    bool Function(String path)? exists,
  }) {
    final check = exists ?? _fileExists;
    for (final root in roots) {
      // Normalised, so "engines/ffmpeg" reads as engines\ffmpeg.
      final dir = p.normalize(p.join(root, folder));
      if (required.every((f) => check(p.join(dir, f)))) return dir;
    }
    return p.normalize(p.join(roots.first, folder));
  }

  /// Whether [dir] holds every file in [required].
  @visibleForTesting
  static bool isComplete(
    String dir,
    List<String> required, {
    bool Function(String path)? exists,
  }) {
    final check = exists ?? _fileExists;
    return required.every((f) => check(p.join(dir, f)));
  }

  static bool _fileExists(String path) => File(path).existsSync();

  /// Remembered answers, so the disk is not checked on every call. Cleared
  /// by [refresh] (after a download, or when a start failed).
  static String? _extensionEngineDir, _ffmpegDir;

  /// The extension engine folder to run from (see [resolve]).
  static String get extensionEngineDirectory => _extensionEngineDir ??= resolve(
    roots: searchRoots,
    folder: extensionEngineFolder,
    required: extensionEngineFiles,
  );

  /// The FFmpeg folder to run from (see [resolve]).
  static String get ffmpegDirectory => _ffmpegDir ??= resolve(
    roots: searchRoots,
    folder: ffmpegFolder,
    required: ffmpegFiles,
  );

  /// Full path of ffmpeg.exe in [ffmpegDirectory].
  static String get ffmpegExe => p.join(ffmpegDirectory, 'ffmpeg.exe');

  /// Full path of ffprobe.exe in [ffmpegDirectory].
  static String get ffprobeExe => p.join(ffmpegDirectory, 'ffprobe.exe');

  /// True when the extension engine is complete in one of the roots.
  static bool get extensionEngineInstalled =>
      isComplete(extensionEngineDirectory, extensionEngineFiles);

  /// True when FFmpeg is complete in one of the roots.
  static bool get ffmpegInstalled => isComplete(ffmpegDirectory, ffmpegFiles);

  /// True when nothing has to be downloaded.
  static bool get allInstalled => extensionEngineInstalled && ffmpegInstalled;

  /// True when the engines in use came from the download (not the app
  /// folder), so a new download would replace files that may be running.
  static bool get usesDownloadedCopy {
    final root = downloadedRoot;
    if (root == null) return false;
    return p.isWithin(root, extensionEngineDirectory) ||
        p.isWithin(root, ffmpegDirectory);
  }

  /// Forgets the remembered folders so the next read checks the disk again.
  static void refresh() {
    _extensionEngineDir = null;
    _ffmpegDir = null;
  }
}
