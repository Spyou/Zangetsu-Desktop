import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/ui/desktop_settings_surface.dart';

/// Regression: Settings > Sources > Providers on Windows. Clicking a row
/// (Zangetsu, Stremio, CloudStream) and coming back left that row lit until
/// the mouse crossed it again; each visit added one more lit row.
///
/// The settings workspace pushes its pages as a fading PageRouteBuilder; the
/// hub then opens the ecosystem page as a MaterialPageRoute. That route has a
/// delegated (zoom) transition the page below does not, so Flutter wraps the
/// covered page in it while it is covered and unwraps it on return. Both
/// times the page subtree is moved (GlobalKey reparent), which deactivates
/// the row's InkWell and throws away its hover highlight while the pointer is
/// still on the row. The pointer exit that follows then never reached
/// InkWell.onHover, so the row kept its hover fill.
void main() {
  /// Alpha of the fill painted behind the row titled [title] (0 = not lit).
  double fillAlpha(WidgetTester tester, String title) {
    final container = tester.widget<AnimatedContainer>(
      find
          .ancestor(
            of: find.text(title),
            matching: find.byType(AnimatedContainer),
          )
          .first,
    );
    final color = (container.decoration as BoxDecoration?)?.color;
    return color?.a ?? 0;
  }

  testWidgets('a clicked row is not left lit after its page is closed', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    final inner = GlobalKey<NavigatorState>();
    // Same shape as the settings workspace: a nested pages-API navigator.
    await tester.pumpWidget(
      MaterialApp(
        home: Navigator(
          key: inner,
          pages: const [
            MaterialPage<void>(
              key: ValueKey('root'),
              child: Scaffold(body: Text('root')),
            ),
          ],
          onDidRemovePage: (_) {},
        ),
      ),
    );
    // A settings page, pushed the way _pushDesktopBuilder pushes it.
    inner.currentState!.push<void>(
      PageRouteBuilder<void>(
        pageBuilder: (context, animation, secondaryAnimation) => Scaffold(
          body: Builder(
            builder: (context) => Column(
              children: [
                for (final title in ['Zangetsu', 'Stremio'])
                  GraphiteSettingsControl(
                    icon: Icons.extension,
                    title: title,
                    // Opens the next page the way the Providers hub does.
                    onTap: () => Navigator.push(
                      context,
                      MaterialPageRoute<void>(
                        builder: (_) => Scaffold(body: Text('$title page')),
                      ),
                    ),
                  ),
              ],
            ),
          ),
        ),
        transitionDuration: const Duration(milliseconds: 220),
        reverseTransitionDuration: const Duration(milliseconds: 180),
        transitionsBuilder: (context, animation, secondaryAnimation, child) =>
            FadeTransition(opacity: animation, child: child),
      ),
    );
    await tester.pumpAndSettle();

    final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
    await mouse.addPointer(location: const Offset(790, 590));
    addTearDown(mouse.removePointer);
    await tester.pump();

    for (final title in ['Zangetsu', 'Stremio']) {
      // Hover lights the row.
      await mouse.moveTo(tester.getCenter(find.text(title)));
      await tester.pump();
      expect(fillAlpha(tester, title), greaterThan(0), reason: '$title hover');

      // Click opens its page; the mouse then leaves the row.
      await mouse.down(tester.getCenter(find.text(title)));
      await mouse.up();
      await tester.pumpAndSettle();
      expect(find.text('$title page'), findsOneWidget);
      await mouse.moveTo(const Offset(790, 590));
      await tester.pump();

      // Back: no row is lit, since the mouse is over none of them.
      inner.currentState!.pop();
      await tester.pumpAndSettle();
      for (final row in ['Zangetsu', 'Stremio']) {
        expect(fillAlpha(tester, row), 0, reason: '$row after $title back');
      }
    }

    // A real hover still lights the row and leaving it clears it.
    await mouse.moveTo(tester.getCenter(find.text('Zangetsu')));
    await tester.pump();
    expect(fillAlpha(tester, 'Zangetsu'), greaterThan(0));
    await mouse.moveTo(const Offset(790, 590));
    await tester.pump();
    expect(fillAlpha(tester, 'Zangetsu'), 0);
    // Reset before the framework checks its debug variables.
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('a row the mouse is still on after Back stays lit', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    final inner = GlobalKey<NavigatorState>();
    await tester.pumpWidget(
      MaterialApp(
        home: Navigator(
          key: inner,
          pages: const [
            MaterialPage<void>(
              key: ValueKey('root'),
              child: Scaffold(body: Text('root')),
            ),
          ],
          onDidRemovePage: (_) {},
        ),
      ),
    );
    inner.currentState!.push<void>(
      PageRouteBuilder<void>(
        pageBuilder: (context, animation, secondaryAnimation) => Scaffold(
          body: Builder(
            builder: (context) => GraphiteSettingsControl(
              icon: Icons.extension,
              title: 'Zangetsu',
              onTap: () => Navigator.push(
                context,
                MaterialPageRoute<void>(
                  builder: (_) => const Scaffold(body: Text('Zangetsu page')),
                ),
              ),
            ),
          ),
        ),
        transitionsBuilder: (context, animation, secondaryAnimation, child) =>
            FadeTransition(opacity: animation, child: child),
      ),
    );
    await tester.pumpAndSettle();

    final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
    final at = tester.getCenter(find.text('Zangetsu'));
    await mouse.addPointer(location: at);
    addTearDown(mouse.removePointer);
    await tester.pump();
    await mouse.down(at);
    await mouse.up();
    await tester.pumpAndSettle();
    // Back with the mouse never moved: it is over the row again.
    inner.currentState!.pop();
    await tester.pumpAndSettle();
    await mouse.moveTo(at + const Offset(1, 0));
    await tester.pump();
    expect(fillAlpha(tester, 'Zangetsu'), greaterThan(0));
    // Reset before the framework checks its debug variables.
    debugDefaultTargetPlatformOverride = null;
  });
}
