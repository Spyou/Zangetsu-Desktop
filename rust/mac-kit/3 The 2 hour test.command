#!/bin/bash
cd "$(dirname "$0")" || exit
app="$PWD/Zangetsu Rust.app"
[ -d "$app" ] || app="/Applications/Zangetsu Rust.app"
echo "Drag a video file into this window, then press Return:"
# Without -r: the Mac puts a \ before each space.
# shellcheck disable=SC2162
read video
open -n "$app" --args --minutes 120 "$video"
