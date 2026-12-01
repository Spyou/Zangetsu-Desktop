// A TMDB title that is an anime (Animation + Japanese origin) is saved under
// its anime entry, and existing TMDB copies of an anime already in My List
// are merged into that entry. Reproduces "Dragon Ball Super: Beerus" saved as
// both zm://anime/mal:63367 and zm://tv/tmdb:312359.
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:hive/hive.dart';
import 'package:watch_app/core/models/media_item.dart';
import 'package:watch_app/core/models/provider_info.dart';
import 'package:watch_app/core/models/watch_status.dart';
import 'package:watch_app/core/playback/list_status_store.dart';
import 'package:watch_app/core/playback/my_list.dart';
import 'package:watch_app/core/playback/resume_store.dart';
import 'package:watch_app/core/playback/tmdb_anime_link.dart';
import 'package:watch_app/core/playback/watch_history.dart';
import 'package:watch_app/core/supabase/supabase_service.dart';
import 'package:watch_app/core/zmode/zmode_ids.dart';

import 'my_list_supabase_test.dart' show FakeMyListRemote;

/// TMDB details shaped like the real `/tv/312359` answer (trimmed).
const Map<String, dynamic> _beerusTmdb = {
  'id': 312359,
  'name': 'Dragon Ball Super: Beerus',
  'original_name': 'ドラゴンボール超 ビルス',
  'first_air_date': '2026-10-11',
  'genres': [
    {'id': 16, 'name': 'Animation'},
    {'id': 10759, 'name': 'Action & Adventure'},
  ],
  'origin_country': ['JP'],
  'original_language': 'ja',
  'number_of_seasons': 1,
};

/// The AniList entry for MAL 63367, as [AnimeCandidate.fromAniList] reads it.
const AnimeCandidate _beerusAnime = AnimeCandidate(
  malId: 63367,
  anilistId: 206814,
  titles: ['Dragon Ball Super: Beerus', 'Dragon Ball Super: Beerus'],
  year: 2026,
  isMovie: false,
  cover: 'https://anilist/beerus.jpg',
);

/// Answers for the resolver without a network. [aniZip] keyed by TMDB id;
/// [search] answers every AniList search.
class _FakeLookup implements TmdbAnimeLookup {
  _FakeLookup({
    this.details = const {},
    this.aniZip = const {},
    this.search = const [],
    this.byId = const {},
  });
  final Map<int, Map> details;
  final Map<int, Map> aniZip;
  final List<AnimeCandidate> search;
  final Map<int, AnimeCandidate> byId;
  int detailCalls = 0;

  @override
  Future<Map?> tmdbDetails({required bool isTv, required int id}) async {
    detailCalls++;
    return details[id];
  }

  @override
  Future<Map?> aniZipByTmdb(int tmdbId) async => aniZip[tmdbId];

  @override
  Future<AnimeCandidate?> animeById({int? malId, int? anilistId}) async =>
      byId[malId];

  @override
  Future<List<AnimeCandidate>> searchAnime(String title) async => search;
}

/// The TMDB catalogue item for Beerus, as the Movie/TV tab hands it over.
MediaItem _tmdbItem({int id = 312359, String title = 'Dragon Ball Super: Beerus'}) =>
    MediaItem(
      id: 'tmdb:$id',
      title: title,
      cover: 'https://tmdb/poster.jpg',
      url: 'zm://tv/tmdb:$id',
      type: ProviderType.movie,
      sourceId: ZmodeIds.sourceId,
      tmdbId: id,
      tmdbIsTv: true,
    );

/// The anime catalogue item for MAL 63367.
MediaItem _animeItem() => MediaItem(
  id: 'mal:63367',
  title: 'Dragon Ball Super: Beerus',
  cover: 'https://anilist/beerus.jpg',
  url: 'zm://anime/mal:63367',
  type: ProviderType.anime,
  sourceId: ZmodeIds.sourceId,
  malId: 63367,
);

void main() {
  group('isTmdbAnime', () {
    test('Animation from Japan is anime', () {
      expect(isTmdbAnime(_beerusTmdb), isTrue);
    });

    test('list-shaped genre_ids with Japanese language is anime', () {
      expect(
        isTmdbAnime({
          'genre_ids': [16, 28],
          'original_language': 'ja',
        }),
        isTrue,
      );
    });

    test('Western animation is not anime', () {
      expect(
        isTmdbAnime({
          'genres': [
            {'id': 16, 'name': 'Animation'},
          ],
          'origin_country': ['US'],
          'original_language': 'en',
        }),
        isFalse,
      );
    });

    test('Japanese live action is not anime', () {
      expect(
        isTmdbAnime({
          'genres': [
            {'id': 18, 'name': 'Drama'},
          ],
          'origin_country': ['JP'],
          'original_language': 'ja',
        }),
        isFalse,
      );
    });
  });

  group('matching rules', () {
    test('AniZip mapping must echo the id and agree on movie vs series', () {
      final payload = {
        'titles': {'en': 'Dragon Ball Super'},
        'mappings': {'themoviedb_id': '62715', 'type': 'TV', 'mal_id': 30694},
      };
      final details = {'name': 'Dragon Ball Super'};
      expect(
        aniZipAnimeFor(payload, tmdbId: 62715, isTv: true, details: details)
            ?.canonical
            ?.key,
        'anime:mal:30694',
      );
      // The same number as a film id is another title.
      expect(
        aniZipAnimeFor(payload, tmdbId: 62715, isTv: false, details: details),
        isNull,
      );
      // Beerus' real payload: AniZip knows the TMDB id but no MAL/AniList id.
      expect(
        aniZipAnimeFor(
          {
            'mappings': {
              'themoviedb_id': '312359',
              'type': null,
              'mal_id': null,
              'anilist_id': null,
            },
          },
          tmdbId: 312359,
          isTv: true,
          details: _beerusTmdb,
        ),
        isNull,
      );
    });

    test('title + year needs the exact name, the same year and one hit', () {
      expect(
        titleYearAnimeFor(
          [_beerusAnime],
          details: _beerusTmdb,
          isTv: true,
        )?.canonical?.key,
        'anime:mal:63367',
      );
      // Same name, another year (a remake): no match.
      expect(
        titleYearAnimeFor(
          [const AnimeCandidate(malId: 1, titles: ['Dragon Ball Super: Beerus'], year: 2015)],
          details: _beerusTmdb,
          isTv: true,
        ),
        isNull,
      );
      // A longer name is not the same name.
      expect(
        titleYearAnimeFor(
          [const AnimeCandidate(malId: 2, titles: ['Dragon Ball Super: Beerus Part 2'], year: 2026)],
          details: _beerusTmdb,
          isTv: true,
        ),
        isNull,
      );
      // Two different entries with the name and year: no guess.
      expect(
        titleYearAnimeFor(
          [
            _beerusAnime,
            const AnimeCandidate(malId: 3, titles: ['Dragon Ball Super: Beerus'], year: 2026),
          ],
          details: _beerusTmdb,
          isTv: true,
        ),
        isNull,
      );
    });
  });

  group('library', () {
    late Directory dir;
    late FakeMyListRemote remote;
    late ListStatusStore statuses;
    late MyListStore store;

    setUp(() async {
      dir = await Directory.systemTemp.createTemp('tmdb_anime_link');
      Hive.init(dir.path);
      await MyListStore.init();
      await ListStatusStore.init();
      await ResumeStore.init();
      await WatchHistory.init();
      remote = FakeMyListRemote();
      statuses = ListStatusStore();
      store = MyListStore(
        SupabaseService(),
        () => 'user1',
        remote: remote,
        statusOf: (m) => statuses.statusOf(m)?.name,
      );
    });

    tearDown(() async {
      TmdbAnimeLinks.lookup = null;
      await Hive.deleteFromDisk();
      if (await dir.exists()) await dir.delete(recursive: true);
    });

    test('saving a TMDB anime lands on its MAL entry (id mapping)', () async {
      TmdbAnimeLinks.lookup = _FakeLookup(
        details: {
          62715: {
            'name': 'Dragon Ball Super',
            'first_air_date': '2015-07-05',
            'genre_ids': [16],
            'origin_country': ['JP'],
            'number_of_seasons': 1,
          },
        },
        aniZip: {
          62715: {
            'titles': {'en': 'Dragon Ball Super'},
            'mappings': {
              'themoviedb_id': '62715',
              'type': 'TV',
              'mal_id': 30694,
              'anilist_id': 21175,
            },
          },
        },
        // AniList supplies the name and cover the Anime tab shows.
        byId: {
          30694: const AnimeCandidate(
            malId: 30694,
            anilistId: 21175,
            titles: ['Dragon Ball Super'],
            cover: 'https://anilist/dbs.jpg',
          ),
        },
      );
      await store.toggle(_tmdbItem(id: 62715, title: 'Dragon Ball Super'));
      final saved = store.all().single;
      expect(saved.url, 'zm://anime/mal:30694');
      expect(saved.type, ProviderType.anime);
      expect(saved.malId, 30694);
      expect(saved.cover, 'https://anilist/dbs.jpg');
      expect(Hive.box<Map>('my_list').keys, ['zm::anime:mal:30694']);
      // The cloud gets the anime row only.
      expect(remote.rows.single['item_id'], 'anime:mal:30694');
    });

    test('a TMDB anime already in the list as anime is not added twice',
        () async {
      TmdbAnimeLinks.lookup = _FakeLookup(
        details: {312359: _beerusTmdb},
        search: [_beerusAnime],
      );
      await store.toggle(_animeItem());
      expect(store.all(), hasLength(1));
      // Saving from the Movie/TV tab: exact title + year finds MAL 63367,
      // which is already listed, so nothing is added and nothing removed.
      await store.toggle(_tmdbItem());
      expect(store.all(), hasLength(1));
      expect(store.all().single.url, 'zm://anime/mal:63367');
      expect(store.contains(_tmdbItem()), isTrue);
      // The list status set from the TMDB page is the anime's status.
      await statuses.setStatus(_tmdbItem(), WatchStatus.watching);
      expect(statuses.statusOf(_animeItem()), WatchStatus.watching);
    });

    test('a TMDB title that is not anime is saved as before', () async {
      final lookup = _FakeLookup(
        details: {
          1399: {
            'name': 'Game of Thrones',
            'genres': [
              {'id': 18, 'name': 'Drama'},
            ],
            'origin_country': ['US'],
          },
        },
      );
      TmdbAnimeLinks.lookup = lookup;
      await store.toggle(_tmdbItem(id: 1399, title: 'Game of Thrones'));
      expect(store.all().single.url, 'zm://tv/tmdb:1399');
      // The negative answer is remembered: no second request.
      await store.toggle(_tmdbItem(id: 1399, title: 'Game of Thrones'));
      await store.toggle(_tmdbItem(id: 1399, title: 'Game of Thrones'));
      expect(lookup.detailCalls, 1);
    });

    test('Beerus: TMDB duplicate merges into the anime entry', () async {
      TmdbAnimeLinks.lookup = _FakeLookup(
        details: {312359: _beerusTmdb},
        search: [_beerusAnime],
      );
      // The state on disk before the fix: two rows, two cloud rows.
      final list = Hive.box<Map>('my_list');
      final anime = repairedAnimeJson(savedAtMs: 2000);
      final tmdb = {
        ..._tmdbItem().toJson(),
        'id': 'tv:tmdb:312359',
        'savedAtMs': 1000,
      };
      await list.put('zm::anime:mal:63367', anime);
      await list.put('zm::tv:tmdb:312359', tmdb);
      final status = Hive.box(ListStatusStore.boxName);
      await status.put('zm::anime:mal:63367', 'paused');
      await status.put('zm::tv:tmdb:312359', 'watching');
      for (final row in [anime, tmdb]) {
        await remote.upsert({
          'user_key': 'user1',
          'source_id': 'zm',
          'item_id': row['id'],
          'title': row['title'],
          'url': row['url'],
          'type': row['type'],
        });
      }
      // Progress: the TMDB copy was watched last (episode 3, 600 s in).
      final history = WatchHistory(SupabaseService(), () => null);
      final resume = ResumeStore();
      await history.restore(
        HistoryEntry(
          sourceId: 'zm',
          showId: 'zm://anime/mal:63367',
          showTitle: 'Dragon Ball Super: Beerus',
          showUrl: 'zm://anime/mal:63367',
          category: '',
          episodeId: '1',
          episodeNumber: 1,
          episodeUrl: 'zm://anime/mal:63367/ep/1',
          position: const Duration(seconds: 100),
          duration: const Duration(minutes: 24),
          updatedAt: 5000,
          malId: 63367,
        ),
      );
      await history.restore(
        HistoryEntry(
          sourceId: 'zm',
          showId: 'zm://tv/tmdb:312359',
          showTitle: 'Dragon Ball Super: Beerus',
          showUrl: 'zm://tv/tmdb:312359',
          category: '',
          episodeId: '3',
          episodeNumber: 3,
          episodeUrl: 'zm://tv/tmdb:312359/ep/3',
          position: const Duration(seconds: 600),
          duration: const Duration(minutes: 24),
          updatedAt: 9000,
        ),
      );
      await resume.save(
        'zm',
        'zm://tv/tmdb:312359',
        '3',
        const Duration(seconds: 600),
        const Duration(minutes: 24),
      );

      final merged = await store.mergeTmdbAnimeDuplicates(
        history: history,
        resume: resume,
      );

      expect(merged, 1);
      // One row, the anime one, with the earliest saved date.
      expect(list.keys, ['zm::anime:mal:63367']);
      final kept = store.all().single;
      expect(kept.url, 'zm://anime/mal:63367');
      expect(kept.type, ProviderType.anime);
      expect(kept.savedAtMs, 1000);
      // The status of the copy used last (the TMDB one) wins.
      expect(status.get('zm::anime:mal:63367'), 'watching');
      // Newest progress now sits on the anime entry; the TMDB row is gone.
      final rows = history.all();
      expect(rows, hasLength(1));
      expect(rows.single.showUrl, 'zm://anime/mal:63367');
      expect(rows.single.episodeId, '3');
      expect(rows.single.position, const Duration(seconds: 600));
      expect(
        resume.get('zm', 'zm://anime/mal:63367', '3')?.position,
        const Duration(seconds: 600),
      );
      // Backed up first, deleted from the cloud through the normal path.
      expect(
        Hive.box<Map>('my_list_repair_backup').containsKey(
          'zm::tv:tmdb:312359',
        ),
        isTrue,
      );
      expect(remote.rows.map((r) => r['item_id']), ['anime:mal:63367']);
      expect(
        remote.tombstones.map((r) => r['item_id']),
        contains('tv:tmdb:312359'),
      );

      // A cloud pull does not bring the copy back, and a second run is a
      // no-op.
      await store.pullFromCloud();
      expect(store.all(), hasLength(1));
      expect(await store.mergeTmdbAnimeDuplicates(history: history), 0);
    });
  });
}

/// The anime row as the library stores it after the identity repair.
Map<String, dynamic> repairedAnimeJson({required int savedAtMs}) => {
  ..._animeItem().toJson(),
  'id': 'anime:mal:63367',
  'savedAtMs': savedAtMs,
};
