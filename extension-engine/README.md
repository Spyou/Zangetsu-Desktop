# Extension engine

Runs Mihon and Aniyomi extensions for the app. It is
[Miwayomi](https://github.com/miwayomi/miwayomi) 0.2.9 (commit
`a3a776e`) with our changes. One finished file, `miwayomi-all.jar`, works on
Windows, Mac and Linux with Java 21.

## Build it

You need Git and Java 21. On Windows, use Git Bash.

```bash
./build.sh
```

The result is `build/miwayomi-all.jar`.

## What we changed

- [`files/`](files): new files
  - `miwayomi/zangetsu/`: the two local addresses the app talks to. Every request needs the app's key. The JSON files come from the Zangetsu mobile app.
  - `android/text/TextUtils`, `android/util/LruCache`, `android/util/Pair`: working versions of Android classes that Miwayomi only has as empty shells.
  - `AppInfo`: a class that newer extensions ask for.
  - `SManga`, `SChapter`, `SMangaUpdate`: from [Mihon](https://github.com/mihonapp/mihon) (commit `769177b`, Apache-2.0), for extensions made for version 1.7.
- [`changes.patch`](changes.patch): edits to Miwayomi's own files
  - `Main.kt`: started by the app, it has no web page, updates or demo sources, and it stops when the app is gone.
  - `ExtensionManager.kt`: lets go of an extension's files, so that Windows can replace them.
  - `JarFixer.kt`: repairs more of the extensions that Java refuses to load.
  - `MangaSource.kt`, `HttpSource.kt`, `Page.kt`: what extensions since 1.6 and 1.7 call.
  - `TorrentUtils.kt`: numbers a torrent's files as the phones do.
  - `AppModule.kt`: offers `ProtoBuf`, which newer extensions need.

This source was recovered from the finished file in our 2.3.7 Beta 3 release,
because we didn't have the original source. It gives the same answers as that file, plus
the `ProtoBuf` fix. The app name it tells extensions is now `Zangetsu` instead of
`Zangetsu-Windows`.

## License

Apache-2.0, like Miwayomi. See [`LICENSE`](LICENSE) and
[`NOTICE-ANIYOMI.md`](NOTICE-ANIYOMI.md).
