import 'package:flutter_test/flutter_test.dart';
import 'package:watch_app/features/tts/piper_store.dart';

void main() {
  test('the engine ships with the Windows app, so only voices download', () {
    const store = PiperStore();
    expect(store.needsEngine, isFalse);
  });

  test('every voice is an int8 build of a licence-checked dataset', () {
    final ids = {for (final v in piperVoices) v.id};
    expect(ids.length, piperVoices.length);
    for (final v in piperVoices) {
      expect(v.archive, endsWith('-int8'));
      expect(v.url, contains('/tts-models/${v.archive}.tar.bz2'));
    }
    for (final g in VoiceGender.values) {
      expect(piperVoices.any((v) => v.gender == g), isTrue, reason: '$g');
    }
    expect({for (final v in piperVoices) v.accent}, {'US', 'UK'});
    expect(piperVoiceById('ljspeech')?.megabytes, 21);
    expect(piperVoiceById('nope'), isNull);
  });
}
