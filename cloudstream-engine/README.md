# CloudStream engine

Runs CloudStream's `.cs3` extensions. Copied from `packages/cs3_engine` of the
Flutter app, without its Dart part: the Rust app talks to it from
[`rust/crates/engines`](../rust/crates/engines).

- `engine/`: the source
- `assets/engine/`: the finished jars that the app uses
- `tool/build_engine.sh`: builds the jars again, with Java 17 or newer
- `UPSTREAM_REVISION.txt`: the CloudStream version it is based on

License: GPL-3.0, see [`LICENSE`](LICENSE).
