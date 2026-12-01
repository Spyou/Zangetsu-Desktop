import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/ui/desktop_focusable.dart';

void main() {
  // Mouse/touch support: a physical tap must trigger the same action as the
  // Enter key — this proves the pointer path is wired.
  testWidgets('DesktopFocusable fires onTap on a physical touch tap', (tester) async {
    var taps = 0;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: Center(
            child: DesktopFocusable(
              onTap: () => taps++,
              child: const SizedBox(width: 120, height: 120),
            ),
          ),
        ),
      ),
    );

    await tester.tap(find.byType(DesktopFocusable));
    await tester.pump();

    expect(taps, 1);
  });
}
