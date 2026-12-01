import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:dio/dio.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:hive/hive.dart';
import 'package:image/image.dart' as img;
import 'package:watch_app/core/metadata/logo_tone.dart';
import 'package:watch_app/core/metadata/title_logo_service.dart';
import 'package:watch_app/core/models/media_item.dart';
import 'package:watch_app/core/models/provider_info.dart';

const _w500 = 'https://image.tmdb.org/t/p/w500';

/// Your Lie in April's real TMDB logo list (tv 61663), trimmed: a Japanese
/// logo, then the English ones in TMDB's order — the best-voted English
/// logo is pure black, the same art in white comes later.
const _japanese = '/o8XjlqNkc6zMinDDRNWapEEzvwJ.png';
const _black = '/9WfeSgo7YaTTY5gJfzkdPwyS6j7.png';
const _white = '/eLddWxFE6B7t4DuHXkvXHK2oAOE.png';

/// Fake TMDB answering `/tv/61663/images` with [logos].
class _Adapter implements HttpClientAdapter {
  List<Map<String, Object?>> logos = [
    {'file_path': _japanese, 'iso_639_1': 'ja'},
    {'file_path': _black, 'iso_639_1': 'en'},
    {'file_path': _white, 'iso_639_1': 'en'},
  ];
  int imagesCalls = 0;

  @override
  Future<ResponseBody> fetch(RequestOptions options, _, _) async {
    final path = options.uri.path;
    if (path != '/3/tv/61663/images') {
      throw UnsupportedError('unexpected path $path');
    }
    imagesCalls++;
    return ResponseBody.fromString(
      jsonEncode({'logos': logos, 'backdrops': [], 'posters': []}),
      200,
      headers: {
        'content-type': ['application/json'],
      },
    );
  }

  @override
  void close({bool force = false}) {}
}

/// A small PNG logo in one [ink] colour on a transparent canvas.
Uint8List _png(int ink) {
  final image = img.Image(width: 40, height: 12, numChannels: 4);
  img.fill(image, color: img.ColorRgba8(0, 0, 0, 0));
  img.fillRect(
    image,
    x1: 4,
    y1: 3,
    x2: 36,
    y2: 9,
    color: img.ColorRgba8(ink, ink, ink, 255),
  );
  return Uint8List.fromList(img.encodePng(image));
}

MediaItem _yourLieInApril() => MediaItem(
  id: 'tmdb:61663',
  title: 'Your Lie in April',
  url: 'zm://tv/tmdb:61663',
  type: ProviderType.anime,
  sourceId: 'zm',
  tmdbId: 61663,
  tmdbIsTv: true,
);

void main() {
  late Directory temp;
  late _Adapter adapter;
  late List<String> measured;

  /// Logo bytes by url: the black logo and the Japanese one are black.
  Future<Uint8List?> bytes(String url) async {
    measured.add(url);
    return _png(url.endsWith(_white) ? 255 : 0);
  }

  TitleLogoService service({bool measure = true}) => TitleLogoService(
    Dio()..httpClientAdapter = adapter,
    logoBytes: measure ? bytes : null,
  );

  setUp(() async {
    temp = await Directory.systemTemp.createTemp('logo_readable');
    Hive.init(temp.path);
    await Hive.openBox<String>('logo_cache');
    await Hive.openBox<String>('tmdb_banner_cache_v4');
    adapter = _Adapter();
    measured = [];
  });

  tearDown(() async {
    await Hive.close();
    await temp.delete(recursive: true);
  });

  test('the white English logo is picked over the black one TMDB ranks '
      'first (Your Lie in April)', () async {
    final logos = service();
    expect(await logos.logoFor(_yourLieInApril()), '$_w500$_white');
    // English before the Japanese logo, black measured and passed over.
    expect(measured, ['$_w500$_black', '$_w500$_white']);
    expect(logos.cachedToneFor('$_w500$_white'), LogoTone.light);
    expect(logos.cachedToneFor('$_w500$_black'), LogoTone.dark);
  });

  test(
    'tones are cached: a restart neither re-measures nor re-fetches',
    () async {
      await service().logoFor(_yourLieInApril());
      measured.clear();
      final restarted = service();
      expect(await restarted.logoFor(_yourLieInApril()), '$_w500$_white');
      expect(restarted.cachedToneFor('$_w500$_white'), LogoTone.light);
      expect(measured, isEmpty);
      expect(adapter.imagesCalls, 1);
    },
  );

  test('with only dark logos the dark one is kept and marked dark, so the '
      'widget draws it white', () async {
    adapter.logos = [
      {'file_path': _black, 'iso_639_1': 'en'},
    ];
    final logos = service();
    expect(await logos.logoFor(_yourLieInApril()), '$_w500$_black');
    expect(await logos.toneFor('$_w500$_black'), LogoTone.dark);
  });

  test('a black logo cached before measuring existed is served at once and '
      'swapped for the light one in the background', () async {
    await Hive.box<String>('logo_cache').put('id:61663:true', '$_w500$_black');
    final logos = service();
    expect(await logos.logoFor(_yourLieInApril()), '$_w500$_black');
    // Let the background re-pick finish.
    for (
      var i = 0;
      i < 20 && logos.cachedLogoFor(_yourLieInApril()) == '$_w500$_black';
      i++
    ) {
      await Future<void>.delayed(const Duration(milliseconds: 20));
    }
    expect(logos.cachedLogoFor(_yourLieInApril()), '$_w500$_white');
  });

  test('a logo that cannot be loaded is unknown, not dark', () async {
    final logos = TitleLogoService(
      Dio()..httpClientAdapter = adapter,
      logoBytes: (_) async => throw const SocketException('offline'),
    );
    expect(await logos.toneFor('$_w500$_white'), LogoTone.unknown);
  });

  test('with measuring off, TMDB order is kept (English first)', () async {
    expect(
      await service(measure: false).logoFor(_yourLieInApril()),
      '$_w500$_black',
    );
    expect(measured, isEmpty);
  });
}
