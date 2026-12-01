import 'dart:convert';
import 'dart:io';

import 'package:dio/dio.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:hive/hive.dart';
import 'package:watch_app/core/metadata/title_logo_service.dart';
import 'package:watch_app/core/models/media_item.dart';
import 'package:watch_app/core/models/provider_info.dart';

const _w500 = 'https://image.tmdb.org/t/p/w500';

/// Logo url TMDB entry [kind]/[id] answers in [_Adapter].
String _logoOf(String kind, int id) => '$_w500/$kind-$id.png';

/// Fake TMDB: `/search/multi` answers [results] for every query, each
/// entry's `/images` answers its own logo (see [_logoOf]), and
/// `/alternative_titles` answers [altTitles] for its id.
class _Adapter implements HttpClientAdapter {
  List<Map<String, Object?>> results = [];
  Map<int, List<String>> altTitles = {};
  final paths = <String>[];

  @override
  Future<ResponseBody> fetch(RequestOptions options, _, _) async {
    final path = options.uri.path;
    paths.add(path);
    if (path == '/3/search/multi') return _json({'results': results});
    final m = RegExp(
      r'^/3/(tv|movie)/(\d+)/(images|alternative_titles)$',
    ).firstMatch(path);
    if (m == null) throw UnsupportedError('unexpected path $path');
    final kind = m.group(1)!;
    final id = int.parse(m.group(2)!);
    if (m.group(3) == 'alternative_titles') {
      final titles = [
        for (final t in altTitles[id] ?? const <String>[]) {'title': t},
      ];
      return _json(kind == 'tv' ? {'results': titles} : {'titles': titles});
    }
    return _json({
      'logos': [
        {'file_path': '/$kind-$id.png', 'iso_639_1': 'en'},
      ],
      'backdrops': [],
      'posters': [],
    });
  }

  ResponseBody _json(Map<String, dynamic> body) => ResponseBody.fromString(
    jsonEncode(body),
    200,
    headers: {
      'content-type': ['application/json'],
    },
  );

  @override
  void close({bool force = false}) {}
}

/// A source title with no TMDB id, so its logo comes from a name search.
MediaItem _named(
  String title, {
  String? english,
  ProviderType type = ProviderType.movie,
}) => MediaItem(
  id: 'src:$title',
  title: title,
  englishTitle: english,
  url: 'https://source.example/$title',
  type: type,
  sourceId: 'cs:example',
);

/// The same source title once detail enrichment found its TMDB tv [id].
MediaItem _withId(String title, int id) => MediaItem(
  id: 'src:$title',
  title: title,
  url: 'https://source.example/$title',
  type: ProviderType.movie,
  sourceId: 'cs:example',
  tmdbId: id,
  tmdbIsTv: true,
);

void main() {
  late Directory temp;
  late _Adapter adapter;
  late TitleLogoService service;

  setUp(() async {
    temp = await Directory.systemTemp.createTemp('logo_search_match');
    Hive.init(temp.path);
    await Hive.openBox<String>('logo_cache');
    await Hive.openBox<String>('tmdb_banner_cache_v4');
    adapter = _Adapter();
    service = TitleLogoService(Dio()..httpClientAdapter = adapter);
  });

  tearDown(() async {
    await Hive.close();
    await temp.delete(recursive: true);
  });

  test('a search hit with a different name is not used: no logo, the '
      'title shows as text', () async {
    adapter.results = [
      {'id': 1, 'media_type': 'movie', 'title': 'The Reluctant Preacher'},
    ];
    expect(await service.logoFor(_named('Reacher')), isNull);
    expect(adapter.paths.where((p) => p.endsWith('/images')), isEmpty);
  });

  test('a hit whose name matches (decorations aside) is used', () async {
    adapter.results = [
      {'id': 1, 'media_type': 'tv', 'name': 'Something Else'},
      {'id': 2, 'media_type': 'tv', 'name': 'Reacher'},
    ];
    expect(
      await service.logoFor(_named('Reacher (2022) Season 2')),
      _logoOf('tv', 2),
    );
  });

  test("the original name counts too (a film listed by its own language's "
      'name)', () async {
    adapter.results = [
      {
        'id': 3,
        'media_type': 'movie',
        'title': 'Spirited Away',
        'original_title': 'Sen to Chihiro no Kamikakushi',
      },
    ];
    expect(
      await service.logoFor(_named('Sen to Chihiro no Kamikakushi')),
      _logoOf('movie', 3),
    );
  });

  test('a same-named title from another year is rejected', () async {
    adapter.results = [
      {
        'id': 4,
        'media_type': 'movie',
        'title': 'Dune',
        'release_date': '1984-12-14',
      },
    ];
    expect(await service.logoMatching(_named('Dune'), year: '2021'), isNull);
  });

  test('the same-named title from the right year is picked past the '
      'other one', () async {
    adapter.results = [
      {
        'id': 4,
        'media_type': 'movie',
        'title': 'Dune',
        'release_date': '1984-12-14',
      },
      {
        'id': 5,
        'media_type': 'movie',
        'title': 'Dune',
        'release_date': '2021-09-15',
      },
    ];
    expect(
      await service.logoMatching(_named('Dune'), year: '2021'),
      _logoOf('movie', 5),
    );
  });

  test('a later season of a series still matches its first-air year', () async {
    adapter.results = [
      {
        'id': 6,
        'media_type': 'tv',
        'name': 'Your Lie in April',
        'first_air_date': '2014-10-10',
      },
    ];
    expect(
      await service.logoMatching(
        _named('Your Lie in April', type: ProviderType.anime),
        year: '2015',
      ),
      _logoOf('tv', 6),
    );
  });

  test('anime never takes a same-named film ranked above the series', () async {
    adapter.results = [
      {'id': 7, 'media_type': 'movie', 'title': 'Monster'},
      {'id': 8, 'media_type': 'tv', 'name': 'Monster'},
    ];
    expect(
      await service.logoFor(_named('Monster', type: ProviderType.anime)),
      _logoOf('tv', 8),
    );
  });

  test('an anime with only a same-named film gets no logo', () async {
    adapter.results = [
      {'id': 7, 'media_type': 'movie', 'title': 'Monster'},
    ];
    expect(
      await service.logoFor(_named('Monster', type: ProviderType.anime)),
      isNull,
    );
  });

  test('a romaji title is confirmed through TMDB alternative titles', () async {
    adapter.results = [
      {
        'id': 61663,
        'media_type': 'tv',
        'name': 'Your Lie in April',
        'original_name': '四月は君の嘘',
      },
    ];
    adapter.altTitles = {
      61663: ['Shigatsu wa Kimi no Uso'],
    };
    expect(
      await service.logoFor(
        _named('Shigatsu wa Kimi no Uso', type: ProviderType.anime),
      ),
      _logoOf('tv', 61663),
    );
  });

  test('an old unchecked search entry is never served again', () async {
    // What earlier builds cached for a name search: whatever came first.
    await Hive.box<String>('logo_cache').put('q:reacher', '$_w500/wrong.png');
    adapter.results = [
      {'id': 2, 'media_type': 'tv', 'name': 'Reacher'},
    ];
    expect(service.cachedLogoFor(_named('Reacher')), isNull);
    expect(await service.logoFor(_named('Reacher')), _logoOf('tv', 2));
  });

  test('searches for different years are cached apart', () async {
    adapter.results = [
      {
        'id': 4,
        'media_type': 'movie',
        'title': 'Dune',
        'release_date': '1984-12-14',
      },
    ];
    expect(
      await service.logoMatching(_named('Dune'), year: '1984'),
      _logoOf('movie', 4),
    );
    // The 1984 answer is not reused for a 2021 Dune.
    expect(await service.logoMatching(_named('Dune'), year: '2021'), isNull);
  });

  test('once the TMDB id is known the id is used, not the name search, and '
      'the searched logo is filed under that id', () async {
    adapter.results = [
      {'id': 2, 'media_type': 'tv', 'name': 'Reacher'},
    ];
    expect(await service.logoFor(_named('Reacher')), _logoOf('tv', 2));
    final enriched = _withId('Reacher', 2);
    expect(service.cachedLogoFor(enriched), _logoOf('tv', 2));

    // A different id (enrichment disagreeing with the search) looks up that
    // id itself and never reuses the searched logo.
    adapter.paths.clear();
    final other = _withId('Reacher', 9);
    expect(service.cachedLogoFor(other), isNull);
    expect(await service.logoFor(other), _logoOf('tv', 9));
    expect(adapter.paths, ['/3/tv/9/images']);
  });
}
