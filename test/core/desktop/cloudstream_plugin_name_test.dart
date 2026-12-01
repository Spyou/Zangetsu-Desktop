// CloudStream plugin names with spaces (NivinCNC's "CNC Verse") install on
// Windows, while names that could escape the plugins folder are refused.
import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/desktop/cloudstream_runtime.dart';

void main() {
  test('plain and spaced plugin names are allowed', () {
    for (final name in [
      'MovieBoxProvider',
      'StreamPlay',
      'Vega_Movies-2.0',
      'CNC Verse',
      'CNC Verse Mobile',
    ]) {
      expect(DesktopCloudStream.isSafePluginName(name), isTrue, reason: name);
    }
  });

  test('path tricks and names Windows would change are refused', () {
    for (final name in [
      '',
      '../evil',
      'a/b',
      r'a\b',
      'a..b',
      ' leading',
      'trailing ',
      'trailing.',
      'colon:name',
    ]) {
      expect(DesktopCloudStream.isSafePluginName(name), isFalse, reason: name);
    }
  });
}
