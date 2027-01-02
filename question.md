# Questions for you

Write your answer under each one. Until then I use the default.

## 1. May GitHub Actions attach a Windows test build to each run? (tasks 5 and 7)
This is the one that holds things up most: without it you would have to build mpv yourself to test video. It isn't a release, but the repo is public, so anyone signed in to GitHub could download it.
- **Default:** no. Nothing is uploaded.
- **Answer:** yes (31 Dec 2026). The workflow "Test builds" makes one for Windows, Mac and Linux, each for Intel/AMD and ARM.

## 2. Do you have the source for the modified Miwayomi engine? (task 3)
Your account uploaded the engine, and its notice mentions a "matching source archive". Look on your PC for a folder or zip with "miwayomi" in its name, from around 23 November 2026.
- **Default:** plan on reusing the existing `miwayomi-all.jar`. It works from the Rust app. Task 3 stays unticked until you agree.
- **Answer:** The dev made the engine and says we may change it. The source isn't in any release: `Zangetsu-engines.zip` holds only the finished `miwayomi-all.jar`. We recovered it from that jar and the public Miwayomi 0.2.9. It is in `extension-engine/`.

## 3. Which real sources should we test with? (task 8)
The plan needs one CloudStream, one Aniyomi, one Mihon and one Dart Mangayomi source, with one of them behind Cloudflare. Please name ones you use yourself. I don't want to pick sites for you.
- **Default:** only made-up test sources. Task 8 stays unticked.
- **Answer:** I should find sources myself (31 Dec 2026). They have to be legal and public.

## 4. Who tests on the other computers? (task 2)
Still needed: a Mac with an Apple chip, a Linux PC, and a name for both. The Windows PC with 8 GB RAM is dropped (1 Jan 2027). Do we support Intel Macs?
- **Default:** you test on your Windows PC. Tasks that need the others stay unticked.
- **Answer:** Ask Spyou.

## 5. What does Spyou say at the STOP after task 8?
The plan stops there until Spyou decides, so I won't start task 9 or later without that.
- **Default:** wait.
- **Answer:** The dev said to go on without waiting, and to test at the end (2 Jan 2027). Spyou still decides about merging and releases.

---

# What to test on your PC

1. Open the newest green run of [Test builds](https://github.com/Spyou/Zangetsu-Desktop/actions/workflows/test-builds.yml), signed in to GitHub.
2. At the bottom of its page, download the one for your system, such as `zangetsu-rust-windows-x64-test`, and extract the zip.
3. Follow `READ ME.txt`. Send me `latest.log` after each test.

## 6. May AI help write the Cloudflare window? (for Spyou, tasks 8 and 15)
The plan and the feature list (SRC-18) ask for a window where the user passes a site's Cloudflare check, and the engine then reuses that session. Section 5 of `AI_POLICY.md` says not to use AI to help bypass anti-scraping protections on a source you don't have the right to access that way. This window may fall under that rule.
- **Default:** nothing is built. The app only says that the site asks for a check.
- **Answer:** The dev said to build it now, as Spyou's partner, and will tell Spyou (1 Jan 2027). Windows only, in the throwaway screen. The person always passes the check themselves. Spyou still has to confirm it before task 15.

## 7. Where will the engines be downloaded from? (for Spyou, tasks 15 and 20)
Java and Dart sources need a pack of engines (about 100 MB). Each system and chip has its own, and GitHub builds all six. The app can download one, check it and replace the old one. It only needs an address. The separate beta repo of task 20 would work.

Answer:

## 8. May CloudStream extensions open hidden web pages? (for Spyou, task 15)
Some CloudStream extensions find their links by loading a page that nobody sees and watching what it requests. The Flutter app does this on Windows. It is close to question 6, so the Rust app doesn't do it yet, and those extensions find fewer links.

Answer:
