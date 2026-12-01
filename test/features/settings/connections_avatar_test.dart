import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:get_it/get_it.dart';
import 'package:watch_app/core/anilist/anilist_service.dart';
import 'package:watch_app/core/tracker/mal_service.dart';
import 'package:watch_app/core/tracker/mangabaka_service.dart';
import 'package:watch_app/core/tracker/simkl_service.dart';
import 'package:watch_app/core/ui/desktop_settings_surface.dart';
import 'package:watch_app/features/settings/settings_screen.dart';
import 'package:watch_app/features/settings/tracker_settings_screen.dart';
import 'package:watch_app/l10n/app_localizations.dart';

/// What the Connections page reads of a tracker. Each stub chooses whether
/// it is signed in and which cached account picture it has. Nothing here
/// talks to a service.
mixin _FakeAccount on ChangeNotifier {
  bool connected = false;
  String? avatar;
  bool get isConnected => connected;
  String? get viewerName => connected ? 'someone' : null;
  String? get viewerAvatar => avatar;
  bool get autoSync => true;
  set autoSync(bool value) {}
}

class _AniList extends ChangeNotifier
    with _FakeAccount
    implements AniListService {
  @override
  String get displayName => 'AniList';
  @override
  noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

class _Mal extends ChangeNotifier with _FakeAccount implements MalService {
  @override
  String get displayName => 'MyAnimeList';
  @override
  noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

class _Simkl extends ChangeNotifier with _FakeAccount implements SimklService {
  @override
  String get displayName => 'Simkl';
  @override
  noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

class _MangaBaka extends ChangeNotifier
    with _FakeAccount
    implements MangaBakaService {
  @override
  String get displayName => 'MangaBaka';
  @override
  noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

/// Connections rows: a connected tracker shows its account picture (or the
/// service's initial when it has none) before the sync icon; a disconnected
/// tracker keeps the plain sync icon with no picture.
void main() {
  final sl = GetIt.instance;

  tearDown(() async => sl.reset());

  testWidgets('connected rows show the account avatar, disconnected do not', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    // AniList: connected with a cached picture. MyAnimeList: connected but
    // the account has no picture (falls back to the initial). Simkl and
    // MangaBaka: not connected.
    final anilist = _AniList()
      ..connected = true
      ..avatar = 'https://example.invalid/a.png';
    final mal = _Mal()..connected = true;
    sl
      ..registerSingleton<AniListService>(anilist)
      ..registerSingleton<MalService>(mal)
      ..registerSingleton<SimklService>(_Simkl())
      ..registerSingleton<MangaBakaService>(_MangaBaka());

    await tester.pumpWidget(
      const MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: DesktopSettingsScope(child: ConnectionsScreen()),
      ),
    );
    await tester.pump();

    Finder avatarIn(String name) => find.descendant(
      of: find.byKey(ValueKey('connection-leading-$name')),
      matching: find.byType(TrackerAccountAvatar),
    );

    // Connected: the leading holds the avatar and the sync icon after it.
    expect(avatarIn('AniList'), findsOneWidget);
    expect(avatarIn('MyAnimeList'), findsOneWidget);
    expect(
      find.descendant(
        of: find.byKey(const ValueKey('connection-leading-AniList')),
        matching: find.byIcon(Icons.sync_alt_rounded),
      ),
      findsOneWidget,
    );
    // The icon sits to the right of the picture.
    expect(
      tester.getCenter(avatarIn('AniList')).dx,
      lessThan(
        tester
            .getCenter(
              find.descendant(
                of: find.byKey(const ValueKey('connection-leading-AniList')),
                matching: find.byIcon(Icons.sync_alt_rounded),
              ),
            )
            .dx,
      ),
    );
    // MyAnimeList has no picture: the service initial stands in.
    expect(
      find.descendant(of: avatarIn('MyAnimeList'), matching: find.text('M')),
      findsOneWidget,
    );

    // Disconnected: no avatar and no custom leading, just today's icon.
    expect(find.byKey(const ValueKey('connection-leading-Simkl')), findsNothing);
    expect(
      find.byKey(const ValueKey('connection-leading-MangaBaka')),
      findsNothing,
    );
    expect(find.byType(TrackerAccountAvatar), findsNWidgets(2));
    // Four rows still carry a sync icon each.
    expect(find.byIcon(Icons.sync_alt_rounded), findsNWidgets(4));

    debugDefaultTargetPlatformOverride = null;
  });
}
