# Questions for you

Write your answer under each one. Until then I use the default.

## 1. May GitHub Actions attach a Windows test build to each run? (tasks 5 and 7)
This is the one that holds things up most: without it you would have to build mpv yourself to test video. It isn't a release, but the repo is public, so anyone signed in to GitHub could download it.
- **Default:** no. Nothing is uploaded.
- **Answer:** not now (31 Dec 2026). Tasks 5 and 7 wait until you want to test on your PC.

## 2. Do you have the source for the modified Miwayomi engine? (task 3)
Your account uploaded the engine, and its notice mentions a "matching source archive". Look on your PC for a folder or zip with "miwayomi" in its name, from around 23 November 2026.
- **Default:** plan on reusing the existing `miwayomi-all.jar`. It works from the Rust app. Task 3 stays unticked until you agree.
- **Answer:** The dev made the engine and says we may change it. The source isn't in any release: `Zangetsu-engines.zip` holds only the finished `miwayomi-all.jar`. We're recovering it from that jar and the public Miwayomi 0.2.9.

## 3. Which real sources should we test with? (task 8)
The plan needs one CloudStream, one Aniyomi, one Mihon and one Dart Mangayomi source, with one of them behind Cloudflare. Please name ones you use yourself. I don't want to pick sites for you.
- **Default:** only made-up test sources. Task 8 stays unticked.
- **Answer:** I should find sources myself (31 Dec 2026). They have to be legal and public.

## 4. Who tests on the other computers? (task 2)
Still needed: a Windows PC with 8 GB RAM, a Mac with an Apple chip, a Linux PC, and a name for each. Do we support Intel Macs?
- **Default:** you test on your Windows PC. Tasks that need the others stay unticked.
- **Answer:** Ask Spyou.

## 5. What does Spyou say at the STOP after task 8?
The plan stops there until Spyou decides, so I won't start task 9 or later without that.
- **Default:** wait.
- **Answer:** Waiting. The dev sends Spyou an update.

---

# What to test on your Windows PC

Once you have a Windows build, open a terminal in its folder. Each command prints what happens.

**Speed (task 7).** Close other apps, run it twice, and send me what the second run prints:
```
zangetsu-rust.exe --poster-test 60
```

**Video (task 5).** Use a file or link you have:
```
zangetsu-rust.exe "C:\Videos\episode.mkv"
zangetsu-rust.exe --key KID:KEY https://example.com/video.mpd
```
Keys: Space pauses, Left and Right seek, F is fullscreen, and A switches Anime4K.

- [ ] The first lines say `on the GPU`
- [ ] A normal DASH link, a ClearKey link with one key, and one with separate video and audio keys
- [ ] A 4K video plays smoothly
- [ ] Styled subtitles look right
- [ ] Anime4K changes the picture on a small video in a big window
- [ ] Resizing and fullscreen work while playing
- [ ] It still plays after the PC sleeps and wakes
- [ ] 2 hours without a crash. Send me the last lines: they show memory and dropped frames.
