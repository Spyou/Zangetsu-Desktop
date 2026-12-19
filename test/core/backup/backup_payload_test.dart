import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/backup/backup_payload.dart';
import 'package:watch_app/core/backup/device_settings.dart';

void main() {
  test('wrap then unwrap round-trips the selected bundles', () {
    final wrapped = wrapPayload(
      {BackupBundle.settings: {'k': 1}},
      createdAtIso: '2026-07-02T00:00:00Z',
    );
    expect(wrapped['app'], 'zangetsu');
    expect(wrapped['version'], 1);
    final out = unwrapPayload(wrapped);
    expect(out[BackupBundle.settings], {'k': 1});
    expect(out.containsKey(BackupBundle.library), isFalse);
  });

  test('unwrap rejects a foreign or newer payload', () {
    expect(() => unwrapPayload({'app': 'other', 'version': 1, 'bundles': {}}),
        throwsA(isA<BackupFormatException>()));
    expect(() => unwrapPayload({'app': 'zangetsu', 'version': 2, 'bundles': {}}),
        throwsA(isA<BackupFormatException>()));
  });

  test('the summary lists followed shows and notifications', () {
    // Without this part in the summary the restore window greyed it out and
    // never restored it.
    final raw = wrapPayload({
      BackupBundle.notifications: {
        'subscriptions': [{}, {}],
        'notifications': [{}],
        'deleted': [],
      },
    }, createdAtIso: '2026-12-07T00:00:00Z');
    expect(summarizeBackup(raw)[BackupBundle.notifications], [
      (count: 2, label: 'followed shows'),
      (count: 1, label: 'notifications'),
    ]);
  });

  test('unwrap puts a Windows backup\x27s appearance settings back', () {
    final raw = {
      ...wrapPayload({
        BackupBundle.settings: {
          'app_prefs': {'onboarded': true},
        },
      }, createdAtIso: '2026-12-07T00:00:00Z'),
      kWindowsAppearanceKey: {
        'theme_prefs': {'accent': 3},
        'app_prefs': {'homeBannerStyle': 'cinema'},
      },
    };
    expect(unwrapPayload(raw)[BackupBundle.settings], {
      'app_prefs': {'onboarded': true, 'homeBannerStyle': 'cinema'},
      'theme_prefs': {'accent': 3},
    });
    expect(summarizeBackup(raw)[BackupBundle.settings]!.first.count, 2);
  });
}
