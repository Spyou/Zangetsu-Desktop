import 'dart:convert';
import 'dart:io';

import 'package:dio/dio.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:hive/hive.dart';
import 'package:watch_app/core/metadata/title_logo_service.dart';
import 'package:watch_app/core/metadata/tmdb_poster_service.dart';
import 'package:watch_app/core/models/media_item.dart';
import 'package:watch_app/core/models/provider_info.dart';

/// Fake TMDB where id 5920 is two different titles, as on the real TMDB:
/// movie 5920 is "Le Mans", tv 5920 is "The Mentalist". Each answers its own
/// logo and backdrop, so a test can tell which namespace was asked.
class _Adapter implements HttpClientAdapter {
  final requests = <String>[];

  @override
  Future<ResponseBody> fetch(RequestOptions options, _, _) async {
    final path = options.uri.path;
    requests.add(path);
    final art = switch (path) {
      '/3/movie/5920/images' => 'le-mans',
      '/3/tv/5920/images' => 'mentalist',
      _ => throw UnsupportedError('unexpected path $path'),
    };
    return ResponseBody.fromString(
      jsonEncode({
        'logos': [
          {'file_path': '/$art-logo.png', 'iso_639_1': 'en'},
        ],
        'backdrops': [
          {'file_path': '/$art-backdrop.jpg', 'iso_639_1': null},
        ],
        'posters': [],
      }),
      200,
      headers: {
        'content-type': ['application/json'],
      },
    );
  }

  @override
  void close({bool force = false}) {}
}

/// The Mentalist as the detail page got it: opened from metadata
/// (`zm://tv/tmdb:5920`) with the TMDB id kept but the tv flag dropped, the
/// way saved rows (history, My List, tracker lists) carry it.
MediaItem _mentalist({bool tmdbIsTv = false}) => MediaItem(
  id: 'tmdb:5920',
  title: 'The Mentalist',
  url: 'zm://tv/tmdb:5920',
  type: ProviderType.movie,
  sourceId: 'zm',
  tmdbId: 5920,
  tmdbIsTv: tmdbIsTv,
);

/// The film that shares the number: movie 5920.
MediaItem _leMans() => MediaItem(
  id: 'tmdb:5920',
  title: 'Le Mans',
  url: 'zm://movie/tmdb:5920',
  type: ProviderType.movie,
  sourceId: 'zm',
  tmdbId: 5920,
);

const _mentalistLogo = 'https://image.tmdb.org/t/p/w500/mentalist-logo.png';
const _leMansLogo = 'https://image.tmdb.org/t/p/w500/le-mans-logo.png';

void main() {
  late Directory temp;
  late _Adapter adapter;
  late TitleLogoService service;

  setUp(() async {
    temp = await Directory.systemTemp.createTemp('logo_collision');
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

  group('tmdbRefFor', () {
    test('a zm tv url beats a dropped tmdbIsTv flag', () {
      expect(TitleLogoService.tmdbRefFor(_mentalist()), (id: 5920, isTv: true));
    });

    test('a zm movie url stays a movie', () {
      expect(TitleLogoService.tmdbRefFor(_leMans()), (id: 5920, isTv: false));
    });

    test('the url id is used when the item has no tmdbId field', () {
      final item = MediaItem(
        id: 'x',
        title: 'The Mentalist',
        url: 'zm://tv/tmdb:5920',
        type: ProviderType.movie,
        sourceId: 'zm',
      );
      expect(TitleLogoService.tmdbRefFor(item), (id: 5920, isTv: true));
    });

    test('without a zm url the item flag decides', () {
      final item = MediaItem(
        id: 'x',
        title: 'Show',
        url: 'https://source.example/show',
        type: ProviderType.movie,
        sourceId: 'cs:example',
        tmdbId: 7,
        tmdbIsTv: true,
      );
      expect(TitleLogoService.tmdbRefFor(item), (id: 7, isTv: true));
    });

    test('no TMDB id at all gives null (title search instead)', () {
      final item = MediaItem(
        id: 'al:1',
        title: 'Anime',
        url: 'zm://anime/al:1',
        type: ProviderType.anime,
        sourceId: 'zm',
      );
      expect(TitleLogoService.tmdbRefFor(item), isNull);
    });
  });

  test('a tv show with the flag dropped gets its own logo, not the movie '
      "with the same TMDB id (The Mentalist showed Le Mans' logo)", () async {
    expect(await service.logoFor(_mentalist()), _mentalistLogo);
    expect(adapter.requests, ['/3/tv/5920/images']);
  });

  test('the movie with that id still gets its own logo', () async {
    expect(await service.logoFor(_leMans()), _leMansLogo);
    expect(adapter.requests, ['/3/movie/5920/images']);
  });

  test('a wrong entry cached earlier under the movie key is not served '
      'for the series', () async {
    // What the bad build left on disk: the series looked up as movie 5920.
    await Hive.box<String>('logo_cache').put('id:5920:false', _leMansLogo);
    expect(service.cachedLogoFor(_mentalist()), isNull);
    expect(await service.logoFor(_mentalist()), _mentalistLogo);
    expect(service.cachedLogoFor(_mentalist()), _mentalistLogo);
  });

  test('the hero backdrop uses the same tv namespace', () async {
    expect(
      await service.bannerFor(_mentalist()),
      'https://image.tmdb.org/t/p/original/mentalist-backdrop.jpg',
    );
    expect(
      service.cachedBannerFor(_mentalist()),
      'https://image.tmdb.org/t/p/original/mentalist-backdrop.jpg',
    );
    expect(service.cachedBannerFor(_leMans()), isNull);
  });

  test('card pictures key the series and the movie apart', () {
    expect(TmdbPosterService.keyFor(_mentalist()), 'tv:5920');
    expect(TmdbPosterService.keyFor(_leMans()), 'movie:5920');
  });
}
