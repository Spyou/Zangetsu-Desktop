# Zangetsu Desktop in Rust: plan for the desktop dev

**Goal:** replace the Flutter desktop app with a smooth native one for **Windows, Mac and Linux**, from one shared codebase.
**Scope:** every feature and every provider type in the current desktop app, plus the newer mobile ones. Nothing is dropped unless Spyou says so.
**Built with:** Rust 1.100.0, GPUI, mpv through `libmpv2`, SQLite for data on the PC.
**Repo:** `Spyou/Zangetsu-Desktop`, branch `zangetsu-rust`. The dev builds all three systems. Spyou approves the design and owns the VPS.

## Checked commits
| Before task | Mobile (`Spyou/Zangetsu` `main`) | Flutter desktop (`Spyou/Zangetsu-Desktop` `main`) |
|---|---|---|
| 1 | `da717a1` (31 Dec 2026) | `d0ddfd4` (31 Dec 2026) |
| 4 | `da717a1` (31 Dec 2026), no new commits | `d0ddfd4` (31 Dec 2026), no new commits |
| 5 | `da717a1` (31 Dec 2026), no new commits | `d0ddfd4` (31 Dec 2026), no new commits |

## Flutter numbers on Windows
Measured in December 2026 on an Intel Core i5-8250U with UHD Graphics 620, 24 GB RAM and Windows 11 Pro. App: 2.3.9 Beta 2. The start and dropped-frame numbers use a test build with the watch-page glow off.

| What | Flutter now | Rust target (half) |
|---|---|---|
| Window appears | about 0.95 s (first launch 1.6 s) | about 0.5 s |
| Startup steps finished | about 2.5 s (first launch 3.7 s) | about 1.25 s |
| Memory, idle on Home for 90 minutes | 354 MB average, 498 MB peak | about 177 MB average |
| Memory, video playing for 1 hour | 870 MB average, 1,038 MB peak | about 435 MB average |
| Dropped frames, downloaded episode | 6 logged, no rate | none set |

- **Start:** no launch came right after a reboot. "Startup steps finished" isn't Home fully drawn: its rows came about 1.4 s later on the first launch.
- **Memory:** Zangetsu alone, without the Java engines. The video number includes a leak and climbs with time, so compare both apps after the same playing time.
- **Still to measure:** a start after a reboot, the same video for a set time in both apps, and frames dropped while scrolling, which task 7 needs.

## Waiting for the server check
Is `mylist_series_groups` live on the VPS, and are the comment notification and mute functions? SYN-09, SYN-11 (task 12) and COM-12 to COM-15 (task 25) wait until this is checked.

## Rules
- **All three systems from day one.** Every change must build on Windows, Mac and Linux. Keep system-specific code in small separate parts (video, web window, installer, media keys).
- **Build each system on its own machine**, using GitHub Actions. Don't build the Mac app from Windows: GPUI, mpv and signing need Apple's tools.
- Work on Windows first inside each task, then check Mac and Linux before the phase ends.
- When a task starts or is ticked, update the progress table in `README.md` too.
- A task is done only when its test passes on a real PC. Show the result (numbers, video or log) before starting the next one.
- **Never change the VPS:** no new tables, routes, functions, settings or logins. The Rust app uses only what is already there. If something seems missing, stop and ask Spyou.
- Use test accounts only: sync bugs can damage mobile users' data.
- **The mobile/TV app (`Spyou/Zangetsu`, `main`) is the reference.** This plan was checked against commit `da717a1` (31 Dec 2026).
- **Before each task, check what changed there** since the last checked commit, mainly sync, login, backup, comments, sources and `server/`. Write the new commit in `plan.md`, and add anything desktop needs to the feature list.
- Rust betas go in a **separate repo**. The Flutter updater offers any newer release with a `-setup.exe`, even a pre-release, so a beta here could replace users' apps.
- The Rust app uses its own data folder and never touches the Flutter app's files.
- `main` gets Flutter bug fixes only, no new features.
- Follow the memory rules in [`feature-list.md`](feature-list.md). They come from leaks already fixed in the Flutter app.
- Keep license notes for copied code in `NOTICE.md`. Follow `AI_POLICY.md` if you use AI.

## All providers and how they run
- **Inside the app:** Zangetsu JS, Nuvio, LNReader and Mangayomi JS (QuickJS), and Stremio (web requests).
- **Java engine, Java 21:** CloudStream, Aniyomi and Mihon. Optional download.
- **Small Dart helper program:** Mangayomi sources written in Dart. Optional download, no Flutter in it.

## Phase 0: Agree first
- [x] **1. Feature list.** Done: [`feature-list.md`](feature-list.md), approved on 31 Dec 2026. List every feature in the Flutter app and put a task number next to each one, so nothing is forgotten. Then add these mobile changes that came after desktop's last copy (21 Dec):
  - Sync and backup: series groups saved to the account, reading progress kept after logout, fuller backups (22–27 Dec).
  - Comments: reply and upvote notifications, muted threads.
  - Sources: Nuvio plugins, matching on every title variant, Mangayomi image headers, Aniyomi lazy videos and torrents, failed updates keep the old version.
  - Player: episode card while loading, audio track and speed remembered per show, better subtitle search, "Smooth motion".
  - Downloads and reader: every audio language kept, downloads restored after a reinstall, new reader controls.
  - Skip phone-only and TV-only changes.
  - *Test: Spyou approves the list.*
- [ ] **2. Test PCs.** One Windows PC with Intel or AMD graphics, a real Mac (Apple chip, plus Intel if we support it) and a real Linux PC (Wayland and X11). Virtual machines aren't enough for video. *Test: every machine has a named tester, and Flutter's startup time, memory and dropped frames are written down on Windows.*
  - Windows with Intel graphics: done by the dev (Serenity-MIST), see [Flutter numbers](#flutter-numbers-on-windows). A second Windows PC with 8 GB RAM was only an idea and is dropped. Still to come: the Mac, the Linux PC, and a named tester for both.
- [x] **3. Java engine source.** Find the source of the modified Miwayomi engine (`miwayomi-all.jar`), so that we can fix bugs. The dev made it, but the source wasn't in any repo or release. It is now recovered in [`extension-engine/`](extension-engine): the public [Miwayomi](https://github.com/miwayomi/miwayomi) at `a3a776e` plus our changes. *Test: it builds, or we agree to reuse the existing file.* It builds, and the old and new file gave the same answers to the same 50 or so calls, apart from the `ProtoBuf` fix.

## Phase 1: Prove it
- [x] **4. Branch and empty app.** Done on 31 Dec 2026: [all three builds passed](https://github.com/Spyou/Zangetsu-Desktop/actions/runs/52962815608). The window has been opened on Linux and on GitHub's Windows machine, not yet on a Mac. Bring in this `plan.md` and `feature-list.md`, open a GPUI window, and set up automatic builds for Windows, Linux and Mac. *Test: all three builds pass and `main` is unchanged.*
- [ ] **5. Video.** Use the player from [GiliGili](https://github.com/mengdehong/GiliGili) (MIT, commit `51b5919`).
  - Start with `apps/desktop/media-mpv`. It also needs `media-output`, `components`, `memory-allocator`, `shared/media-core`, `shared/media-mpv` and `vendor/libmpv2-sys`.
  - It needs the GPUI fork `mengdehong/gpui` at `18afa42`. Keep our own copy of both.
  - Backup if it fails: the [mpv-engine](https://github.com/ophymx/mpv-engine) library, with our own GPUI video part. This is more work, so ask Spyou first.
  - **Add DASH to the mpv build first.** `scripts/desktop/build-libmpv` leaves out libxml2 and the `dash` demuxer, so normal DASH videos can fail too. Build libxml2, then add `--enable-libxml2` and `dash` to `--enable-demuxer`. Check the Windows mpv file we ship as well.
  - Use FFmpeg 8.1 or newer. It takes several ClearKey keys.
  - *Test on Windows: a normal DASH video, a ClearKey one with one key, and one with different video and audio keys. Also 4K, styled subtitles, Anime4K, resize, fullscreen, sleep and wake, and 2 hours without a crash or growing memory.*
  - **So far (31 Dec 2026):** our own mpv builds with DASH. Normal DASH and ClearKey with one and two keys play in automatic tests on Windows, Linux and Mac, and at least 98% of the pictures are identical to the unencrypted clip (100% in most runs). Two DASH videos at once crashed because of a bug in FFmpeg; our mpv build fixes it. Styled subtitles, seeking and 4K were seen working on Linux without a graphics card, and 20 minutes of play stayed at 344 MB.
  - Styled subtitles, Anime4K and resizing while playing also pass automatic tests on Windows and Mac.
  - **Dev's Windows PC, 1 Jan 2027:** a 90-minute 720p film played twice, 3 hours without a crash. All 260,000 pictures were drawn on the graphics card, 0 were dropped, and sound and picture stayed together. Memory was 435 MB on average in the first hour (Flutter: 870 MB, with another video). It rose once, from 435 to 630 MB in the last 4 minutes of the film, and then stayed near 650 MB for the whole second time, including those same minutes. So it doesn't keep growing, but the cause isn't known yet.
  - **Still to test on a real Windows PC:** 4K, styled subtitles, Anime4K, resize, fullscreen, sleep and wake. Also find out why that film needs 430 MB from the start, when a 720p episode needed 150 to 215 MB.
  - The mpv file that the Flutter app ships (2.3.9 Beta 2) has DASH, but its FFmpeg is 7.1.5, so it takes only one ClearKey key.
  - For task 19: without a key the player says "ended", not "failed". Show a clear error.
- [ ] **6. Video on Mac and Linux.** Both use a patched mpv that we build ourselves (`scripts/desktop/build-libmpv`), with the same DASH fix and FFmpeg version. *Test: the same checks as task 5 on a real Mac and Linux PC, with a 30-minute run.*
  - On Mac, pictures go straight from the decoder to the window, so our mpv patch draws styled subtitles on them first. An automatic test on Mac confirms it. Dolby Vision videos don't get them this way yet.
  - **So far (31 Dec 2026):** our mpv builds on both, and [the DASH and ClearKey tests pass](https://github.com/Spyou/Zangetsu-Desktop/actions/runs/52967231565) on both, drawn without the graphics card. A real Mac and a real Linux PC still have to run the full checks.
- [x] **7. Speed.** A grid of 1,000 posters. *Test: on the same PC, startup and memory (without Java) are at most half of Flutter's, and under 1% of frames drop while scrolling.*
  - **So far:** `zangetsu-rust --poster-test` scrolls through 1,000 posters and prints start time, missed frames and memory. At most 120 pictures are in memory at once. The numbers have to come from the Windows PC in [Flutter numbers](#flutter-numbers-on-windows), with a release build.
  - **On that PC, 1 Jan 2027:** 3,601 frames at 60 Hz, 0 missed, longest gap 19 ms. Memory was 126 MB at most. The window opened after 0.21 s and the first screen was full after 0.31 s. That run first made its test pictures, and its clock started only after that, so it was run again.
  - **Second run, start time included:** the window opened after 0.19 s and the first screen was full after 0.29 s. Memory was 113 MB at most, and 0 of 3,601 frames were missed. Every number is under half of Flutter's. This is only the poster grid, so measure the real Home again in task 17.
- [ ] **8. Java and Dart providers.** Prove the hard providers early.
  - CloudStream uses JSON over stdin/stdout. Miwayomi uses local HTTP with a key and won't start on Java 20 or older.
  - Dart helper: build `third_party/zangetsu_source_bridge` and `third_party/d4rt` into a small program. Replace its few Flutter imports first (`cloudflare_http.dart`, `runtime_worker.dart`, `js_runtime.dart`).
  - *Test on Windows, Mac and Linux: one CloudStream, Aniyomi, Mihon and Dart Mangayomi source each go from search to a playable link or pages, including one Cloudflare site.*
  - **So far:** `rust/crates/engines` starts all three engines and `dart-helper` is the Dart program (17 MB, no Flutter). CloudStream's own test extension goes from its home page to a link, a made-up Dart source goes from search to a link, and the Aniyomi and Mihon engine starts and answers. All of this passes on Windows, Mac and Linux. A stuck Dart source is ended alone, and a Cloudflare page is reported so that the app can open its window.
  - Real websites, tried by hand on Linux: CloudStream and a Dart source both find a film on the Internet Archive and its link.
  - The Mihon source Pepper&Carrot goes from its list to its pages and a picture, tried by hand on Linux. It needed the `ProtoBuf` fix in our engine.
  - The Aniyomi source Newgrounds loads, but its site refuses our test server (403).
  - On the dev's Windows PC a Mihon source with a Cloudflare check is recognised and the message appears.
  - The test screen has a small Windows window where the person passes the check, and the source tries again with that session. On the dev's PC (1 Jan 2027) the Mihon source Manganato listed its titles after the check and opened a chapter with its pages. Spyou still has to confirm it, see `question.md`.
  - On the dev's Windows PC (1 Jan 2027) the Aniyomi source Anikoto and the CloudStream source MovieBox both play a video.
  - **Windows is done:** all four kinds work with real sources, one of them behind Cloudflare. Dart was only run on GitHub's Windows.
  - **Still to test:** real sources on Mac and Linux. Linux misses Aniyomi, and Mac misses all four. The Cloudflare window is only on Windows, so that part has to wait for task 15 there.
- **Throwaway test screen**, asked for by the dev so that testers can use tasks 4 to 8 themselves: pick a source, search, play or read, and add sources. It also logs the time of every frame. All of it is in `rust/crates/app/src/throwaway`, and task 17 deletes that folder.
- [ ] **STOP: Spyou decides.** If 5, 6, 7 or 8 fails, talk before doing more.
  - **2 Jan 2027:** the dev said to go on with the next tasks and to do the open tests of 2, 5, 6 and 8 at the end. Boxes are still ticked only after their test. Merging to `main` and releasing stay with Spyou.

## Phase 2: First beta (Windows, Mac and Linux)
- [x] **9. Bring back what we need.** The dev had the old code removed from `zangetsu-rust` early, during task 4. All of it is still on `old-flutter-app` (commit `d0ddfd4`), so old file paths in this plan mean that branch. If `main` got more fixes, update that branch first. Don't create `flutter-legacy`. Tasks 5 and 8 can bring back the parts they need sooner.
  - **Move the JavaScript inside `lib/core/provider/js_bootstrap.dart` to its own `.js` file.** Zangetsu providers need it.
  - Bring back icons, fonts, translations, `assets/js`, `extractors`, `packages/cs3_engine` (engine, assets, tools), the Dart helper's code and licenses.
  - **Built (2 Jan 2027):** everything is back, unchanged: `rust/assets` (fonts, icons, brand, translations, JavaScript, extractors, licenses) and `cloudstream-engine`. The JavaScript of `js_bootstrap.dart` is now `bootstrap.js`, `provider.js` and `extractor.js`. The Rust app and the Dart helper build on Windows, Mac and Linux.
  - *Test: the Rust app and Dart helper build, and every file listed here is there.*
- [x] **10. Base.** Models, networking, SQLite, settings and a memory log. *Test: automatic tests for no internet, damaged data and a crash while saving.*
  - **Built (2 Jan 2027):** `rust/crates/base` with the models, title matching, database, settings, web requests, connection watcher, picture cache and log redaction. All tests of this task pass on Windows, Mac and Linux: no internet, damaged data, and 8 kills while saving. The screens for it (splash, boot error, storage page, "Share logs") come with tasks 17 and 18.
- [ ] **11. Login and profiles.** `sb.zangetsu.online` for login, `sync.zangetsu.online` for data. Handle `zangetsu://` links without breaking the Flutter app. *Test: login, restart, expired session, profile PIN.*
  - **In progress (2 Jan 2027):** `rust/crates/account` signs in, up and out, renews the login, resets the password, changes the name and checks a PIN offline. Viewer profiles work offline and are sent later, PINs are set, changed, recovered and removed on the server, and share links are made and read. Tested only against a made-up server. No internet or server trouble never signs anyone out. The login is kept in Windows' Credential Manager or Mac's Keychain, and in a file for this user only on Linux.
  - Each account and the guest keep their own data on a PC, so they can't mix.
  - Profile pictures are made small enough and uploaded. A `zangetsu://` link goes to the copy of the app that is running, and the Flutter app keeps its links.
  - **Still to build:** the screens. Then try it with a test account.
- [ ] **12. Sync.** My List, history, reading history, categories and series groups. Follow the **mobile app's** rules.
  - **Built (2 Jan 2027):** `rust/crates/library` saves My List, statuses, history, positions, categories and series groups on this PC first, and sends them when the server can be reached. Tested with two devices and a made-up server: offline changes on both, deletions, unsent deletions, 1,100 titles, a locked profile, and an account change in the middle. Nothing is lost.
  - Better than the mobile app: categories, statuses and history removed offline are sent later too, and two categories with the same name made offline become one.
  - Mobile app checked at `4b2e362e`.
  - **Still to test:** a real phone and PC with a test account.
  - The newest history entry wins. My List uses deletion markers and a sync version.
  - Use `mylist_series_groups`. **Never add `series_groups` to the server:** old apps could delete people's groups.
  - *Test: port the Dart sync tests; change the same item on a phone and PC, offline and online, and lose nothing.*
- [ ] **13. Backups and old data.** Make file, cloud and automatic backups, and restore them. Read the Zangetsu backup file and offer to reinstall the user's providers. Tell users they may need to log in again. *Test: item counts match a real backup; for each kind, back up, reset the app and restore.*
  - **Built (2 Jan 2027):** `rust/crates/backup` reads and writes the same backup file as the phones and the Flutter app, as a file, in the cloud and automatically. A restore only adds, never replaces something newer, and can be undone. Nothing of an old backup is lost: what the app can't use yet is kept and goes into the next backup. Tested with a made-up phone backup with all odd cases, for a file and the cloud, into an empty app.
  - Settings keep the mobile app's names, so backups need no translation.
  - **Still to do:** try a real backup of the dev, and install the sources again (tasks 14 and 15) from the list that the backup gives.
- [ ] **14. Providers inside the app.** Zangetsu JS, Nuvio, Stremio and Mangayomi JS.
  - Nuvio is only in the mobile app today. Bring over `nuvio_harness.js` and `nuvio_cryptojs.js` from its `assets/js`, and port `lib/core/nuvio`.
  - *Test on all three: search, details and links for each type; a broken source can't freeze the app.*
  - **In progress (2 Jan 2027):** `rust/crates/scripts` runs Zangetsu's own JavaScript sources. Each source has its own engine and thread, so one that hangs or uses too much memory is stopped alone and works again afterwards.
  - `rust/crates/sources` installs Zangetsu sources and Nuvio plugins from repos, and Stremio addons from their link. Each profile has its own list. A failed update keeps the old version. Stremio addons are the same on all devices of an account, and their links are only saved encrypted.
  - Mobile app checked at `4b2e362e`.
  - Mangayomi JS and the source proxy (HTTP and SOCKS5) are in too. **Still to test:** real repos on a PC.
- [ ] **15. Java and Dart providers, finished.** Install, update and remove extensions, stop engines when idle, and add a Cloudflare window.
  - The current engine download is Windows only. Make one for each system and chip type (Intel/AMD and ARM).
  - Each system needs its own web window (WebView2, WKWebView, WebKitGTK).
  - **Built (2 Jan 2027):** CloudStream, Aniyomi, Mihon and Mangayomi Dart sources install, update, go off and on, and uninstall. Engines start when needed, again after a crash, and stop after 20 minutes without use. A failed update keeps the old version. All of them can use the source proxy.
  - Also in: adding any link or short code (the app finds out what it is), updating all, a health test, the language filter, saved checks, and sources in backups.
  - The Mihon engine now knows the extension format 1.7, and lets a source load its own pages. Before that, none of five new Mihon extensions worked. Now all five do.
  - GitHub makes a pack of engines for six systems: Windows, Mac and Linux, each for Intel/AMD and ARM. The app can download one. It needs an address first (question 7).
  - Tried with real repos of every kind: `cargo run -p sources --example try_repos` with your own list of links.
  - Mobile app checked at `621d6b63`.
  - **Still to do:** the web window on Mac and Linux, after Spyou answers question 6, and the PC test.
  - *Test: works on all three without Java installed; recovers if an engine crashes.*
- [ ] **16. Torrents and TorBox playback.** Many Stremio addons need this. Try the Rust library [librqbit](https://github.com/ikatson/rqbit) first. *Test on all three: a magnet link starts playing, seeking works, the right file is picked from a season pack, a TorBox link plays, and temporary files are removed.*
  - **Built (2 Jan 2027):** `rust/crates/torrents`. librqbit works, so no other library is needed. The player gets an address on the PC that only it knows, and what it asks for is downloaded first. It picks the right episode of a season, two players can share a torrent, and the files go when the video closes.
  - TorBox: sign-in by key or code, instant links, preparing the top links, and the same filters and templates as the mobile app, with the same names in backups.
  - The source proxy doesn't cover torrents. The screens have to say that others can see the person's address.
  - **Still to test:** a real magnet link and a real TorBox account on a PC.
- [ ] **16b. Catalogues and matching.** AniList, MAL, TMDB and Simkl catalogues, Auto Resolve, source priority and "Wrong title?". *Test: the same titles as the mobile app find the right show on each source type, whichever title language is shown.*
  - **Built (2 Jan 2027, mobile app at `621d6b6`):** `rust/crates/catalogue`. All four catalogues answer, and the other one helps out when the chosen one is down. The saved home page shows at once, also without a connection.
  - Auto Resolve asks three sources at a time and keeps the order. It knows episodes by their number, so a recap or a missing episode doesn't shift the others. Matches, order and choices have the same names as on the phones.
  - Tried with `try_titles`: three titles in all three title languages found the right show on Zangetsu and Mihon sources.
  - **Still to test:** CloudStream, Aniyomi and Mangayomi sources, and "Wrong title?" on its page (task 17).
- [ ] **17. Main screens.** Home, search and details. Use the new desktop design, not the phone looks, but keep the functions. *Test: mouse, keyboard, small and large windows; Spyou approves the look.*
- [ ] **18. Other screens.** My List, history, settings, shortcuts and first-time setup. *Test: same as 17.*
- [ ] **19. Player.** Our controls, tracks, subtitles and subtitle search, resume, skip intro, next episode, mini player and external player. ClearKey channels go through `cenc_decryption_key` first; if that fails, tell Spyou. *Test: a full episode, a dead link and a slow network.*
- [ ] **20. Beta 1.** Windows `-setup.exe`, Mac `.dmg` and Linux AppImage, plus an updater, in the separate repo. The release notes and the app must say clearly that trackers come later (task 24). The Mac app needs an Apple Developer account for signing, or users will see a warning. *Test: install, update and uninstall on a clean machine of each type, with the Flutter app still working beside it on Windows.*

## Phase 3: Everything else
- [ ] **21. Downloads.** Direct files, HLS, DASH, torrents and TorBox, with every audio language. Needs FFmpeg 8.1 or newer on all three systems. *Test: close the app mid-download, then resume; the file plays.*
- [ ] **22. Manga.** Mihon and Mangayomi (JS and Dart), the reader, chapter downloads and page translation. *Test: long chapters, saved position, low memory.*
- [ ] **23. Novels.** LNReader and Mangayomi (JS and Dart), the reader, read aloud and EPUB export. *Test: long chapters and Arabic text.*
- [ ] **24. Trackers and Discord.** AniList, MAL, Simkl, MangaBaka and Discord status. *Test: login and progress update on each.*
- [ ] **25. Comments and extras.** Comments, moderation, notifications, stats, schedule, trailers and announcements. *Test: works with a test account; moderation only shows for staff.*
- [ ] **26. Watch Together (blocked).** We want it, but it needs `/realtime`, which the VPS answers with 404. It can't work without a VPS change, so hide it until Spyou decides. *Test: no broken button; once allowed, a phone and a PC in one room.*
- [ ] **27. Languages.** All 12, including right-to-left Arabic. *Test: no missing or cut-off text.*
- [ ] **28. Full check on all three.** *Test: every line of the feature list passes on real Windows, Mac and Linux machines.*
- [ ] **29. Switch over.** Do a last check against the newest mobile release, then merge to `main` only when Spyou says so. *Test: a Flutter user updates and keeps their list and history, and the VPS setup is unchanged.*

## Please check
- The speed targets in task 7 are our proposal. Adjust them after task 2.
- Manga and novels come after Beta 1. All video providers, torrents and TorBox are in Beta 1.
