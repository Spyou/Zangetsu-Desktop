import 'dart:convert';

import 'package:media_kit/media_kit.dart';

/// Every video player that exists right now, so the memory log can say how
/// many there are and how much video each one holds. A player that was
/// forgotten instead of disposed stays in this list, which is the point.
class OpenPlayers {
  OpenPlayers._();

  static final Map<Player, String> _players = {};

  /// Counts [player] under [label] until it is disposed.
  static Player track(Player player, String label) {
    _players[player] = label;
    player.platform?.release.add(() async => _players.remove(player));
    return player;
  }

  /// `label -> bytes of video held` for each player, as `(label, bytes)`.
  /// Bytes is null when the player could not say.
  static Future<List<(String, int?)>> read() => Future.wait([
    for (final entry in Map.of(_players).entries)
      _held(entry.key).then((bytes) => (entry.value, bytes)),
  ]);

  static Future<int?> _held(Player player) async {
    final platform = player.platform;
    if (platform is! NativePlayer) return null;
    try {
      return heldBytes(
        await platform
            .getProperty('demuxer-cache-state')
            .timeout(const Duration(seconds: 1)),
      );
    } catch (_) {
      return null;
    }
  }

  /// Reads `total-bytes` out of mpv's `demuxer-cache-state` text.
  static int? heldBytes(String state) {
    if (state.isEmpty) return null;
    try {
      final total = (jsonDecode(state) as Map)['total-bytes'];
      return total is num ? total.toInt() : null;
    } catch (_) {
      return null;
    }
  }
}
