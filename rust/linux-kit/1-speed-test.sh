#!/bin/sh
cd "$(dirname "$0")" || exit
./zangetsu-rust --poster-test 60
