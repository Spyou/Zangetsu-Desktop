import 'package:flutter/foundation.dart';
import 'package:hive/hive.dart';
import 'package:watch_app/core/hive/safe_box.dart';
import 'package:watch_app/core/hive/hive_key.dart';

import '../privacy/incognito_mode.dart';
import '../profiles/profile_scope.dart';
import 'tmdb_anime_link.dart';

/// A saved playback position for one episode.
class ResumeMark {
  ResumeMark({
    required this.position,
    required this.duration,
    this.markedWatched = false,
    this.markedUnwatched = false,
  });
  final Duration position;
  final Duration duration;

  /// Set by hand from the episode list rather than inferred from playback.
  /// Stored separately instead of faking a position: a made-up duration would
  /// report a bogus progress fraction, and there'd be no way to tell a manual
  /// mark from a genuinely finished episode when unmarking.
  final bool markedWatched;

  /// Windows: the user explicitly marked this episode unwatched. Kept as a row
  /// (instead of deleting it) so it can veto the tracker's high-water mark,
  /// which would otherwise keep ticking the episode as watched.
  final bool markedUnwatched;

  /// True for a row that only says "user unmarked this" with no real playback
  /// behind it. Continue/resume logic must not treat it as a resume mark.
  bool get isUnwatchedOverride => markedUnwatched && position == Duration.zero;

  /// Treat as watched when within the last ~8% of the runtime. An explicit
  /// unwatched override always wins.
  bool get finished =>
      !markedUnwatched &&
      (markedWatched ||
          (duration.inMilliseconds > 0 &&
              position.inMilliseconds >= duration.inMilliseconds * 0.92));
}

/// Hive-backed per-(sourceId, episodeId) resume positions.
class ResumeStore {
  ResumeStore({String? Function()? currentProfileId, this.onEpisodeFinished})
    : _currentProfileId = currentProfileId;

  /// Called once, the moment an episode first plays through to the end (never
  /// for hand-marked ones). Feeds the Stats activity log.
  final void Function(Duration duration)? onEpisodeFinished;

  final String? Function()? _currentProfileId;
  String get _profileId => _currentProfileId?.call() ?? kDefaultProfileId;

  static const String boxName = 'resume_positions';

  static Future<void> init() async {
    if (!Hive.isBoxOpen(boxName)) {
      await openBoxSafely<Map>(boxName);
    }
  }

  Box<Map> get _box => Hive.box<Map>(boxName);

  // Key includes the SHOW because providers like 4khdhub reuse episode ids
  // ('S1E3', …) across every title — without it, one show's resume position
  // collides with another's.
  //
  // Windows: a TMDB title linked to its anime entry ([TmdbAnimeLinks]) keeps
  // its marks under the anime's show and episode, so the TMDB page and the
  // anime page resume from the same place (only where the episode numbers
  // line up — see [TmdbAnimeLinks.routeEpisode]).
  String _key(String sourceId, String showId, String episodeId) {
    final r = TmdbAnimeLinks.routeEpisode(sourceId, showId, episodeId);
    if (r != null) return _rawKey(sourceId, r.showUrl, r.episodeId);
    return _rawKey(sourceId, showId, episodeId);
  }

  /// The key exactly as given, without the anime routing of [_key].
  String _rawKey(String sourceId, String showId, String episodeId) =>
      profileScopedKey(_profileId, hiveKey('$sourceId::$showId::$episodeId'));

  /// Copies a linked TMDB anime's marks for [showUrl] onto its anime entry
  /// where the anime has none for that episode. Originals are kept (as the
  /// library repair keeps its source state). Returns how many were copied.
  Future<int> adoptAnimeMarks(String sourceId, String showUrl) async {
    final prefix = _rawKey(sourceId, showUrl, '');
    var copied = 0;
    for (final key in _box.keys.toList()) {
      if (key is! String || !key.startsWith(prefix)) continue;
      final episodeId = key.substring(prefix.length);
      final target = _key(sourceId, showUrl, episodeId);
      if (target == key || _box.containsKey(target)) continue;
      final raw = _box.get(key);
      if (raw == null) continue;
      await _box.put(target, raw);
      copied++;
    }
    return copied;
  }

  Future<void> save(
    String sourceId,
    String showId,
    String episodeId,
    Duration position,
    Duration duration,
  ) async {
    if (IncognitoMode.on) return; // incognito: don't remember playback position
    final key = _key(sourceId, showId, episodeId);
    final prev = _box.get(key);
    final manuallyWatched = prev?['markedWatched'] == true;
    final wasFinished = _playedThrough(
      (prev?['positionMs'] as num?)?.toInt() ?? 0,
      (prev?['durationMs'] as num?)?.toInt() ?? 0,
    );
    // An unwatched override survives partial replays (so the tracker can't
    // re-tick an episode being rewatched) and is dropped once playback
    // actually reaches the end, same 92% rule as [ResumeMark.finished].
    final reachedEnd =
        duration.inMilliseconds > 0 &&
        position.inMilliseconds >= duration.inMilliseconds * 0.92;
    final keepUnwatched = prev?['markedUnwatched'] == true && !reachedEnd;
    await _box.put(key, {
      'positionMs': position.inMilliseconds,
      'durationMs': duration.inMilliseconds,
      if (manuallyWatched) 'markedWatched': true,
      if (keepUnwatched) 'markedUnwatched': true,
    });
    if (!manuallyWatched &&
        !wasFinished &&
        _playedThrough(position.inMilliseconds, duration.inMilliseconds)) {
      onEpisodeFinished?.call(duration);
    }
    // Logged because its ABSENCE is the interesting case. The flush runs from
    // the player's dispose(), so when Android kills the app straight out of
    // picture-in-picture it never happens and the position is silently lost —
    // a complaint that could not be checked in a shared log, because a write
    // that did happen left no more trace than one that did not.
    debugPrint(
      '[resume] saved ${position.inSeconds}s/${duration.inSeconds}s '
      '· $sourceId $episodeId',
    );
  }

  /// One pass over this profile's marks: how many episodes were played to
  /// the end, their total runtime in ms, and the `sourceId::showId` of every
  /// title with at least one. Hand-marked episodes don't count, so the stats
  /// can't be pumped by marking a whole season watched. Keys too long to read
  /// back (hashed) still count, but can't name their title.
  ({int count, int ms, Set<String> shows}) finishedSummary() {
    if (!Hive.isBoxOpen(boxName)) return (count: 0, ms: 0, shows: <String>{});
    final prefix = _profileId == kDefaultProfileId
        ? ''
        : profileScopePrefix(_profileId);
    var count = 0;
    var ms = 0;
    final shows = <String>{};
    for (final key in _box.keys) {
      if (!profileOwnsKey(key, _profileId)) continue;
      final m = _box.get(key);
      if (m == null || m['markedWatched'] == true) continue;
      final dur = (m['durationMs'] as num?)?.toInt() ?? 0;
      if (!_playedThrough((m['positionMs'] as num?)?.toInt() ?? 0, dur)) {
        continue;
      }
      count++;
      ms += dur;
      final parts = (key as String).substring(prefix.length).split('::');
      if (parts.length >= 3) shows.add('${parts[0]}::${parts[1]}');
    }
    return (count: count, ms: ms, shows: shows);
  }

  /// A 1 minute floor: a bogus 1 ms "duration" can't count as an episode.
  static bool _playedThrough(int posMs, int durMs) =>
      durMs >= 60000 && posMs >= durMs * 0.92;

  ResumeMark? get(String sourceId, String showId, String episodeId) {
    // A mark saved under the TMDB key before the anime link was known is
    // still found.
    final raw =
        _box.get(_key(sourceId, showId, episodeId)) ??
        _box.get(_rawKey(sourceId, showId, episodeId));
    if (raw == null) return null;
    final m = Map<String, dynamic>.from(raw);
    return ResumeMark(
      position: Duration(milliseconds: (m['positionMs'] as num?)?.toInt() ?? 0),
      duration: Duration(milliseconds: (m['durationMs'] as num?)?.toInt() ?? 0),
      // Absent on every mark written before this existed, which is the whole
      // point of defaulting it: an old mark keeps being judged by position.
      markedWatched: m['markedWatched'] == true,
      markedUnwatched: m['markedUnwatched'] == true,
    );
  }

  /// Mark an episode watched (or not) by hand, from the episode list.
  ///
  /// Unmarking clears the stale position rather than keeping it: "not
  /// watched" and "watched 4 minutes in" are different states, and keeping a
  /// stale position would leave the episode showing a progress bar it no
  /// longer deserves. The row is replaced by a zero-position override
  /// ([ResumeMark.markedUnwatched]) so a connected tracker's progress can't
  /// keep the episode ticked.
  Future<void> setWatched(
    String sourceId,
    String showId,
    String episodeId, {
    required bool watched,
  }) async {
    final key = _key(sourceId, showId, episodeId);
    if (!watched) {
      // Windows-only app: always keep an explicit "unwatched" row instead of
      // deleting it (the old phone delete branch never ran on Windows).
      // Zero duration => no progress bar; the flag vetoes tracker ticks.
      await _box.put(key, {
        'positionMs': 0,
        'durationMs': 0,
        'markedUnwatched': true,
      });
      return;
    }
    final raw = _box.get(key);
    final m = raw == null
        ? <String, dynamic>{}
        : Map<String, dynamic>.from(raw);
    await _box.put(key, {
      // Position and duration are left as they were — a half-watched episode
      // marked watched keeps its real numbers, so unmarking it later doesn't
      // invent a position it never had.
      'positionMs': (m['positionMs'] as num?)?.toInt() ?? 0,
      'durationMs': (m['durationMs'] as num?)?.toInt() ?? 0,
      'markedWatched': true,
    });
  }
}
