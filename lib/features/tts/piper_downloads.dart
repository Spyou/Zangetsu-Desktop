import 'package:flutter/foundation.dart';

import 'piper_store.dart';

/// How far one voice download has got.
typedef PiperDownload = ({double progress, bool unpacking});

const _store = PiperStore();

/// Voice downloads live here, not in the picker, so closing the picker
/// doesn't cancel one and reopening it shows where it got to.
class PiperDownloads extends ChangeNotifier {
  /// The tracker is a single shared instance.
  PiperDownloads._();

  /// The one download tracker.
  static final instance = PiperDownloads._();

  final _active = <String, PiperDownload>{};

  /// Whether a download is running (only one at a time).
  bool get busy => _active.isNotEmpty;

  /// The running download of [v], or null.
  PiperDownload? of(PiperVoice v) => _active[v.id];

  /// Records progress for [v] and tells listeners.
  void _set(PiperVoice v, double progress, {bool unpacking = false}) {
    _active[v.id] = (progress: progress.clamp(0, 1), unpacking: unpacking);
    notifyListeners();
  }

  /// Downloads and unpacks [v]. Returns false if it failed; nothing
  /// half-installed is left behind.
  Future<bool> download(PiperVoice v) async {
    if (busy) return false;
    _set(v, 0);
    try {
      await _store.installVoice(
        v,
        onProgress: (p) => _set(v, p),
        onUnpack: () => _set(v, 1, unpacking: true),
      );
      return true;
    } catch (_) {
      return false;
    } finally {
      _active.remove(v.id);
      notifyListeners();
    }
  }
}
