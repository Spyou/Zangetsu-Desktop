# Feature list for the Rust app (task 1)

**Status:** approved on 31 Dec 2026. This is the final feature list.
**Flutter desktop checked at:** `d0ddfd4` (31 Dec 2026), on `Spyou/Zangetsu-Desktop` `main`.
**Mobile app checked at:** `da717a1` (31 Dec 2026), the newest commit on `Spyou/Zangetsu` `main` that day.

## How to use it
- **254 features**, each with an ID and the plan task that builds it. Task 28 ticks off every ID on Windows, Mac and Linux.
- **New** (48 of them) means a mobile feature or fix that Flutter desktop doesn't have.
- The list comes from reading the code, not from using the app. If a feature turns out to be missing, add it with a new ID.
- IDs never change. A dropped feature's ID is retired, not reused.
- Where a feature says Windows, tray or taskbar, Mac and Linux get their own version of it.

## Decisions
1. **Backups:** task 13 covers file, cloud and automatic backups.
2. **Catalogues and matching:** they get their own task, 16b, before task 17.
3. **Trackers:** Beta 1 ships without them. The release notes and the app must say so clearly.
4. **ClearKey, seek bar previews and manga page translation:** all three stay.
5. **Encrypted DNS:** skipped for now. The source proxy (SRC-24) covers it.
6. **Server:** still being checked, see below. Nothing on it gets changed.
7. **Design:** use the new desktop design, not the phone looks. Keep the functions.

**Still open:** is `mylist_series_groups` live on the VPS, and are the comment notification and mute functions? SYN-09, SYN-11 and COM-12 to COM-15 wait until the server has been checked.

## Changes to the plan
These are already worked into [`plan.md`](plan.md).

- **Tasks 5 and 6: DASH in mpv.** GiliGili's `scripts/desktop/build-libmpv` turns every FFmpeg part off, then lists the ones it wants. The `dash` demuxer and libxml2 are missing, so normal DASH videos can fail too, not just ClearKey.
  - Build libxml2, then add `--enable-libxml2` and `dash` to `--enable-demuxer`.
  - The same script builds the Windows, Mac and Linux files, so fix it before task 5. Check the Windows mpv file we really ship as well.
  - Use FFmpeg 8.1 or newer. GiliGili already uses 8.1.4.
  - *Test on all three: a normal DASH video, a ClearKey one with one key, and one with different video and audio keys.*
- **Task 9:** `Spyou/Zangetsu-Desktop` already has an `old-flutter-app` branch at `d0ddfd4`. Use it, and don't create `flutter-legacy`. If `main` gets more fixes, update the branch before task 9 starts.
- **Task 13:** also make file, cloud and automatic backups. *Test: back up, reset the app and restore, for each kind.*
- **Task 16b (new): Catalogues and matching.** AniList, MAL, TMDB and Simkl catalogues, Auto Resolve, source priority and "Wrong title?". *Test: the same titles as the mobile app find the right show on each source type, whichever title language is shown.*
- **Task 20:** tell beta users that trackers come later.
- **Task 21:** needs FFmpeg 8.1 or newer on all three systems.
- **Tasks 22 and 23:** also cover Mangayomi manga and novels, in JS and Dart.

## Memory rules
Flutter desktop had to fix these memory problems (`b21bce1` to `d0ddfd4`). The Rust app should avoid them from the start.

| Rule | Why | Tasks |
|---|---|---|
| Free a picture when its card is gone, even if it finishes loading later | Posters that scrolled away were never freed | 7, 17 |
| Decode each picture once, and share a load that is already running | Posters were decoded again each time they came back | 7, 17 |
| Decode pictures at the size shown, logos too | A page of 2,000 px logos took gigabytes | 7, 17 |
| Free the copies made for colours, banners and covers | Full-size copies stayed in memory | 17 |
| Build rows at most two screens ahead | Built rows kept posters outside the picture limit | 7, 17 |
| Load a row's next pictures only after it is moved sideways | Every visible row loaded a second screen at once | 17 |
| Set mpv's `demuxer-donate-buffer` to `no` | Watched video filled the buffer: about 520 MB in an hour | 5, 19 |
| Never open a second page trailer over the first | The hidden one kept playing and never closed | 17 |
| Make idle Java engines give memory back: G1 collector with a clean-up every 30 seconds | One kept 1.6 GB when it needed 150 MB | 8, 15 |
| Log memory from the start (APP-13) | Leaks are hard to find without it; tasks 5 and 7 need the numbers | 5, 7, 10 |

## ClearKey test (PLY-23)
Tried on Linux with mpv 0.37 and FFmpeg 6.1, on clips we encrypted ourselves. **It works when video and audio share one key.**

| Stream | Result |
|---|---|
| DASH, right key in `cenc_decryption_key` | Plays; every frame matches the original, sound is right |
| DASH, no key or a wrong key | Doesn't play |
| DASH, audio with a different key | Doesn't play with one key |
| Direct MP4 link | Needs `decryption_key` instead |

- Pass the key with mpv's `demuxer-lavf-o`. Providers give it as base64url; FFmpeg wants hex.
- For several keys, FFmpeg 8.1 has `cenc_decryption_keys` (DASH) and `decryption_keys` (direct MP4). 8.0 takes only one key. We haven't tried several keys yet.
- Still to test: a real live channel, and our own mpv build on Windows and Mac.

## Features

### Startup, storage and logs

| ID | Feature | Task |
|---|---|---|
| APP-01 | Splash screen first, while the network check and data loading run behind it | 10 |
| APP-02 | Works offline: detects no internet, retries by itself, syncs on reconnect | 10 |
| APP-03 | Boot error screen: details, copy, retry, reset app data | 10 |
| APP-04 | Damaged local data is detected and kept, never silently wiped | 10 |
| APP-05 | App data folder, with "Open app data folder" | 10 |
| APP-06 | Storage page: size and clear button for posters, player and reading cache, source scripts, extension data, logs, downloads | 10 |
| APP-07 | Image cache on disk, with a memory limit based on the PC's RAM | 10 |
| APP-08 | In-app log, freeze detector, "Share logs" with a report code | 10 |
| APP-09 | Incognito mode: pauses history, tracking and Discord | 18 |
| APP-10 | 18+ switches: sources, Aniyomi extensions, catalogue | 18 |
| APP-11 | First-time setup: welcome, how it works, add sources | 18 |
| APP-12 | About page: version, website, source code, contributors, donate, community links | 18 |
| APP-13 | Memory log: app, engines, pictures and players; sent with "Share logs" | 10 |

### Login and profiles

| ID | Feature | Task |
|---|---|---|
| ACC-01 | Sign up, log in and log out, email confirmation, password reset | 11 |
| ACC-02 | Session restore, expired-session reconnect, connection screen | 11 |
| ACC-03 | Offer a backup before logout; ask before losing unsynced data | 11 |
| ACC-04 | Edit account name and photo | 11 |
| ACC-05 | `zangetsu://` links: tracker logins and shared titles | 11 |
| ACC-06 | Viewer profiles: create, edit, delete, switch, launch picker | 11 |
| ACC-07 | Kids profile: hides adult titles | 11 |
| ACC-08 | Profile look: picture, cover, bio, own theme colours | 11 |
| ACC-09 | Avatar from file, drag and drop, paste, link or GIF search (KLIPY), with zoom and crop | 11 |
| ACC-10 | Profile PIN: set, change, remove; works offline and syncs | 11 |
| ACC-11 | Auto-lock after idle, lock when the PC locks, lock now | 11 |
| ACC-12 | Own sources per profile, or use the main profile's sources | 11 |
| ACC-13 | **New:** Show progress while logging out | 11 |
| ACC-14 | **New:** Opening the app signed out is never treated as a logout | 11 |
| ACC-15 | **New:** An old account without a PIN no longer blocks backups | 11 |

### Sync

| ID | Feature | Task |
|---|---|---|
| SYN-01 | My List sync with deletion markers and sync version | 12 |
| SYN-02 | Watch history and resume positions | 12 |
| SYN-03 | Reading history and progress for manga and novels | 12 |
| SYN-04 | Categories | 12 |
| SYN-05 | Followed shows and new-episode notifications (`subscriptions`, `notifications`) | 12 |
| SYN-06 | Sync status indicator, "Sync now", "Sync library to cloud" | 12 |
| SYN-07 | Offline changes are kept and sent later | 12 |
| SYN-08 | Library repair: merges doubles and old addresses of the same title | 12 |
| SYN-09 | **New:** Series groups saved to the account in `mylist_series_groups` (Flutter desktop still asks for `series_groups`) | 12 |
| SYN-10 | **New:** Logout uploads reading progress first, and stays signed in if that fails | 12 |
| SYN-11 | **New:** Series groups come back right after login | 12 |

### Backup and import

| ID | Feature | Task |
|---|---|---|
| BAK-01 | Read a Zangetsu backup file, including phone backups | 13 |
| BAK-02 | Preview, choose parts, safety copy, undo restore | 13 |
| BAK-03 | Reinstall sources from a backup, with progress and a list of failures | 13 |
| BAK-04 | Save a backup to a file | 13 |
| BAK-05 | Cloud backup and restore, with a warning before replacing a phone's backup | 13 |
| BAK-06 | Automatic backups: daily or weekly, folder, how many to keep | 13 |
| BAK-07 | Backup contents: sources and repos, list, history, categories, episode positions, reader settings per title, settings, followed shows, notifications, manual and tracker matches | 13 |
| BAK-08 | Password for backups that hold Stremio addon links | 13 |
| BAK-09 | **New:** Backups also hold daily stats | 13 |
| BAK-10 | **New:** Backups also hold the TorBox filters, never the key | 13 |

### Providers: all types

| ID | Feature | Task |
|---|---|---|
| SRC-01 | Zangetsu JS sources, with extractors and source settings | 14 |
| SRC-02 | Stremio addons: install, order, enable, configure, update, remove | 14 |
| SRC-03 | Stremio catalogues, details, links and subtitles | 14 |
| SRC-04 | Stremio addon setup synced to the account | 14 |
| SRC-05 | Mangayomi JS sources: video, manga and novels | 14, 22, 23 |
| SRC-06 | JS calls have time limits; one broken source can't freeze the app | 14 |
| SRC-07 | CloudStream extensions | 15 |
| SRC-08 | Aniyomi extensions | 15 |
| SRC-09 | Mihon extensions | 15 |
| SRC-10 | Mangayomi Dart sources: video, manga and novels | 15, 22, 23 |
| SRC-11 | LNReader novel plugins | 23 |
| SRC-12 | Repositories: add by link, shortcode, paste or drop; refresh; remove | 15 |
| SRC-13 | Install, update, update all, uninstall, automatic updates | 15 |
| SRC-14 | Clear message for each failed install or load | 15 |
| SRC-15 | Source settings, custom source domain, clear a source's data | 15 |
| SRC-16 | Source language filter and 18+ labels | 15 |
| SRC-17 | Extension engines and FFmpeg: download, status, start, stop when idle, recover after a crash | 15 |
| SRC-18 | Cloudflare window, saved clearance, and replay for the Java engine | 15 |
| SRC-19 | Source health test | 15 |
| SRC-20 | Browse one source: popular, latest, search and its own filters | 17 |
| SRC-21 | **New:** Nuvio plugins: repos, on/off, settings, tester, languages, plugins at once | 14 |
| SRC-22 | **New:** Nuvio links in the source picker and beside Stremio links, grouped by repo | 14 |
| SRC-23 | **New:** Nuvio repo updates run five downloads at a time; switches stay quick | 14 |
| SRC-24 | **New:** Source proxy: HTTP or SOCKS5 with login, for every provider type | 14, 15 |
| SRC-25 | **New:** A failed update keeps the old version, and never turns a disabled source back on | 15 |
| SRC-26 | **New:** Mangayomi: send the headers page images and covers need | 14 |
| SRC-27 | **New:** Aniyomi: resolve lazy videos before playing | 15 |
| SRC-28 | **New:** Aniyomi torrent extensions list and play episodes; batches use the picked episode | 15 |
| SRC-29 | **New:** An updated novel plugin is used straight away | 23 |
| SRC-30 | **New:** Provider pages: search and a list of updates | 15 |

### Catalogues and matching

| ID | Feature | Task |
|---|---|---|
| MAT-01 | Anime, manga and novel info from AniList or MyAnimeList | 16b |
| MAT-02 | Movie and TV info from TMDB or Simkl | 16b |
| MAT-03 | Title language: romaji, English, native | 16b |
| MAT-04 | Catalogue choice: metadata, one source, or Stremio | 16b |
| MAT-05 | Auto Resolve: finds the title across sources in priority order | 16b |
| MAT-06 | Source priority, pinned sources, preferred source per media type | 16b |
| MAT-07 | "Wrong title?" and the Manual matches page | 16b |
| MAT-08 | Season chains and episode numbering across catalogues | 16b |
| MAT-09 | Links between TMDB and anime entries | 16b |
| MAT-10 | **New:** Match on English, romaji and native titles together | 16b |
| MAT-11 | **New:** The source picker lists sources for the title's own type | 16b |

### Home and navigation

| ID | Feature | Task |
|---|---|---|
| HOM-01 | Media selector: Anime, Movies & TV, Manga, Novel | 17 |
| HOM-02 | Sidebar with pages, badges and Arrange tabs | 17 |
| HOM-03 | Featured banner with artwork, logo and trailer | 17 |
| HOM-04 | Continue Watching and Continue Reading, also from trackers | 17 |
| HOM-05 | New from your list, airing today, downloads on Home | 17 |
| HOM-06 | Home rows: show, hide, reorder, reset | 17 |
| HOM-07 | Streaming services, with region choice | 17 |
| HOM-08 | Genre pages and See all | 17 |
| HOM-09 | Poster cards: shape, size, title placement, logo, badges | 17 |
| HOM-10 | Custom poster source by URL pattern | 17 |
| HOM-11 | Hover, keyboard focus and right-click menus everywhere | 17 |
| HOM-12 | Row scrolling, smooth scrolling, list animations | 17 |
| HOM-13 | **New:** Clicked Continue card grows into the episode card | 17 |
| HOM-15 | **New:** Option to fade cards when they leave a list | 17 |

### Search

| ID | Feature | Task |
|---|---|---|
| SEA-01 | Quick search dropdown from the top bar | 17 |
| SEA-02 | Search across all sources, grid or rows, results as they arrive | 17 |
| SEA-03 | Search in the catalogue, chosen sources or the current source | 17 |
| SEA-04 | Filters: genre, year, season, score, tags, status, audio, type | 17 |
| SEA-05 | Sort, suggestions, recent searches, retry failed sources | 17 |

### Details page

| ID | Feature | Task |
|---|---|---|
| DET-01 | Artwork, logo, synopsis, genres, score, where to watch | 17 |
| DET-02 | Autoplay trailer behind the header | 17 |
| DET-03 | Episodes and chapters: list or grid, seasons, ranges, search, reverse, go to | 17 |
| DET-04 | Episode names, pictures, air dates and filler marks | 17 |
| DET-05 | Mark watched or read, including "this and all above"; multi-select | 17 |
| DET-06 | Cast, creators, person pages, relations, recommendations | 17 |
| DET-07 | Source picker, link list, choose link before playing | 17 |
| DET-08 | Stremio link list with search, filters and sorting | 17 |
| DET-09 | Copy title, share, open source page, list status, alerts | 17 |

### My List, history and schedule

| ID | Feature | Task |
|---|---|---|
| LST-01 | My List with statuses, categories and series groups | 18 |
| LST-02 | Sort, filter, search, random pick, bulk actions | 18 |
| LST-03 | Automatic status changes: "Auto-add to My List" when you start watching, move to Completed at the end, rating prompt | 18 |
| LST-04 | Idle titles move to Paused, then Dropped (off by default) | 18 |
| LST-05 | List actions with undo | 18 |
| LST-06 | History for watching and reading: search, resume, remove, clear | 18 |
| LST-07 | Schedule: airing by day, coming soon, only my list, saved copy offline | 25 |
| LST-08 | **New:** Select several My List titles, select all, delete together | 18 |
| LST-09 | **New:** My List opens faster | 18 |
| LST-10 | **New:** History: select several titles and remove them with undo; show how much is left | 18 |

### Settings and shortcuts

| ID | Feature | Task |
|---|---|---|
| SET-01 | Settings sections, search in settings, jump to the setting | 18 |
| SET-02 | Theme: accent, background, adaptive colour, pure black | 18 |
| SET-03 | App font, title logo, splash style, banner style | 18 |
| SET-04 | Keyboard shortcuts for app, Home, show, player, reader, downloads, lists; change, reset, conflict check | 18 |
| SET-05 | Performance choices: blur, animations | 18 |

### Desktop window and system

| ID | Feature | Task |
|---|---|---|
| WIN-01 | Own title bar, snap, full screen, remember size and position | 18 |
| WIN-02 | Close button choice, tray menu, warning while downloads run | 18 |
| WIN-03 | Launch at sign-in, start page, one running copy | 18 |
| WIN-04 | Desktop notifications that open the right page | 18 |
| WIN-05 | Media keys and the system media panel | 19 |
| WIN-06 | Taskbar buttons | 19 |
| WIN-07 | Download progress on the taskbar or dock | 21 |
| WIN-08 | Drag and drop, clipboard images, mouse Back button | 18 |
| WIN-09 | App updater: check, download, install on restart | 20 |
| WIN-10 | Release notes page | 20 |

### Player

| ID | Feature | Task |
|---|---|---|
| PLY-01 | Watch page, theatre, full screen, mini player, floating window, keep on top | 19 |
| PLY-02 | Play, seek, volume and boost, speed, frame step, aspect ratio | 19 |
| PLY-03 | Player bar: reorder and hide buttons | 19 |
| PLY-04 | Quality choice, default quality (also inside one stream), video buffer size and length | 19 |
| PLY-05 | Remember audio track, speed and quality per show | 19 |
| PLY-06 | Audio tracks, default sub/dub, audio delay, volume evening | 19 |
| PLY-07 | Hardware or software decoder, with automatic fallback | 19 |
| PLY-08 | Anime4K styles and GPU levels | 19 |
| PLY-09 | Colour profiles, brightness, contrast, saturation, gamma, hue | 19 |
| PLY-10 | Subtitle tracks, files, style, own fonts, delay, tap-to-sync | 19 |
| PLY-11 | Styled ASS subtitles | 19 |
| PLY-12 | Subtitle search on OpenSubtitles and SubDL in separate tabs, by season and episode; automatic download, translation | 19 |
| PLY-13 | Resume, ask before jumping, exact resume per episode | 19 |
| PLY-14 | Skip opening, ending and recap, by button or automatically; MegaSkip | 19 |
| PLY-15 | Next-episode card, countdown, autoplay, early loading, skip filler | 19 |
| PLY-16 | Switch server or source when one fails; play the downloaded copy instead | 19 |
| PLY-17 | Episode list and source list inside the player | 19 |
| PLY-18 | Playback info, screenshot, copy link, sleep timer | 19 |
| PLY-19 | External player: mpv, VLC or MPC-HC, with stream headers | 19 |
| PLY-20 | Ambient glow around the video | 19 |
| PLY-21 | Content warnings card | 19 |
| PLY-22 | Keep screen on, ask before closing | 19 |
| PLY-23 | ClearKey DRM channels (see "ClearKey test") | 19 |
| PLY-24 | Preview picture on the seek bar (Android only today) | 19 |
| PLY-25 | **New:** Episode card with number, name, speed and resume point while loading | 19 |
| PLY-26 | **New:** "Smooth motion" setting | 19 |
| PLY-27 | **New:** Default aspect ratio | 19 |
| PLY-28 | **New:** Anime4K as Upscale and Sharpen switches, shaders included in the app | 19 |
| PLY-30 | **New:** Translate subtitles button on the player bar | 19 |

### Torrents and TorBox

| ID | Feature | Task |
|---|---|---|
| TOR-01 | Play magnet and torrent links, with peers, speed and buffering | 16 |
| TOR-02 | Pick the right file from a season pack | 16 |
| TOR-03 | Remove temporary torrent files | 16 |
| TOR-04 | TorBox sign-in by code or API key, connection test | 16 |
| TOR-05 | TorBox instant playback, prepare top links | 16 |
| TOR-06 | TorBox filters: quality, codec, HDR, uncached, size sort, limit | 16 |
| TOR-07 | TorBox name and description templates with preview | 16 |

### Downloads

| ID | Feature | Task |
|---|---|---|
| DWN-01 | Download one, many or a range; pick source, quality, audio, subtitles | 21 |
| DWN-02 | Size estimate and free-space warning | 21 |
| DWN-03 | Direct files with several connections, HLS, DASH, torrents, TorBox | 21 |
| DWN-04 | Active downloads panel with total speed and time left | 21 |
| DWN-05 | Pause, resume, retry, cancel, download next; for one or all | 21 |
| DWN-06 | Resume after closing the app or losing internet | 21 |
| DWN-07 | Parallel downloads and connections per download | 21 |
| DWN-08 | Download folder on any drive, folder per show | 21 |
| DWN-09 | Subtitles saved beside the video | 21 |
| DWN-10 | Library: sort, select, delete to Recycle Bin, show in folder | 21 |
| DWN-11 | Import download folders by dropping them on the app | 21 |
| DWN-12 | Offline playback with saved skip times and artwork | 21 |
| DWN-13 | Finished and failed notifications | 21 |
| DWN-14 | **New:** Keep every audio language | 21 |
| DWN-15 | **New:** Downloads come back when the same folder is chosen after a reinstall, for video, manga and novels | 21 |
| DWN-16 | **New:** Read progress shown on downloaded manga and novels | 21 |
| DWN-17 | **New:** Local tab: videos, CBZ/ZIP/picture folders and EPUB books from chosen folders | 21 |
| DWN-18 | FFmpeg joins separate video and audio, and saves DASH streams | 21 |

### Manga

| ID | Feature | Task |
|---|---|---|
| MNG-01 | Single page, vertical strip, automatic webtoon, left or right direction | 22 |
| MNG-02 | Two pages, shift the pair, crop borders, fit modes, page width | 22 |
| MNG-03 | Zoom, sharp drawing of very large pages, background colour | 22 |
| MNG-04 | Click zones, click to turn, keyboard, mouse wheel | 22 |
| MNG-05 | Auto-scroll, pull to change chapter, paper page turn | 22 |
| MNG-06 | Brightness, colour filters, page numbers, full screen | 22 |
| MNG-07 | Chapter list with mark as read, page slider, chapter bookmarks, comments | 22 |
| MNG-08 | Per-title reader settings | 22 |
| MNG-09 | Copy or save a page | 22 |
| MNG-10 | Page preloading with a memory limit; resume at the exact page | 22 |
| MNG-11 | Chapter downloads and offline reading | 22 |
| MNG-12 | Page translation with Google, Gemini or Groq (Android only today, needs a desktop text reader) | 22 |
| MNG-13 | **New:** Reader settings in tabs, and a menu for less used actions | 22 |
| MNG-14 | **New:** Bookmark any page; bookmarks listed beside chapters | 22 |
| MNG-15 | **New:** Auto-scroll speed preview | 22 |
| MNG-16 | **New:** Chapter and page shown under the title | 22 |
| MNG-17 | **New:** Continue Reading keeps going into the next chapter | 22 |
| MNG-18 | **New:** No black flash when zooming | 22 |

### Novels

| ID | Feature | Task |
|---|---|---|
| NOV-01 | Scrolling or book pages, paper page turn | 23 |
| NOV-02 | Fonts, size, spacing, margins, alignment, text direction, themes | 23 |
| NOV-03 | Own and system fonts | 23 |
| NOV-04 | Auto-scroll, chapter list, search the web, translate selected text | 23 |
| NOV-05 | Per-title settings and exact position | 23 |
| NOV-06 | Chapter downloads | 23 |
| NOV-07 | EPUB export with chapter range | 23 |
| NOV-08 | Read aloud: system voice or downloaded Piper voices | 23 |
| NOV-09 | Read aloud controls: speed, sentence, sleep timer, name pronunciations | 23 |
| NOV-10 | **New:** Next chapter opens without a wait | 23 |
| NOV-11 | **New:** Bookmark any spot; settings tabs and menu as in manga | 23 |
| NOV-12 | **New:** Downloaded voices no longer pause on the first clip | 23 |

### Trackers and Discord

| ID | Feature | Task |
|---|---|---|
| TRK-01 | AniList, MyAnimeList, Simkl and MangaBaka login | 24 |
| TRK-02 | Automatic progress and status updates, including Simkl playback | 24 |
| TRK-03 | Offline update queue, retry, sign-in-again message | 24 |
| TRK-04 | Edit status, score and progress; AniList custom lists | 24 |
| TRK-05 | Show tracker lists in My List and Home | 24 |
| TRK-06 | Fix a wrong tracker match; sync all trackers together | 24 |
| TRK-07 | Discord status: watching, reading, browsing, paused | 24 |
| TRK-08 | Discord options: text fields, images, button, online status, only while watching | 24 |

### Comments, alerts and extras

| ID | Feature | Task |
|---|---|---|
| COM-01 | Comments on episodes, chapters and movies, with counts | 25 |
| COM-02 | Rules, username, Discord or Telegram verification | 25 |
| COM-03 | Post, edit, delete, reply, vote, spoilers, formatting, GIFs | 25 |
| COM-04 | Nested replies, fold, continue thread, sort | 25 |
| COM-05 | Report, block, commenter profile card | 25 |
| COM-06 | Moderation for staff: queue, hidden, bans, log, pins | 25 |
| COM-07 | Admin: moderators, pause all comments | 25 |
| COM-08 | Follow a show; alerts for new episodes and chapters; notification inbox | 25 |
| COM-09 | Stats page: totals, streaks, habits, genres, share picture | 25 |
| COM-10 | Trailer window | 25 |
| COM-11 | Announcements | 25 |
| COM-12 | **New:** Reply notifications, opening the exact reply | 25 |
| COM-13 | **New:** Upvote and moderation notifications, each with its own switch | 25 |
| COM-14 | **New:** Mute a thread, and list muted threads | 25 |
| COM-15 | **New:** Tell an author when reports hide their comment | 25 |
| COM-16 | **New:** Confirm before deleting a comment | 25 |

### Watch Together

| ID | Feature | Task |
|---|---|---|
| PTY-01 | Create, join by code, chat, members, control requests (switched off in the app today) | 26 |

### Languages

| ID | Feature | Task |
|---|---|---|
| LNG-01 | 12 languages, system language, right-to-left Arabic | 27 |
| LNG-02 | Translate text that is still fixed English, such as comments, moderation and stats | 27 |

## Left out on purpose
- **Retired, phone looks:** PLY-29 (Classic or glass player, menu position, seek bar style) and HOM-14 (slim Continue Reading card).
- **For now:** encrypted DNS for CloudStream.
- **TV only:** remote control, TV layouts, TV pairing, Apple TV changes, "Fix screen flickering".
- **Phone only:** touch gestures, vibration, screen rotation, fingerprint unlock, volume keys for pages, phone navigation bars, app icon picker, home screen effects, mobile data switches, Live Updates, camera notch setting, casting, UPI donations.
- **Android player only:** ExoPlayer settings, its buffers and caches, renderer choice.
- **Firebase:** push messages, in-app messages, analytics and crash reports. Desktop has them switched off already.
- **Voice search:** uses the phone's speech service and never shows on desktop.

## Mobile changes since 20 Dec
Every non-merge commit from `101869f` to `da717a1`, so nothing is missed. "Already there" means Flutter desktop has it.

| Result | Commits |
|---|---|
| ACC-13 to ACC-15 | `fe554ff` `7a16ecd` `cd07785` |
| SYN-09 to SYN-11 | `bef0642` `43e983c` |
| BAK-09, BAK-10 | `cd07785` `0c2d7a6` |
| SRC-23 | `3cbb9b9` |
| SRC-25 to SRC-29 | `c79e412` `0ee43eb` `25ff8bb` `84ec987` `db56db5` |
| SRC-30 | `aa499be` `63bfa4a` `1c21ca9` `3512c35` `eedea46` `05e4d46` `edec7d8` `ae39446` `23b22b7` `70ed302` `f23bb70` `ad284ee` `0eb0f14` |
| MAT-10, MAT-11 | `d7cf529` `ccef807` |
| HOM-13 | `ec9670c` |
| Retired phone look | `da717a1` |
| LST-08 to LST-10 | `9135505` `a93d942` `b6b8572` |
| PLY-25, PLY-26, PLY-28 | `ae7c251` `094afe6` `b59ee1b` `32de837` |
| DWN-14 to DWN-17 | `23111de` `45379f4` `c61a75b` |
| MNG-13 to MNG-18 | `373244e` `035c0a0` `d5f9be6` `f87cfe6` |
| NOV-10 to NOV-12 | `5235c10` `373244e` `112e0b5` |
| COM-12 to COM-16 | `60475e4` `4e3f3e2` `ec32e05` `e4c6bd1` `e7b44e1` `8ec3cac` `90701aa` `1755b5f` `b6c170a` `1614292` `599cd32` |
| Already there | `101869f` `43a5b65` `25b713c` `299e94a` `27be31f` `d0b8c98` `6fb1a9b` |
| Server only, no app work | `2f572ee` `1f23780` |
| Skipped: phone or Android player | `f757128` `1d08caf` `51c49df` `547a1e9` `2846dba` `b3b53a2` `a1d5949` `90a942c` `1283c63` `b4112f1` `a453515` `476333e` `b1acc41` `e472cb5` `6fb3321` `9fba561` |
| Skipped: drawing speed, Flutter only | `8939497` `b1b355c` `a029d5c` |
| Skipped: release and tests | `42c4dec` `514ffca` |
| Skipped: TV only | `54b08d5` `6589969` `0c8b553` `bce819c` `891c961` `be40039` `56ca8b6` `381eeb2` `27b6bb5` `250a232` `cd9115f` `beebc28` `fd5a477` `346caf6` `faa0e19` `bb9eb03` `b06aeed` `f9b1637` |

Mobile features from before 20 Dec that desktop never got: SRC-21, SRC-22, SRC-24, HOM-15, PLY-27 and PLY-30.
