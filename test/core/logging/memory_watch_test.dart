import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/core/desktop/desktop_process_memory.dart';
import 'package:watch_app/core/logging/app_logger.dart';
import 'package:watch_app/core/logging/memory_watch.dart';
import 'package:watch_app/core/logging/open_players.dart';

const mb = 1 << 20;

MemorySample at(int app, {Map<String, int> engines = const {}, int live = 0}) =>
    MemorySample(
      app: app * mb,
      programs: {for (final e in engines.entries) e.key: e.value * mb},
      liveImages: live,
    );

void main() {
  const second = Duration(seconds: 1);

  test('small wobbles stay quiet, a real rise or drop is written', () {
    final moves = MemoryMoves();
    expect(moves.shouldWrite(at(400), Duration.zero), isTrue);
    moves.line(at(400), Duration.zero);
    expect(moves.shouldWrite(at(405), second), isFalse);
    expect(moves.shouldWrite(at(412), second), isTrue);
    expect(moves.shouldWrite(at(388), second), isTrue);
  });

  test('a slow climb is measured from the last line, so it is not missed', () {
    final moves = MemoryMoves()..line(at(400), Duration.zero);
    expect(moves.shouldWrite(at(404), second), isFalse);
    expect(moves.shouldWrite(at(408), second * 2), isFalse);
    expect(moves.shouldWrite(at(412), second * 3), isTrue);
  });

  test('a quiet app still gets a line every minute', () {
    final moves = MemoryMoves()..line(at(400), Duration.zero);
    expect(moves.shouldWrite(at(400), const Duration(seconds: 59)), isFalse);
    expect(moves.shouldWrite(at(400), const Duration(seconds: 60)), isTrue);
  });

  test('a climb to 7 GB stays far below the log limit', () {
    final moves = MemoryMoves();
    var lines = 0;
    for (var i = 0; i < 7000; i++) {
      if (!moves.shouldWrite(at(200 + i), Duration.zero)) continue;
      moves.line(at(200 + i), Duration.zero);
      lines++;
    }
    expect(lines, inInclusiveRange(50, 400));
  });

  test('engines are written when they start, grow and stop', () {
    final moves = MemoryMoves()..line(at(400), Duration.zero);
    final started = at(400, engines: {'CloudStream engine': 80});
    expect(moves.shouldWrite(started, second), isTrue);
    expect(moves.line(started, second), contains('80 MB started'));
    final grown = at(400, engines: {'CloudStream engine': 900});
    expect(moves.shouldWrite(grown, second), isTrue);
    expect(moves.line(grown, second), contains('900 MB (+820)'));
    expect(moves.shouldWrite(at(400), second), isTrue);
    expect(moves.line(at(400), second), contains('engine stopped (-900)'));
  });

  test('the line says what changed and what was going on', () {
    final moves = MemoryMoves()..line(at(400, live: 100), Duration.zero);
    final line = moves.line(
      at(460, live: 140),
      second,
      players: [('page trailer', 32 * mb), ('episode', null)],
      place: 'tab home pages 2',
      after: '[detail] load start',
    );
    expect(line, contains('app 460 MB (+60)'));
    expect(line, contains('140 in use (+40)'));
    expect(line, contains('players 2: page trailer 32 MB, episode'));
    expect(line, contains('tab home pages 2'));
    expect(line, contains('after: [detail] load start'));
  });

  test('reads the held video from mpv', () {
    expect(
      OpenPlayers.heldBytes('{"eof":false,"total-bytes":145456,"ranges":[]}'),
      145456,
    );
    expect(OpenPlayers.heldBytes(''), isNull);
    expect(OpenPlayers.heldBytes('not json'), isNull);
  });

  test('finds programs started by programs, and survives a loop', () {
    final found = descendantsOf(10, {
      10: (99, 'Zangetsu'),
      11: (10, 'javaw'),
      12: (11, 'helper'),
      13: (1, 'other'),
      99: (12, 'reused id'),
    });
    expect(found, {11: 'javaw', 12: 'helper', 99: 'reused id'});
  });

  test('the memory log is sent with the normal log', () async {
    final dir = await Directory.systemTemp.createTemp('memlog');
    addTearDown(() {
      AppLogger.instance.clearForTest();
      AppLogger.memory.clearForTest();
      return dir.delete(recursive: true);
    });
    AppLogger.instance.clearForTest();
    AppLogger.memory.clearForTest();
    AppLogger.instance.log('normal line');
    expect(AppLogger.instance.report, AppLogger.instance.contents);
    AppLogger.memory.log('[memory] app 400 MB');
    expect(AppLogger.instance.contents, isNot(contains('[memory]')));
    expect(AppLogger.instance.report, contains('normal line'));
    expect(AppLogger.instance.report, contains('[memory] app 400 MB'));
  });
}
