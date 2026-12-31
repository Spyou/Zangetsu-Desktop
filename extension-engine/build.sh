#!/usr/bin/env bash
# Builds build/miwayomi-all.jar: the public Miwayomi with our changes.
set -euo pipefail

commit=a3a776ebd26f91f558cd59a4bd57fff9119ee987
here=$(cd "$(dirname "$0")" && pwd)
source="$here/build/miwayomi"

rm -rf "$source"
mkdir -p "$source"
cd "$source"
git init -q
git config core.autocrlf false
git fetch -q --depth 1 https://github.com/miwayomi/miwayomi.git "$commit"
git checkout -q FETCH_HEAD
git apply "$here/changes.patch"
cp -R "$here/files/." .

# One at a time: the download servers refuse too many requests at once.
bash ./gradlew --no-daemon --max-workers=1 -Dorg.gradle.parallel=false :server:shadowJar
cp server/build/libs/miwayomi-all.jar "$here/build/"
echo "Built $here/build/miwayomi-all.jar"
