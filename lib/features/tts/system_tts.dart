import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter_tts/flutter_tts.dart';

import 'piper_engine.dart';
import 'piper_store.dart';
import 'tts_cubit.dart';

/// Whether this build can read novels aloud. The app runs on Windows, where
/// the system voices come from Windows itself.
bool get supportsNovelTts =>
    !kIsWeb && defaultTargetPlatform == TargetPlatform.windows;

/// Prefix of a saved voice id that names one installed Windows voice.
const systemVoicePrefix = 'system:';

/// One installed Windows voice, as offered in the voice picker.
typedef SystemVoice = ({String name, String locale});

/// The voice id saved for a Windows voice.
String systemVoiceId(SystemVoice voice) => '$systemVoicePrefix${voice.name}';

/// Speaks for [TtsCubit] with a Windows voice or a downloaded Piper voice.
///
/// There is no media notification on Windows: playback is driven from the
/// listening screen and its keys.
class SystemTts implements TtsOutput {
  /// Use [instance].
  SystemTts._();

  /// The shared output, made on first use.
  static SystemTts? _instance;

  /// The one shared voice output.
  static Future<SystemTts> instance() async => _instance ??= SystemTts._();

  final FlutterTts _voice = FlutterTts();
  TtsCubit? _cubit;
  bool _initialized = false;
  // The Windows plugin crashes when stop() runs with no speech pending, so
  // stop is only sent while something is being said.
  bool _systemSpeaking = false;
  int _speechGeneration = 0;
  double? _speechSpeed;
  PiperEngine? _piper;
  String _voiceId = '';
  List<SystemVoice>? _systemVoices;

  /// The voice now in use: '' for the default Windows voice, a
  /// [systemVoicePrefix] id for a named one, else a Piper voice id.
  String get voiceId => _voiceId;

  /// The Windows voices installed on this PC, English ones first.
  Future<List<SystemVoice>> systemVoices() async {
    final known = _systemVoices;
    if (known != null) return known;
    final voices = <SystemVoice>[];
    try {
      final raw = await _voice.getVoices;
      if (raw is List) {
        for (final entry in raw) {
          if (entry is! Map) continue;
          final name = '${entry['name'] ?? ''}'.trim();
          if (name.isEmpty) continue;
          voices.add((name: name, locale: '${entry['locale'] ?? ''}'));
        }
      }
    } catch (_) {
      // No voice list: the default voice still works.
    }
    bool english(SystemVoice v) => v.locale.toLowerCase().startsWith('en');
    voices.sort((a, b) {
      if (english(a) != english(b)) return english(a) ? -1 : 1;
      return a.name.compareTo(b.name);
    });
    return _systemVoices = voices;
  }

  /// Switch voice. Falls back to the default Windows voice when the picked
  /// one can't start; returns the id actually in use.
  Future<String> useVoice(String id) async {
    if (id == _voiceId && (_piper != null || !_isPiperId(id))) return _voiceId;
    final old = _piper;
    _piper = null;
    await old?.dispose();
    final wasNamed = _voiceId.startsWith(systemVoicePrefix);
    _voiceId = '';
    if (id.startsWith(systemVoicePrefix)) {
      final name = id.substring(systemVoicePrefix.length);
      final match = (await systemVoices()).where((v) => v.name == name);
      if (match.isNotEmpty) {
        try {
          final voice = match.first;
          await _voice.setVoice({'name': voice.name, 'locale': voice.locale});
          _voiceId = id;
          return _voiceId;
        } catch (_) {
          // Fall through to the default voice.
        }
      }
    }
    if (wasNamed) await _resetSystemVoice();
    if (id.startsWith(systemVoicePrefix)) return _voiceId;
    final voice = piperVoiceById(id);
    if (voice != null) {
      _piper = await PiperEngine.start(voice);
      if (_piper != null) _voiceId = id;
    }
    return _voiceId;
  }

  /// Back to a voice in the Windows display language after a named voice.
  /// The plugin can't name the Windows default voice, so this picks a voice
  /// in the same language instead.
  Future<void> _resetSystemVoice() async {
    try {
      final locale = PlatformDispatcher.instance.locale.toLanguageTag();
      await _voice.setLanguage(locale);
    } catch (_) {
      // Keep whatever voice is set.
    }
  }

  /// Whether [id] names a Piper voice rather than a Windows one.
  bool _isPiperId(String id) =>
      id.isNotEmpty && !id.startsWith(systemVoicePrefix);

  /// Hands the output to [cubit], stopping any other reader still using it.
  Future<void> attach(TtsCubit cubit) async {
    final previous = _cubit;
    if (previous != null && previous != cubit && !previous.isClosed) {
      await previous.stop();
    }
    if (cubit.isClosed) return;
    _cubit = cubit;
  }

  /// Releases the output when [cubit] is the one holding it.
  Future<void> detach(TtsCubit cubit) async {
    if (_cubit == cubit) _cubit = null;
  }

  @override
  Future<bool> activate() async {
    if (!_initialized) {
      await _voice.awaitSpeakCompletion(true);
      _initialized = true;
    }
    return true;
  }

  @override
  Future<bool> speak(
    String text,
    double speed,
    ValueChanged<TtsWord> onWord,
  ) async {
    final piper = _piper;
    if (piper != null) {
      final spoken = await piper.speak(text, speed, onWord);
      if (spoken != null) return spoken;
      // The voice failed on this sentence: use the Windows voice from here on.
      _piper = null;
      _voiceId = '';
      unawaited(piper.dispose());
    }
    final generation = ++_speechGeneration;
    if (_speechSpeed != speed) {
      await _voice.setSpeechRate(0.5 * novelNarrationBaseRate * speed);
      _speechSpeed = speed;
    }
    // Keep each utterance short even for source text without punctuation.
    final chunks = RegExp(
      r'.{1,1500}(?:\s|$)|.{1,1500}',
      unicode: true,
      dotAll: true,
    );
    for (final chunk in chunks.allMatches(text)) {
      if (generation != _speechGeneration) return false;
      final utterance = chunk[0]!.trim();
      if (utterance.isEmpty) continue;
      // Windows voices report no word positions, so the whole sentence stays
      // highlighted instead of the word being said.
      _systemSpeaking = true;
      final result = await _voice.speak(utterance);
      if (generation == _speechGeneration) _systemSpeaking = false;
      if (result != 1) return false;
    }
    return generation == _speechGeneration;
  }

  @override
  void prefetch(List<String> upcoming, double speed) =>
      _piper?.prefetch(upcoming, speed);

  @override
  Future<void> halt() async {
    await _piper?.halt();
    _speechGeneration++;
    if (_initialized && _systemSpeaking) {
      _systemSpeaking = false;
      await _voice.stop();
    }
  }

  @override
  Future<void> deactivate() async {}
}
