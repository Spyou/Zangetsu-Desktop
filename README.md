# Zangetsu Desktop in Rust

The new Zangetsu desktop app for Windows, Mac and Linux, built with Rust and
GPUI. It is in early development and has no release yet.

- [`plan.md`](plan.md): the tasks and rules
- [`feature-list.md`](feature-list.md): every feature the app must have
- [`rust/`](rust): the code
- [`extension-engine/`](extension-engine): the Java engine for Mihon and Aniyomi extensions
- [`cloudstream-engine/`](cloudstream-engine): the Java engine for CloudStream extensions
- [`dart-helper/`](dart-helper): the program that runs Dart sources

The current Flutter app is on the
[`old-flutter-app`](https://github.com/Spyou/Zangetsu-Desktop/tree/old-flutter-app) branch.

## Progress

**6 of 30 tasks done, 6 in progress, 4 built.** Last updated on 2 January 2027. The full
details and test results are in [`plan.md`](plan.md).

✅ done · 🔨 in progress · 🧪 built, tested at the end · ⬜ not started · ⛔ blocked

### Phase 0: Agree first

| | Task | What is done and tested |
|---|---|---|
| ✅ | 1. Feature list | Approved on 31 December 2026 |
| 🔨 | 2. Test PCs | Windows is done. A Mac and a Linux PC still need testers |
| ✅ | 3. Java engine source | Recovered, and builds from source |

### Phase 1: Prove it

| | Task | What is done and tested |
|---|---|---|
| ✅ | 4. Branch and empty app | Builds on all three systems |
| 🔨 | 5. Video on Windows | 3 hours without a crash or a dropped frame. Real-PC checks left: 4K, styled subtitles, Anime4K, resizing, fullscreen, sleep and wake |
| 🔨 | 6. Video on Mac and Linux | Automatic tests pass. A real Mac and a real Linux PC still have to try it |
| ✅ | 7. Speed | 1,000 posters on the Windows PC: no missed frames, at most 113 MB, window open in 0.19 s |
| 🔨 | 8. Java and Dart sources | All four kinds work on Windows. Mac and Linux are left, see below |
| ⏭️ | **Stop: Spyou decides whether to go on** | Skipped by the dev for now. Spyou still decides before any release or merge |

### Phase 2: First beta

| | Task |
|---|---|
| ✅ | 9. Bring back what we need from the Flutter app |
| ✅ | 10. Base: networking, database, settings |
| 🔨 | 11. Login and profiles |
| 🧪 | 12. Sync |
| 🧪 | 13. Backups and old data |
| 🧪 | 14. Sources inside the app: Zangetsu JS, Nuvio, Stremio, Mangayomi JS |
| 🧪 | 15. Java and Dart sources, finished |
| 🔨 | 16. Torrents and TorBox playback |
| ⬜ | 16b. Catalogues and matching |
| ⬜ | 17. Main screens: Home, search, details |
| ⬜ | 18. Other screens: My List, history, settings |
| ⬜ | 19. Player |
| ⬜ | 20. Beta 1 |

### Phase 3: Everything else

| | Task |
|---|---|
| ⬜ | 21. Downloads |
| ⬜ | 22. Manga |
| ⬜ | 23. Novels |
| ⬜ | 24. Trackers and Discord |
| ⬜ | 25. Comments and extras |
| ⛔ | 26. Watch Together: needs a server change |
| ⬜ | 27. Languages |
| ⬜ | 28. Full check on all three systems |
| ⬜ | 29. Switch over |

### Tested on each system

| | Windows | Linux | Mac |
|---|---|---|---|
| Builds and automatic tests | ✅ | ✅ | ✅ |
| DASH and ClearKey video | ✅ | ✅ | ✅ |
| Long video on a real PC | ✅ 3 hours | ⬜ | ⬜ |
| Speed test on a real PC | ✅ | ⬜ | ⬜ |
| Aniyomi source | ✅ | ⬜ | ⬜ |
| CloudStream source | ✅ | ✅ | ⬜ |
| Mihon source | ✅ | ✅ | ⬜ |
| Dart source | ✅ | ✅ | ⬜ |
| Site with a Cloudflare check | ✅ | ⬜ | ⬜ |

### Devices used

| Device | System | What ran on it |
|---|---|---|
| Serenity-MIST's PC: Intel Core i5-8250U, UHD Graphics 620, 24 GB RAM | Windows 11 Pro | 3-hour video, ClearKey video, speed test, and the Aniyomi, CloudStream, Mihon and Cloudflare tests |
| GitHub's test machine, no graphics card | Windows Server 2025 | Every build and automatic test, the Dart source |
| GitHub's test machine, no graphics card | Ubuntu 24.04 | Every build and automatic test |
| GitHub's test machine | macOS 26 | Every build and automatic test |
| Development server, no graphics card | Linux | The CloudStream, Mihon and Dart sources |
| **Needed:** a real Mac and a real Linux PC | | Nothing yet |

## Run it

Install [Rust](https://rustup.rs), then:

```bash
cd rust
cargo run
```

On Ubuntu, first install `libfontconfig-dev libwayland-dev libx11-xcb-dev libxkbcommon-x11-dev pkg-config`.

## License

GPL-3.0 with additional terms. See [`LICENSE`](LICENSE) and [`NOTICE.md`](NOTICE.md).
