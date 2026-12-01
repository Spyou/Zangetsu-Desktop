import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:image/image.dart' as img;
import 'package:watch_app/features/profiles/profile_image_crop_math.dart';
import 'package:watch_app/features/profiles/profile_image_cropper.dart';

/// Widget tests for the profile picture cropper dialog: it opens, the slider
/// zooms, Save returns bytes of the output size and Cancel returns null.
void main() {
  /// An 800x400 PNG with a horizontal colour ramp.
  Uint8List samplePng() {
    final image = img.Image(width: 800, height: 400);
    for (var y = 0; y < 400; y++) {
      for (var x = 0; x < 800; x++) {
        image.setPixelRgb(x, y, x * 255 ~/ 800, y * 255 ~/ 400, 128);
      }
    }
    return Uint8List.fromList(img.encodePng(image));
  }

  /// Opens the dialog for [kind] over a bare app. The returned record's
  /// `result()` reads what the dialog popped with, `done()` whether it did.
  Future<({Uint8List? Function() result, bool Function() done})> open(
    WidgetTester tester,
    ProfileImageCropKind kind,
  ) async {
    tester.view.physicalSize = const Size(1400, 1000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final bytes = samplePng();
    final picture = (await tester.runAsync(
      () => decodeProfileCropPreview(bytes),
    ))!;
    addTearDown(picture.dispose);
    Uint8List? popped;
    var finished = false;
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (context) => Center(
            child: TextButton(
              onPressed: () =>
                  showDialog<Uint8List>(
                    context: context,
                    builder: (_) => ProfileImageCropperDialog(
                      bytes: bytes,
                      picture: picture,
                      kind: kind,
                    ),
                  ).then((value) {
                    popped = value;
                    finished = true;
                  }),
              child: const Text('open'),
            ),
          ),
        ),
      ),
    );
    await tester.tap(find.text('open'));
    await tester.pumpAndSettle();
    return (result: () => popped, done: () => finished);
  }

  /// Lets the background crop isolate finish, pumping between waits.
  Future<void> waitFor(WidgetTester tester, bool Function() done) async {
    for (var i = 0; i < 100 && !done(); i++) {
      await tester.runAsync(
        () => Future<void>.delayed(const Duration(milliseconds: 50)),
      );
      await tester.pump();
    }
  }

  testWidgets('banner: opens, slider zooms, Save returns 1500x556 bytes', (
    tester,
  ) async {
    final dialog = await open(tester, ProfileImageCropKind.banner);
    expect(find.text('Adjust cover'), findsOneWidget);

    final before = tester.getSize(find.byType(RawImage));
    await tester.drag(
      find.byKey(const ValueKey('profile-crop-zoom')),
      const Offset(200, 0),
    );
    await tester.pumpAndSettle();
    final after = tester.getSize(find.byType(RawImage));
    expect(after.width, greaterThan(before.width * 1.5));

    // Reset goes back to the starting zoom.
    await tester.tap(find.byKey(const ValueKey('profile-crop-reset')));
    await tester.pumpAndSettle();
    expect(tester.getSize(find.byType(RawImage)).width, before.width);

    await tester.tap(find.byKey(const ValueKey('profile-crop-save')));
    await tester.pump();
    await waitFor(tester, dialog.done);
    await tester.pumpAndSettle();

    final out = dialog.result();
    expect(out, isNotNull);
    final decoded = img.decodeImage(out!)!;
    expect(decoded.width, 1500);
    expect(decoded.height, 556);
    expect(find.text('Adjust cover'), findsNothing);
  });

  testWidgets('avatar: Save returns a 512x512 PNG', (tester) async {
    final dialog = await open(tester, ProfileImageCropKind.avatar);
    expect(find.text('Adjust avatar'), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('profile-crop-save')));
    await tester.pump();
    await waitFor(tester, dialog.done);
    await tester.pumpAndSettle();
    final out = dialog.result()!;
    final decoded = img.decodePng(out)!;
    expect(decoded.width, 512);
    expect(decoded.height, 512);
  });

  testWidgets('Cancel returns null', (tester) async {
    final dialog = await open(tester, ProfileImageCropKind.avatar);
    await tester.tap(find.byKey(const ValueKey('profile-crop-cancel')));
    await tester.pumpAndSettle();
    expect(dialog.done(), isTrue);
    expect(dialog.result(), isNull);
  });

  testWidgets('GIF files skip the cropper and come back unchanged', (
    tester,
  ) async {
    final gif = Uint8List.fromList(
      img.encodeGif(img.Image(width: 4, height: 4)),
    );
    late BuildContext ctx;
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (context) {
            ctx = context;
            return const SizedBox();
          },
        ),
      ),
    );
    final out = await cropProfileImageForUpload(
      ctx,
      gif,
      ProfileImageCropKind.avatar,
    );
    expect(identical(out, gif), isTrue);
    expect(find.byType(ProfileImageCropperDialog), findsNothing);
  });

  testWidgets('preview decode returns null for junk bytes', (tester) async {
    final image = await tester.runAsync<ui.Image?>(
      () => decodeProfileCropPreview(Uint8List.fromList([1, 2, 3])),
    );
    expect(image, isNull);
  });
}
