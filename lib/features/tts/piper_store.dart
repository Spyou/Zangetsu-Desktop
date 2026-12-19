import 'dart:io';
import 'dart:isolate';

import 'package:archive/archive.dart';
import 'package:dio/dio.dart';
import 'package:flutter/foundation.dart';
import 'package:path_provider/path_provider.dart';

/// sherpa-onnx 2.x dropped the built-in Piper phonemizer, so this stays on the
/// last 1.x. The engine ships with the Windows app; voices are downloaded on
/// demand.
const piperEngineVersion = '1.13.8';

/// How a Piper voice sounds, for the picker's filters.
enum VoiceGender { female, male, neutral }

/// One downloadable Piper voice.
class PiperVoice {
  /// Describes a voice from the sherpa-onnx model releases.
  const PiperVoice(
    this.id,
    this.label,
    this.archive,
    this.accent,
    this.gender, {
    this.megabytes = 21,
  });

  /// Saved voice id.
  final String id;

  /// Name shown in the picker.
  final String label;

  /// sherpa-onnx release asset, without .tar.bz2.
  final String archive;

  /// 'US' or 'UK'.
  final String accent;

  /// How the voice sounds.
  final VoiceGender gender;

  /// Approximate download size.
  final int megabytes;

  /// Where the voice archive is downloaded from.
  String get url =>
      'https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/$archive.tar.bz2';
}

// Only voices whose dataset licence allows this (public domain, CC0, CC BY,
// CC BY-SA, Apache-2.0); credits are in NOTICE.md. int8 builds keep each
// download near 21 MB. Gender is from a pitch check of each voice's output.
/// Every voice the picker offers.
const piperVoices = [
  PiperVoice(
    'ljspeech',
    'LJSpeech',
    'vits-piper-en_US-ljspeech-medium-int8',
    'US',
    VoiceGender.female,
  ),
  PiperVoice(
    'kristin',
    'Kristin',
    'vits-piper-en_US-kristin-medium-int8',
    'US',
    VoiceGender.female,
  ),
  PiperVoice(
    'kathleen',
    'Kathleen',
    'vits-piper-en_US-kathleen-low-int8',
    'US',
    VoiceGender.female,
  ),
  PiperVoice(
    'norman',
    'Norman',
    'vits-piper-en_US-norman-medium-int8',
    'US',
    VoiceGender.male,
  ),
  PiperVoice(
    'john',
    'John',
    'vits-piper-en_US-john-medium-int8',
    'US',
    VoiceGender.male,
  ),
  PiperVoice(
    'joe',
    'Joe',
    'vits-piper-en_US-joe-medium-int8',
    'US',
    VoiceGender.male,
  ),
  PiperVoice(
    'bryce',
    'Bryce',
    'vits-piper-en_US-bryce-medium-int8',
    'US',
    VoiceGender.male,
  ),
  PiperVoice(
    'sam',
    'Sam',
    'vits-piper-en_US-sam-medium-int8',
    'US',
    VoiceGender.neutral,
  ),
  PiperVoice(
    'alba',
    'Alba',
    'vits-piper-en_GB-alba-medium-int8',
    'UK',
    VoiceGender.female,
  ),
  PiperVoice(
    'cori',
    'Cori',
    'vits-piper-en_GB-cori-medium-int8',
    'UK',
    VoiceGender.female,
  ),
  PiperVoice(
    'aru',
    'Aru',
    'vits-piper-en_GB-aru-medium-int8',
    'UK',
    VoiceGender.female,
    megabytes: 23,
  ),
  PiperVoice(
    'northern',
    'Northern English',
    'vits-piper-en_GB-northern_english_male-medium-int8',
    'UK',
    VoiceGender.male,
  ),
];

/// The voice saved under [id], or null when [id] is not a Piper voice.
PiperVoice? piperVoiceById(String id) {
  for (final v in piperVoices) {
    if (v.id == id) return v;
  }
  return null;
}

/// Where downloaded Piper voices live, and how they are fetched.
///
/// On Windows the sherpa-onnx engine DLLs ship next to the app, so only the
/// voices themselves are downloaded.
class PiperStore {
  /// Creates the store; it holds no state of its own.
  const PiperStore();

  /// Whether the engine must be downloaded before a voice can run. Never on
  /// Windows: the engine is part of the app.
  bool get needsEngine => false;

  /// Whether Piper voices can run on this machine.
  bool get supported => Platform.isWindows;

  /// The folder holding every read-aloud download.
  Future<Directory> _root() async =>
      Directory('${(await getApplicationSupportDirectory()).path}/tts');

  /// The folder a voice unpacks into.
  Future<String> voiceDir(PiperVoice v) async =>
      '${(await _root()).path}/voices/${v.archive}';

  /// Whether the engine can start (always, as it ships with the app).
  Future<bool> engineReady() async => true;

  /// Whether [v] is downloaded and unpacked.
  Future<bool> voiceReady(PiperVoice v) async =>
      File('${await voiceDir(v)}/tokens.txt').existsSync();

  /// Downloads and unpacks [v], reporting download progress from 0 to 1 and
  /// calling [onUnpack] once the download is done.
  Future<void> installVoice(
    PiperVoice v, {
    void Function(double)? onProgress,
    VoidCallback? onUnpack,
  }) async {
    if (await voiceReady(v)) return;
    final bytes = await _fetch(v.url, onProgress);
    onUnpack?.call();
    final dir = await voiceDir(v);
    await Isolate.run(() {
      final tar = TarDecoder().decodeBytes(BZip2Decoder().decodeBytes(bytes));
      // The archive nests everything under its own folder; flatten it.
      _extract(tar, dir, keep: (_) => true, stripFirst: true);
    });
  }

  /// Deletes a downloaded voice.
  Future<void> removeVoice(PiperVoice v) async {
    final dir = Directory(await voiceDir(v));
    if (dir.existsSync()) await dir.delete(recursive: true);
  }

  /// Deletes every read-aloud download.
  Future<void> remove() async {
    final root = await _root();
    if (root.existsSync()) await root.delete(recursive: true);
  }

  /// Downloads [url] into memory, reporting progress from 0 to 1.
  Future<Uint8List> _fetch(
    String url,
    void Function(double)? onProgress,
  ) async {
    final res = await Dio().get<List<int>>(
      url,
      options: Options(responseType: ResponseType.bytes),
      onReceiveProgress: (got, total) {
        if (total > 0) onProgress?.call(got / total);
      },
    );
    return Uint8List.fromList(res.data!);
  }
}

/// Unpacks the kept entries of [tar] into [dir]. Writes into `<dir>.part`,
/// then renames, so a cancelled download never leaves a half-installed
/// folder that looks ready.
void _extract(
  Archive tar,
  String dir, {
  required bool Function(String) keep,
  bool stripFirst = false,
}) {
  final part = Directory('$dir.part');
  if (part.existsSync()) part.deleteSync(recursive: true);
  for (final f in tar) {
    if (!f.isFile || !keep(f.name)) continue;
    var rel = f.name;
    if (stripFirst) rel = rel.substring(rel.indexOf('/') + 1);
    if (rel.isEmpty || rel.contains('..')) continue;
    final out = File('${part.path}/${stripFirst ? rel : rel.split('/').last}');
    out.parent.createSync(recursive: true);
    out.writeAsBytesSync(f.content as List<int>);
  }
  final target = Directory(dir);
  if (target.existsSync()) target.deleteSync(recursive: true);
  target.parent.createSync(recursive: true);
  part.renameSync(dir);
}
