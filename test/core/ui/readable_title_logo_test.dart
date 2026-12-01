import 'dart:async';

import 'package:dio/dio.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/di/injector.dart';
import 'package:watch_app/core/metadata/logo_tone.dart';
import 'package:watch_app/core/metadata/title_logo_service.dart';
import 'package:watch_app/core/ui/readable_title_logo.dart';

/// Logo service whose tones are set by the test: [cached] answers at once,
/// [pending] answers [toneFor] when the test completes it.
class _Tones extends TitleLogoService {
  _Tones() : super(Dio());
  final Map<String, LogoTone> cached = {};
  final Map<String, Completer<LogoTone>> pending = {};

  @override
  LogoTone? cachedToneFor(String url) => cached[url];

  @override
  Future<LogoTone> toneFor(String url) =>
      (pending[url] ??= Completer<LogoTone>()).future;
}

const _logoKey = Key('logo');

/// The logo stand-in the wrapper draws.
Widget _logo(String url) => MaterialApp(
  home: ReadableTitleLogo(
    url: url,
    child: const SizedBox(key: _logoKey, width: 120, height: 30),
  ),
);

/// The colour filter applied above the logo, or null when none is.
ColorFilter? _filter(WidgetTester tester) {
  final f = find.ancestor(
    of: find.byKey(_logoKey),
    matching: find.byType(ColorFiltered),
  );
  return f.evaluate().isEmpty
      ? null
      : tester.widget<ColorFiltered>(f).colorFilter;
}

/// The opacity the logo is drawn at.
double _opacity(WidgetTester tester) {
  final f = find.ancestor(
    of: find.byKey(_logoKey),
    matching: find.byType(Opacity),
  );
  return f.evaluate().isEmpty ? 1 : tester.widget<Opacity>(f).opacity;
}

void main() {
  late _Tones tones;

  setUp(() {
    tones = _Tones();
    sl.registerSingleton<TitleLogoService>(tones);
  });

  tearDown(() => sl.reset());

  testWidgets('a dark logo is drawn recoloured to white', (tester) async {
    tones.cached['dark.png'] = LogoTone.dark;
    await tester.pumpWidget(_logo('dark.png'));
    expect(_filter(tester), ReadableTitleLogo.whiten);
    expect(_opacity(tester), 1);
  });

  testWidgets('a light logo is drawn as it is', (tester) async {
    tones.cached['light.png'] = LogoTone.light;
    await tester.pumpWidget(_logo('light.png'));
    expect(_filter(tester), isNull);
  });

  testWidgets('an unmeasured logo stays hidden until measured, then turns '
      'white if dark — no black flash', (tester) async {
    await tester.pumpWidget(_logo('new.png'));
    expect(_opacity(tester), 0);
    tones.pending['new.png']!.complete(LogoTone.dark);
    await tester.pump();
    expect(_opacity(tester), 1);
    expect(_filter(tester), ReadableTitleLogo.whiten);
  });

  testWidgets('a logo that cannot be measured is shown as it is', (
    tester,
  ) async {
    await tester.pumpWidget(_logo('broken.png'));
    tones.pending['broken.png']!.complete(LogoTone.unknown);
    await tester.pump();
    expect(_opacity(tester), 1);
    expect(_filter(tester), isNull);
  });

  testWidgets('without a logo service the logo is shown as it is', (
    tester,
  ) async {
    await sl.reset();
    await tester.pumpWidget(_logo('any.png'));
    expect(_opacity(tester), 1);
    expect(_filter(tester), isNull);
  });
}
