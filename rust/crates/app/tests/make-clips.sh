#!/usr/bin/env bash
# Remakes the test clips. Needs ffmpeg and Shaka Packager (path in $PACKAGER).
# The keys are made up and protect nothing: the picture is FFmpeg's test pattern.
set -euo pipefail
cd "$(dirname "$0")/clips"
A=00112233445566778899aabbccddeeff:key=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
B=ffeeddccbbaa99887766554433221100:key=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
src=$(mktemp -d)
trap 'rm -r "$src"' EXIT
ffmpeg -v error -f lavfi -i testsrc2=s=320x180:r=24:d=4 -f lavfi -i sine=440:d=4 \
    -c:v libx264 -crf 35 -g 48 -pix_fmt yuv420p -c:a aac -b:a 32k "$src/a.mp4"
cp "$src/a.mp4" plain.mp4
package() {
    local name=$1; shift
    rm -rf "$name"; mkdir "$name"
    "$PACKAGER" --quiet \
        "in=$src/a.mp4,stream=video,init_segment=$name/vi.mp4,segment_template=$name/v\$Number\$.m4s,drm_label=V" \
        "in=$src/a.mp4,stream=audio,init_segment=$name/ai.mp4,segment_template=$name/a\$Number\$.m4s,drm_label=S" \
        --generate_static_live_mpd --segment_duration 2 --mpd_output "$name/a.mpd" "$@"
}
package plain
package one-key --enable_raw_key_encryption --clear_lead 0 --keys "label=:key_id=$A"
package two-keys --enable_raw_key_encryption --clear_lead 0 --keys "label=V:key_id=$A,label=S:key_id=$B"
