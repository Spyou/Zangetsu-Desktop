import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/ui/desktop_tmdb_backdrop.dart';

void main() {
  test('a hero card wider than 16:9 decodes by width at the drawn size', () {
    // 1400 x 520 logical px at 1.5x: drawn 2100 px wide.
    final size = desktopHeroDecodeSize(1400, 520, 1.5);
    expect(size.width, 2304); // 2100 rounded up to a 256 px step
    expect(size.height, isNull);
    // Never smaller than drawn (the old fixed 800 px decode blurred it).
    expect(size.width! >= 1400 * 1.5, isTrue);
  });

  test('a box taller than 16:9 decodes by height so cover never upscales', () {
    final size = desktopHeroDecodeSize(800, 600, 1);
    expect(size.width, isNull);
    expect(size.height, 768);
  });

  test('capped at 4K and floored at 256 px', () {
    expect(desktopHeroDecodeSize(5000, 1000, 2).width, 3840);
    expect(desktopHeroDecodeSize(50, 10, 1).width, 256);
  });

  test('an unbounded box falls back to 1920 wide', () {
    expect(desktopHeroDecodeSize(double.infinity, 300, 1).width, 1920);
    expect(desktopHeroDecodeSize(0, 0, 1).width, 1920);
  });
}
