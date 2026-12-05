import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/models/media_item.dart';
import 'package:watch_app/core/models/provider_info.dart';
import 'package:watch_app/core/models/watch_status.dart';
import 'package:watch_app/core/playback/list_auto_status.dart';
import 'package:watch_app/core/ui/completion_rate_prompt.dart';

/// A tiny stand-in for an episode: season, number and whether it is watched.
typedef _Ep = ({int season, double? number, String id, bool watched});

_Ep _ep(double? n, {bool watched = true, int season = 1, String? id}) =>
    (season: season, number: n, id: id ?? 'e$n', watched: watched);

/// Same grouping the show page uses: one key per season and number, and
/// episodes with no number on their own.
bool _all(List<_Ep> eps) => everyEpisodeWatched<_Ep>(
  eps,
  keyOf: (e) => e.number == null ? 'id:${e.id}' : '${e.season}:${e.number}',
  watched: (e) => e.watched,
);

void main() {
  group('everyEpisodeWatched', () {
    test('true once every episode is watched (Select all + Mark watched)', () {
      expect(_all([for (var i = 1; i <= 12; i++) _ep(i.toDouble())]), isTrue);
    });
    test('false while any episode is still unwatched', () {
      expect(_all([_ep(1), _ep(2), _ep(3, watched: false)]), isFalse);
    });
    test('an empty list never counts as all watched', () {
      expect(_all(const []), isFalse);
    });
    test('two copies of one chapter count once, watched if either is', () {
      expect(
        _all([
          _ep(1, id: 'a1'),
          _ep(1, id: 'b1', watched: false),
          _ep(2, id: 'b2'),
        ]),
        isTrue,
      );
    });
    test('the same number in another season is a different episode', () {
      expect(_all([_ep(1), _ep(1, season: 2, watched: false)]), isFalse);
    });
    test('episodes with no number each need their own mark', () {
      expect(
        _all([_ep(null, id: 'x'), _ep(null, id: 'y', watched: false)]),
        isFalse,
      );
    });
  });

  group('markedWatchedListStatus', () {
    WatchStatus? mark(
      WatchStatus? s, {
      bool finished = true,
      bool all = true,
    }) => markedWatchedListStatus(
      current: s,
      finishedAiring: finished,
      everyEpisodeWatched: all,
    );

    test('every episode of a finished show completes it', () {
      for (final s in [
        null, // not listed yet: added as Completed (Auto-add rule applies)
        WatchStatus.planning,
        WatchStatus.watching,
        WatchStatus.paused,
        WatchStatus.dropped,
      ]) {
        expect(mark(s), WatchStatus.completed, reason: '$s');
      }
    });
    test('an already Completed show is left alone', () {
      expect(mark(WatchStatus.completed), isNull);
    });
    test('some episodes still unwatched: no change at all', () {
      // Marking a few episodes never moves a show to Watching either.
      expect(mark(WatchStatus.planning, all: false), isNull);
      expect(mark(null, all: false), isNull);
      expect(mark(WatchStatus.watching, all: false), isNull);
    });
    test('a show still airing is never completed', () {
      expect(mark(WatchStatus.watching, finished: false), isNull);
    });
  });

  group('shouldAskToRate', () {
    test('asks when a tracker is connected and nothing is rated', () {
      expect(
        shouldAskToRate(trackerConnected: true, existingScores: [null, 0]),
        isTrue,
      );
    });
    test('skips when no tracker is connected (the app keeps no score)', () {
      expect(
        shouldAskToRate(trackerConnected: false, existingScores: const []),
        isFalse,
      );
    });
    test('skips when any tracker already has a score', () {
      expect(
        shouldAskToRate(trackerConnected: true, existingScores: [null, 8]),
        isFalse,
      );
    });
  });

  group('CompletionRatePrompt queue', () {
    final item = MediaItem(
      id: 'opm',
      title: 'One Punch Man',
      url: 'https://example.test/opm',
      type: ProviderType.anime,
      sourceId: 'src',
    );

    test('a completion is queued once and can be undone', () {
      final prompt = CompletionRatePrompt.forTest();
      prompt.queue(item.url, item);
      prompt.queue(item.url, item); // a second trigger keeps one question
      expect(prompt.isPending(item.url), isTrue);
      prompt.cancelFor(item);
      expect(prompt.isPending(item.url), isFalse);
    });
  });
}
