import 'package:flutter/foundation.dart';
import 'package:hive/hive.dart';

import '../stremio/stremio_backup.dart';

import 'backup_payload.dart';
import 'device_settings.dart';
import 'sources_backup.dart';
import 'library_backup.dart';
import 'notifications_backup.dart';
import 'settings_backup.dart';

class RestoreReport {
  const RestoreReport({
    required this.restored,
    required this.failures,
    this.deferredSources,
  });
  final Set<BackupBundle> restored;
  final List<String> failures;

  /// Windows staged restore only: the sources bundle whose extension
  /// installs still have to run (see [BackupService.planSourceInstalls]).
  /// Null when nothing was deferred.
  final Map<String, dynamic>? deferredSources;
  bool get hasFailures => failures.isNotEmpty;
}

class BackupService {
  BackupService(
    this._sources,
    this._library,
    this._settings, {
    DateTime Function()? now,
    Future<void> Function()? authorize,
    StremioBackup Function()? stremio,
    NotificationsBackup? notifications,
  }) : _now = now ?? DateTime.now,
       _authorize = authorize,
       _stremio = stremio,
       _notifications = notifications;
  final StremioBackup Function()? _stremio;
  final SourcesBackup _sources;
  final LibraryBackup _library;
  final SettingsBackup _settings;
  final NotificationsBackup? _notifications;
  final DateTime Function() _now;
  final Future<void> Function()? _authorize;
  bool _authorized = false;

  Future<void> authorize() async {
    _authorized = false;
    await _authorize?.call();
    _authorized = true;
  }

  Map<String, dynamic> build(Set<BackupBundle> bundles) {
    if (_authorize != null && !_authorized) {
      throw StateError(
        'Profile authorization is required before exporting a backup',
      );
    }
    _authorized = false;
    final out = <BackupBundle, Map<String, dynamic>>{};
    if (bundles.contains(BackupBundle.sources)) {
      out[BackupBundle.sources] = _sources.build();
    }
    if (bundles.contains(BackupBundle.library)) {
      out[BackupBundle.library] = _library.build();
    }
    Map<String, dynamic>? appearance;
    if (bundles.contains(BackupBundle.settings)) {
      // The PC's look (theme, font, tabs, home rows) goes beside the
      // bundle, so a phone restoring this backup keeps its own look.
      final split = splitAppearanceSettings(_settings.build());
      out[BackupBundle.settings] = split.shared;
      if (split.appearance.isNotEmpty) appearance = split.appearance;
    }
    if (bundles.contains(BackupBundle.notifications) &&
        _notifications != null) {
      out[BackupBundle.notifications] = _notifications.build();
    }
    return {
      ...wrapPayload(
        out,
        createdAtIso: _now().toUtc().toIso8601String(),
        // Records the device type so a restore can tell a PC backup from a
        // phone one. This app only runs on Windows, so it is always set.
        device: kBackupDeviceWindows,
      ),
      kWindowsAppearanceKey: ?appearance,
    };
  }

  Future<Map<String, dynamic>> buildProtected(
    Set<BackupBundle> bundles, {
    String? password,
    bool forFile = false,
  }) async {
    final payload = build(bundles);
    if (bundles.contains(BackupBundle.sources)) {
      await _addCarriedSourceParts(payload['bundles']['sources'] as Map);
    }
    if (bundles.contains(BackupBundle.sources) && _stremio != null) {
      final envelope = await _stremio().encode(
        password: password,
        forFile: forFile,
      );
      (payload['bundles']['sources'] as Map)['stremio'] = envelope;
    }
    return payload;
  }

  Future<RestoreReport> restore(
    Map<String, dynamic> payload,
    Set<BackupBundle> bundles, {
    String? password,
  }) async {
    await authorize();
    _authorized = false;
    final data = unwrapPayload(
      payload,
    ); // throws BackupFormatException on bad app/version
    Map<String, dynamic>? addonConfiguration;
    Future<void> Function(Map<String, dynamic>)? restoreAddons;
    final envelope = data[BackupBundle.sources]?['stremio'];
    if (bundles.contains(BackupBundle.sources) && envelope != null) {
      if (_stremio == null || envelope is! Map) {
        throw const BackupFormatException(
          'This build cannot restore the addon backup.',
        );
      }
      restoreAddons = _stremio().guardedRestore();
      addonConfiguration = await _stremio().decode(
        Map<String, dynamic>.from(envelope),
        password: password,
      );
      await _stremio().validate(addonConfiguration);
    }
    final failures = <String>[];
    final restored = <BackupBundle>{};
    for (final b in bundles) {
      final d = data[b];
      if (d == null) continue;
      switch (b) {
        case BackupBundle.sources:
          await _keepCarriedSourceParts(d);
          failures.addAll(await _sources.merge(d));
          if (addonConfiguration != null) {
            try {
              await restoreAddons!(addonConfiguration);
            } catch (_) {
              failures.add(
                'Stremio addons could not be restored. Current addons were kept.',
              );
            }
          }
          restored.add(b);
        case BackupBundle.library:
          await _library.merge(d);
          restored.add(b);
        case BackupBundle.settings:
          await _settings.merge(d);
          restored.add(b);
        case BackupBundle.notifications:
          final n = _notifications;
          if (n == null) continue;
          failures.addAll(await n.merge(d));
          restored.add(b);
      }
    }
    // A restore rewrites sources, library and settings at once. Unlogged, the
    // result looks like the app spontaneously changing state — which is how it
    // read in a shared log until the bundles were named here.
    debugPrint(
      '[backup] restore · ${restored.map((b) => b.name).join(", ")} '
      '· ${failures.length} failed',
    );
    return RestoreReport(restored: restored, failures: failures);
  }

  /// Windows restore in two steps. Library, settings, JS sources, repos and
  /// Stremio addons are restored here; the slow CloudStream / extension
  /// installs are NOT run but handed back in [RestoreReport.deferredSources]
  /// for [planSourceInstalls], so the caller can run them with progress, time
  /// limits and Cancel.
  ///
  /// Settings never take phone-only values (Android player options and the
  /// like), and appearance settings (theme, font, poster style, home rows,
  /// tabs) only when [includeAppearance]. The source choices always restore.
  Future<RestoreReport> restoreStaged(
    Map<String, dynamic> payload,
    Set<BackupBundle> bundles, {
    String? password,
    required bool includeAppearance,
  }) async {
    await authorize();
    _authorized = false;
    final data = unwrapPayload(payload);
    Map<String, dynamic>? addonConfiguration;
    Future<void> Function(Map<String, dynamic>)? restoreAddons;
    final envelope = data[BackupBundle.sources]?['stremio'];
    if (bundles.contains(BackupBundle.sources) && envelope != null) {
      if (_stremio == null || envelope is! Map) {
        throw const BackupFormatException(
          'This build cannot restore the addon backup.',
        );
      }
      restoreAddons = _stremio().guardedRestore();
      addonConfiguration = await _stremio().decode(
        Map<String, dynamic>.from(envelope),
        password: password,
      );
      await _stremio().validate(addonConfiguration);
    }
    final failures = <String>[];
    final restored = <BackupBundle>{};
    Map<String, dynamic>? deferred;
    // Fixed order, not the order of [bundles]: library and settings first,
    // so a slow repo or CloudStream runtime in the sources step can never
    // hold them up.
    for (final b in kStagedRestoreOrder) {
      if (!bundles.contains(b)) continue;
      final d = data[b];
      if (d == null) continue;
      switch (b) {
        case BackupBundle.sources:
          await _keepCarriedSourceParts(d);
          failures.addAll(await _sources.mergeWithoutInstalls(d));
          if (addonConfiguration != null) {
            try {
              await restoreAddons!(addonConfiguration);
            } catch (_) {
              failures.add(
                'Stremio addons could not be restored. Current addons were kept.',
              );
            }
          }
          deferred = d;
          restored.add(b);
        case BackupBundle.library:
          await _library.merge(d);
          restored.add(b);
        case BackupBundle.settings:
          await _settings.merge(
            settingsForWindowsRestore(d, includeAppearance: includeAppearance),
          );
          restored.add(b);
        case BackupBundle.notifications:
          // Same as [restore]: skipped when this build has no notifications
          // codec.
          final n = _notifications;
          if (n == null) continue;
          failures.addAll(await n.merge(d));
          restored.add(b);
      }
    }
    debugPrint(
      '[backup] staged restore · ${restored.map((b) => b.name).join(", ")} '
      '· appearance ${includeAppearance ? "on" : "off"} '
      '· ${failures.length} failed',
    );
    return RestoreReport(
      restored: restored,
      failures: failures,
      deferredSources: deferred,
    );
  }

  /// Sources-bundle parts that only the phone app uses (its JS scraper
  /// plugins and their saved passwords). Windows can't use them, but keeps
  /// them from the last restore and writes them into its own backups, so a
  /// phone that restores a PC backup gets them back.
  static const Set<String> kCarriedSourceParts = {'nuvioState', 'nuvioSecrets'};

  /// Hive box holding the parts in [kCarriedSourceParts].
  static const String carriedBox = 'backup_carried_parts';

  /// The [carriedBox], opened on first use; null while Hive is not set up
  /// (no app box open yet, as in unit tests).
  Future<Box<dynamic>?> _carried() async {
    if (Hive.isBoxOpen(carriedBox)) return Hive.box(carriedBox);
    if (!Hive.isBoxOpen('app_prefs')) return null;
    return Hive.openBox(carriedBox);
  }

  /// Saves the [kCarriedSourceParts] found in a restored sources bundle.
  Future<void> _keepCarriedSourceParts(Map<String, dynamic> sources) async {
    final parts = {
      for (final k in kCarriedSourceParts)
        if (sources[k] != null) k: sources[k],
    };
    if (parts.isEmpty) return;
    try {
      final box = await _carried();
      if (box == null) return;
      await box.putAll(parts);
    } catch (e) {
      debugPrint('[backup] could not keep phone-only source parts: $e');
    }
  }

  /// Adds the kept [kCarriedSourceParts] to a sources bundle being backed up.
  Future<void> _addCarriedSourceParts(Map sources) async {
    try {
      final box = await _carried();
      if (box == null) return;
      for (final k in kCarriedSourceParts) {
        final v = box.get(k);
        if (v != null && !sources.containsKey(k)) sources[k] = v;
      }
    } catch (_) {
      // Optional extra: never fail a backup over it.
    }
  }

  /// Windows: the extension installs left by [restoreStaged], looked up in
  /// their repos and ready for `runSourceInstalls`. [cancel] stops the
  /// lookups between repos.
  Future<SourceInstallPlan> planSourceInstalls(
    Map<String, dynamic> sources, {
    SourceInstallCancel? cancel,
  }) => _sources.planInstalls(sources, cancel: cancel);
}

/// The order [BackupService.restoreStaged] restores bundles in: library and
/// settings before sources, whose repo steps reach the network.
const List<BackupBundle> kStagedRestoreOrder = [
  BackupBundle.library,
  BackupBundle.settings,
  // Subscriptions and the alert feed: local only, so it never waits on the
  // network either.
  BackupBundle.notifications,
  BackupBundle.sources,
];
