#!/bin/bash
cd "$(dirname "$0")" || exit
app="$PWD/Zangetsu Rust.app"
[ -d "$app" ] || app="/Applications/Zangetsu Rust.app"
open -n "$app" --args --minutes 1 \
  --key 00112233445566778899aabbccddeeff:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa \
  --key ffeeddccbbaa99887766554433221100:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb \
  "$PWD/clips/two-keys/a.mpd"
