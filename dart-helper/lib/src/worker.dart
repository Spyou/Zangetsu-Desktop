import 'dart:async';
import 'dart:io';
import 'dart:isolate';

import 'dart_runtime.dart';
import 'mangayomi_config.dart';
import 'models.dart';
import 'session_client.dart';

/// An error to report to the app: a short [type] it can act on, and a message.
class SourceError implements Exception {
  SourceError(this.type, this.message);

  final String type;
  final String message;
}

/// One source in its own isolate, so that a source stuck in a loop can be ended.
class SourceWorker {
  SourceWorker(this._start);

  final WorkerStart _start;
  Isolate? _isolate;
  SendPort? _commands;
  final List<ReceivePort> _ports = [];
  Completer<Object?>? _answer;
  Future<void> _queue = Future.value();

  /// Runs one call at a time. Past [limit] the source is ended, and the next
  /// call starts it again.
  Future<Object?> call(
    String operation,
    List<Object?> arguments,
    Map<String, Map<String, String>> sessions,
    Duration limit,
  ) {
    final result = _queue.then((_) async {
      final answer = _answer = Completer<Object?>();
      // A failed start must not be reported twice.
      answer.future.ignore();
      try {
        return await () async {
          await _ensureStarted();
          _commands!.send([operation, arguments, sessions]);
          return answer.future;
        }().timeout(limit);
      } on TimeoutException {
        stop();
        throw SourceError('Timeout', 'No answer in ${limit.inSeconds} seconds');
      }
    });
    _queue = result.then((_) {}, onError: (_) {});
    return result;
  }

  Future<void> _ensureStarted() async {
    if (_commands != null) return;
    final ready = Completer<SendPort>();
    ReceivePort listen(void Function(Object?) onMessage) {
      final port = ReceivePort()..listen(onMessage);
      _ports.add(port);
      return port;
    }

    final answers = listen((message) {
      if (message is SendPort) return ready.complete(message);
      final [ok as bool, value, type] = message as List;
      _finish(ok, value, type as String?);
    });
    final gone = listen((message) {
      stop();
      final reason = message is List ? '${message.first}' : 'The source ended';
      if (!ready.isCompleted) ready.completeError(SourceError('Crash', reason));
      _finish(false, reason, 'Crash');
    });
    _isolate = await Isolate.spawn(
      _run,
      (answers.sendPort, _start),
      onError: gone.sendPort,
      onExit: gone.sendPort,
    );
    _commands = await ready.future;
  }

  void _finish(bool ok, Object? value, String? type) {
    final answer = _answer;
    if (answer == null || answer.isCompleted) return;
    if (ok) {
      answer.complete(value);
    } else {
      answer.completeError(SourceError(type ?? 'Source', '$value'));
    }
  }

  void stop() {
    _isolate?.kill(priority: Isolate.immediate);
    _isolate = null;
    _commands = null;
    for (final port in _ports) {
      port.close();
    }
    _ports.clear();
  }
}

class WorkerStart {
  WorkerStart(this.source, this.code, this.preferences);

  final Map<String, dynamic> source;
  final String code;
  final Map<String, dynamic> preferences;
}

Future<void> _run((SendPort, WorkerStart) start) => runZoned(
  () => _serve(start.$1, start.$2),
  // Only answers may go to standard output.
  zoneSpecification: ZoneSpecification(
    print: (_, _, _, line) => stderr.writeln(line),
  ),
);

Future<void> _serve(SendPort reply, WorkerStart start) async {
  final json = start.source;
  final source = MSource(
    id: json['id'] as int?,
    name: json['name'] as String?,
    baseUrl: json['baseUrl'] as String?,
    lang: json['lang'] as String?,
    isFullData: json['isFullData'] as bool?,
    hasCloudflare: json['hasCloudflare'] as bool?,
    dateFormat: json['dateFormat'] as String?,
    dateFormatLocale: json['dateFormatLocale'] as String?,
    apiUrl: json['apiUrl'] as String?,
    additionalParams: json['additionalParams'] as String?,
    notes: json['notes'] as String?,
  );
  final runtime = DartSourceRuntime(
    source,
    start.code,
    preferences: start.preferences,
  );
  final commands = ReceivePort();
  reply.send(commands.sendPort);
  await for (final message in commands) {
    final [operation as String, arguments as List, sessions as Map] =
        message as List;
    SessionClient.sessions = sessions.cast();
    try {
      final result = await _invoke(runtime, operation, arguments);
      reply.send([true, result, null]);
    } catch (error) {
      // d4rt wraps errors from inside a source, so look at the text as well.
      final challenge =
          error is CloudflareChallenge ||
          '$error'.contains('Cloudflare challenge at');
      reply.send([false, '$error', challenge ? 'Cloudflare' : 'Source']);
    }
  }
}

Future<Object?> _invoke(
  DartSourceRuntime runtime,
  String name,
  List args,
) async {
  switch (name) {
    case 'getPopular':
      return _pages(await runtime.getPopular(args[0] as int));
    case 'getLatestUpdates':
      return _pages(await runtime.getLatestUpdates(args[0] as int));
    case 'search':
      final filters = [
        for (final filter in args.elementAtOrNull(2) as List? ?? const [])
          dartFilter(Map<String, dynamic>.from(filter as Map)),
      ];
      return _pages(
        await runtime.search(args[0] as String, args[1] as int, filters),
      );
    case 'getDetail':
      return _manga(await runtime.getDetail(args[0] as String));
    case 'getVideoList':
      final videos = await runtime.getVideoList(args[0] as String);
      return [for (final video in videos) _video(video)];
    case 'getPageList':
      final pages = await runtime.getPageList(args[0] as String);
      return [
        for (final page in pages) {'url': page.url, 'headers': page.headers},
      ];
    case 'getHtmlContent':
      return runtime.getHtmlContent(args[0] as String, args[1] as String);
    case 'cleanHtmlContent':
      return runtime.cleanHtmlContent(args[0] as String);
    case 'getFilterList':
      final filters = await runtime.invoke<List<dynamic>>('getFilterList');
      return filters.map(filterMap).toList();
    case 'getSourcePreferences':
      final settings = await runtime.invoke<List<dynamic>>(
        'getSourcePreferences',
      );
      return settings.map(preferenceMap).toList();
    default:
      throw ArgumentError('Unknown operation $name');
  }
}

Map<String, Object?> _pages(MPages pages) => {
  'list': pages.list.map(_manga).toList(),
  'hasNextPage': pages.hasNextPage,
};

Map<String, Object?> _manga(MManga manga) => {
  'name': manga.name,
  'link': manga.link,
  'imageUrl': manga.imageUrl,
  'description': manga.description,
  'author': manga.author,
  'artist': manga.artist,
  'status': manga.status?.name,
  'genre': manga.genre,
  'chapters': [
    for (final chapter in manga.chapters ?? const <MChapter>[])
      {
        'name': chapter.name,
        'url': chapter.url,
        'dateUpload': chapter.dateUpload,
        'scanlator': chapter.scanlator,
        'isFiller': chapter.isFiller,
        'thumbnailUrl': chapter.thumbnailUrl,
        'description': chapter.description,
        'downloadSize': chapter.downloadSize,
        'duration': chapter.duration,
      },
  ],
};

Map<String, Object?> _video(MVideo video) {
  List<Map<String, Object?>> tracks(List<Track>? tracks) => [
    for (final track in tracks ?? const <Track>[])
      {'file': track.file, 'label': track.label},
  ];
  return {
    'url': video.url,
    'quality': video.quality,
    'originalUrl': video.originalUrl,
    'headers': video.headers,
    'subtitles': tracks(video.subtitles),
    'audios': tracks(video.audios),
  };
}
