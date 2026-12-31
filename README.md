# Zangetsu Desktop in Rust

The new Zangetsu desktop app for Windows, Mac and Linux, built with Rust and
GPUI. It is in early development and has no release yet.

- [`plan.md`](plan.md): the tasks and rules
- [`feature-list.md`](feature-list.md): every feature the app must have
- [`rust/`](rust): the code
- [`extension-engine/`](extension-engine): the Java engine for Mihon and Aniyomi extensions
- [`dart-helper/`](dart-helper): the program that runs Dart sources

The current Flutter app is on the
[`old-flutter-app`](https://github.com/Spyou/Zangetsu-Desktop/tree/old-flutter-app) branch.

## Run it

Install [Rust](https://rustup.rs), then:

```bash
cd rust
cargo run
```

On Ubuntu, first install `libfontconfig-dev libwayland-dev libx11-xcb-dev libxkbcommon-x11-dev pkg-config`.

## License

GPL-3.0 with additional terms. See [`LICENSE`](LICENSE) and [`NOTICE.md`](NOTICE.md).
