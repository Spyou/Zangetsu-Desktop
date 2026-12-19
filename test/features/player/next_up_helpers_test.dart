import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/models/episode.dart';
import 'package:watch_app/features/player/next_up_helpers.dart';

void main() {
  group('cleanNextEpisodeTitleText', () {
    test('keeps a real episode name', () {
      const ep = Episode(
        id: '2',
        url: 'https://example.com/2',
        title: 'Sapphire Berry',
        number: 2,
      );
      expect(
        cleanNextEpisodeTitleText(episode: ep, index: 1, showTitle: 'Show'),
        'Sapphire Berry',
      );
    });

    test('drops generic and show-identical names', () {
      const generic = Episode(
        id: '3',
        url: 'https://example.com/3',
        title: 'Episode 3',
        number: 3,
      );
      expect(cleanNextEpisodeTitleText(episode: generic, index: 2), '');
      const sameAsShow = Episode(
        id: '4',
        url: 'https://example.com/4',
        title: 'Fool Night',
        number: 4,
      );
      expect(
        cleanNextEpisodeTitleText(
          episode: sameAsShow,
          index: 3,
          showTitle: 'Fool Night',
        ),
        '',
      );
    });
  });

  group('nextUpTriggerMs', () {
    test('is null without a duration', () {
      expect(
        nextUpTriggerMs(skips: const [], durationMs: 0, countdownSeconds: 6),
        isNull,
      );
    });

    test('falls back to the last 12-34 seconds', () {
      // 6s countdown -> 10s lead, clamped up to 12s.
      expect(
        nextUpTriggerMs(
          skips: const [],
          durationMs: 1400000,
          countdownSeconds: 6,
        ),
        1388000,
      );
      // 30s countdown -> 34s lead.
      expect(
        nextUpTriggerMs(
          skips: const [],
          durationMs: 1400000,
          countdownSeconds: 30,
        ),
        1366000,
      );
    });
  });
}
