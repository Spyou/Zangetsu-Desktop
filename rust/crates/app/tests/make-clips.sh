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

# A black video whose only light is a white box drawn by a styled subtitle. The box
# is a shape, so the test needs no font.
cat > "$src/box.ass" <<'ASS'
[Script Info]
PlayResX: 320
PlayResY: 180

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Box,Sans,20,&H00FFFFFF,&H00FFFFFF,&H00FFFFFF,&H00FFFFFF,0,0,0,0,100,100,0,0,1,0,0,5,0,0,0,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:04.00,Box,,0,0,0,,{\p1}m 0 0 l 100 0 100 50 0 50{\p0}
ASS
ffmpeg -v error -y -f lavfi -i color=black:s=320x180:r=24:d=4 -i "$src/box.ass" \
    -map 0 -map 1 -c:v libx264 -crf 35 -pix_fmt yuv420p -c:s ass styled.mkv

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
