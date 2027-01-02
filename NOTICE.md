Zangetsu
Copyright (C) 2026 Krishna Vishwakarma (https://github.com/Spyou)

This program is free software: you can redistribute it and/or modify it under
the terms of the GNU General Public License version 3.0 (GPL-3.0) as published
by the Free Software Foundation. See the LICENSE file for the full text.

The vast majority of this project is original work. The notices below cover the
third-party code it incorporates, and the licenses that apply to those parts.

────────────────────────────────────────────────────────────────────────────
Third-party components
────────────────────────────────────────────────────────────────────────────

Novel read-aloud
  flutter_tts (Daniel Lutton), MIT
  https://pub.dev/packages/flutter_tts
  scrollable_positioned_list (Dart project authors), BSD-3-Clause
  https://pub.dev/packages/scrollable_positioned_list
  sherpa-onnx (k2-fsa), Apache-2.0 — runs the downloadable Piper voices; the
  Windows app ships its sherpa-onnx-c-api.dll
  https://github.com/k2-fsa/sherpa-onnx
  ONNX Runtime (Microsoft), MIT — onnxruntime.dll, shipped with sherpa-onnx
  https://github.com/microsoft/onnxruntime
  Piper voices (downloaded on demand, not bundled). Voice datasets:
    LJSpeech (Keith Ito), Kristin, Norman, John, Bryce (LibriVox), public domain
    Kathleen, Joe (OHF-Voice), CC0
    Cori (NVIDIA Hi-Fi Multi-Speaker English TTS), CC BY 4.0, https://www.openslr.org/109/
    Alba (University of Edinburgh), CC BY 4.0, https://datashare.ed.ac.uk/handle/10283/3270
    Aru (University of Liverpool Acoustics Research Unit), CC BY 4.0
    Northern English male, CC BY-SA 4.0, http://www.openslr.org/83/
    Sam (Accenture non-binary voice), Apache-2.0
  espeak-ng data shipped with each voice, GPL-3.0

AndroidX Jetpack Compose
  https://developer.android.com/jetpack/compose
  License: Apache-2.0
  Compose UI, Material 3, and Activity integration provide runtime support for
  Android extension settings screens.

Nuvio Mobile (NuvioMedia)
  https://github.com/NuvioMedia/NuvioMobile
  License: GPL-3.0
  The custom poster URL resolver (placeholder syntax, RPDB-style id fallbacks and
  pattern validation) in `lib/core/poster_source/` is adapted from this project.

CloudStream (recloudstream)
  https://github.com/recloudstream/cloudstream
  License: GPL-3.0 (cloudstream-engine/LICENSE)
  Zangetsu bundles the CloudStream `library` artifact and includes app-internal
  compatibility classes under the `com.lagradost.cloudstream3` namespace so that
  CloudStream `.cs3` extensions load and run against it. Because CloudStream is
  licensed under GPL-3.0 (copyleft), Zangetsu as a combined work is likewise
  licensed under GPL-3.0.

librqbit
  https://github.com/ikatson/rqbit
  License: Apache-2.0
  Plays torrents in the Rust app. We keep a changed copy of its part
  librqbit-tracker-comms in rust/vendor/librqbit-tracker-comms.

Aniyomi / Tachiyomi
  https://github.com/aniyomiorg/aniyomi
  https://github.com/tachiyomiorg/tachiyomi
  https://github.com/quickdesh/Animiru        (extensions-lib v17 API files)
  https://github.com/mihonapp/mihon           (Mihon manga-source runtime)
  License: Apache-2.0
  Portions of the Android extension-loading code (files under
  android/app/src/main/kotlin/com/spyou/watch_app/aniyomi/) are derived from
  Aniyomi/Tachiyomi and retain their original Apache-2.0 headers.

  The vendored extension runtime under
  android/app/src/main/kotlin/eu/kanade/tachiyomi/ is likewise derived from
  Aniyomi/Tachiyomi and Mihon. Its extensions-lib v16 baseline comes from
  itsmechinmoy/Dantotsu, and the extensions-lib v17 API files added on top of
  it are copied verbatim from quickdesh/Animiru branch animiru-new-main, path
  source-api/, pinned at commit 662e889c9cc8d4be7990f5c130767fc32f182318:
  animesource/model/{AnimeRelation, SAnimeEpisodeUpdate, SAnimeSeasonUpdate,
  ThumbnailInfo}.kt and util/JsonExtensions.kt.

  Two v17 files are not vendored (HttpServer, VideoInfo) and AnimeSource.kt
  carries deliberate deviations, so the vendored surface is v17 minus HttpServer
  rather than a verbatim v17. See the "Deviations" section of the full
  attribution for the reasoning and for a known runtime limitation that follows
  from the missing HttpServer. The full attribution, per-file provenance, and
  the commit pins for every vendored tree, are in
  docs/licenses/aniyomi-extensions-lib-NOTICE.md. The full Apache License 2.0
  text is included as LICENSE-Apache-2.0.txt.

  The Mihon manga-source runtime, which lives under that same
  eu/kanade/tachiyomi/ path, is a separate ecosystem on a separate version
  line and was not touched by this change.

flutter_inappwebview_windows
  https://github.com/pichillilorenzo/flutter_inappwebview
  License: Apache-2.0 (included in third_party/flutter_inappwebview_windows/LICENSE)
  The Windows implementation v0.6.0 is vendored under third_party/ with a Dart
  channel-id fix: environment disposal targets the created environment rather
  than the static factory, preserving successful verification/browser sessions.

cached_network_image
  https://github.com/Baseflow/flutter_cached_network_image
  License: MIT (included in third_party/cached_network_image/LICENSE)
  Version 3.4.1 is vendored under third_party/ with a memory fix: decoded
  pictures are freed when their card is gone and still pictures decode once.

Other dependencies (Flutter/Dart packages and Android libraries) are used under
their respective open-source licenses; refer to each package for details.

Liquid Glass Widgets
  https://pub.dev/packages/liquid_glass_widgets
  License: MIT
  Used for the optional phone navigation style.

KLIPY proxy (server-side Python dependencies)
  PyJWT 2.15.1 — MIT
  https://github.com/jpadilla/pyjwt
  cryptography 50.0.2 — Apache-2.0 OR BSD-3-Clause
  https://github.com/pyca/cryptography
  cffi 2.1.1 — MIT-0
  https://github.com/python-cffi/cffi
  pycparser 3.12 — BSD-3-Clause
  https://github.com/eliben/pycparser
  Pinned versions are listed in server/sync/requirements-klipy.txt.

Mozilla CA certificate bundle
  https://curl.se/docs/caextract.html
  Source: Mozilla NSS certdata, extracted by curl's mk-ca-bundle.
  License: Mozilla Public License 2.0 (https://www.mozilla.org/MPL/2.0/).
  The dated, unmodified PEM is bundled at
  android/app/src/main/res/raw/trusted_roots.pem for Android/Dart HTTPS trust.

Runtime-loaded profile teaser GIF (not bundled)
  Source: https://custom-doodle.com/wp-content/uploads/doodle/auto-draft/one-piece-dancing-roronoa-zoro-doodle.gif
  Loaded from Custom Doodle when the profile screen is shown and cached on the
  device. The GIF is not included in the repository or app package.

Runtime-loaded voice-search GIF (not bundled)
  Source: https://media.tenor.com/EjowFmPUajMAAAAj/death-note-l-lawliet.gif
  L Lawliet voice-search animation hosted by Tenor, fetched when phone voice
  search opens and cached on the device. Not included in the repository or APK.

Runtime-loaded Zoro voice-search GIF (not bundled)
  Source: https://media1.tenor.com/m/9Y5b3kVpNzsAAAAC/zoro-baron-omatsuri.gif
  Transparent redraw hosted at:
  https://avatars.zangetsu.online/voice-search/zoro-hearing-bf88c2298404.gif
  Fetched when selected for phone voice search and cached on the device.
  Not included in the repository or app package.

────────────────────────────────────────────────────────────────────────────
Keeping this file current
────────────────────────────────────────────────────────────────────────────

Any pull request that adds a new third-party dependency, incorporates code
derived from another project, or bundles another project's assets must update
this file in the same PR — see CONTRIBUTING.md. This file is treated as the
authoritative record of what's bundled and under what terms; if it's out of
date, that's considered a bug, not a formality.

────────────────────────────────────────────────────────────────────────────
Reporting a concern
────────────────────────────────────────────────────────────────────────────

If you believe this project incorporates third-party code, assets, or content
without proper attribution or in violation of its license, please open an
issue or contact Spyou directly (https://github.com/Spyou) so it can be
corrected or removed.

Phone remote additions

ZXing Android Embedded
  https://github.com/journeyapps/zxing-android-embedded
  Dependency: com.journeyapps:zxing-android-embedded:4.3.0
  License: Apache-2.0. Used for the phone remote QR pairing scanner.

ZXing core
  https://github.com/zxing/zxing
  Dependency: com.google.zxing:core:3.5.3
  License: Apache-2.0. Barcode decoding used by ZXing Android Embedded.

AndroidX Test runner 1.6.2 and ext:junit 1.2.1
  https://github.com/android/android-test
  License: Apache-2.0. Used for Android instrumentation tests.

Android Bluetooth HID keyboard
  API reference: https://developer.android.com/reference/android/bluetooth/BluetoothHidDevice
  RemoteConnectionService.java implements a Bluetooth HID keyboard using the public
  android.bluetooth.BluetoothHidDevice API.

Lucide dock icons
  https://lucide.dev
  Six dock icons are rendered from Lucide SVGs with a 1.8 stroke.
  Licenses: ISC (Lucide) and MIT (Feather-derived icons).
  Full notices: rust/assets/icons/lucide/LICENSE

Local Authentication (Flutter)
  https://pub.dev/packages/local_auth
  License: BSD-3-Clause
  Used for optional device-local profile unlock with biometrics.

Contains data from IntroDB (introdb.app), available under the ODbL.

Connected services logos
  MangaBaka site icon: https://mangabaka.org/images/maomao/96x96.png
  Discord symbol: https://discord.com/branding
  The marks belong to their respective owners and identify integrations.

Windows desktop additions

FFmpeg
  https://ffmpeg.org (source: https://ffmpeg.org/download.html#get-sources)
  Build: 9.0.2 "essentials" static Windows build from https://www.gyan.dev/ffmpeg/builds/
  License: GPL-3.0 (built with --enable-gpl --enable-version3).
  ffmpeg.exe and ffprobe.exe ship in engines/ffmpeg/ with their LICENSE.txt,
  README.txt and BUILD-CONFIGURATION.txt, inside the app folder and in the
  Zangetsu-engines.zip release download. Used for downloads, audio merging and
  thumbnails.

Eclipse Temurin (Java runtime)
  https://adoptium.net (source: https://github.com/adoptium)
  Version: Temurin 21.0.12.1+1 (OpenJDK 21)
  License: GPL-2.0 with the Classpath Exception.
  Ships in extension-engine/runtime/ (app folder and Zangetsu-engines.zip) to
  run the Windows extension engine and the CloudStream engine.

Miwayomi (modified)
  https://github.com/miwayomi/miwayomi
  License: Apache-2.0 (extension-engine/LICENSE).
  The extension engine (miwayomi-all.jar) is built from extension-engine/, based on
  Miwayomi, modified for Zangetsu: authenticated loopback API, native protocol
  adapters, extension compatibility, source preferences and lifecycle
  management. See extension-engine/README.md for every change and
  extension-engine/NOTICE-ANIYOMI.md.

mpv / libmpv
  https://mpv.io (source: https://github.com/mpv-player/mpv)
  License: LGPL-2.1-or-later / GPL-2.0-or-later, depending on the build.
  libmpv-2.dll is the video player, bundled through the media_kit package
  (media_kit_libs_windows_video).

Discord Social SDK
  https://discord.com/developers/docs/discord-social-sdk/overview
  License: Discord's terms for the Social SDK (assets/licenses/discord_social_sdk.txt).
  discord_partner_sdk.dll ships in release builds for Discord status. It is not
  committed to this repository; the app runs without it.

Inno Setup
  https://jrsoftware.org/isinfo.php
  License: Inno Setup License (https://jrsoftware.org/files/is/license.txt).
  The Windows installer (Zangetsu-PC-*-setup.exe) is built with Inno Setup.

Rust desktop app (rust/, in development)

The entries above are for the Flutter app. Its code is on the old-flutter-app
branch and is not on this one.

GPUI (Zed Industries), modified fork by mengdehong
  https://github.com/mengdehong/gpui
  Original: https://github.com/zed-industries/gpui
  License: Apache-2.0 (rust/vendor/gpui/LICENSE-APACHE).
  Copyright 2022 - 2025 Zed Industries, Inc.
  Draws the Rust app's window and screens. Copied into rust/vendor/gpui from
  commit 18afa42672223319508ddae84655fbf24c0caefb. gpui_video_frame inside it is
  MIT. Its IBM Plex Sans and Lilex fonts are under the SIL Open Font License 1.1
  (license files beside the fonts).

GiliGili video player (wenmou)
  https://github.com/mengdehong/GiliGili
  License: MIT (rust/vendor/giligili/LICENSE). Copyright (c) 2026 wenmou.
  The Rust app's video player and mpv build scripts. Copied into
  rust/vendor/giligili from commit 51b59190cde1d45306377149823f0b5df2554298.
  Our changes are listed in rust/vendor/README.md.
  It includes:
    libmpv2-sys, LGPL-2.1 (vendor/libmpv2-sys/LICENSE)
    Anime4K, ArtCNN and other shaders, MIT (shared/media-mpv/shaders/LICENSE)
    FidelityFX CAS and FSR (AMD), MIT (LICENSE.CAS, fsr/LICENSE.AMD)
    FSRCNNX, LGPL-3.0 (shared/media-mpv/shaders/fsrcnnx)

Test builds
  The one for Windows ships our own build of mpv (LGPL-2.1-or-later) with FFmpeg 8.1.4
  (LGPL-2.1-or-later), dav1d (BSD-2-Clause), libplacebo (LGPL-2.1-or-later) and
  libxml2 (MIT) inside. rust/vendor/giligili/scripts builds it and names every
  source. The other DLLs beside it come unchanged from MSYS2
  (https://packages.msys2.org, environments UCRT64 and CLANGARM64), which has their sources:
  libass and fontconfig, FreeType, HarfBuzz, FriBidi, Graphite2, GLib, PCRE2,
  Little CMS, zimg, shaderc, SPIRV-Cross, libpng, zlib, bzip2, Brotli, Expat,
  libiconv, gettext, libunibreak and the GCC or LLVM runtime.
  Those for Mac and Linux ship mpv from the same scripts. On Linux it is under
  GPL-2.0-or-later, and Little CMS (MIT), zimg (WTFPL) and libXpresent (MIT) come
  unchanged from Ubuntu 22.04, with their licenses in the folder "licenses".

libxml2
  https://gitlab.gnome.org/GNOME/libxml2
  License: MIT. Built into our mpv library so that it can read DASH videos.

dirs
  https://crates.io/crates/dirs
  License: MIT OR Apache-2.0
  Finds the user's data folder on each system.

ureq, getrandom and memory-stats
  https://crates.io/crates/ureq, https://crates.io/crates/getrandom and
  https://crates.io/crates/memory-stats
  License: MIT OR Apache-2.0
  Local requests to the extension engine, its secret key, and the memory log.

rustls and webpki-roots
  https://github.com/rustls/rustls, https://github.com/rustls/webpki-roots
  License: Apache-2.0 OR ISC OR MIT, and CDLA-Permissive-2.0 for webpki-roots.
  Secure downloads for the test screen.

sysinfo
  https://crates.io/crates/sysinfo
  License: MIT
  Measures the engines' memory for the test logs.

rusqlite and SQLite
  https://github.com/rusqlite/rusqlite (MIT), https://www.sqlite.org (public domain)
  The app's database.

regex and sha2
  https://github.com/rust-lang/regex, https://github.com/RustCrypto/hashes
  License: MIT OR Apache-2.0
  Title matching, hiding logins in the log, and names of cached pictures.

ring and keyring
  https://github.com/briansmith/ring (Apache-2.0 AND ISC),
  https://github.com/open-source-cooperative/keyring-rs (MIT OR Apache-2.0)
  Hashes of profile PINs, and the system's password store for the login.

tao, wry and webview2-com (Windows)
  https://github.com/tauri-apps/tao, https://github.com/tauri-apps/wry and
  https://github.com/wravery/webview2-rs
  License: Apache-2.0 (tao), Apache-2.0 OR MIT (wry), MIT (webview2-com).
  The window where the person passes a site's check.

Dart source helper (dart-helper/)
  Bridge code from Spyou/Zangetsu-Source-Bridge, copied from the Flutter app.
  Notices: dart-helper/NOTICE.txt, dart-helper/LICENSES and dart-helper/CHANGES.md.
  It includes d4rt 0.2.4 (https://github.com/kodjodevf/d4rt), MIT, with the
  patches listed in dart-helper/third_party/d4rt/PATCHES.txt. Its other Dart
  packages are listed with exact versions in dart-helper/pubspec.lock.

JavaScript for sources (rust/assets/js/)
  bootstrap.js, provider.js, extractor.js, nuvio_harness.js, the extractors and
  the LNReader shell come from the Flutter and mobile apps of Spyou/Zangetsu.
  nuvio_cryptojs.js: crypto-js 4.2.0, MIT, Jeff Mott and Evan Vosberg.
  lnreader_cheerio.js: cheerio and its packages, MIT, BSD-2-Clause and ISC.
  The notices are inside the files. The engine is QuickJS-NG through rquickjs,
  MIT.

Other Rust packages are listed with exact versions in rust/Cargo.lock and are
used under their respective open-source licenses.

Fonts (rust/assets/fonts/)
  Inter, Lato, Montserrat, Noto Sans, Nunito, Open Sans, Poppins, Roboto Flex,
  Rubik and Source Sans 3.
  License: SIL Open Font License 1.1 (rust/assets/fonts/OFL.txt, which also lists
  the copyright of each font).
