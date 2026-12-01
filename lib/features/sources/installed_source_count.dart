import 'package:flutter/foundation.dart';

import '../../core/desktop/extension_runtime.dart';
import '../../core/di/injector.dart';
import '../../core/lnreader/lnreader_manager.dart';
import '../../core/mangayomi/mangayomi_manager.dart';
import '../../core/mihon/mihon_manager.dart';
import '../../core/provider/cloudstream_provider.dart';
import '../../core/provider/provider_manager.dart';
import '../../core/provider/provider_registry.dart';
import '../../core/stremio/stremio_manager.dart';

/// Whether the Windows-only source rules apply (engine-missing rows still
/// count, Stremio addons count). Same gate the Providers hub uses.
bool get _windows => defaultTargetPlatform == TargetPlatform.windows;

/// How many sources are installed across every ecosystem: Zangetsu JS
/// providers, CloudStream plugins, Aniyomi and Mihon extensions, LNReader
/// plugins, Mangayomi sources and (on Windows) Stremio addons.
///
/// This is the one shared count behind the Providers hub header ("N installed
/// sources") and the Settings "Providers" row, so the two always agree. It
/// only reads the managers' current lists; nothing is fetched or changed.
int installedSourceCount() {
  // Each manager is read only when registered, so a screen (or a test) with
  // a partial service set never crashes on a missing one.
  final zangetsuCount = sl.isRegistered<ProviderRegistry>()
      ? sl<ProviderRegistry>().getAll().length
      : 0;
  // Aniyomi and Mihon rows stay visible (and counted) on Windows even when
  // the bundled engine files are missing.
  final engineMissing = _windows && DesktopExtensionRuntime.engineMissing;
  final showExtensions = DesktopExtensionRuntime.isAvailable || engineMissing;

  final csInstalled = sl.isRegistered<CloudStreamManager>()
      ? sl<CloudStreamManager>().repoGroups.fold<int>(
          0,
          (sum, group) => sum + group.sources.length,
        )
      : 0;
  final aniCount = showExtensions && sl.isRegistered<AniyomiManager>()
      ? sl<AniyomiManager>().all.length
      : 0;
  final mihonCount = showExtensions && sl.isRegistered<MihonManager>()
      ? sl<MihonManager>().all.length
      : 0;
  final lnrCount = sl.isRegistered<LnReaderManager>()
      ? sl<LnReaderManager>().installedSources.length
      : 0;
  final mangayomiCount = sl.isRegistered<MangayomiManager>()
      ? sl<MangayomiManager>().installed.length
      : 0;
  final stremioCount = _windows && sl.isRegistered<StremioManager>()
      ? sl<StremioManager>().installations.length
      : 0;

  return zangetsuCount +
      csInstalled +
      aniCount +
      mihonCount +
      lnrCount +
      mangayomiCount +
      stremioCount;
}

/// Fires whenever [installedSourceCount] may have changed: merges every
/// source manager that is a ChangeNotifier (CloudStream, Aniyomi, Mihon and,
/// Mangayomi, Stremio and LNReader), each only when registered.
///
/// The Zangetsu [ProviderRegistry] is not a Listenable; it can only change
/// from its own screen, so callers refresh on returning from it.
Listenable installedSourcesListenable() => Listenable.merge([
  if (sl.isRegistered<CloudStreamManager>()) sl<CloudStreamManager>(),
  if (sl.isRegistered<AniyomiManager>()) sl<AniyomiManager>(),
  if (sl.isRegistered<MihonManager>()) sl<MihonManager>(),
  if (sl.isRegistered<MangayomiManager>()) sl<MangayomiManager>(),
  if (sl.isRegistered<StremioManager>()) sl<StremioManager>(),
  if (sl.isRegistered<LnReaderManager>()) sl<LnReaderManager>(),
]);
