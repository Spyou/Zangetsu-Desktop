import 'package:dio/dio.dart';
import 'package:youtube_explode_dart/youtube_explode_dart.dart';

import '../logging/app_logger.dart';
import '../models/provider_info.dart';

/// Resolves a YouTube trailer id for a title from a metadata provider.
///
/// Streaming sources (AllAnime / NetMirror) don't expose trailers, so we match
/// the title against a free/keyed metadata API and pull its YouTube trailer:
///   • Anime  → AniList GraphQL (free, no key).
///   • Movie/TV → TMDB (key-gated; gracefully disabled when [kTmdbApiKey] is
///     empty).
///
/// Best-effort and cheap: every lookup is wrapped so any network/parse failure
/// resolves to `null` rather than throwing — the caller just hides the button.
class TrailerService {
  TrailerService(this._dio);
  final Dio _dio;

  static const String _anilistEndpoint = 'https://graphql.anilist.co';
  // TMDB v3 — api_key attached by the Dio interceptor (initDependencies).
  static const String _tmdbBase = 'https://api.themoviedb.org/3';

  static const String _anilistQuery =
      'query(\$search:String){ Media(search:\$search, type:ANIME){ '
      'id title{romaji english} trailer{ id site } } }';

  /// Ranked YouTube ids from the last TMDB lookup, keyed by the id that
  /// lookup returned (its best one). See [candidatesFor].
  final Map<String, List<String>> _ranked = {};

  /// Every trailer id worth trying for a title whose best id was [videoId],
  /// best first, [videoId] included. A TMDB title often lists several
  /// trailers and the first can be private, removed or region-blocked, so
  /// the hero moves on to the next one instead of giving up.
  List<String> candidatesFor(String videoId) =>
      _ranked[videoId] ?? <String>[videoId];

  /// Returns a YouTube video id for the title, or null. Cheap + best-effort.
  ///
  /// [tmdbId] (with [tmdbIsTv] naming TMDB's tv or movie namespace) asks TMDB
  /// for that exact title's videos instead of searching by name, which could
  /// land on a different title with the same name.
  Future<String?> youtubeId({
    required String title,
    String? englishTitle,
    required ProviderType type,
    String? year,
    int? tmdbId,
    bool tmdbIsTv = false,
  }) async {
    switch (type) {
      case ProviderType.anime:
        return _anilistTrailer(title: title, englishTitle: englishTitle);
      case ProviderType.movie:
        return _tmdbTrailer(
          title: title,
          englishTitle: englishTitle,
          year: year,
          tmdbId: tmdbId,
          tmdbIsTv: tmdbIsTv,
        );
      case ProviderType.manga:
      case ProviderType.novel:
        // No trailer source for reading types.
        return null;
    }
  }

  // ── Direct stream extraction (youtube_explode_dart) ───────────────────────

  /// Resolves a YouTube video [youtubeId] to a direct, muxed (video+audio)
  /// stream URL that media_kit can play natively — no iframe, no YouTube
  /// chrome. Returns null when extraction fails (then the caller falls back to
  /// the static cover / a "trailer unavailable" message).
  ///
  /// Muxed streams from YouTube cap at ~360p, which is exactly what we want:
  ///   • [low] = true  → the LOWEST muxed quality, a light stream for the
  ///     autoplaying hero banner (cover-fitted, so the crop hides the low res).
  ///   • [low] = false → the muxed stream with the HIGHEST bitrate, the best
  ///     available for the fullscreen trailer.
  ///
  /// NOTE: googlevideo URLs are short-lived and can vary by region — resolve
  /// them fresh each time you want to play (the hero / fullscreen do exactly
  /// that), never persist them.
  Future<String?> streamUrl(String youtubeId, {bool low = false}) async {
    final manifest = await _manifest(youtubeId);
    if (manifest == null) return null;
    try {
      final muxed = manifest.muxed; // mp4 video+audio
      if (muxed.isEmpty) {
        // The muted banner needs no audio: when YouTube offers no muxed
        // stream, a light video-only one still plays instead of failing.
        return low ? _lightVideoOnly(manifest) : null;
      }
      // sortByVideoQuality() is descending (best first), so .last is the
      // lowest muxed quality — the light pick for the banner.
      final pick = low
          ? muxed.sortByVideoQuality().last
          : muxed.withHighestBitrate();
      return pick.url.toString();
    } catch (_) {
      return null;
    }
  }

  /// The sharpest mp4 video-only stream at or below 720p (else the smallest
  /// one), for the muted banner when a video has no muxed stream.
  static String? _lightVideoOnly(StreamManifest manifest) {
    final videos = manifest.videoOnly
        .where((s) => s.container == StreamContainer.mp4)
        .toList();
    if (videos.isEmpty) return null;
    videos.sort(
      (a, b) => b.videoResolution.height.compareTo(a.videoResolution.height),
    );
    final small = videos.where((s) => s.videoResolution.height <= 720);
    return (small.isNotEmpty ? small.first : videos.last).url.toString();
  }

  /// Manifests fetched recently, per video id, with when they expire. The
  /// hero asks for HD, then 360p, then the fullscreen trailer asks again:
  /// one YouTube round trip (3-7 s, ~27 s for a dead video) serves them all.
  final Map<String, ({DateTime until, Future<StreamManifest?> run})>
  _manifests = {};

  /// A working manifest is reused this long (YouTube urls last ~6 h).
  static const Duration _manifestTtl = Duration(minutes: 20);

  /// A failed one is retried after this long, so a network blip heals.
  static const Duration _failedManifestTtl = Duration(minutes: 2);

  /// Longest wait for one manifest; a dead video can take ~27 s to fail.
  static const Duration _manifestTimeout = Duration(seconds: 20);

  /// The stream manifest for [youtubeId], shared by every caller (see
  /// [_manifests]); null when extraction fails.
  Future<StreamManifest?> _manifest(String youtubeId) {
    final hit = _manifests[youtubeId];
    if (hit != null && DateTime.now().isBefore(hit.until)) return hit.run;
    final run = _fetchManifest(youtubeId);
    _manifests[youtubeId] = (
      until: DateTime.now().add(_manifestTtl),
      run: run,
    );
    // A failure is kept only briefly (see [_failedManifestTtl]).
    run.then((m) {
      final entry = _manifests[youtubeId];
      if (m == null && entry != null && identical(entry.run, run)) {
        _manifests[youtubeId] = (
          until: DateTime.now().add(_failedManifestTtl),
          run: run,
        );
      }
    });
    return run;
  }

  /// One manifest fetch, logged either way so a trailer that never plays
  /// says why in the app log (`[trailer] ...`).
  Future<StreamManifest?> _fetchManifest(String youtubeId) async {
    final yt = YoutubeExplode();
    final sw = Stopwatch()..start();
    try {
      final manifest = await yt.videos.streamsClient
          .getManifest(youtubeId)
          .timeout(_manifestTimeout);
      AppLogger.instance.log(
        '[trailer] manifest id=$youtubeId muxed=${manifest.muxed.length} '
        'video=${manifest.videoOnly.length} ${sw.elapsedMilliseconds}ms',
      );
      return manifest;
    } catch (e) {
      AppLogger.instance.log(
        '[trailer] manifest failed id=$youtubeId '
        '${sw.elapsedMilliseconds}ms: ${'$e'.split('\n').first}',
      );
      return null;
    } finally {
      yt.close();
    }
  }

  /// HD variant of [streamUrl]: resolves a VIDEO-ONLY stream up to 1080p plus a
  /// best AUDIO-ONLY stream. YouTube only offers anything above ~720p as
  /// separate adaptive streams, so the caller plays [video] and attaches
  /// [audio] as an external track (mpv `audio-add`). Returns null when the
  /// video has no adaptive streams or extraction fails — the caller then falls
  /// back to [streamUrl] (the light muxed 360p). Same short-lived-URL rule:
  /// resolve fresh, never persist.
  Future<({String video, String audio})?> streamUrlHd(String youtubeId) async {
    // Shared with [streamUrl], so the 360p fallback costs no second fetch.
    final manifest = await _manifest(youtubeId);
    if (manifest == null) return null;
    try {
      final videoOnly = manifest.videoOnly.toList();
      final audioOnly = manifest.audioOnly;
      if (videoOnly.isEmpty || audioOnly.isEmpty) return null;
      // Highest quality at or below 1080p (a trailer doesn't need 1440/4K);
      // if nothing is ≤1080p, take the lowest available (closest to 1080).
      videoOnly.sort(
        (a, b) => b.videoResolution.height.compareTo(a.videoResolution.height),
      );
      final atMost1080 =
          videoOnly.where((s) => s.videoResolution.height <= 1080);
      final video = atMost1080.isNotEmpty ? atMost1080.first : videoOnly.last;
      final audio = audioOnly.withHighestBitrate();
      return (video: video.url.toString(), audio: audio.url.toString());
    } catch (_) {
      return null;
    }
  }

  // ── Anime: AniList GraphQL ────────────────────────────────────────────────

  Future<String?> _anilistTrailer({
    required String title,
    String? englishTitle,
  }) async {
    final search = (englishTitle != null && englishTitle.isNotEmpty)
        ? englishTitle
        : title;
    try {
      final res = await _dio.post<dynamic>(
        _anilistEndpoint,
        data: {
          'query': _anilistQuery,
          'variables': {'search': search},
        },
        options: Options(
          headers: {
            'Content-Type': 'application/json',
            'Accept': 'application/json',
          },
        ),
      );
      final data = _asMap(res.data);
      final media = _asMap(_asMap(data?['data'])?['Media']);
      final trailer = _asMap(media?['trailer']);
      if (trailer == null) return null;
      final site = trailer['site']?.toString().toLowerCase();
      final id = trailer['id']?.toString();
      if (site == 'youtube' && id != null && id.isNotEmpty) return id;
      return null;
    } catch (_) {
      return null;
    }
  }

  // ── Movie/TV: TMDB ────────────────────────────────────────────────────────

  Future<String?> _tmdbTrailer({
    required String title,
    String? englishTitle,
    String? year,
    int? tmdbId,
    bool tmdbIsTv = false,
  }) async {
    try {
      // A known TMDB id goes straight to that title's videos; only a title
      // without one is searched by name.
      final picked = tmdbId != null
          ? (mediaType: tmdbIsTv ? 'tv' : 'movie', id: '$tmdbId')
          : await _tmdbSearch(
              (englishTitle != null && englishTitle.isNotEmpty)
                  ? englishTitle
                  : title,
              year,
            );
      if (picked == null) return null;

      final videos = await _dio.get<dynamic>(
        '$_tmdbBase/${picked.mediaType}/${picked.id}/videos',
      );
      final keys = rankTmdbVideos(_asList(_asMap(videos.data)?['results']));
      if (keys.isEmpty) return null;
      // Remember the runners-up so the hero can try them (see candidatesFor).
      _ranked[keys.first] = keys;
      return keys.first;
    } catch (e) {
      AppLogger.instance.log(
        '[trailer] tmdb lookup failed title="$title": ${'$e'.split('\n').first}',
      );
      return null;
    }
  }

  /// TMDB search for a title without an id: movie/tv results only, the one
  /// whose release year matches first. Null when nothing fits.
  Future<({String mediaType, String id})?> _tmdbSearch(
    String query,
    String? year,
  ) async {
    final search = await _dio.get<dynamic>(
      '$_tmdbBase/search/multi',
      queryParameters: {'query': query},
    );
    final results = _asList(_asMap(search.data)?['results']);
    if (results == null || results.isEmpty) return null;

    // Keep only movie/tv results, then prefer one whose release year matches.
    final candidates = results
        .map(_asMap)
        .whereType<Map<String, dynamic>>()
        .where((r) {
          final mt = r['media_type']?.toString();
          return mt == 'movie' || mt == 'tv';
        })
        .toList();
    if (candidates.isEmpty) return null;

    Map<String, dynamic> picked = candidates.first;
    if (year != null && year.isNotEmpty) {
      for (final r in candidates) {
        if (_tmdbYear(r) == year) {
          picked = r;
          break;
        }
      }
    }

    final mediaType = picked['media_type']?.toString();
    final id = picked['id']?.toString();
    if (id == null || id.isEmpty || mediaType == null) return null;
    return (mediaType: mediaType, id: id);
  }

  /// YouTube keys from a TMDB `/videos` result list, best first: Trailers,
  /// then Teasers, then anything else, official uploads ahead of fan ones
  /// within each group, TMDB's own order kept otherwise.
  static List<String> rankTmdbVideos(List<dynamic>? results) {
    final vids = (results ?? const [])
        .map(_asMap)
        .whereType<Map<String, dynamic>>()
        .where((v) => v['site']?.toString() == 'YouTube')
        .where((v) => (v['key']?.toString() ?? '').isNotEmpty)
        .toList();
    // Lower is better: the video's kind first, then official before not.
    int rank(Map<String, dynamic> v) {
      final kind = switch (v['type']?.toString()) {
        'Trailer' => 0,
        'Teaser' => 1,
        _ => 2,
      };
      return kind * 2 + (v['official'] == false ? 1 : 0);
    }

    final order = List<int>.generate(vids.length, (i) => i)
      ..sort((a, b) {
        final byRank = rank(vids[a]).compareTo(rank(vids[b]));
        return byRank != 0 ? byRank : a.compareTo(b);
      });
    return [for (final i in order) vids[i]['key'].toString()];
  }

  /// Year from a TMDB result's release_date (movie) or first_air_date (tv).
  static String? _tmdbYear(Map<String, dynamic> r) {
    final date = (r['release_date'] ?? r['first_air_date'])?.toString() ?? '';
    if (date.length >= 4) return date.substring(0, 4);
    return null;
  }

  // ── tiny JSON helpers (defensive against dynamic shapes) ──────────────────

  static Map<String, dynamic>? _asMap(dynamic v) => v is Map<String, dynamic>
      ? v
      : (v is Map ? Map<String, dynamic>.from(v) : null);

  static List<dynamic>? _asList(dynamic v) => v is List ? v : null;
}
