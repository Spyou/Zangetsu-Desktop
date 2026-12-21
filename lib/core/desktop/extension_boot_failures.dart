import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:hive_flutter/hive_flutter.dart';

import '../hive/safe_box.dart';
import 'extension_load_failures.dart';
import 'extension_runtime.dart';

/// src-10 (Windows): startup reporting for the Aniyomi / Mihon boot steps in
/// the injector, so installed extensions that cannot load are listed in the
/// one-time load-failure notice instead of silently disappearing.

/// Name of the notice entry for installed extensions that could not load
/// because the bundled engine files are missing.
/// These three are ids as well as English text: the notice clears entries by
/// name, so they stay fixed and extensionFailureText translates them on show.
const missingEngineEntry = 'Installed extensions';

/// Name of the notice entry for a boot step that threw.
const bootFailureEntry = 'Startup';

/// Text shown when the engine files are missing (same wording as the hub).
const missingEngineMessage =
    'Extension engine not found. Re-extract the app folder.';

/// Lets tests run the Windows-only paths on any host.
@visibleForTesting
bool? debugBootFailuresOnWindows;

/// Real OS check: the engine and its files only exist on Windows.
bool get _onWindows => debugBootFailuresOnWindows ?? Platform.isWindows;

/// When the extension engine files are missing but the user has installed
/// [ecosystem] extensions, lists them in the load-failure notice. Retry
/// re-reads the disk (e.g. after re-extracting the app folder) and, if the
/// engine is back, runs [boot] again. No-op off Windows.
Future<void> reportMissingExtensionEngine({
  required String ecosystem,
  required String installedBoxName,
  required Future<void> Function() boot,
}) async {
  if (!_onWindows) return;
  // Remembered even when nothing is installed yet, so "Download engines"
  // can run the boot step once the engine is there, without a restart.
  _bootsWaitingForEngine[ecosystem] = boot;
  try {
    if (!Hive.isBoxOpen(installedBoxName)) {
      await openBoxSafely<dynamic>(installedBoxName);
    }
    // Nothing installed: nothing went missing, so no notice.
    if (Hive.box<dynamic>(installedBoxName).isEmpty) return;
  } catch (_) {
    return; // the notice is never worth a boot failure
  }
  ExtensionLoadFailures.registerRetry(ecosystem, () async {
    DesktopExtensionRuntime.recheckAvailability();
    if (!DesktopExtensionRuntime.isAvailable) return; // still missing
    // Running it here, so a later engine download need not run it again.
    _bootsWaitingForEngine.remove(ecosystem);
    ExtensionLoadFailures.clear(ecosystem, name: missingEngineEntry);
    await boot();
  });
  ExtensionLoadFailures.report(
    ExtensionLoadFailure(
      ecosystem: ecosystem,
      name: missingEngineEntry,
      message: missingEngineMessage,
    ),
  );
}

/// Boot steps (by ecosystem) that were skipped at start-up because the
/// engine files were missing.
final Map<String, Future<void> Function()> _bootsWaitingForEngine = {};

/// Ecosystems whose boot step still waits for the engine (tests).
@visibleForTesting
Set<String> get bootsWaitingForEngine => _bootsWaitingForEngine.keys.toSet();

/// Clears [bootsWaitingForEngine] between tests.
@visibleForTesting
void debugResetBootsWaitingForEngine() => _bootsWaitingForEngine.clear();

/// Called after "Download engines" put the engine in place: re-reads the
/// disk and, when the engine is there now, runs every boot step that was
/// skipped at start-up (they load and list the installed extensions), and
/// clears their "missing engine" notice entries. Each boot step reports its
/// own errors. Returns how many boot steps ran.
Future<int> runBootsWaitingForEngine() async {
  DesktopExtensionRuntime.recheckAvailability();
  if (!DesktopExtensionRuntime.isAvailable) return 0;
  final waiting = Map.of(_bootsWaitingForEngine);
  _bootsWaitingForEngine.clear();
  for (final entry in waiting.entries) {
    ExtensionLoadFailures.clear(entry.key, name: missingEngineEntry);
    try {
      await entry.value();
    } catch (_) {
      // A boot step reports its own failure; the others still run.
    }
  }
  return waiting.length;
}

/// A boot step that threw (e.g. listing sources failed) is listed in the
/// notice with a Retry that runs [boot] again. The entry is skipped when the
/// engine or an extension folder already reported a failure for it, so one
/// problem is not listed twice; their Retry then runs [boot] afterwards
/// (see [DesktopExtensionRuntime.registerBootStep]). No-op off Windows.
void reportExtensionBootFailure(
  String ecosystem,
  Object error,
  Future<void> Function() boot,
) {
  if (!_onWindows) return;
  // How a Retry reloads AND registers this ecosystem's sources. Registered
  // even when the entry itself is skipped below: the engine and folder
  // Retries only reload inside the engine, so they run this afterwards,
  // otherwise the sources would stay missing after a "successful" Retry.
  Future<void> rerun() async {
    ExtensionLoadFailures.clear(ecosystem, name: bootFailureEntry);
    await boot();
  }

  DesktopExtensionRuntime.registerBootStep(ecosystem, rerun);
  final alreadyListed = ExtensionLoadFailures.failures.value.any(
    (f) =>
        (f.ecosystem == ecosystem && f.name != bootFailureEntry) ||
        f.ecosystem == DesktopExtensionRuntime.engineEcosystem,
  );
  if (alreadyListed) return;
  ExtensionLoadFailures.registerRetry(ecosystem, rerun);
  ExtensionLoadFailures.report(
    ExtensionLoadFailure(
      ecosystem: ecosystem,
      name: bootFailureEntry,
      message: error is PlatformException
          ? (error.message ?? error.code)
          : '$error',
    ),
  );
}
