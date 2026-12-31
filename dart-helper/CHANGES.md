# Where this code comes from

- `lib/src/crypto.dart`, `dart_runtime.dart`, `html.dart`, `mangayomi_config.dart` and `models.dart` come from `third_party/zangetsu_source_bridge` in the Flutter app (branch `old-flutter-app`, commit `d0ddfd4`), itself from Spyou/Zangetsu-Source-Bridge. See `NOTICE.txt` and `LICENSES`.
- `third_party/d4rt` is that app's patched copy of [d4rt](https://github.com/kodjodevf/d4rt) 0.2.4 (MIT). See its `PATCHES.txt`.

Changes: the Flutter imports are gone, `session_client.dart` replaces `cloudflare_http.dart`, `worker.dart` replaces `runtime_worker.dart`, and lists that a source writes as literals no longer fail.
