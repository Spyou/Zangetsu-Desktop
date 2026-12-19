// Windows restore of a backup from another device: the device field, and
// which settings are appearance-only or phone-only.
import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/backup/backup_payload.dart';
import 'package:watch_app/core/backup/device_settings.dart';

void main() {
  test('wrapPayload writes the device only when given', () {
    final pc = wrapPayload(
      const {},
      createdAtIso: '2026-11-28T00:00:00Z',
      device: kBackupDeviceWindows,
    );
    expect(pc['device'], 'windows');
    expect(backupMadeOnWindows(pc), isTrue);

    final phone = wrapPayload(const {}, createdAtIso: '2026-11-28T00:00:00Z');
    expect(phone.containsKey('device'), isFalse);
    expect(backupDevice(phone), isNull);
    expect(backupMadeOnWindows(phone), isFalse);
  });

  final phoneSettings = <String, dynamic>{
    'theme_prefs': {'accent': 1},
    'nav_prefs': {
      'tabs': ['home'],
    },
    'zmode_source': {'video': 'anikoto'},
    'app_prefs': {
      'homeBannerStyle': 'cinema',
      'active_source': 'x',
      'appIconId': 'red',
      'onboarded': true,
    },
    'playback_prefs': {
      'posterCardLayout': 'wide',
      'autoplayTrailer': false,
      'externalPlayerPackage': 'zangetsu.android.player',
      'playerOrientation': 'portrait',
      'phoneDiskCacheGb': 4,
      'defaultSpeed': 1.5,
    },
    'zmode_matches': {
      'anime:1@src': {'pinned': true},
    },
  };

  test('appearance off keeps ordinary settings and the source choices', () {
    final out = settingsForWindowsRestore(
      phoneSettings,
      includeAppearance: false,
    );
    expect(
      out.keys,
      unorderedEquals([
        'app_prefs',
        'playback_prefs',
        'zmode_matches',
        'zmode_source',
      ]),
    );
    // Zangetsu Mode's source and the active source decide what plays, so a
    // phone backup restored with Appearance unticked still brings them.
    expect(out['zmode_source'], {'video': 'anikoto'});
    expect(out['app_prefs'], {'active_source': 'x', 'onboarded': true});
    expect(out['playback_prefs'], {'defaultSpeed': 1.5});
    expect(out['zmode_matches'], phoneSettings['zmode_matches']);
  });

  test('appearance on still never applies phone-only settings', () {
    final out = settingsForWindowsRestore(
      phoneSettings,
      includeAppearance: true,
    );
    expect(out['theme_prefs'], {'accent': 1});
    expect(out['zmode_source'], {'video': 'anikoto'});
    expect(out['app_prefs'], {
      'homeBannerStyle': 'cinema',
      'active_source': 'x',
      'onboarded': true,
    });
    expect(out['playback_prefs'], {
      'posterCardLayout': 'wide',
      'autoplayTrailer': false,
      'defaultSpeed': 1.5,
    });
  });

  test('the input map is left unchanged', () {
    settingsForWindowsRestore(phoneSettings, includeAppearance: false);
    expect((phoneSettings['playback_prefs'] as Map).length, 6);
  });

  test('isAppearanceSetting / isPhoneOnlySetting match prefixes', () {
    expect(isAppearanceSetting('playback_prefs', 'posterScoreBadge'), isTrue);
    expect(isAppearanceSetting('playback_prefs', 'defaultSpeed'), isFalse);
    expect(isPhoneOnlySetting('playback_prefs', 'phoneNativeCacheMb'), isTrue);
    expect(isPhoneOnlySetting('playback_prefs', 'videoDecoder'), isFalse);
  });

  test('the seek step and keep-screen-on are Windows settings too', () {
    expect(isPhoneOnlySetting('playback_prefs', 'tvSeekSeconds'), isFalse);
    expect(isPhoneOnlySetting('playback_prefs', 'keepScreenOn'), isFalse);
    final out = settingsForWindowsRestore(const {
      'playback_prefs': {'tvSeekSeconds': 15, 'keepScreenOn': false},
    }, includeAppearance: false);
    expect(out['playback_prefs'], {'tvSeekSeconds': 15, 'keepScreenOn': false});
  });

  test('a Windows backup keeps its look out of the settings bundle', () {
    // The phone applies every key of the settings bundle, so the PC's theme,
    // tabs and home rows go beside it and only Windows reads them back.
    final settings = <String, dynamic>{
      'theme_prefs': {'accent': 1},
      'nav_prefs': {
        'tabs': ['home'],
      },
      'zmode_source': {'video': 'anikoto'},
      'app_prefs': {'homeBannerStyle': 'cinema', 'active_source': 'x'},
    };
    final split = splitAppearanceSettings(settings);
    expect(split.shared, {
      'zmode_source': {'video': 'anikoto'},
      'app_prefs': {'active_source': 'x'},
    });
    expect(split.appearance, {
      'theme_prefs': {'accent': 1},
      'nav_prefs': {
        'tabs': ['home'],
      },
      'app_prefs': {'homeBannerStyle': 'cinema'},
    });
    final back = withWindowsAppearance(split.shared, {
      kWindowsAppearanceKey: split.appearance,
    });
    expect(back, settings);
    // A phone backup has no such key and is left as it is.
    expect(withWindowsAppearance(split.shared, const {}), split.shared);
  });
}
