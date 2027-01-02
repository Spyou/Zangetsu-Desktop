#!/bin/bash
cd "$(dirname "$0")" || exit
app="$PWD/Zangetsu Rust.app"
[ -d "$app" ] || app="/Applications/Zangetsu Rust.app"
open -n "$app" --args --poster-test 60
