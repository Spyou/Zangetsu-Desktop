/// Runs Mangayomi sources written in Dart, for the Rust app.
///
/// One JSON request per line on standard input, one answer per line on standard
/// output: `{"id", "method", "params"}` gives `{"id", "result"}` or
/// `{"id", "error": {"type", "message"}}`. It ends when its input closes.
///
/// - `hello`
/// - `load` `{key, code, source, preferences}`: adds or replaces a source
/// - `unload` `{key}`
/// - `sessions` `{hosts: {host: {header: value}}}`: from the Cloudflare window
/// - `call` `{key, operation, arguments, timeoutMs}`
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:zangetsu_dart_sources/src/worker.dart';

final _workers = <String, SourceWorker>{};
var _sessions = <String, Map<String, String>>{};

Future<void> main() async {
  final lines = stdin
      .transform(const Utf8Decoder(allowMalformed: true))
      .transform(const LineSplitter());
  await for (final line in lines) {
    if (line.trim().isNotEmpty) unawaited(_answer(line));
  }
  exit(0);
}

Future<void> _answer(String line) async {
  Object? id;
  Map<String, Object?> answer;
  try {
    final request = jsonDecode(line) as Map<String, dynamic>;
    id = request['id'];
    final params = request['params'] as Map<String, dynamic>? ?? const {};
    answer = {'result': await _handle(request['method'] as String, params)};
  } on SourceError catch (error) {
    answer = {
      'error': {'type': error.type, 'message': error.message},
    };
  } catch (error) {
    answer = {
      'error': {'type': 'Request', 'message': '$error'},
    };
  }
  stdout.writeln(jsonEncode({'id': id, ...answer}));
}

Future<Object?> _handle(String method, Map<String, dynamic> params) async {
  switch (method) {
    case 'hello':
      return {'helper': 1, 'dart': Platform.version.split(' ').first};
    case 'load':
      _workers.remove(params['key'])?.stop();
      _workers[params['key'] as String] = SourceWorker(
        WorkerStart(
          params['source'] as Map<String, dynamic>,
          params['code'] as String,
          params['preferences'] as Map<String, dynamic>? ?? const {},
        ),
      );
      return null;
    case 'unload':
      _workers.remove(params['key'])?.stop();
      return null;
    case 'sessions':
      _sessions = {
        for (final MapEntry(:key, :value) in (params['hosts'] as Map).entries)
          key as String: Map<String, String>.from(value as Map),
      };
      return null;
    case 'call':
      final worker = _workers[params['key']];
      if (worker == null) {
        throw SourceError('NotLoaded', 'Load ${params['key']} first');
      }
      return worker.call(
        params['operation'] as String,
        params['arguments'] as List? ?? const [],
        _sessions,
        Duration(milliseconds: params['timeoutMs'] as int? ?? 30000),
      );
    default:
      throw SourceError('Request', 'Unknown method $method');
  }
}
