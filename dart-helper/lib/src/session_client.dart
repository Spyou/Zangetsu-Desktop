import 'package:http/http.dart' as http;

/// Adds what the app's Cloudflare window saved for a site, and says clearly when
/// a site asks for that check.
class SessionClient extends http.BaseClient {
  SessionClient({required this.protected}) : _inner = http.Client();

  /// Headers by host name, for this isolate. The app sends them with each call.
  static Map<String, Map<String, String>> sessions = const {};

  /// Whether the source says that its site uses Cloudflare.
  final bool protected;
  final http.Client _inner;

  @override
  Future<http.StreamedResponse> send(http.BaseRequest request) async {
    if (protected) request.headers.addAll(_session(request.url.host));
    final response = await _inner.send(request);
    if (protected && _isChallenge(response)) {
      await response.stream.drain<void>();
      throw CloudflareChallenge(request.url);
    }
    return response;
  }

  /// What was saved for a site also counts below it, such as for `www.`.
  static Map<String, String> _session(String host) {
    for (var site = host; ; site = site.substring(site.indexOf('.') + 1)) {
      final session = sessions[site];
      if (session != null || !site.contains('.')) return session ?? const {};
    }
  }

  static bool _isChallenge(http.StreamedResponse response) =>
      response.headers['cf-mitigated'] == 'challenge' ||
      {403, 503}.contains(response.statusCode) &&
          '${response.headers['server']}'.toLowerCase().contains('cloudflare');

  @override
  void close() => _inner.close();
}

class CloudflareChallenge implements Exception {
  CloudflareChallenge(this.url);

  final Uri url;

  @override
  String toString() => 'Cloudflare challenge at $url';
}
