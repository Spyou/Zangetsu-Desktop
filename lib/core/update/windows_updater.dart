import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:dio/dio.dart';
import 'package:flutter/foundation.dart';
import 'package:path_provider/path_provider.dart';

import '../desktop/desktop_window.dart';
import '../logging/app_logger.dart';
import 'update_service.dart';
import 'windows_release.dart';

/// Where the updater is in its flow. The sidebar update icon shows for
/// [downloading], [ready] and [failed].
enum WindowsUpdatePhase {
  idle,
  checking,
  available,
  downloading,
  ready,
  failed,
}

/// One downloadable file of a GitHub release.
@immutable
class WindowsUpdateAsset {
  const WindowsUpdateAsset({
    required this.name,
    required this.url,
    required this.size,
    this.sha256,
  });

  /// File name on GitHub (for example `Zangetsu-PC-beta4-setup.exe`).
  final String name;

  /// Direct download address.
  final String url;

  /// Size in bytes from the GitHub API (0 when unknown).
  final int size;

  /// SHA-256 (lower-case hex) GitHub reports for the file, when it does.
  final String? sha256;

  /// True for the installer, false for the portable zip.
  bool get isSetup => name.toLowerCase().endsWith('.exe');
}

/// A newer Windows release found on GitHub, with the file this copy needs.
@immutable
class WindowsRelease {
  const WindowsRelease({
    required this.tag,
    required this.notes,
    required this.asset,
    this.isPrerelease = false,
  });

  /// Release tag, for example `v2.3.7-beta4`.
  final String tag;

  /// Release notes (the GitHub release text, markdown).
  final String notes;

  /// The installer (installed copies) or the zip (portable copies).
  final WindowsUpdateAsset asset;

  /// True for a GitHub pre-release.
  final bool isPrerelease;

  /// Friendly name for the UI, for example `Beta 4 (2.3.7)`.
  String get name => friendlyReleaseName(tag);
}

/// Everything the update UI needs to draw itself.
@immutable
class WindowsUpdateState {
  const WindowsUpdateState({
    this.phase = WindowsUpdatePhase.idle,
    this.release,
    this.received = 0,
    this.total = 0,
    this.error,
  });

  final WindowsUpdatePhase phase;

  /// The release being offered / downloaded / ready (null when idle).
  final WindowsRelease? release;

  /// Bytes downloaded so far and the expected total (0 when unknown).
  final int received, total;

  /// Plain-language reason when [phase] is [WindowsUpdatePhase.failed].
  final String? error;

  /// Download progress 0..1, or null while the total is unknown.
  double? get progress => total > 0 ? (received / total).clamp(0.0, 1.0) : null;

  /// Whether the sidebar shows the update icon.
  bool get showsInSidebar =>
      phase == WindowsUpdatePhase.downloading ||
      phase == WindowsUpdatePhase.ready ||
      phase == WindowsUpdatePhase.failed;

  WindowsUpdateState copyWith({
    WindowsUpdatePhase? phase,
    WindowsRelease? release,
    int? received,
    int? total,
    String? error,
  }) => WindowsUpdateState(
    phase: phase ?? this.phase,
    release: release ?? this.release,
    received: received ?? this.received,
    total: total ?? this.total,
    error: error,
  );
}

/// The Windows in-app updater.
///
/// Flow: [check] asks GitHub for a newer release → the app asks the user →
/// [download] fetches the installer (installed copy) or zip (portable copy)
/// in the background and checks its size and SHA-256 → [applyAndRestart]
/// closes Zangetsu, puts the new files in place and starts it again. A
/// downloaded update that was never applied is applied on the next start
/// ([applyPendingOnStart]), so closing the app also finishes the update.
class WindowsUpdater {
  WindowsUpdater({
    Dio? dio,
    UpdateService? service,
    this.currentTag = kWindowsAppTag,
    String? appDir,
    Future<Directory> Function()? workDir,
  }) : _dio = dio ?? Dio(),
       _service = service ?? UpdateService(),
       _appDir = appDir,
       _workDirOverride = workDir;

  /// The one updater the app uses.
  static WindowsUpdater instance = WindowsUpdater();

  final Dio _dio;
  final UpdateService _service;
  final String? _appDir;
  final Future<Directory> Function()? _workDirOverride;

  /// This build's release tag.
  final String currentTag;

  /// Live state for the dialog and the sidebar icon.
  final ValueNotifier<WindowsUpdateState> state = ValueNotifier(
    const WindowsUpdateState(),
  );

  /// Cancels a running download.
  CancelToken? _cancel;

  /// Name of the small file that remembers a finished download.
  static const String _pendingFile = 'pending.json';

  /// Folder of the running Zangetsu.exe.
  String get appDir => _appDir ?? File(Platform.resolvedExecutable).parent.path;

  /// True when this copy came from the installer (it has an uninstaller next
  /// to it); false for the portable zip.
  bool get isInstalled =>
      File('$appDir${Platform.pathSeparator}unins000.exe').existsSync();

  /// Folder that holds downloads and the pending-update note.
  Future<Directory> _workDir() async {
    final dir = _workDirOverride != null
        ? await _workDirOverride()
        : Directory(
            '${(await getApplicationSupportDirectory()).path}${Platform.pathSeparator}updates',
          );
    if (!await dir.exists()) await dir.create(recursive: true);
    return dir;
  }

  /// Asks GitHub for a release newer than this build. Returns null when there
  /// is none (or it was skipped and [respectSkip] is true). Throws when GitHub
  /// can't be reached, so a manual check can say so.
  Future<WindowsRelease?> check({bool respectSkip = false}) async {
    // A finished download (or one in progress) wins over a new check.
    if (state.value.phase == WindowsUpdatePhase.downloading ||
        state.value.phase == WindowsUpdatePhase.ready) {
      return state.value.release;
    }
    state.value = state.value.copyWith(phase: WindowsUpdatePhase.checking);
    try {
      final data = await _service.getFirst<List<dynamic>>([
        kWindowsReleasesApi,
      ]);
      final skipped = respectSkip ? await _service.skippedVersion() : null;
      final found = pickRelease(
        data ?? const [],
        currentTag,
        installed: isInstalled,
        skippedTag: skipped,
      );
      state.value = found == null
          ? const WindowsUpdateState()
          : WindowsUpdateState(
              phase: WindowsUpdatePhase.available,
              release: found,
            );
      return found;
    } catch (e) {
      state.value = const WindowsUpdateState();
      rethrow;
    }
  }

  /// From GitHub's release list, the newest release above [currentTag] that
  /// has a file this copy can use: the `-setup.exe` when [installed], else
  /// the portable `.zip`. Drafts and [skippedTag] are ignored.
  @visibleForTesting
  static WindowsRelease? pickRelease(
    List<dynamic> releases,
    String currentTag, {
    required bool installed,
    String? skippedTag,
  }) {
    WindowsRelease? best;
    for (final r in releases) {
      if (r is! Map) continue;
      if (r['draft'] == true) continue;
      final tag = (r['tag_name'] as String?)?.trim() ?? '';
      if (tag.isEmpty) continue;
      if (UpdateService.compareVersions(tag, currentTag) <= 0) continue;
      if (skippedTag != null &&
          UpdateService.compareVersions(tag, skippedTag) == 0) {
        continue;
      }
      final asset = pickAsset(
        (r['assets'] as List?) ?? const [],
        installed: installed,
      );
      if (asset == null) continue;
      if (best != null && UpdateService.compareVersions(tag, best.tag) <= 0) {
        continue;
      }
      best = WindowsRelease(
        tag: tag,
        notes: (r['body'] as String?) ?? '',
        asset: asset,
        isPrerelease: r['prerelease'] == true,
      );
    }
    return best;
  }

  /// The file this copy needs: the installer (`...-setup.exe`) for an
  /// installed copy, the app zip for a portable one. A separate engines-only
  /// zip (name containing "engine") is never picked.
  @visibleForTesting
  static WindowsUpdateAsset? pickAsset(
    List<dynamic> assets, {
    required bool installed,
  }) {
    for (final a in assets) {
      if (a is! Map) continue;
      final name = (a['name'] as String?) ?? '';
      final url = (a['browser_download_url'] as String?) ?? '';
      final lower = name.toLowerCase();
      if (url.isEmpty) continue;
      final fits = installed
          ? lower.endsWith('-setup.exe')
          : lower.endsWith('.zip') && !lower.contains('engine');
      if (!fits) continue;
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

  /// Never offer [tag] again at start-up (the user pressed Skip).
  Future<void> skip(String tag) async {
    await _service.skipVersion(tag);
    state.value = const WindowsUpdateState();
  }

  /// Downloads the offered release in the background. Progress, success and
  /// failure all show through [state]; this never throws.
  Future<void> download() async {
    final release = state.value.release;
    if (release == null ||
        state.value.phase == WindowsUpdatePhase.downloading) {
      return;
    }
    final asset = release.asset;
    _cancel = CancelToken();
    state.value = WindowsUpdateState(
      phase: WindowsUpdatePhase.downloading,
      release: release,
      total: asset.size,
    );
    try {
      final dir = await _workDir();
      // Old downloads (an older or a cancelled update) are not needed now.
      await _clearDir(dir);
      final part = File(
        '${dir.path}${Platform.pathSeparator}${asset.name}.part',
      );
      await _dio.download(
        asset.url,
        part.path,
        cancelToken: _cancel,
        onReceiveProgress: (received, total) {
          state.value = state.value.copyWith(
            received: received,
            total: total > 0 ? total : asset.size,
          );
        },
      );
      // Integrity: the size GitHub promised, then its SHA-256 when known.
      final length = await part.length();
      if (asset.size > 0 && length != asset.size) {
        throw const _UpdateError(
          'The download was incomplete. Please try again.',
        );
      }
      if (asset.sha256 != null) {
        final hash = (await sha256.bind(part.openRead()).first).toString();
        if (hash != asset.sha256) {
          throw const _UpdateError(
            "The downloaded file didn't match the official one, so it was "
            'thrown away. Please try again.',
          );
        }
      }
      final file = await part.rename(
        '${dir.path}${Platform.pathSeparator}${asset.name}',
      );
      await _writePending(dir, release, file.path);
      state.value = WindowsUpdateState(
        phase: WindowsUpdatePhase.ready,
        release: release,
        received: length,
        total: length,
      );
    } catch (e, st) {
      if (e is DioException && CancelToken.isCancel(e)) {
        // The user cancelled: back to quiet, nothing half-done left behind.
        state.value = const WindowsUpdateState();
        unawaited(_workDir().then(_clearDir).catchError((Object _) {}));
        return;
      }
      AppLogger.instance.logError(e, st);
      state.value = WindowsUpdateState(
        phase: WindowsUpdatePhase.failed,
        release: release,
        error: e is _UpdateError
            ? e.message
            : "Couldn't download the update. Check your internet and try "
                  'again.',
      );
    } finally {
      _cancel = null;
    }
  }

  /// Stops a running download.
  void cancelDownload() => _cancel?.cancel();

  /// Hides a failed download's icon until the next start.
  void dismiss() => state.value = const WindowsUpdateState();

  /// Remembers a finished download so the next start can apply it.
  Future<void> _writePending(
    Directory dir,
    WindowsRelease release,
    String path,
  ) async {
    await File(
      '${dir.path}${Platform.pathSeparator}$_pendingFile',
    ).writeAsString(
      jsonEncode({
        'tag': release.tag,
        'notes': release.notes,
        'file': path,
        'name': release.asset.name,
        'size': release.asset.size,
        'sha256': release.asset.sha256,
        'prerelease': release.isPrerelease,
        // Set once the app tried to apply it, so a failing update can't
        // restart the app over and over.
        'attempted': false,
      }),
    );
  }

  /// Reads the pending-update note, or null when there is none.
  Future<Map<String, dynamic>?> _readPending(Directory dir) async {
    final f = File('${dir.path}${Platform.pathSeparator}$_pendingFile');
    if (!await f.exists()) return null;
    try {
      return jsonDecode(await f.readAsString()) as Map<String, dynamic>;
    } catch (_) {
      return null;
    }
  }

  /// Deletes everything in the update folder (old downloads, the note).
  Future<void> _clearDir(Directory dir) async {
    await for (final e in dir.list()) {
      try {
        await e.delete(recursive: true);
      } catch (_) {
        // A file still in use (the installer finishing up) goes next time.
      }
    }
  }

  /// At start-up, before the window shows: a downloaded update newer than
  /// this build that was never tried is applied now (Zangetsu closes and
  /// comes back on the new version). An update that is already installed is
  /// cleaned up; one that was tried and failed is offered again through the
  /// sidebar icon instead of looping. Returns true when the app is closing.
  Future<bool> applyPendingOnStart() async {
    try {
      final dir = await _workDir();
      final pending = await _readPending(dir);
      if (pending == null) return false;
      final tag = (pending['tag'] as String?) ?? '';
      final path = (pending['file'] as String?) ?? '';
      // Already on that version (or newer): the update worked; tidy up.
      if (tag.isEmpty ||
          UpdateService.compareVersions(tag, currentTag) <= 0 ||
          !File(path).existsSync()) {
        await _clearDir(dir);
        return false;
      }
      final release = WindowsRelease(
        tag: tag,
        notes: (pending['notes'] as String?) ?? '',
        isPrerelease: pending['prerelease'] == true,
        asset: WindowsUpdateAsset(
          name:
              (pending['name'] as String?) ?? File(path).uri.pathSegments.last,
          url: '',
          size: (pending['size'] as num?)?.toInt() ?? 0,
          sha256: pending['sha256'] as String?,
        ),
      );
      final size = await File(path).length();
      state.value = WindowsUpdateState(
        phase: WindowsUpdatePhase.ready,
        release: release,
        received: size,
        total: size,
      );
      if (pending['attempted'] == true) return false;
      pending['attempted'] = true;
      await File(
        '${dir.path}${Platform.pathSeparator}$_pendingFile',
      ).writeAsString(jsonEncode(pending));
      await _launchApplier(path, dir);
      return true;
    } catch (e, st) {
      AppLogger.instance.logError(e, st);
      return false;
    }
  }

  /// "Restart now": closes Zangetsu, installs the downloaded update and
  /// starts the new version.
  Future<void> applyAndRestart() async {
    final dir = await _workDir();
    final pending = await _readPending(dir);
    final path = pending?['file'] as String?;
    if (pending == null || path == null || !File(path).existsSync()) {
      state.value = state.value.copyWith(
        phase: WindowsUpdatePhase.failed,
        error: 'The downloaded update is missing. Please download it again.',
      );
      return;
    }
    try {
      await _launchApplier(path, dir);
    } catch (e, st) {
      // The helper could not start: stay open and say why.
      AppLogger.instance.logError(e, st);
      state.value = state.value.copyWith(
        phase: WindowsUpdatePhase.failed,
        error: e is _UpdateError
            ? e.message
            : "Couldn't start the update. Please try again.",
      );
      return;
    }
    // Remembered only once the helper is running, so a failed start can be
    // tried again.
    pending['attempted'] = true;
    await File(
      '${dir.path}${Platform.pathSeparator}$_pendingFile',
    ).writeAsString(jsonEncode(pending));
    // Quit without the close-to-tray / confirm guard; the helper waits for
    // this process to end before touching any file.
    await DesktopWindow.forceClose();
    // Safety net if the window refused to close.
    Timer(const Duration(seconds: 4), () => exit(0));
  }

  /// Name of the no-window update helper that ships next to Zangetsu.exe
  /// (built from windows/updater).
  static const String helperExe = 'ZangetsuUpdater.exe';

  /// Starts ZangetsuUpdater.exe, which waits for Zangetsu to close, then runs
  /// the installer silently (installed copy) or copies the new files over
  /// this folder (portable copy), then starts Zangetsu again. Nothing shows
  /// on screen apart from Windows' own administrator prompt for an
  /// installed copy.
  Future<void> _launchApplier(String updateFile, Directory dir) async {
    final sep = Platform.pathSeparator;
    final helper = File('$appDir$sep$helperExe');
    if (!await helper.exists()) {
      throw const _UpdateError(
        'This copy of Zangetsu is missing its update helper. Please '
        'download the new version from GitHub.',
      );
    }
    // Run a copy from the update folder, so a portable update can replace
    // the helper in the app folder too.
    final runner = await helper.copy('${dir.path}$sep$helperExe');
    await Process.start(
      runner.path,
      helperArgs(
        pid: pid,
        updateFile: updateFile,
        appDir: appDir,
        workDir: dir.path,
      ),
      // Detached: keeps running after Zangetsu closes. It is a windowed
      // program, so no console window opens.
      mode: ProcessStartMode.detached,
    );
  }

  /// The helper's command-line arguments.
  @visibleForTesting
  static List<String> helperArgs({
    required int pid,
    required String updateFile,
    required String appDir,
    required String workDir,
  }) => [
    '--pid',
    '$pid',
    '--file',
    updateFile,
    '--app',
    appDir,
    '--work',
    workDir,
  ];
}

/// An update failure whose [message] is shown to the user as is.
class _UpdateError implements Exception {
  const _UpdateError(this.message);
  final String message;
}
