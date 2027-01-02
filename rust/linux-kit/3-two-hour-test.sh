#!/bin/sh
if [ -z "$1" ]; then
  echo "Name a video: ./3-two-hour-test.sh VIDEO"
  exit 1
fi
video=$(realpath "$1")
cd "$(dirname "$0")" || exit
./zangetsu-rust --minutes 120 "$video"
