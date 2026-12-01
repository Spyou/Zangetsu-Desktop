import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/desktop/extension_load_failures.dart';
import 'package:watch_app/core/desktop/extension_runtime.dart';
import 'package:watch_app/core/di/injector.dart';
import 'package:watch_app/core/mihon/mihon_manager.dart';
import 'package:watch_app/core/mihon/mihon_provider.dart';
import 'package:watch_app/core/provider/base_provider.dart';
import 'package:watch_app/core/provider/cloudstream_provider.dart';
import 'package:watch_app/core/provider/provider_manager.dart';
import 'package:watch_app/core/provider/provider_registry.dart';
import 'package:watch_app/core/provider/provider_repo_registry.dart';
import 'package:watch_app/core/state/active_source_cubit.dart';
import 'package:watch_app/core/ui/desktop_settings_surface.dart';
import 'package:watch_app/features/sources/installed_source_count.dart';
import 'package:watch_app/features/sources/providers_hub_screen.dart';

// The shared installed-source count behind the Providers hub header and the
// Settings "Providers" row: it counts every ecosystem (not just the built-in
// Zangetsu registry) and its Listenable fires when a manager changes.

/// Empty Zangetsu registry: the user has no built-in JS providers.
class _Registry implements ProviderRegistry {
  @override
  List<ProviderRegistryEntry> getAll() => [];
  @override
  noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

/// Empty repo manifest (no fetch, no Hive).
class _Repos implements ProviderReposRegistry {
  @override
  List<ProviderRepo> getAll() => [];
  @override
  noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

/// Stand-in Aniyomi extension; only counted, never called.
class _AniSource implements BaseProvider {
  @override
  noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

/// Stand-in Mihon extension; only counted, never called.
class _MihonSource implements MihonProvider {
  @override
  noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

/// Aniyomi manager with a settable number of installed extensions.
class _Aniyomi extends AniyomiManager {
  int count = 0;

  @override
  List<BaseProvider> get all => [for (var i = 0; i < count; i++) _AniSource()];

  /// Installs/removes extensions and tells listeners, like a real install.
  void setCount(int value) {
    count = value;
    notifyListeners();
  }
}

/// Mihon manager with a fixed number of installed extensions.
class _Mihon extends MihonManager {
  _Mihon(this.count);
  final int count;

  @override
  List<MihonProvider> get all => [
    for (var i = 0; i < count; i++) _MihonSource(),
  ];
}

/// Matches the hub header's count text ("N installed sources" or
/// "N sources ready") for exactly [n].
RegExp _header(int n) => RegExp('\\b$n (installed sources|sources ready)');

void main() {
  late _Aniyomi aniyomi;

  setUp(() {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    DesktopExtensionRuntime.debugAvailableOverride = true;
    aniyomi = _Aniyomi()..count = 3;
    sl.registerSingleton<ProviderRegistry>(_Registry());
    sl.registerSingleton<ProviderReposRegistry>(_Repos());
    sl.registerSingleton<CloudStreamManager>(CloudStreamManager());
    sl.registerSingleton<AniyomiManager>(aniyomi);
    sl.registerSingleton<MihonManager>(_Mihon(8));
    sl.registerSingleton<ActiveSourceCubit>(ActiveSourceCubit(fallback: ''));
    ExtensionLoadFailures.debugReset();
  });

  tearDown(() async {
    debugDefaultTargetPlatformOverride = null;
    DesktopExtensionRuntime.debugAvailableOverride = null;
    ExtensionLoadFailures.debugReset();
    await sl<ActiveSourceCubit>().close();
    sl<CloudStreamManager>().dispose();
    aniyomi.dispose();
    sl<MihonManager>().dispose();
    await sl.reset();
  });

  test('counts every ecosystem, not only the empty Zangetsu registry', () {
    // 0 Zangetsu + 3 Aniyomi + 8 Mihon: the old Settings row showed 0 here.
    expect(installedSourceCount(), 11);
  });

  test('the listenable fires when a manager changes', () {
    var fired = 0;
    final listenable = installedSourcesListenable();
    void onChange() => fired++;
    listenable.addListener(onChange);
    aniyomi.setCount(4);
    expect(fired, 1);
    expect(installedSourceCount(), 12);
    listenable.removeListener(onChange);
  });

  testWidgets('the hub header shows the same shared count and updates live', (
    tester,
  ) async {
    await tester.binding.setSurfaceSize(const Size(1000, 1400));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    await tester.pumpWidget(
      const MaterialApp(
        home: DesktopSettingsScope(child: ProvidersHubScreen()),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.textContaining(_header(11)), findsWidgets);

    aniyomi.setCount(5);
    await tester.pumpAndSettle();
    expect(find.textContaining(_header(13)), findsWidgets);
    expect(tester.takeException(), isNull);
    // Widget tests must reset the platform override inside the test body.
    debugDefaultTargetPlatformOverride = null;
  });
}
