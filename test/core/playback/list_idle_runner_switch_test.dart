import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:hive/hive.dart';
import 'package:watch_app/core/playback/list_idle_runner.dart';

/// The Interface "Move idle titles automatically" switch: off by default,
/// stored in the runner's prefs box, and off means the sweep moves nothing.
void main() {
  late Directory dir;

  setUp(() async {
    dir = await Directory.systemTemp.createTemp('list_idle_switch');
    Hive.init(dir.path);
    await ListIdleRunner.init();
  });

  tearDown(() async {
    await Hive.close();
    await dir.delete(recursive: true);
  });

  test('defaults to off, so a sweep moves nothing until it is turned on',
      () async {
    final runner = ListIdleRunner.instance;
    expect(runner.enabled, isFalse);
    expect(await runner.sweep(force: true), isEmpty);
  });

  test('turning it on and off again is saved', () async {
    final runner = ListIdleRunner.instance;
    await runner.setEnabled(true);
    expect(Hive.box(ListIdleRunner.prefsBox).get('enabled'), isTrue);
    expect(runner.enabled, isTrue);
    await runner.setEnabled(false);
    expect(Hive.box(ListIdleRunner.prefsBox).get('enabled'), isFalse);
    expect(runner.enabled, isFalse);
    expect(await runner.sweep(force: true), isEmpty);
  });
}
