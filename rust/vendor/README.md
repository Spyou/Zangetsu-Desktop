# Copied code

We keep our own copies so the app still builds if the originals move or vanish.

| Folder | From | Commit | License |
|---|---|---|---|
| `gpui` | [mengdehong/gpui](https://github.com/mengdehong/gpui), a fork of [zed-industries/gpui](https://github.com/zed-industries/gpui) | `18afa42672223319508ddae84655fbf24c0caefb` | Apache-2.0 |
| `giligili` | [mengdehong/GiliGili](https://github.com/mengdehong/GiliGili) | `51b59190cde1d45306377149823f0b5df2554298` | MIT, with other licenses beside some files |
| `librqbit-tracker-comms` | [ikatson/rqbit](https://github.com/ikatson/rqbit), from crates.io | version 9.1.0 | Apache-2.0 |

The folder structure inside each copy matches the original, so fixes can be compared and brought over.

## What we changed

**gpui**
- Left out the examples, benchmarks, website and symlinked license files.
- `crates/gpui/src/gpui.rs`: turned off the missing-documentation warnings.

**giligili**
- Only the video player and its mpv build script are here.
- `scripts/desktop/build-libmpv`: builds libxml2 and turns on FFmpeg's `dash` demuxer. It also removes an FFmpeg call that crashed when two DASH videos played at once.
- `scripts/desktop/macos/libmpv-videotoolbox.patch`: draws styled subtitles on pictures that go straight to the window.
- `apps/desktop/media-mpv/build.rs`, `src/playback/library.rs`: load only our own mpv, from beside the app, its `lib` folder (Linux) or `MPV_DIR`.
- `apps/desktop/media-mpv/src/playback.rs`: `ZANGETSU_TEST_AUDIO` replaces the sound card in tests.
- Common log messages and the errors of a video that fails are in English. Other messages are still Chinese, so never show them to users.
- `shared/media-core/src/source.rs`, `shared/media-mpv/src/lib.rs`, `request.rs`: request headers, ClearKey keys and styled subtitles for online streams.

**librqbit-tracker-comms**
- `src/tracker_comms_udp.rs`: works on a PC where IPv6 is switched off.
