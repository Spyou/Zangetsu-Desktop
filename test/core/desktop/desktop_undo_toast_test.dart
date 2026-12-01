import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/desktop/desktop_undo_toast.dart';
import 'package:watch_app/l10n/app_localizations.dart';

/// Finds the Windows undo toast's pill.
final _toast = find.byKey(const ValueKey('desktop-undo-toast'));

/// The match-saved text from the bug report.
const _message = 'Saved. Matched to MovieBox now.';

/// A tiny app whose "go" button shows an undo toast through [show].
Widget _app(void Function(BuildContext) show) => MaterialApp(
  localizationsDelegates: AppLocalizations.localizationsDelegates,
  supportedLocales: AppLocalizations.supportedLocales,
  home: Scaffold(
    body: Builder(
      builder: (context) => TextButton(
        onPressed: () => show(context),
        child: const Text('go'),
      ),
    ),
  ),
);

void main() {
  testWidgets(
    'Windows: the match-saved toast goes away by itself after its duration',
    (tester) async {
      var expired = 0;
      var undone = 0;
      await tester.pumpWidget(
        _app(
          (context) => showUndoToast(
            context,
            message: _message,
            onUndo: () => undone++,
            onExpired: () => expired++,
          ),
        ),
      );
      await tester.tap(find.text('go'));
      await tester.pump();
      expect(_toast, findsOneWidget);
      // Still up just before the default 6 s...
      await tester.pump(const Duration(seconds: 5));
      expect(_toast, findsOneWidget);
      // ...and gone right after, counted as expired (not undone).
      await tester.pump(const Duration(seconds: 2));
      expect(_toast, findsNothing);
      expect((expired, undone), (1, 0));
    },
    variant: TargetPlatformVariant.only(TargetPlatform.windows),
  );

  testWidgets(
    'Windows: × closes the toast and Undo still undoes',
    (tester) async {
      var expired = 0;
      var undone = 0;
      await tester.pumpWidget(
        _app(
          (context) => showUndoToast(
            context,
            message: _message,
            onUndo: () => undone++,
            onExpired: () => expired++,
          ),
        ),
      );
      await tester.tap(find.text('go'));
      await tester.pump();
      await tester.tap(find.byIcon(Icons.close_rounded));
      await tester.pump();
      expect(_toast, findsNothing);
      expect((expired, undone), (1, 0));

      await tester.tap(find.text('go'));
      await tester.pump();
      await tester.tap(find.text('Undo'));
      await tester.pump();
      expect(_toast, findsNothing);
      expect((expired, undone), (1, 1));
      // No late timer brings anything back or fires twice.
      await tester.pump(const Duration(seconds: 7));
      expect((expired, undone), (1, 1));
    },
    variant: TargetPlatformVariant.only(TargetPlatform.windows),
  );

  testWidgets(
    'SnackBar fallback with Undo leaves by itself after its duration',
    (tester) async {
      var expired = 0;
      await tester.pumpWidget(
        _app(
          (context) => showUndoToast(
            context,
            message: _message,
            onUndo: () {},
            onExpired: () => expired++,
          ),
        ),
      );
      await tester.tap(find.text('go'));
      await tester.pumpAndSettle();
      expect(find.byType(SnackBar), findsOneWidget);
      await tester.pump(const Duration(seconds: 7));
      await tester.pumpAndSettle();
      expect(find.byType(SnackBar), findsNothing);
      expect(expired, 1);
    },
    variant: TargetPlatformVariant.only(TargetPlatform.android),
  );
}
