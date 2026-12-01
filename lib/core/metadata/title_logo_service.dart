import 'dart:async';
import 'dart:typed_data';

import 'package:dio/dio.dart';
import 'package:watch_app/core/hive/safe_box.dart';
import 'package:hive_flutter/hive_flutter.dart';

import '../cache/app_image_cache.dart';
import '../models/media_item.dart';
import '../models/provider_info.dart';
import '../stremio/stremio_ref.dart';
import '../zmode/zmode_ids.dart';
import 'logo_tone.dart';
import 'tmdb.dart';

/// Loads the encoded bytes of a logo image (null when it can't be had), so
/// [TitleLogoService] can measure how dark it is. Wired to the shared image
/// disk cache in the app, so measuring and drawing download a logo once.
typedef LogoBytesLoader = Future<Uint8List?> Function(String url);

/// Best-effort TMDB "title logo" (the stylized title-art PNG) and backdrop
/// ("banner") for a hero item — the logo lets the banner show stylized title
/// art instead of plain text, and the banner lets an AniList-sourced anime
/// (whose own `bannerImage` is often missing or low-res) show TMDB's backdrop
/// instead. Resolves by tmdbId when the item has one, else a title search —
/// both come off the one `/images` response, so asking for both costs one
/// network round trip, not two.
///
/// Two-level cache so neither "pops in" every time:
///  - in-memory (per session),
///  - Hive ([_boxName] / [_bannerBoxName], persisted) — keyed by tmdbId/title,
///    value = image URL ('' means "genuinely has none", so we don't re-search
///    it).
/// Only RESOLVED results are cached; a network error (e.g. a TMDB reset) is NOT
/// cached, so a later attempt can still succeed once TMDB is reachable. Any
/// failure yields null → the banner keeps its text title / original art.
///
/// Readability: TMDB often lists the same title art in black and in white.
/// Logo candidates are ordered English first, then textless, then the rest,
/// and (when [logoBytes] is given) each is measured until a light one is
/// found; a title with only dark art gets its dark logo, which
/// `ReadableTitleLogo` draws recoloured to white. Tones are cached per url
/// in the logo box under `tone:<url>`.
///
/// Identity: a title search (no TMDB id) only accepts a TMDB result whose
/// name matches the item's, of the right kind and year — otherwise no logo,
/// and the title shows as text. Search results are cached under their own
/// `q2:` keys (kind + year + name), never shared with a TMDB id's entry.
class TitleLogoService {
  TitleLogoService(this._dio, {this.addonLogoFor, this.logoBytes});
  final Dio _dio;
  final Future<String?> Function(MediaItem)? addonLogoFor;

  /// Fetches a logo's bytes to measure its tone; null turns measuring off
  /// (logos are then taken in TMDB's order and never recoloured).
  final LogoBytesLoader? logoBytes;

  /// [LogoBytesLoader] backed by the app's shared image disk cache — the
  /// one `CachedNetworkImage` draws from — so a logo downloaded to measure
  /// it is the same file the screen then shows.
  static Future<Uint8List?> diskCacheBytes(String url) async {
    final file = await AppImageCache.manager.getSingleFile(url);
    return file.readAsBytes();
  }

  /// Logo candidates measured at most per title before settling for a dark
  /// one, so a title with many black logos doesn't download all of them.
  static const int _maxMeasuredCandidates = 4;

  /// Cache-key prefix of a logo's measured tone.
  static const String _tonePrefix = 'tone:';

  /// Measured tones by logo url (memory copy of the `tone:` cache entries).
  final Map<String, LogoTone> _tones = {};

  /// In-flight tone measurements by url, so concurrent callers share one.
  final Map<String, Future<LogoTone>> _toneLookups = {};

  /// Cache keys whose old, never-measured logo is being re-picked in the
  /// background (once per session each).
  final Set<String> _upgrading = {};

  static const String _boxName = 'logo_cache';
  // Bumped each time what gets cached here changes shape (v2: w780→original;
  // v3: prefer poster over backdrop; v4: plain backdrop first again) —
  // otherwise an already-cached (now stale) banner would be served forever
  // instead of being re-resolved.
  static const String _bannerBoxName = 'tmdb_banner_cache_v4';

  final Map<String, String> _mem = {}; // '' = known "no logo"
  final Map<String, String> _bannerMem = {}; // '' = known "no backdrop"
  final Set<String> _failedAddonLogos = {};
  final Map<String, Future<String?>> _stremioLookups = {};
  final Map<String, Future<_TmdbImages>> _tmdbLookups = {};
  Future<void> _posterLogoQueue = Future<void>.value();
  Box<String>? _boxRef;
  Box<String> get _box => _boxRef ??= Hive.box<String>(_boxName);
  Box<String>? _bannerBoxRef;
  Box<String> get _bannerBox =>
      _bannerBoxRef ??= Hive.box<String>(_bannerBoxName);

  /// Open the persisted caches. Call once in initDependencies before use.
  ///
  /// Resilient: a half-written frame (e.g. the app was killed mid-cache) can make
  /// a box fail — or hang — to open, which would trap the whole app on the
  /// splash. Both caches are disposable, so on any failure/timeout we wipe the
  /// offending one from disk and reopen fresh instead of blocking boot.
  static Future<void> init() async {
    for (final box in [_boxName, _bannerBoxName]) {
      try {
        await openBoxSafely<String>(box).timeout(const Duration(seconds: 6));
      } catch (_) {
        try {
          await Hive.deleteBoxFromDisk(box);
        } catch (_) {}
        try {
          await openBoxSafely<String>(box);
        } catch (_) {}
      }
    }
  }

  /// Warm logos for the hero carousel up front — SEQUENTIALLY (one TMDB lookup
  /// chain at a time), so it never bursts requests at TMDB (which would trip its
  /// connection-reset rate limit) nor competes for the network all at once. By
  /// the time a banner rotates in, its logo is already cached → no pop-in.
  Future<void> prefetch(List<MediaItem> items) async {
    for (final it in items) {
      if (it.sourceId == stremioSourceId && _imageUrl(it.titleLogo) == null) {
        continue;
      }
      try {
        await logoFor(it);
      } catch (_) {
        /* best-effort */
      }
    }
  }

  /// Reuse title artwork during playback startup without a metadata request.
  String? cachedLogoFor(MediaItem item) {
    String? read(String key) =>
        _mem[key] ?? (Hive.isBoxOpen(_boxName) ? _box.get(key) : null);

    if (item.sourceId == stremioSourceId) {
      var id = item.id;
      if (StremioRef.isRef(item.url)) {
        try {
          final ref = StremioRef.parse(item.url);
          id = stremioMediaId(
            type: ref.type,
            itemId: ref.itemId,
            installationId: ref.installationId,
          );
        } on FormatException {
          // Retain the item's existing identity if its reference is malformed.
        }
      }
      final logo =
          _imageUrl(item.titleLogo) ??
          _imageUrl(read('stremio-title:$id')) ??
          _imageUrl(read('stremio-title:${item.id}'));
      if (logo != null && !_failedAddonLogos.contains(logo)) return logo;
    }
    // [_key] reads the TMDB id and its movie/tv kind from the zm url too.
    return _imageUrl(read(_key(item)));
  }

  /// The title logo url for [item], or null to show its name as text.
  Future<String?> logoFor(MediaItem item) => logoMatching(item);

  /// [logoFor] with the title's release [year] (e.g. "2014") when the
  /// caller knows it — the detail page does. A title search then only
  /// accepts a TMDB result from around that year, so a remake or a
  /// same-named title from another year can't lend its logo.
  Future<String?> logoMatching(MediaItem item, {String? year}) async {
    if (item.sourceId != stremioSourceId) {
      return _tmdbLogoFor(item, year: year);
    }
    final key = '${item.id}|${item.titleLogo ?? ''}';
    return _stremioLookups.putIfAbsent(
      key,
      () => _stremioLogoFor(item).whenComplete(() {
        _stremioLookups.remove(key);
      }),
    );
  }

  Future<String?> _stremioLogoFor(MediaItem item) async {
    final addonKey = 'stremio-title:${item.id}';
    final cached =
        _mem[addonKey] ??
        (Hive.isBoxOpen(_boxName) ? _box.get(addonKey) : null);
    var addonLogo = _imageUrl(item.titleLogo) ?? cached;
    if (addonLogo == null && addonLogoFor != null) {
      try {
        addonLogo = _imageUrl(
          await addonLogoFor!(item).timeout(const Duration(seconds: 5)),
        );
      } catch (_) {
        // Missing addon metadata still permits the existing TMDB fallback.
      }
    }
    if (addonLogo != null && !_failedAddonLogos.contains(addonLogo)) {
      _mem[addonKey] = addonLogo;
      if (cached != addonLogo && Hive.isBoxOpen(_boxName)) {
        try {
          await _box.put(addonKey, addonLogo);
        } catch (_) {
          // A disposable cache must not hide an available logo.
        }
      }
      return addonLogo;
    }
    return _tmdbLogoFor(item);
  }

  /// Only a failed addon image may trigger the TMDB fallback.
  Future<String?> fallbackFor(MediaItem item, String failedUrl) async {
    if (item.sourceId != stremioSourceId) return null;
    final key = 'stremio-title:${item.id}';
    final addonLogo =
        _imageUrl(item.titleLogo) ??
        _mem[key] ??
        (Hive.isBoxOpen(_boxName) ? _box.get(key) : null);
    if (addonLogo != failedUrl) return null;
    _failedAddonLogos.add(failedUrl);
    final fallback = await logoFor(item);
    return fallback == failedUrl ? null : fallback;
  }

  static String? _imageUrl(String? value) {
    final text = value?.trim();
    final uri = text == null ? null : Uri.tryParse(text);
    return uri != null &&
            uri.host.isNotEmpty &&
            (uri.scheme == 'https' || uri.scheme == 'http')
        ? text
        : null;
  }

  /// The TMDB id of [item] and whether it lives in TMDB's tv namespace, or
  /// null when the item has no TMDB id at all (then a title search is used).
  ///
  /// TMDB movie and tv ids overlap: movie 5920 is "Le Mans" while tv 5920 is
  /// "The Mentalist". Saved rows (history, My List, tracker lists) often keep
  /// the id but drop [MediaItem.tmdbIsTv], so a series came back as a movie
  /// and showed another title's logo. A metadata url (`zm://tv/tmdb:5920`)
  /// names the kind outright, so it wins over the flag; the flag is only used
  /// when the url says nothing (a source item, or an anime url).
  static ({int id, bool isTv})? tmdbRefFor(MediaItem item) {
    final show = ZmodeIds.parseShow(item.url);
    var id = item.tmdbId;
    // A `tmdb:` metadata id is the title itself, so it beats a stale field.
    if (show != null && show.id.startsWith('tmdb:')) {
      id = int.tryParse(show.id.substring(5)) ?? id;
    }
    if (id == null) return null;
    final isTv = switch (show?.kind) {
      ZKind.tv => true,
      ZKind.movie => false,
      _ => item.tmdbIsTv,
    };
    return (id: id, isTv: isTv);
  }

  /// Cache key for [item]: its TMDB id and kind (see [tmdbRefFor]), else a
  /// title-search key holding everything the search was checked against —
  /// the kind it may match (see [_searchKindOf]), the [year] when known and
  /// the normalised name — so a result is never reused for a different
  /// kind or year.
  ///
  /// `q2:` replaces the old `q:` keys, which were filled by an unchecked
  /// search (the first TMDB hit, whatever its name) and may hold another
  /// title's logo; those entries are simply never read again.
  static String _key(MediaItem item, {String? year}) {
    final ref = tmdbRefFor(item);
    if (ref != null) return 'id:${ref.id}:${ref.isTv}';
    final y = _yearOf(year) ?? '';
    final name = _normName(item.englishTitle ?? item.title);
    return 'q2:${_searchKindOf(item).name}:$y:$name';
  }

  /// Which TMDB kinds a title search for [item] may accept. Anime is a tv
  /// entry on TMDB unless its name says it is a film; other video sources
  /// mix films and series under one type, so either is allowed for them.
  static _SearchKind _searchKindOf(MediaItem item) {
    if (item.type != ProviderType.anime) return _SearchKind.any;
    final name = '${item.title} ${item.englishTitle ?? ''}';
    return _animeFilm.hasMatch(name) ? _SearchKind.any : _SearchKind.tv;
  }

  /// Words that mark an anime title as a film rather than a series.
  static final RegExp _animeFilm = RegExp(
    r'\b(?:movie|film|gekijou?ban)\b',
    caseSensitive: false,
  );

  /// Season / part / year markers stripped before comparing names, so a
  /// source's "Attack on Titan Season 3" or "Dune (2021)" still matches the
  /// TMDB entry "Attack on Titan" / "Dune".
  static final RegExp _nameDecorations = RegExp(
    r'\((?:tv|19\d{2}|20\d{2})\)'
    r'|\b(?:19|20)\d{2}\b'
    r'|\b\d+(?:st|nd|rd|th)\s+season\b'
    r'|\bseason\s*\d+\b|\bpart\s*\d+\b|\bcour\s*\d+\b|\bs\d{1,2}\b',
    caseSensitive: false,
  );

  /// [s] reduced to the form two names are compared in (see
  /// [normalizeTitle]), with season/part/year markers removed.
  static String _normName(String s) =>
      normalizeTitle(s.replaceAll(_nameDecorations, ' '));

  /// The four-digit year at the start of [value] ("2014", "2014-10-10"), or
  /// null when it has none.
  static String? _yearOf(String? value) {
    final m = RegExp(r'^\s*((?:19|20)\d{2})').firstMatch(value ?? '');
    return m?.group(1);
  }

  /// Whether a TMDB result first released in [resultYear] can be the title
  /// [wantYear] belongs to. A film must be within a year (release dates
  /// differ by country). A series started on or before the wanted year —
  /// a later season of it carries a later year than its first air date.
  static bool _yearOk(String? resultYear, String? wantYear, bool isTv) {
    final r = int.tryParse(resultYear ?? '');
    final w = int.tryParse(wantYear ?? '');
    if (r == null || w == null) return true;
    return isTv ? r <= w + 1 : (r - w).abs() <= 1;
  }

  /// The TMDB backdrop already saved for [item], read without waiting, or
  /// null when none is known yet. Lets the Windows detail hero paint the
  /// sharp TMDB picture on its first frame instead of swapping it in later.
  String? cachedBannerFor(MediaItem item) {
    final key = _key(item);
    final hit =
        _bannerMem[key] ??
        (Hive.isBoxOpen(_bannerBoxName) ? _bannerBox.get(key) : null);
    return _imageUrl(hit);
  }

  Future<String?> _tmdbLogoFor(MediaItem item, {String? year}) async {
    final key = _key(item, year: year);
    final cached = _mem[key] ?? _box.get(key);
    if (cached != null) {
      _mem[key] = cached;
      if (cached.isEmpty) return null;
      // Cached before logos were measured: serve it now (the widget
      // recolours it if it is dark) and re-pick a light one for next time.
      if (logoBytes != null && cachedToneFor(cached) == null) {
        unawaited(_upgrade(item, key, year));
      }
      return cached;
    }
    try {
      final url = await _resolveLogo(item, key, year);
      // Cache the resolved result (a URL, or '' for a genuine "no logo").
      _mem[key] = url ?? '';
      if (url != null) await _box.put(key, url);
      return url;
    } catch (_) {
      // Network error (e.g. a TMDB reset) — do NOT cache, so a later attempt
      // (this session or a future launch) can still resolve the logo.
      return null;
    }
  }

  /// Fetches [item]'s TMDB images and picks its most readable logo (see
  /// [_pickReadable]). A title found by name search also files the logo
  /// under its TMDB id, so the detail page — which looks it up by the id
  /// enrichment found — reuses it instead of searching again.
  Future<String?> _resolveLogo(MediaItem item, String key, String? year) async {
    final images = await _images(item, key, year);
    final url = await _pickReadable(images.logos);
    final id = images.id;
    if (url != null && id != null && key.startsWith('q2:')) {
      final idKey = 'id:$id:${images.isTv}';
      if (_mem[idKey] == null && _box.get(idKey) == null) {
        _mem[idKey] = url;
        try {
          await _box.put(idKey, url);
        } catch (_) {
          // A disposable cache must not hide the logo just resolved.
        }
      }
    }
    return url;
  }

  /// Re-picks the logo cached under [key] from TMDB's candidates, now that
  /// tones are measured, and saves the result for the next time the title
  /// is shown. Best-effort and once per key per session.
  Future<void> _upgrade(MediaItem item, String key, String? year) async {
    if (!_upgrading.add(key)) return;
    try {
      final url = await _resolveLogo(item, key, year);
      if (url == null) return;
      _mem[key] = url;
      await _box.put(key, url);
    } catch (_) {
      // Offline or TMDB unreachable: the old logo stays, drawn recoloured.
    }
  }

  /// The first logo of [candidates] (already in preference order) that
  /// reads on a dark background. When none of the first few does, the first
  /// dark one — the widget draws it recoloured to white. With measuring off
  /// ([logoBytes] null) or nothing measurable, TMDB's first choice.
  Future<String?> _pickReadable(List<String> candidates) async {
    if (candidates.isEmpty) return null;
    if (logoBytes == null) return candidates.first;
    String? firstDark;
    for (final url in candidates.take(_maxMeasuredCandidates)) {
      final tone = await toneFor(url);
      if (tone == LogoTone.light) return url;
      if (tone == LogoTone.dark) firstDark ??= url;
    }
    return firstDark ?? candidates.first;
  }

  /// The measured tone of the logo at [url], read without waiting, or null
  /// while it has not been measured.
  LogoTone? cachedToneFor(String url) {
    final mem = _tones[url];
    if (mem != null) return mem;
    if (!Hive.isBoxOpen(_boxName)) return null;
    final saved = LogoTone.fromStorage(_box.get('$_tonePrefix$url'));
    if (saved != null) _tones[url] = saved;
    return saved;
  }

  /// How dark the logo at [url] is (see [LogoTone]), measured once from its
  /// pixels on a background isolate and cached. [LogoTone.unknown] when it
  /// can't be loaded or decoded, or when measuring is off.
  Future<LogoTone> toneFor(String url) async {
    final cached = cachedToneFor(url);
    if (cached != null) return cached;
    if (logoBytes == null) return LogoTone.unknown;
    return _toneLookups.putIfAbsent(
      url,
      // Block body on purpose: `remove` returns this very future, and a
      // whenComplete callback that returns a future is awaited — returning
      // it would make the lookup wait on itself forever.
      () => _measureTone(url).whenComplete(() {
        _toneLookups.remove(url);
      }),
    );
  }

  /// Loads and measures one logo for [toneFor]. A failed load is remembered
  /// for this session only, so a later launch can still measure it.
  Future<LogoTone> _measureTone(String url) async {
    var tone = LogoTone.unknown;
    try {
      final bytes = await logoBytes!(url).timeout(const Duration(seconds: 8));
      if (bytes != null && bytes.isNotEmpty) {
        tone = await measureLogoTone(bytes);
      }
    } catch (_) {
      // Unreachable or undecodable: stays unknown and is drawn as it is.
    }
    _tones[url] = tone;
    if (tone != LogoTone.unknown && Hive.isBoxOpen(_boxName)) {
      try {
        await _box.put('$_tonePrefix$url', tone.storageName);
      } catch (_) {
        // The memory copy still serves this session.
      }
    }
    return tone;
  }

  /// TMDB backdrop ("banner") for an item whose own art is missing or weak —
  /// an AniList anime's `bannerImage`, mainly. Same id resolution and cache
  /// shape as [logoFor], in a separate box so a title with a logo but no
  /// backdrop (or vice versa) caches each independently.
  Future<String?> bannerFor(MediaItem item) async {
    final key = _key(item);
    final cached = _bannerMem[key] ?? _bannerBox.get(key);
    if (cached != null) {
      _bannerMem[key] = cached;
      return cached.isEmpty ? null : cached;
    }
    try {
      final url = (await _images(item, key, null)).banner;
      _bannerMem[key] = url ?? '';
      if (url != null) await _bannerBox.put(key, url);
      return url;
    } catch (_) {
      return null;
    }
  }

  /// Poster grids can build many cards at once. Keep their opt-in logo
  /// lookups sequential so a large grid doesn't burst TMDB requests.
  Future<String?> logoForPoster(MediaItem item) async {
    final previous = _posterLogoQueue;
    final done = Completer<void>();
    _posterLogoQueue = done.future;
    _posterLogosWaiting++;
    await previous;
    try {
      return await logoFor(item);
    } finally {
      _posterLogosWaiting--;
      done.complete();
    }
  }

  /// Poster logos still queued or being looked up. Windows Home builds its
  /// far-away shelves only while this is low.
  int get posterLogosWaiting => _posterLogosWaiting;
  int _posterLogosWaiting = 0;

  /// Fetches TMDB's `/images` for [item] (search-by-title when it has no
  /// tmdbId) and pulls both the logo and the lead backdrop out of the one
  /// response, so asking for logo and banner together is one network call,
  /// not two. Keyed on [key] (shared with the logo/banner caches) and
  /// deduplicated across concurrent callers — the hero's logo lookup and
  /// banner lookup for the same title land on the same in-flight request.
  ///
  /// Failures (timeout, TMDB reset, …) propagate to every caller awaiting
  /// this key — each of [_tmdbLogoFor]/[bannerFor] catches its own and skips
  /// caching, so a transient failure isn't mistaken for a genuine "no image"
  /// and locked in forever.
  Future<_TmdbImages> _images(MediaItem item, String key, String? year) {
    return _tmdbLookups.putIfAbsent(
      key,
      () => _fetchImages(item, year)
          .timeout(const Duration(seconds: 8))
          .whenComplete(() {
            _tmdbLookups.remove(key);
          }),
    );
  }

  /// The TMDB entry a title search for [item] lands on, or null when no
  /// result is clearly the same title.
  ///
  /// A result is only accepted when it is a kind [item] may be (see
  /// [_searchKindOf]), from a matching [year] when one is known, and its
  /// name or original name equals the item's title or English title once
  /// normalised. A result of the right kind and year whose names differ
  /// (an anime known by its romaji name, which TMDB lists only as an
  /// alternative title) is checked against TMDB's alternative titles — at
  /// most two of them. Anything else is a guess, and a guess can show
  /// another title's logo, so it gives null and the name shows as text.
  Future<({int id, bool isTv})?> _searchMatch(
    MediaItem item,
    String? year,
  ) async {
    final names = <String>{
      for (final n in [item.englishTitle, item.title])
        if (n != null && _normName(n).isNotEmpty) _normName(n),
    };
    if (names.isEmpty) return null;
    final queries = <String>{
      for (final n in [item.englishTitle, item.title])
        if (n != null && n.trim().isNotEmpty) n.trim(),
    };
    final kind = _searchKindOf(item);
    final wantYear = _yearOf(year);
    final unconfirmed = <({int id, bool isTv})>[];
    for (final q in queries) {
      final s = await _dio.get<dynamic>(
        '${Tmdb.base}/search/multi',
        queryParameters: {'query': q},
        options: Options(validateStatus: (c) => c != null && c < 500),
      );
      final results = (s.data is Map) ? s.data['results'] : null;
      if (results is! List) continue;
      for (final r in results) {
        if (r is! Map) continue;
        final mt = r['media_type'];
        if (mt != 'tv' && mt != 'movie') continue;
        final isTv = mt == 'tv';
        // Anime is a tv entry on TMDB: a same-named film ranked above the
        // series (TMDB sorts by popularity) must not lend its art.
        if (kind == _SearchKind.tv && !isTv) continue;
        final id = (r['id'] as num?)?.toInt();
        if (id == null) continue;
        final date = (r['first_air_date'] ?? r['release_date']) as String?;
        if (!_yearOk(_yearOf(date), wantYear, isTv)) continue;
        final resultNames = [
          r['name'],
          r['original_name'],
          r['title'],
          r['original_title'],
        ].whereType<String>().map(_normName);
        if (resultNames.any(names.contains)) return (id: id, isTv: isTv);
        final candidate = (id: id, isTv: isTv);
        if (unconfirmed.length < 2 && !unconfirmed.contains(candidate)) {
          unconfirmed.add(candidate);
        }
      }
    }
    for (final c in unconfirmed) {
      if (await _alternativeTitleMatches(c.id, c.isTv, names)) return c;
    }
    return null;
  }

  /// Whether TMDB lists one of [names] among the alternative titles of
  /// entry [id]. Any failure counts as "no".
  Future<bool> _alternativeTitleMatches(
    int id,
    bool isTv,
    Set<String> names,
  ) async {
    try {
      final res = await _dio.get<dynamic>(
        '${Tmdb.base}/${isTv ? 'tv' : 'movie'}/$id/alternative_titles',
        options: Options(validateStatus: (c) => c != null && c < 500),
      );
      final data = res.data is Map ? res.data as Map : const {};
      // tv answers `results`, movie answers `titles`; both hold `title`.
      final list = data['results'] ?? data['titles'];
      if (list is! List) return false;
      return list.any(
        (t) =>
            t is Map &&
            t['title'] is String &&
            names.contains(_normName(t['title'] as String)),
      );
    } catch (_) {
      return false;
    }
  }

  /// [logos] (TMDB's `/images` logo list) as full w500 urls in preference
  /// order: English first, then textless (no language), then the rest —
  /// each group in TMDB's own order, which is by vote.
  static List<String> _orderedLogos(Object? logos) {
    if (logos is! List) return const [];
    final english = <String>[];
    final neutral = <String>[];
    final other = <String>[];
    for (final l in logos) {
      if (l is! Map) continue;
      final path = l['file_path'];
      if (path is! String || path.isEmpty) continue;
      final url = '${Tmdb.img}/w500$path';
      switch (l['iso_639_1']) {
        case 'en':
          english.add(url);
        case null:
          neutral.add(url);
        default:
          other.add(url);
      }
    }
    return [...english, ...neutral, ...other];
  }

  Future<_TmdbImages> _fetchImages(MediaItem item, String? year) async {
    // Same id + kind as the cache key, so a series is never looked up in
    // TMDB's movie namespace (see [tmdbRefFor]).
    final ref = tmdbRefFor(item);
    int? id = ref?.id;
    var isTv = ref?.isTv ?? item.tmdbIsTv;
    if (id == null) {
      final match = await _searchMatch(item, year);
      if (match == null) return const _TmdbImages();
      id = match.id;
      isTv = match.isTv;
    }
    final kind = isTv ? 'tv' : 'movie';
    final imgs = await _dio.get<dynamic>(
      '${Tmdb.base}/$kind/$id/images',
      queryParameters: {'include_image_language': 'en,null'},
      options: Options(validateStatus: (c) => c != null && c < 500),
    );
    final data = imgs.data is Map ? imgs.data as Map : const {};

    final logos = _orderedLogos(data['logos']);

    // The hero and Detail banner want a plain backdrop: the title is drawn on
    // top as a logo or text, so a picture with the title printed into it shows
    // it twice. Prefer a backdrop with no language (no text on it), then the
    // best-voted one (TMDB already orders these by vote), and only fall back to
    // a poster when TMDB has no backdrop at all.
    String? lead(dynamic list, {bool textless = false}) {
      if (list is! List || list.isEmpty) return null;
      Object? pick = list.first;
      if (textless) {
        for (final e in list) {
          if (e is Map && e['iso_639_1'] == null) {
            pick = e;
            break;
          }
        }
      }
      final path = pick is Map ? pick['file_path'] as String? : null;
      return path != null && path.isNotEmpty
          ? '${Tmdb.img}/original$path'
          : null;
    }

    final banner =
        lead(data['backdrops'], textless: true) ?? lead(data['posters']);

    return _TmdbImages(logos: logos, banner: banner, id: id, isTv: isTv);
  }
}

/// Which TMDB kinds a title search may accept (see
/// [TitleLogoService._searchKindOf]).
enum _SearchKind {
  /// Only a tv entry (anime series).
  tv,

  /// A film or a series.
  any,
}

/// One `/images` answer: the logo candidates in preference order, the lead
/// backdrop, and which TMDB entry they belong to.
class _TmdbImages {
  const _TmdbImages({
    this.logos = const [],
    this.banner,
    this.id,
    this.isTv = false,
  });

  /// Logo urls, best first (see [TitleLogoService._orderedLogos]).
  final List<String> logos;
  final String? banner;

  /// The TMDB id the images came from; null when nothing was found.
  final int? id;

  /// Whether [id] is in TMDB's tv namespace.
  final bool isTv;
}
