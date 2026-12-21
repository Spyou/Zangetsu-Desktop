/// Which device made a backup, and which settings only fit the device that
/// saved them.
///
/// Windows writes [kBackupDeviceWindows] into each backup's `device` field.
/// Phone and TV builds write no such field (they build backups exactly as
/// upstream does), so a backup without it came from a phone, a TV or an older
/// app version.
library;

/// The `device` value a Windows backup carries.
const String kBackupDeviceWindows = 'windows';

/// The device type saved in a backup's `device` field, or null when the
/// backup has none (phone, TV or older version).
String? backupDevice(Map<String, dynamic> raw) {
  final v = raw['device'];
  return v is String && v.isNotEmpty ? v : null;
}

/// True when the backup in [raw] was made on a Windows PC, so its
/// appearance settings fit this device.
bool backupMadeOnWindows(Map<String, dynamic> raw) =>
    backupDevice(raw) == kBackupDeviceWindows;

/// Settings boxes that are wholly about how the app looks on the device that
/// saved them: accent and theme, UI font, navigation tabs, home rows and the
/// search layout.
///
/// The source choices (Zangetsu Mode's source per kind, the active source and
/// the Home source) are NOT appearance: they decide what plays, so a restore
/// always takes them, also from a phone backup with Appearance unticked.
const Set<String> kAppearanceBoxes = {
  'theme_prefs',
  'app_font_prefs',
  'nav_prefs',
  'home_rows_prefs',
  'search_view_prefs',
};

/// Appearance keys inside boxes that also hold ordinary settings: the home
/// banner and splash in `app_prefs`; poster style, hero style and trailer
/// autoplay in `playback_prefs`; list animations in `ui_prefs`. Key names
/// ending in `*` match by prefix.
const Map<String, Set<String>> kAppearanceKeys = {
  'app_prefs': {'homeBannerStyle', 'splashStyleId'},
  'playback_prefs': {
    'poster*',
    'heroStyle',
    'qualityBadges',
    'autoplayTrailer',
    'trailerHd',
  },
  'ui_prefs': {'listAnimations', 'listAnimStyle'},
};

/// Phone and TV settings that mean nothing on Windows and are never applied
/// there: the Android external / native player, TV decoder, screen
/// orientation, picture-in-picture, mini player, gestures, the phone video
/// output and caches, and the Android launcher icon.
///
/// The seek step (`tvSeekSeconds`) and `keepScreenOn` are NOT listed: the
/// Windows player uses both (arrow keys / J / L / mouse Forward, and the
/// wakelock), and the Windows playback settings show them.
const Map<String, Set<String>> kPhoneOnlyKeys = {
  'playback_prefs': {
    'externalPlayerPackage',
    'externalPlayerLabel',
    'experimentalExoPlayer',
    'nativeTvPlayer',
    'tvDecoderMode',
    'tvSoftwareDecoding',
    'playerOrientation',
    'portraitVideoEdgeToEdge',
    'inAppMiniPlayer',
    'autoPip',
    'gestureControls',
    'swipeSeek',
    'videoOutput',
    'phone*',
  },
  'app_prefs': {'appIconId'},
};

/// True when [key] is listed in [patterns] (exactly, or by a `prefix*`).
bool _matches(Set<String>? patterns, String key) {
  if (patterns == null) return false;
  for (final p in patterns) {
    if (p.endsWith('*')
        ? key.startsWith(p.substring(0, p.length - 1))
        : key == p) {
      return true;
    }
  }
  return false;
}

/// True when setting [key] of box [box] is an appearance setting.
bool isAppearanceSetting(String box, String key) =>
    kAppearanceBoxes.contains(box) || _matches(kAppearanceKeys[box], key);

/// True when setting [key] of box [box] only applies to phones and TVs.
bool isPhoneOnlySetting(String box, String key) =>
    _matches(kPhoneOnlyKeys[box], key);

/// The settings bundle [data] (`{box: {key: value}}`) as a Windows restore
/// applies it: phone-only settings are always removed, and appearance
/// settings are removed unless [includeAppearance]. Boxes left empty are
/// dropped. [data] itself is not changed.
Map<String, dynamic> settingsForWindowsRestore(
  Map<String, dynamic> data, {
  required bool includeAppearance,
}) {
  final out = <String, dynamic>{};
  for (final entry in data.entries) {
    final box = entry.key;
    final values = entry.value;
    if (values is! Map) {
      out[box] = values;
      continue;
    }
    if (!includeAppearance && kAppearanceBoxes.contains(box)) continue;
    final kept = <String, dynamic>{};
    for (final e in values.entries) {
      final key = e.key.toString();
      if (isPhoneOnlySetting(box, key)) continue;
      if (!includeAppearance && isAppearanceSetting(box, key)) continue;
      kept[key] = e.value;
    }
    if (kept.isNotEmpty) out[box] = kept;
  }
  return out;
}

/// Top-level payload key where a Windows backup keeps its appearance
/// settings, outside the `settings` bundle.
///
/// The phone app applies every key of the `settings` bundle and ignores
/// payload keys it doesn't know. Keeping the PC's theme, font, tabs and home
/// rows here means a Windows backup restored on a phone leaves the phone's
/// look alone, while a Windows restore reads them back ([unwrapPayload]).
const String kWindowsAppearanceKey = 'windowsAppearance';

/// Splits a settings bundle [data] (`{box: {key: value}}`) into the settings
/// every device may take ([shared]) and the appearance settings that only fit
/// the PC ([appearance]). [data] itself is not changed.
({Map<String, dynamic> shared, Map<String, dynamic> appearance})
splitAppearanceSettings(Map<String, dynamic> data) {
  final shared = <String, dynamic>{};
  final appearance = <String, dynamic>{};
  for (final entry in data.entries) {
    final box = entry.key;
    final values = entry.value;
    if (kAppearanceBoxes.contains(box)) {
      appearance[box] = values;
      continue;
    }
    if (values is! Map || !kAppearanceKeys.containsKey(box)) {
      shared[box] = values;
      continue;
    }
    final keep = <String, dynamic>{};
    final look = <String, dynamic>{};
    for (final e in values.entries) {
      final key = e.key.toString();
      (isAppearanceSetting(box, key) ? look : keep)[key] = e.value;
    }
    shared[box] = keep;
    if (look.isNotEmpty) appearance[box] = look;
  }
  return (shared: shared, appearance: appearance);
}

/// [settings] with the appearance settings a Windows backup keeps under
/// [kWindowsAppearanceKey] in [raw] put back into their boxes. Returns
/// [settings] unchanged when [raw] has none (phone, TV or older backups).
Map<String, dynamic> withWindowsAppearance(
  Map<String, dynamic> settings,
  Map<String, dynamic> raw,
) {
  final look = raw[kWindowsAppearanceKey];
  if (look is! Map || look.isEmpty) return settings;
  final out = Map<String, dynamic>.from(settings);
  for (final e in look.entries) {
    final box = e.key.toString();
    final values = e.value;
    final current = out[box];
    out[box] = values is Map && current is Map
        ? <String, dynamic>{
            for (final c in current.entries) c.key.toString(): c.value,
            for (final v in values.entries) v.key.toString(): v.value,
          }
        : values;
  }
  return out;
}
