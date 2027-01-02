#!/bin/sh
cd "$(dirname "$0")" || exit
./zangetsu-rust --minutes 1 \
  --key 00112233445566778899aabbccddeeff:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa \
  --key ffeeddccbbaa99887766554433221100:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb \
  clips/two-keys/a.mpd
