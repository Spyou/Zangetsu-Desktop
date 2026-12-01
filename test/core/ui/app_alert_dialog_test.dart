import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/di/injector.dart';
import 'package:watch_app/core/ui/app_alert_dialog.dart';
import 'package:watch_app/core/ui/desktop_focusable.dart';

/// AppAlertDialog backs app dialogs on Windows; its actions draw their own
/// outline instead of the DesktopFocusable shading.
void main() {
  setUp(() {
  });

  tearDown(sl.reset);

  testWidgets(
    'dialog actions draw their own outline and skip DesktopFocusable shading',
    (tester) async {
      await tester.binding.setSurfaceSize(const Size(1280, 720));
      addTearDown(() => tester.binding.setSurfaceSize(null));

      await tester.pumpWidget(
        MaterialApp(
          home: Builder(
            builder: (context) => Scaffold(
              body: TextButton(
                onPressed: () {
                  showAppAlertDialog<void>(
                    context,
                    title: 'Restore complete',
                    body: const Text('Library restored'),
                    actions: const [
                      AppAlertAction(label: 'Cancel', onTap: _noop),
                      AppAlertAction(
                        label: 'OK',
                        primary: true,
                        autofocus: true,
                        onTap: _noop,
                      ),
                    ],
                  );
                },
                child: const Text('Open'),
              ),
            ),
          ),
        ),
      );
      await tester.tap(find.text('Open'));
      await tester.pumpAndSettle();

      final actions = tester
          .widgetList<DesktopFocusable>(find.byType(DesktopFocusable))
          .where((w) => w.semanticLabel == 'Cancel' || w.semanticLabel == 'OK')
          .toList();
      expect(actions, hasLength(2));
      for (final action in actions) {
        expect(action.variant, DesktopFocusVariant.none);
      }
    },
  );
}

void _noop() {}
