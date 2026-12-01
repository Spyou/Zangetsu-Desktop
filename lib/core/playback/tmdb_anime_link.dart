import 'dart:async';

import 'package:dio/dio.dart';
import 'package:hive/hive.dart';
import 'package:watch_app/core/hive/safe_box.dart';

import '../di/injector.dart';
import '../logging/app_logger.dart';
import '../metadata/tmdb.dart';
import '../metadata/tmdb_poster_service.dart';
import '../models/media_item.dart';
import '../models/provider_info.dart';
import '../zmode/anilist_catalogue.dart';
import '../zmode/zmode_ids.dart';

/// TMDB's genre id for Animation (the same id on movies and TV).
const int tmdbAnimationGenreId = 16;

/// Whether a TMDB movie / TV details answer describes an anime: genre
/// Animation (id 16) AND made in Japan (`origin_country` holds `JP`, or the
/// `original_language` is `ja`).
///
/// Both the details shape (`genres: [{id, name}]`) and the list shape
/// (`genre_ids: [16, ...]`) are understood, so a caller can pass either.
bool isTmdbAnime(Map details) {
  // Collect every genre id the answer carries, in either shape.
  final genreIds = <int>{
    for (final g in (details['genres'] as List? ?? const []))
      if (g is Map && g['id'] is num) (g['id'] as num).toInt(),
    for (final g in (details['genre_ids'] as List? ?? const []))
      if (g is num) g.toInt(),
  };
  if (!genreIds.contains(tmdbAnimationGenreId)) return false;
  // Japanese origin: a country list holding JP, or Japanese as the original
  // language (films have no origin_country on older answers).
  final countries = details['origin_country'];
  final fromJapan =
      countries is List && countries.any((c) => '$c'.toUpperCase() == 'JP');
  final japanese = '${details['original_language'] ?? ''}'.toLowerCase() == 'ja';
  return fromJapan || japanese;
}

/// The year a TMDB answer starts in (`first_air_date` for TV, `release_date`
/// for films), or null when it has none.
int? tmdbStartYear(Map details) {
  final date = details['first_air_date'] ?? details['release_date'];
  if (date is! String || date.length < 4) return null;
  return int.tryParse(date.substring(0, 4));
}

/// One anime entry a TMDB title may be the same show as.
class AnimeCandidate {
  const AnimeCandidate({
    this.malId,
    this.anilistId,
    this.titles = const [],
    this.year,
    this.episodes,
    this.isMovie,
    this.cover,
  });

  final int? malId;
  final int? anilistId;

  /// Every name the entry is known by (romaji, English, native, synonyms).
  final List<String> titles;

  /// The year it started airing, when known.
  final int? year;

  /// Its episode count, when known (null while airing with no total).
  final int? episodes;

  /// True for a film, false for a series, null when the format is unknown.
  final bool? isMovie;

  /// Its AniList cover, when known.
  final String? cover;

  /// The anime identity the library keys this entry by: `mal:` when there is
  /// a MAL id (what [repairedLibraryItem] prefers), else AniList's `al:`.
  ZCanonical? get canonical => malId != null
      ? ZCanonical(ZKind.anime, 'mal:$malId')
      : anilistId != null
      ? ZCanonical(ZKind.anime, 'al:$anilistId')
      : null;

  /// Reads one AniList `Media` map (the fields [DioTmdbAnimeLookup] asks for).
  static AnimeCandidate fromAniList(Map m) {
    final t = m['title'] is Map ? m['title'] as Map : const {};
    final start = m['startDate'] is Map ? m['startDate'] as Map : const {};
    return AnimeCandidate(
      malId: (m['idMal'] as num?)?.toInt(),
      anilistId: (m['id'] as num?)?.toInt(),
      titles: [
        for (final k in const ['romaji', 'english', 'native'])
          if (t[k] case final String s when s.trim().isNotEmpty) s,
        for (final s in (m['synonyms'] as List? ?? const []))
          if (s is String && s.trim().isNotEmpty) s,
      ],
      year:
          (m['seasonYear'] as num?)?.toInt() ??
          (start['year'] as num?)?.toInt(),
      episodes: (m['episodes'] as num?)?.toInt(),
      isMovie: m['format'] == null ? null : m['format'] == 'MOVIE',
      cover: m['coverImage'] is Map
          ? (m['coverImage'] as Map)['large'] as String?
          : null,
    );
  }
}

/// The network calls the TMDB -> anime resolution needs. An interface so
/// tests can answer without a network.
abstract class TmdbAnimeLookup {
  /// TMDB `/tv/{id}` or `/movie/{id}` details, or null.
  Future<Map?> tmdbDetails({required bool isTv, required int id});

  /// AniZip's mapping payload for a TMDB id (`?themoviedb_id=`), or null.
  Future<Map?> aniZipByTmdb(int tmdbId);

  /// One AniList anime by MAL id (or AniList id when [malId] is null), or null.
  Future<AnimeCandidate?> animeById({int? malId, int? anilistId});

  /// AniList anime whose names match [title] (a plain search, unfiltered).
  Future<List<AnimeCandidate>> searchAnime(String title);
}

/// Production [TmdbAnimeLookup] over the app's shared Dio, which attaches the
/// TMDB key itself (see initDependencies). AniList goes through the same
/// transport the anime catalogue uses.
class DioTmdbAnimeLookup implements TmdbAnimeLookup {
  DioTmdbAnimeLookup(this._dio) : _gql = AniListCatalogue.dioGql(_dio);
  final Dio _dio;
  final Gql _gql;

  /// The AniList fields [AnimeCandidate.fromAniList] reads.
  static const _fields =
      'id idMal title{romaji english native} synonyms seasonYear '
      'startDate{year} episodes format coverImage{large}';

  /// One GET returning a JSON map, or null on any failure.
  Future<Map?> _getMap(String url, [Map<String, dynamic>? query]) async {
    try {
      final res = await _dio
          .get<dynamic>(
            url,
            queryParameters: query,
            options: Options(validateStatus: (s) => s != null && s < 500),
          )
          .timeout(const Duration(seconds: 8));
      return res.data is Map ? res.data as Map : null;
    } catch (_) {
      return null;
    }
  }

  @override
  Future<Map?> tmdbDetails({required bool isTv, required int id}) =>
      _getMap('${Tmdb.base}/${isTv ? 'tv' : 'movie'}/$id');

  @override
  Future<Map?> aniZipByTmdb(int tmdbId) =>
      _getMap('https://api.ani.zip/mappings', {'themoviedb_id': tmdbId});

  @override
  Future<AnimeCandidate?> animeById({int? malId, int? anilistId}) async {
    if (malId == null && anilistId == null) return null;
    try {
      final data = await _gql(
        malId != null
            ? 'query(\$id:Int){Media(idMal:\$id,type:ANIME){$_fields}}'
            : 'query(\$id:Int){Media(id:\$id,type:ANIME){$_fields}}',
        {'id': malId ?? anilistId},
      ).timeout(const Duration(seconds: 8));
      final m = data?['Media'];
      return m is Map ? AnimeCandidate.fromAniList(m) : null;
    } catch (_) {
      return null;
    }
  }

  @override
  Future<List<AnimeCandidate>> searchAnime(String title) async {
    try {
      final data = await _gql(
        'query(\$s:String){Page(perPage:10){media(search:\$s,type:ANIME)'
        '{$_fields}}}',
        {'s': title},
      ).timeout(const Duration(seconds: 8));
      final list = (data?['Page'] as Map?)?['media'];
      if (list is! List) return const [];
      return [
        for (final m in list)
          if (m is Map) AnimeCandidate.fromAniList(m),
      ];
    } catch (_) {
      return const [];
    }
  }
}

/// The anime entry an AniZip-by-TMDB payload points at, or null when the
/// payload does not prove it is the same title.
///
/// AniZip's `themoviedb_id` does not say whether it is a movie or a TV id, so
/// the payload must echo [tmdbId], its `type` must agree with [isTv] (MOVIE
/// only for a film, anything but MOVIE for a series), it must carry a MAL or
/// AniList id, and, when it lists names, one must agree with TMDB's (the same
/// check the TMDB poster lookup uses).
AnimeCandidate? aniZipAnimeFor(
  Map? payload, {
  required int tmdbId,
  required bool isTv,
  required Map details,
}) {
  if (payload == null) return null;
  final mappings = payload['mappings'];
  if (mappings is! Map) return null;
  if ('${mappings['themoviedb_id']}' != '$tmdbId') return null;
  final type = '${mappings['type'] ?? ''}'.toUpperCase();
  // An unknown type cannot tell a film id from a series id: no guess.
  if (type.isEmpty || type == 'NULL') return null;
  if ((type == 'MOVIE') == isTv) return null;
  final mal = (mappings['mal_id'] as num?)?.toInt();
  final al = (mappings['anilist_id'] as num?)?.toInt();
  if (mal == null && al == null) return null;
  final titles = payload['titles'];
  final names = <String>[
    if (titles is Map)
      for (final v in titles.values)
        if (v is String && v.trim().isNotEmpty) v,
  ];
  if (names.isNotEmpty && !TmdbPosterService.tmdbNameAgrees(details, names)) {
    return null;
  }
  return AnimeCandidate(
    malId: mal,
    anilistId: al,
    titles: names,
    episodes: (payload['episodeCount'] as num?)?.toInt(),
    isMovie: type == 'MOVIE',
  );
}

/// The one AniList candidate with exactly TMDB's normalised name and start
/// year, or null. Used only when no id mapping exists.
///
/// Strict on purpose: the name must be equal (not a prefix) once the shared
/// noise words are stripped ([titleIdentityMatches]), the year must be equal
/// (no slack), a film must match a film and a series a series, and more than
/// one distinct match counts as no match.
AnimeCandidate? titleYearAnimeFor(
  List<AnimeCandidate> candidates, {
  required Map details,
  required bool isTv,
}) {
  final year = tmdbStartYear(details);
  if (year == null) return null;
  // TMDB's display and original names (the original is usually Japanese).
  final tmdbNames = <String>{
    for (final f in const ['name', 'original_name', 'title', 'original_title'])
      if (details[f] case final String s when s.trim().isNotEmpty) s,
  };
  if (tmdbNames.isEmpty) return null;
  final hits = <String, AnimeCandidate>{};
  for (final c in candidates) {
    final id = c.canonical;
    if (id == null || c.year != year) continue;
    if (c.isMovie != null && c.isMovie == isTv) continue;
    final same = c.titles.any((t) {
      final probe = MediaItem(
        id: '',
        title: t,
        url: '',
        type: ProviderType.anime,
        sourceId: '',
      );
      return tmdbNames.any((n) => titleIdentityMatches(probe, n));
    });
    if (same) hits[id.key] = c;
  }
  return hits.length == 1 ? hits.values.single : null;
}

/// Windows: which anime entry (`zm://anime/mal:N`) a TMDB title that is
/// really an anime belongs to, so saving it from the Movie/TV catalogue lands
/// on the anime entry instead of making a second copy in My List.
///
/// TMDB files anime as ordinary TV shows and films, so the same show can be
/// opened from either catalogue. The Movie/TV catalogue keeps showing it; only
/// what is SAVED (My List, list status, Continue Watching, resume marks) is
/// moved onto the anime identity.
///
/// Answers are remembered in a small Hive box so the synchronous key builders
/// can use them: a found link for good, a "not an anime / no mapping" answer
/// for [noneDays] (mappings get added later). Network failures are never
/// remembered.
class TmdbAnimeLinks {
  const TmdbAnimeLinks._();

  /// Hive box: TMDB canonical key (`tv:tmdb:N`) -> link record map.
  static const String boxName = 'tmdb_anime_links';

  /// How long a negative answer is trusted before it is asked again.
  static const int noneDays = 7;

  /// The network seam. Null uses [DioTmdbAnimeLookup] over `sl<Dio>()` when
  /// it is registered (tests without one never reach the network).
  static TmdbAnimeLookup? lookup;

  /// Clock seam for the negative-answer expiry.
  static DateTime Function() now = DateTime.now;

  /// Lookups already running, so a burst of saves shares one resolution.
  static final Map<String, Future<ZCanonical?>> _inflight = {};

  /// Opens the link box. Called from [MyListStore.init].
  static Future<void> init() async {
    if (!Hive.isBoxOpen(boxName)) await openBoxSafely<Map>(boxName);
  }

  static Box<Map>? get _box =>
      Hive.isBoxOpen(boxName) ? Hive.box<Map>(boxName) : null;

  static TmdbAnimeLookup? get _lookup =>
      lookup ?? (sl.isRegistered<Dio>() ? DioTmdbAnimeLookup(sl<Dio>()) : null);

  /// The TMDB identity of a `zm://tv/tmdb:N` or `zm://movie/tmdb:N` url, or
  /// null for anything else (anime, manga, source urls).
  static ZCanonical? tmdbCanonical(String url) {
    final c = ZmodeIds.parseShow(url);
    if (c == null || (c.kind != ZKind.tv && c.kind != ZKind.movie)) {
      return null;
    }
    return c.id.startsWith('tmdb:') ? c : null;
  }

  /// The saved link record for [tmdb] when it points at an anime, else null.
  static Map? _link(ZCanonical tmdb) {
    final raw = _box?.get(tmdb.key);
    if (raw == null || raw['anime'] is! String) return null;
    return raw;
  }

  /// The anime identity [tmdb] is saved under, from the saved links only
  /// (never the network), or null.
  static ZCanonical? cachedAnime(ZCanonical tmdb) {
    final link = _link(tmdb);
    if (link == null) return null;
    return ZCanonical(ZKind.anime, link['anime'] as String);
  }

  /// [m] re-keyed to its anime entry when a saved link says it is one; [m]
  /// itself otherwise. Synchronous, so key builders can call it.
  static MediaItem routedItem(MediaItem m) {
    if (m.sourceId != ZmodeIds.sourceId) return m;
    final tmdb = tmdbCanonical(m.url);
    if (tmdb == null) return m;
    final link = _link(tmdb);
    if (link == null) return m;
    final anime = ZCanonical(ZKind.anime, link['anime'] as String);
    return MediaItem(
      id: anime.key,
      title: (link['title'] as String?) ?? m.title,
      englishTitle: link['englishTitle'] as String?,
      // The anime's own cover keeps the Anime tab looking like the rest of
      // it; the TMDB poster is only a fallback.
      cover: (link['cover'] as String?) ?? m.cover,
      url: ZmodeIds.showUrl(anime),
      type: ProviderType.anime,
      sourceId: ZmodeIds.sourceId,
      malId: (link['malId'] as num?)?.toInt(),
      anilistId: (link['anilistId'] as num?)?.toInt(),
      tmdbId: m.tmdbId,
      tmdbIsTv: m.tmdbIsTv,
      savedAtMs: m.savedAtMs,
    );
  }

  /// [routedItem] after making sure the link for [m] was looked up. Waits at
  /// most [timeout]; on a timeout or failure [m] is returned unchanged, which
  /// is exactly today's behaviour.
  static Future<MediaItem> routeForSave(
    MediaItem m, {
    Duration timeout = const Duration(seconds: 10),
  }) async {
    if (m.sourceId != ZmodeIds.sourceId) return m;
    final tmdb = tmdbCanonical(m.url);
    if (tmdb == null) return m;
    try {
      await resolve(tmdb, item: m).timeout(timeout);
    } catch (_) {
      // Offline or slow: save as before.
    }
    return routedItem(m);
  }

  /// Starts a lookup for a `zm://` url without waiting for it (history saves
  /// call this so the next save is routed).
  static void prefetch(String url) {
    final tmdb = tmdbCanonical(url);
    if (tmdb == null || _box == null) return;
    unawaited(resolve(tmdb).catchError((_) => null));
  }

  /// The anime [tmdb] is the same show as, looking it up when no fresh
  /// answer is saved. Ids first (AniZip by TMDB id), then, only when no id
  /// mapping exists, one exact normalised title + year AniList match.
  /// Null when it is not an anime, nothing matches, or the network failed.
  static Future<ZCanonical?> resolve(ZCanonical tmdb, {MediaItem? item}) {
    final box = _box;
    if (box == null) return Future.value(null);
    final saved = box.get(tmdb.key);
    if (saved != null) {
      if (saved['anime'] is String) {
        return Future.value(ZCanonical(ZKind.anime, saved['anime'] as String));
      }
      final at = (saved['at'] as num?)?.toInt() ?? 0;
      final age = now().millisecondsSinceEpoch - at;
      if (age >= 0 && age < noneDays * Duration.millisecondsPerDay) {
        return Future.value(null);
      }
    }
    // A list answer that names its genres without Animation is not an anime;
    // no request needed (and nothing saved, the list may be partial).
    if (item != null &&
        item.genres.isNotEmpty &&
        !item.genres.any((g) => g.toLowerCase() == 'animation')) {
      return Future.value(null);
    }
    return _inflight.putIfAbsent(tmdb.key, () {
      final f = _lookUp(tmdb, box);
      f.whenComplete(() => _inflight.remove(tmdb.key));
      return f;
    });
  }

  /// The network half of [resolve].
  static Future<ZCanonical?> _lookUp(ZCanonical tmdb, Box<Map> box) async {
    final api = _lookup;
    if (api == null) return null;
    final id = int.tryParse(tmdb.id.substring('tmdb:'.length));
    if (id == null) return null;
    final isTv = tmdb.kind == ZKind.tv;
    final details = await api.tmdbDetails(isTv: isTv, id: id);
    // No answer is a network problem: ask again next time.
    if (details == null) return null;
    if (!isTmdbAnime(details)) {
      await _rememberNone(box, tmdb, 'not anime');
      return null;
    }
    var via = 'anizip';
    var found = aniZipAnimeFor(
      await api.aniZipByTmdb(id),
      tmdbId: id,
      isTv: isTv,
      details: details,
    );
    if (found != null) {
      // AniZip names the ids only; AniList supplies the title and cover the
      // Anime tab shows. Its failure keeps the mapping (titles from AniZip).
      final full = await api.animeById(
        malId: found.malId,
        anilistId: found.malId == null ? found.anilistId : null,
      );
      if (full != null &&
          (found.malId == null || full.malId == found.malId)) {
        found = AnimeCandidate(
          malId: found.malId ?? full.malId,
          anilistId: found.anilistId ?? full.anilistId,
          titles: full.titles.isEmpty ? found.titles : full.titles,
          year: full.year,
          episodes: full.episodes ?? found.episodes,
          isMovie: found.isMovie,
          cover: full.cover,
        );
      }
    } else {
      via = 'title+year';
      final name =
          (details[isTv ? 'name' : 'title'] as String?)?.trim() ?? '';
      if (name.isNotEmpty) {
        found = titleYearAnimeFor(
          await api.searchAnime(name),
          details: details,
          isTv: isTv,
        );
      }
    }
    final anime = found?.canonical;
    if (found == null || anime == null) {
      await _rememberNone(box, tmdb, 'no mapping');
      return null;
    }
    final seasons = (details['number_of_seasons'] as num?)?.toInt();
    await box.put(tmdb.key, {
      'anime': anime.id,
      'malId': found.malId,
      'anilistId': found.anilistId,
      'title': found.titles.isEmpty ? null : found.titles.first,
      'englishTitle': found.titles.length > 1 ? found.titles[1] : null,
      'cover': found.cover,
      'episodes': found.episodes,
      'tmdbSeasons': isTv ? seasons : 1,
      'via': via,
      'at': now().millisecondsSinceEpoch,
    });
    AppLogger.instance.log('tmdb anime link ${tmdb.key} -> ${anime.key} ($via)');
    return anime;
  }

  static Future<void> _rememberNone(
    Box<Map> box,
    ZCanonical tmdb,
    String why,
  ) => box.put(tmdb.key, {
    'anime': null,
    'why': why,
    'at': now().millisecondsSinceEpoch,
  });

  /// Saves a link by hand (tests, and callers that already know the anime).
  static Future<void> remember(
    ZCanonical tmdb,
    AnimeCandidate anime, {
    int? tmdbSeasons,
    String via = 'manual',
  }) async {
    final box = _box;
    final c = anime.canonical;
    if (box == null || c == null) return;
    await box.put(tmdb.key, {
      'anime': c.id,
      'malId': anime.malId,
      'anilistId': anime.anilistId,
      'title': anime.titles.isEmpty ? null : anime.titles.first,
      'englishTitle': anime.titles.length > 1 ? anime.titles[1] : null,
      'cover': anime.cover,
      'episodes': anime.episodes,
      'tmdbSeasons': tmdbSeasons,
      'via': via,
      'at': now().millisecondsSinceEpoch,
    });
  }

  /// Where one TMDB episode's playback state belongs on the anime entry, or
  /// null to keep it where it is.
  ///
  /// The TMDB catalogue numbers episodes straight through all seasons, the
  /// anime entry only its own. So an episode moves only when the numbers are
  /// known to line up: a film's only episode, an episode within the anime's
  /// known count, or (count unknown) a TMDB show with a single season.
  static ({ZCanonical anime, String showUrl, String episodeId, String episodeUrl, int? malId})?
  routeEpisode(String sourceId, String showUrl, String episodeId) {
    if (sourceId != ZmodeIds.sourceId) return null;
    final tmdb = tmdbCanonical(showUrl);
    if (tmdb == null) return null;
    final link = _link(tmdb);
    if (link == null) return null;
    final n = int.tryParse(episodeId);
    if (n == null || n <= 0) return null;
    final episodes = (link['episodes'] as num?)?.toInt();
    final seasons = (link['tmdbSeasons'] as num?)?.toInt();
    final fits = tmdb.kind == ZKind.movie
        ? n == 1
        : episodes != null
        ? n <= episodes
        : seasons == 1;
    if (!fits) return null;
    final anime = ZCanonical(ZKind.anime, link['anime'] as String);
    return (
      anime: anime,
      showUrl: ZmodeIds.showUrl(anime),
      episodeId: '$n',
      episodeUrl: ZmodeIds.episodeUrl(anime, n),
      malId: (link['malId'] as num?)?.toInt(),
    );
  }
}
