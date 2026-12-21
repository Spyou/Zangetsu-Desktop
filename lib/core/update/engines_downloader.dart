import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:isolate';

import 'package:archive/archive_io.dart';
import 'package:crypto/crypto.dart';
import 'package:dio/dio.dart';
import 'package:flutter/foundation.dart';
import 'package:path/path.dart' as p;

import '../desktop/cloudstream_runtime.dart';
import '../desktop/desktop_engine_files.dart';
import '../desktop/desktop_engine_warmup.dart';
import '../desktop/extension_boot_failures.dart';
import '../desktop/extension_load_failures.dart';
import '../desktop/extension_runtime.dart';
import '../logging/app_logger.dart';
import 'update_service.dart';
import 'windows_release.dart';
import 'windows_updater.dart' show WindowsUpdateAsset;

/// Where "Download engines" is in its flow.
enum EnginesPhase {
  /// Nothing running (the engines may or may not be installed; ask
  /// [DesktopEngineFiles] for that).
  idle,

  /// Asking GitHub which release carries the engines zip.
  checking,

  /// Fetching the zip.
  downloading,

  /// Unpacking the zip and putting the files in place.
  installing,

  /// The last attempt failed; [EnginesState.error] says why.
  failed,
}

/// The engines zip found on GitHub and the release it belongs to.
@immutable
class EnginesPackage {
  const EnginesPackage({required this.tag, required this.asset});

  /// Release tag that carries the zip, for example `v2.3.7-beta4`.
  final String tag;

  /// The zip itself (name, address, size, SHA-256).
  final WindowsUpdateAsset asset;
}

/// Everything the engines button and the Settings row need to draw.
@immutable
class EnginesState {
  const EnginesState({
    this.phase = EnginesPhase.idle,
    this.package,
    this.received = 0,
    this.total = 0,
    this.error,
  });

  final EnginesPhase phase;

  /// The zip on GitHub, once it was looked up (also while idle, so the
  /// button can show its size).
  final EnginesPackage? package;

  /// Bytes downloaded so far and the expected total (0 when unknown).
  final int received, total;

  /// Plain-language reason when [phase] is [EnginesPhase.failed].
  final String? error;

  /// Download progress 0..1, or null while the total is unknown.
  double? get progress => total > 0 ? (received / total).clamp(0.0, 1.0) : null;

  /// True while something is running (checking, downloading, installing).
  bool get busy =>
      phase == EnginesPhase.checking ||
      phase == EnginesPhase.downloading ||
      phase == EnginesPhase.installing;

  /// Size of the zip in bytes, or 0 when not known yet.
  int get size => package?.asset.size ?? 0;
}

/// What a finished install remembers (read back for the Settings row).
@immutable
class EnginesInstallInfo {
  const EnginesInstallInfo({required this.tag, required this.installedAt});

  /// Release the engines came from.
  final String tag;

  /// When they were installed.
  final DateTime? installedAt;
}

/// Downloads the extension engine and FFmpeg as one zip from the app's
/// GitHub releases and puts them where the app looks for them.
///
/// Flow: [lookUp] finds the newest release with an engines zip (see
/// [isEnginesAssetName]) → [downloadAndInstall] fetches it with progress,
/// checks its size and SHA-256, unpacks it into a fresh folder, checks that
/// every needed file is there, swaps that folder in for any older copy, and
/// then starts the engines without an app restart.
class EnginesDownloader {
  EnginesDownloader({
    Dio? dio,
    UpdateService? service,
    this.currentTag = kWindowsAppTag,
    String? Function()? installRoot,
    Future<void> Function()? stopEngines,
    Future<void> Function()? afterInstall,
  }) : _dio = dio ?? Dio(),
       _service = service ?? UpdateService(),
       _installRoot = installRoot ?? (() => DesktopEngineFiles.downloadedRoot),
       _stopEngines = stopEngines ?? _stopRunningEngines,
       _afterInstall = afterInstall ?? _startEnginesNow;

  /// The one downloader the app uses.
  static EnginesDownloader instance = EnginesDownloader();

  final Dio _dio;
  final UpdateService _service;
  final String? Function() _installRoot;
  final Future<void> Function() _stopEngines;
  final Future<void> Function() _afterInstall;

  /// This build's release tag (used to prefer an engines zip made for it).
  final String currentTag;

  /// Live state for the buttons and the Settings row.
  final ValueNotifier<EnginesState> state = ValueNotifier(const EnginesState());

  /// Cancels a running download.
  CancelToken? _cancel;

  /// A look-up already running (joined by later callers).
  Future<EnginesPackage?>? _lookingUp;

  /// GitHub API address listing more releases than the updater asks for: the
  /// engines zip is not attached to every release, so older ones count too.
  static const String releasesApi =
      'https://api.github.com/repos/$kWindowsReleaseRepo/releases?per_page=100';

  /// Name of the note written into the install folder after a good install.
  static const String installNoteName = 'engine-pack.json';

  /// The asset name the engines zip must have: `Zangetsu-engines.zip`, or
  /// with a suffix such as `Zangetsu-engines-v2.3.7.zip` (any case). The app
  /// updater skips these names, so they never replace the app.
  static final RegExp assetNamePattern = RegExp(
    r'^zangetsu-engines(-[a-z0-9._-]+)?\.zip$',
    caseSensitive: false,
  );

  /// Whether [name] is an engines zip (see [assetNamePattern]).
  static bool isEnginesAssetName(String name) =>
      assetNamePattern.hasMatch(name.trim());

  /// The engines zip among one release's [assets], or null.
  @visibleForTesting
  static WindowsUpdateAsset? pickEnginesAsset(List<dynamic> assets) {
    for (final a in assets) {
      if (a is! Map) continue;
      final name = (a['name'] as String?) ?? '';
      final url = (a['browser_download_url'] as String?) ?? '';
      if (url.isEmpty || !isEnginesAssetName(name)) continue;
      // GitHub reports "sha256:<hex>" for uploaded files.
      final digest = (a['digest'] as String?) ?? '';
      return WindowsUpdateAsset(
        name: name,
        url: url,
        size: (a['size'] as num?)?.toInt() ?? 0,
        sha256: digest.startsWith('sha256:')
            ? digest.substring(7).toLowerCase()
            : null,
      );
    }
    return null;
  }

  /// From GitHub's release list, the release whose engines zip to use.
  /// Drafts are ignored. A zip from this build's release or an older one is
  /// preferred (it was made for this app or kept working with it); the
  /// newest of those wins. Only when no such release has one is the newest
  /// newer release used.
  @visibleForTesting
  static EnginesPackage? pickEnginesRelease(
    List<dynamic> releases,
    String currentTag,
  ) {
    EnginesPackage? bestOlder, bestNewer;
    for (final r in releases) {
      if (r is! Map) continue;
      if (r['draft'] == true) continue;
      final tag = (r['tag_name'] as String?)?.trim() ?? '';
      if (tag.isEmpty) continue;
      final asset = pickEnginesAsset((r['assets'] as List?) ?? const []);
      if (asset == null) continue;
      final found = EnginesPackage(tag: tag, asset: asset);
      if (UpdateService.compareVersions(tag, currentTag) <= 0) {
        if (bestOlder == null ||
            UpdateService.compareVersions(tag, bestOlder.tag) > 0) {
          bestOlder = found;
        }
      } else if (bestNewer == null ||
          UpdateService.compareVersions(tag, bestNewer.tag) > 0) {
        bestNewer = found;
      }
    }
    return bestOlder ?? bestNewer;
  }

  /// Finds the engines zip on GitHub (once per app session; [force] asks
  /// again). Returns null when no release has one. Throws when GitHub can't
  /// be reached.
  Future<EnginesPackage?> lookUp({bool force = false}) {
    if (!force && state.value.package != null) {
      return Future.value(state.value.package);
    }
    return _lookingUp ??= _lookUp().whenComplete(() => _lookingUp = null);
  }

  Future<EnginesPackage?> _lookUp() async {
    final data = await _service.getFirst<List<dynamic>>([releasesApi]);
    final found = pickEnginesRelease(data ?? const [], currentTag);
    if (found != null && !state.value.busy) {
      state.value = EnginesState(
        phase: state.value.phase,
        package: found,
        error: state.value.error,
      );
    }
    return found;
  }

  /// Whether [lookUpQuietly] may ask GitHub. Off in widget tests, so showing
  /// a button never reaches the network there.
  bool autoLookUp = Platform.environment['FLUTTER_TEST'] != 'true';

  /// Quietly looks the zip up so a button can show its size. Never throws.
  Future<void> lookUpQuietly() async {
    if (!autoLookUp) return;
    try {
      await lookUp();
    } catch (_) {
      // No size shown; pressing the button tries again and says why.
    }
  }

  /// Downloads, checks and installs the engines. Progress, success and
  /// failure all show through [state]; this never throws. Returns true when
  /// the engines are installed.
  Future<bool> downloadAndInstall() async {
    if (state.value.busy) return false;
    final root = _installRoot();
    if (root == null) {
      _fail(null, "Couldn't find a folder to put the engines in.");
      return false;
    }
    _cancel = CancelToken();
    state.value = EnginesState(
      phase: EnginesPhase.checking,
      package: state.value.package,
    );
    EnginesPackage? package;
    try {
      package = await lookUp(force: true);
      if (package == null) {
        throw const _EnginesError(
          "The engines download isn't on GitHub yet. Please try again "
          'later.',
        );
      }
      final asset = package.asset;
      state.value = EnginesState(
        phase: EnginesPhase.downloading,
        package: package,
        total: asset.size,
      );
      final downloads = Directory(downloadDirFor(root));
      await _emptyDir(downloads);
      final zip = File(p.join(downloads.path, '${asset.name}.part'));
      await _dio.download(
        asset.url,
        zip.path,
        cancelToken: _cancel,
        onReceiveProgress: (received, total) {
          state.value = EnginesState(
            phase: EnginesPhase.downloading,
            package: package,
            received: received,
            total: total > 0 ? total : asset.size,
          );
        },
      );
      await checkDownload(zip, asset);
      state.value = EnginesState(
        phase: EnginesPhase.installing,
        package: package,
        received: asset.size,
        total: asset.size,
      );
      await installZip(zip.path, root, stopEngines: _stopEngines);
      await _writeInstallNote(root, package);
      // The zip is not needed any more.
      unawaited(_deleteQuietly(downloads));
      AppLogger.instance.log('[engines] installed from ${package.tag}');
      state.value = EnginesState(package: package);
      // Start what can start now; failures there are reported by the
      // engines themselves, the install itself worked.
      try {
        await _afterInstall();
      } catch (e, st) {
        AppLogger.instance.logError(e, st);
      }
      return true;
    } catch (e, st) {
      if (e is DioException && CancelToken.isCancel(e)) {
        // The user cancelled: back to quiet, nothing half-done left behind.
        state.value = EnginesState(package: package ?? state.value.package);
        unawaited(_deleteQuietly(Directory(downloadDirFor(root))));
        return false;
      }
      AppLogger.instance.logError(e, st);
      _fail(
        package,
        e is _EnginesError
            ? e.message
            : e is DioException
            ? "Couldn't download the engines. Check your internet and try "
                  'again.'
            : "Couldn't install the engines. Please try again.",
      );
      return false;
    } finally {
      _cancel = null;
    }
  }

  /// Stops a running download.
  void cancel() => _cancel?.cancel();

  /// Clears a shown failure.
  void dismiss() => state.value = EnginesState(package: state.value.package);

  void _fail(EnginesPackage? package, String message) {
    state.value = EnginesState(
      phase: EnginesPhase.failed,
      package: package ?? state.value.package,
      error: message,
    );
  }

  /// Checks a finished download: the size GitHub promised, then its
  /// SHA-256 when GitHub reported one. Throws a readable error otherwise.
  @visibleForTesting
  static Future<void> checkDownload(File zip, WindowsUpdateAsset asset) async {
    final length = await zip.length();
    if (asset.size > 0 && length != asset.size) {
      throw const _EnginesError(
        'The download was incomplete. Please try again.',
      );
    }
    if (asset.sha256 != null) {
      final hash = (await sha256.bind(zip.openRead()).first).toString();
      if (hash != asset.sha256) {
        throw const _EnginesError(
          "The downloaded file didn't match the official one, so it was "
          'thrown away. Please try again.',
        );
      }
    }
  }

  // -------------------------------------------------------------------------
  // Folders and unpacking
  // -------------------------------------------------------------------------

  /// Folder the zip is downloaded into, next to the install folder [root].
  @visibleForTesting
  static String downloadDirFor(String root) => '$root.download';

  /// Folder a new copy is unpacked into before it replaces [root].
  @visibleForTesting
  static String stagingDirFor(String root) => '$root.new';

  /// Folder an older copy is moved to while the new one takes its place.
  @visibleForTesting
  static String oldDirFor(String root) => '$root.old';

  /// Where one zip entry called [entryName] is written inside [outDir], or
  /// null when it must be skipped: empty names, absolute paths, drive
  /// letters and anything that would land outside [outDir] (`..`).
  @visibleForTesting
  static String? unpackTarget(String outDir, String entryName) {
    final name = entryName.replaceAll('\\', '/').trim();
    if (name.isEmpty || name.startsWith('/') || name.contains(':')) {
      return null;
    }
    final target = p.normalize(p.join(outDir, name));
    if (!p.isWithin(p.normalize(outDir), target)) return null;
    return target;
  }

  /// Unpacks [zipPath] into [outDir] on a background isolate (the zip is a
  /// few hundred megabytes; the window stays responsive). Folders are
  /// created as needed; links and unsafe names are skipped.
  @visibleForTesting
  static Future<void> unpackZip(String zipPath, String outDir) =>
      Isolate.run(() => _unpackZipSync(zipPath, outDir));

  static void _unpackZipSync(String zipPath, String outDir) {
    final input = InputFileStream(zipPath);
    try {
      final archive = ZipDecoder().decodeStream(input);
      Directory(outDir).createSync(recursive: true);
      for (final entry in archive) {
        if (entry.isSymbolicLink) continue;
        final target = unpackTarget(outDir, entry.name);
        if (target == null) continue;
        if (!entry.isFile) {
          Directory(target).createSync(recursive: true);
          continue;
        }
        Directory(p.dirname(target)).createSync(recursive: true);
        final output = OutputFileStream(target);
        try {
          entry.writeContent(output);
        } finally {
          output.closeSync();
        }
      }
    } finally {
      input.closeSync();
    }
  }

  /// Files the app needs that are missing under [root] (empty when the
  /// unpacked zip is complete), as paths relative to [root].
  @visibleForTesting
  static List<String> missingFiles(String root) => [
    for (final f in DesktopEngineFiles.extensionEngineFiles)
      if (!File(
        p.join(root, DesktopEngineFiles.extensionEngineFolder, f),
      ).existsSync())
        p.normalize(p.join(DesktopEngineFiles.extensionEngineFolder, f)),
    for (final f in DesktopEngineFiles.ffmpegFiles)
      if (!File(p.join(root, DesktopEngineFiles.ffmpegFolder, f)).existsSync())
        p.normalize(p.join(DesktopEngineFiles.ffmpegFolder, f)),
  ];

  /// Unpacks [zipPath] into a fresh folder, checks it is complete and swaps
  /// it in for [root]. An older copy is stopped ([stopEngines]) and moved
  /// aside first, and put back if the swap fails, so a failed install never
  /// leaves the app with no engines.
  @visibleForTesting
  static Future<void> installZip(
    String zipPath,
    String root, {
    Future<void> Function()? stopEngines,
  }) async {
    final staging = Directory(stagingDirFor(root));
    final old = Directory(oldDirFor(root));
    // Leftovers of an earlier attempt.
    await _deleteQuietly(staging);
    await _deleteQuietly(old);
    try {
      await unpackZip(zipPath, staging.path);
    } catch (e) {
      await _deleteQuietly(staging);
      if (e is FileSystemException) {
        throw const _EnginesError(
          "Couldn't unpack the engines. Check that there is enough free "
          'disk space and try again.',
        );
      }
      throw const _EnginesError(
        "The engines download is damaged. Please try again.",
      );
    }
    final missing = missingFiles(staging.path);
    if (missing.isNotEmpty) {
      await _deleteQuietly(staging);
      throw _EnginesError(
        'The engines download is missing files (${missing.join(', ')}).',
      );
    }
    final current = Directory(root);
    if (await current.exists()) {
      // Engines running from the old copy lock their files.
      if (stopEngines != null) {
        try {
          await stopEngines();
        } catch (_) {}
      }
      try {
        await current.rename(old.path);
      } on FileSystemException {
        await _deleteQuietly(staging);
        throw const _EnginesError(
          'The engines are in use. Stop playback and downloads, or restart '
          'Zangetsu, then try again.',
        );
      }
    }
    try {
      await Directory(p.dirname(root)).create(recursive: true);
      await staging.rename(root);
    } on FileSystemException {
      // Put the old copy back so nothing is lost.
      if (await old.exists() && !await current.exists()) {
        try {
          await old.rename(root);
        } catch (_) {}
      }
      await _deleteQuietly(staging);
      throw const _EnginesError(
        "Couldn't put the engines in place. Please try again.",
      );
    }
    unawaited(_deleteQuietly(old));
  }

  /// Writes the note that says which release the engines came from.
  Future<void> _writeInstallNote(String root, EnginesPackage package) async {
    try {
      await File(p.join(root, installNoteName)).writeAsString(
        jsonEncode({
          'tag': package.tag,
          'name': package.asset.name,
          'size': package.asset.size,
          'sha256': package.asset.sha256,
          'installedAt': DateTime.now().toIso8601String(),
        }),
      );
    } catch (_) {
      // Only used for the Settings text; the engines work without it.
    }
  }

  /// What the last install wrote, or null when the engines were never
  /// downloaded (or came with the app).
  EnginesInstallInfo? installInfo() {
    final root = _installRoot();
    if (root == null) return null;
    try {
      final file = File(p.join(root, installNoteName));
      if (!file.existsSync()) return null;
      final data = jsonDecode(file.readAsStringSync());
      if (data is! Map) return null;
      return EnginesInstallInfo(
        tag: '${data['tag'] ?? ''}',
        installedAt: DateTime.tryParse('${data['installedAt'] ?? ''}'),
      );
    } catch (_) {
      return null;
    }
  }

  /// Empties [dir] (creating it when missing).
  static Future<void> _emptyDir(Directory dir) async {
    await _deleteQuietly(dir);
    await dir.create(recursive: true);
  }

  /// Deletes [dir] with everything in it; a file still in use is left for
  /// the next attempt.
  static Future<void> _deleteQuietly(Directory dir) async {
    try {
      if (await dir.exists()) await dir.delete(recursive: true);
    } catch (_) {}
  }

  // -------------------------------------------------------------------------
  // The real app's hooks
  // -------------------------------------------------------------------------

  /// Stops the Java engines (when nothing runs on them) so a re-download can
  /// replace their files.
  static Future<void> _stopRunningEngines() async {
    await DesktopExtensionRuntime.instance.stopIfIdle(Duration.zero);
    await DesktopCloudStream.instance.stopIfIdle(Duration.zero);
  }

  /// After an install: re-read the disk, load the extensions that were
  /// skipped at start-up, retry what failed because the engine was missing
  /// and warm the engines the user has sources for. No restart needed.
  static Future<void> _startEnginesNow() async {
    DesktopExtensionRuntime.recheckAvailability();
    await runBootsWaitingForEngine();
    await ExtensionLoadFailures.retryAll();
    await DesktopEngineWarmup.enginesInstalled();
  }
}

/// A failure whose [message] is shown to the user as is.
class _EnginesError implements Exception {
  const _EnginesError(this.message);
  final String message;

  @override
  String toString() => message;
}
