import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/features/sources/sources_desktop_kit.dart';

/// The bundled Flutter keeps a SnackBar with an action on screen until it is
/// tapped unless `persist: false` is passed. The 'Update all' summary has a
/// Details action and must still close by itself after its 10 s duration.
void main() {
  testWidgets('update-all summary with Details closes by itself',
      (tester) async {
    final messengerKey = GlobalKey<ScaffoldMessengerState>();
    await tester.pumpWidget(MaterialApp(
      scaffoldMessengerKey: messengerKey,
      home: const Scaffold(body: SizedBox()),
    ));

    showUpdateAllSummary(
      messengerKey.currentState!,
      total: 5,
      done: 3,
      failures: const [
        ExtensionUpdateFailure(name: 'A', reason: 'timeout'),
        ExtensionUpdateFailure(name: 'B', reason: 'timeout'),
      ],
      successText: 'All updated',
    );
    await tester.pumpAndSettle();
    expect(find.byType(SnackBar), findsOneWidget);
    expect(find.byType(SnackBarAction), findsOneWidget);

    // Still up just before the duration runs out.
    await tester.pump(const Duration(seconds: 9));
    expect(find.byType(SnackBar), findsOneWidget);

    // Gone once the 10 s duration (plus the exit animation) has passed.
    await tester.pump(const Duration(seconds: 2));
    await tester.pumpAndSettle();
    expect(find.byType(SnackBar), findsNothing);
  });
}
