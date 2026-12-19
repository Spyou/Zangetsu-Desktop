import 'package:supabase_flutter/supabase_flutter.dart'
    show PostgrestClient, PostgrestException;

import 'comments_models.dart';

/// The calls the app makes to the comments server (`sync_api.comments_*`).
/// The server checks everything; the app only shows or hides buttons.
abstract interface class CommentsApi {
  /// The signed-in account's comment profile.
  Future<CommentsMe> me();
  /// Records that the person accepted the comment rules.
  Future<void> acceptRules();

  /// A one-time code for the Discord / Telegram verification.
  Future<String> startLink(String provider);
  /// Sets the comment username and returns the saved name.
  Future<String> setUsername(String name);

  /// Whether nobody else has [name] (case-insensitive). Checked while typing.
  Future<bool> usernameFree(String name);

  /// One page of comments for [subject].
  Future<CommentsPage> list(
    String subject, {
    String sort,
    int? parent,
    int limit,
    Map<String, dynamic>? after,
  });

  /// Comment count per thread for one show (`mal:1`, `tmdb:tv:5`).
  Future<Map<String, int>> counts(String show);

  /// Posts a comment or reply and returns it.
  Future<Comment> post(
    String subject,
    String body, {
    required String profileId,
    bool spoiler,
    int? parent,
    String? gifUrl,
  });
  /// Replaces the text of comment [id].
  Future<Comment> edit(int id, String body);
  /// Deletes comment [id].
  Future<void> delete(int id);

  /// 1 up, -1 down, 0 take the vote back. Returns the new score.
  Future<int> vote(int id, int value);
  /// Reports comment [id] for [reason].
  Future<void> report(int id, String reason);
  /// Hides everything from the author of comment [id].
  Future<void> block(int id);
  /// Shows the author of comment [id] again.
  Future<void> unblock(int id);
  /// The profile card of the author of comment [id].
  Future<CommentProfile> profile(int id);
}

/// The comments calls over the sync server's database functions.
class PostgrestCommentsApi implements CommentsApi {
  PostgrestCommentsApi(this._client, this._accessToken, {this.refreshToken});
  final PostgrestClient _client;
  final String? Function() _accessToken;
  final Future<String?> Function()? refreshToken;

  /// Calls the server function [fn] with [params].
  Future<Object?> _rpc(String fn, [Map<String, dynamic>? params]) =>
      commentsRpc(_client, _accessToken, fn, params, refreshToken);

  /// Reads one JSON object from a server reply.
  Map<String, dynamic> _map(Object? v) =>
      v is Map ? Map<String, dynamic>.from(v) : <String, dynamic>{};

  @override
  Future<CommentsMe> me() async =>
      CommentsMe.fromJson(_map(await _rpc('comments_me')));

  @override
  Future<void> acceptRules() async {
    await _rpc('comments_accept_rules');
  }

  @override
  Future<String> startLink(String provider) async =>
      (await _rpc('comments_start_link', {'p_provider': provider})) as String;

  @override
  Future<String> setUsername(String name) async =>
      _map(await _rpc('comments_set_username', {'p_name': name}))['username']
          as String? ??
      name;

  @override
  Future<bool> usernameFree(String name) async =>
      (await _rpc('comments_username_free', {'p_name': name})) == true;

  @override
  Future<CommentsPage> list(
    String subject, {
    String sort = 'top',
    int? parent,
    int limit = 20,
    Map<String, dynamic>? after,
  }) async => CommentsPage.fromJson(
    _map(
      await _rpc('comments_list', {
        'p_subject': subject,
        'p_sort': sort,
        'p_parent': parent,
        'p_limit': limit,
        'p_after': after,
      }),
    ),
  );

  @override
  Future<Map<String, int>> counts(String show) async => {
    for (final e in _map(
      await _rpc('comments_counts', {'p_show': show}),
    ).entries)
      e.key: (e.value as num).toInt(),
  };

  @override
  Future<Comment> post(
    String subject,
    String body, {
    required String profileId,
    bool spoiler = false,
    int? parent,
    String? gifUrl,
  }) async => Comment.fromJson(
    _map(
      await _rpc('comments_post', {
        'p_subject': subject,
        'p_body': body,
        'p_profile_id': profileId,
        'p_spoiler': spoiler,
        'p_parent': parent,
        // only sent when there is one, so an older server keeps working
        'p_gif_url': ?gifUrl,
      }),
    ),
  );

  @override
  Future<Comment> edit(int id, String body) async => Comment.fromJson(
    _map(await _rpc('comments_edit', {'p_id': id, 'p_body': body})),
  );

  @override
  Future<void> delete(int id) async {
    await _rpc('comments_delete', {'p_id': id});
  }

  @override
  Future<int> vote(int id, int value) async =>
      (_map(
                await _rpc('comments_vote', {'p_id': id, 'p_value': value}),
              )['score']
              as num?)
          ?.toInt() ??
      0;

  @override
  Future<void> report(int id, String reason) async {
    await _rpc('comments_report', {'p_id': id, 'p_reason': reason});
  }

  @override
  Future<void> block(int id) async {
    await _rpc('comments_block', {'p_id': id});
  }

  @override
  Future<void> unblock(int id) async {
    await _rpc('comments_unblock', {'p_id': id});
  }

  @override
  Future<CommentProfile> profile(int id) async => CommentProfile.fromJson(
    _map(await _rpc('comments_profile', {'p_id': id})),
  );
}

/// One call to the comments server. Turns the server's short refusal codes
/// into [CommentsException]; never puts parameters or bodies in an error.
///
/// A token that expired while the app sat idle is refreshed once and the call
/// retried, so a long-closed app doesn't say "sign in" to a signed-in person.
Future<Object?> commentsRpc(
  PostgrestClient client,
  String? Function() accessToken,
  String fn, [
  Map<String, dynamic>? params,
  Future<String?> Function()? refresh,
]) async {
  Future<Object?> once(String? token) async {
    if (token == null || token.isEmpty) {
      throw const CommentsException('NOT_SIGNED_IN');
    }
    try {
      return await client
          .setAuth(token)
          .rpc(fn, params: params)
          .timeout(const Duration(seconds: 15));
    } on PostgrestException catch (e) {
      final expired = e.code == 'PGRST301' || e.code == 'PGRST303';
      if (expired) throw const _Expired();
      final code = (e.code ?? '').startsWith('PT') ? e.message : 'ERROR';
      throw CommentsException(code, detail: e.details?.toString());
    } on CommentsException {
      rethrow;
    } catch (_) {
      throw const CommentsException('OFFLINE');
    }
  }

  try {
    try {
      return await once(accessToken());
    } on _Expired {
      final fresh = refresh == null ? null : await _safeRefresh(refresh);
      if (fresh == null) throw const CommentsException('NOT_SIGNED_IN');
      return await once(fresh);
    }
  } on _Expired {
    throw const CommentsException('NOT_SIGNED_IN');
  }
}

/// Thrown when the access token was rejected, so one refresh can be tried.
class _Expired implements Exception {
  const _Expired();
}

/// Refreshes the token, or null when that fails.
Future<String?> _safeRefresh(Future<String?> Function() refresh) async {
  try {
    return await refresh().timeout(const Duration(seconds: 15));
  } catch (_) {
    return null;
  }
}
