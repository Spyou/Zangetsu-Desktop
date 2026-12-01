import 'dart:convert';

import 'package:dio/dio.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/models/provider_info.dart';
import 'package:watch_app/core/trailer/trailer_service.dart';

/// Fake TMDB: a name search that would land on the wrong title (a movie),
/// and per-title `/videos` lists.
class _Adapter implements HttpClientAdapter {
  final requests = <String>[];

  @override
  Future<ResponseBody> fetch(RequestOptions options, _, _) async {
    final path = options.uri.path;
    requests.add(path);
    final body = switch (path) {
      '/3/search/multi' => {
        'results': [
          {'id': 1, 'media_type': 'movie', 'release_date': '2008-01-01'},
        ],
      },
      '/3/tv/5920/videos' => {
        'results': [
          {'key': 'bts', 'site': 'YouTube', 'type': 'Behind the Scenes'},
          {'key': 'fan', 'site': 'YouTube', 'type': 'Trailer', 'official': false},
          {'key': 'vimeo', 'site': 'Vimeo', 'type': 'Trailer'},
          {'key': 'main', 'site': 'YouTube', 'type': 'Trailer', 'official': true},
          {'key': 'teaser', 'site': 'YouTube', 'type': 'Teaser'},
        ],
      },
      '/3/movie/1/videos' => {
        'results': [
          {'key': 'wrong-title', 'site': 'YouTube', 'type': 'Trailer'},
        ],
      },
      _ => throw UnsupportedError('unexpected path $path'),
    };
    return ResponseBody.fromString(
      jsonEncode(body),
      200,
      headers: {
        'content-type': ['application/json'],
      },
    );
  }

  @override
  void close({bool force = false}) {}
}

void main() {
  test('ranks official trailers, then fan trailers, teasers, the rest; '
      'YouTube only', () {
    final keys = TrailerService.rankTmdbVideos([
      {'key': 'clip', 'site': 'YouTube', 'type': 'Clip'},
      {'key': 'teaser', 'site': 'YouTube', 'type': 'Teaser'},
      {'key': 'fan', 'site': 'YouTube', 'type': 'Trailer', 'official': false},
      {'key': 'vimeo', 'site': 'Vimeo', 'type': 'Trailer'},
      {'key': 'main', 'site': 'YouTube', 'type': 'Trailer', 'official': true},
      {'key': '', 'site': 'YouTube', 'type': 'Trailer'},
    ]);
    expect(keys, ['main', 'fan', 'teaser', 'clip']);
    expect(TrailerService.rankTmdbVideos(null), isEmpty);
  });

  test('a known TMDB tv id fetches that title\'s videos, no name search, '
      'and keeps the runners-up for the hero', () async {
    final adapter = _Adapter();
    final service = TrailerService(Dio()..httpClientAdapter = adapter);
    final id = await service.youtubeId(
      title: 'The Mentalist',
      type: ProviderType.movie,
      year: '2008',
      tmdbId: 5920,
      tmdbIsTv: true,
    );
    expect(id, 'main');
    expect(adapter.requests, ['/3/tv/5920/videos']);
    expect(service.candidatesFor('main'), ['main', 'fan', 'teaser', 'bts']);
  });

  test('without an id it still searches by name', () async {
    final adapter = _Adapter();
    final service = TrailerService(Dio()..httpClientAdapter = adapter);
    final id = await service.youtubeId(
      title: 'Some Title',
      type: ProviderType.movie,
    );
    expect(id, 'wrong-title');
    expect(adapter.requests, ['/3/search/multi', '/3/movie/1/videos']);
  });

  test('an id with no ranked list is its own only candidate', () {
    final service = TrailerService(Dio());
    expect(service.candidatesFor('abc'), ['abc']);
  });
}
