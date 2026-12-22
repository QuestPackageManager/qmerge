#!/usr/bin/env bash
# Makes target/qmod/qmerge.qmod, and test_mod.qmod with the example. Needs
# cargo-ndk, zip and qpm2.
set -euo pipefail
cd "$(dirname "$0")/.."
game=${GAME:-com.beatgames.beatsaber}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
target=${CARGO_TARGET_DIR:-target}
libraries=$target/aarch64-linux-android/release
out=$target/qmod

cargo ndk -t arm64-v8a build --release -p qmerge-runtime -p test_mod
rm -rf "$out"
mkdir -p "$out/qmerge" "$out/test_mod"
cp "$libraries/libqmerge.so" "$out/qmerge"
cp "$libraries/libtest_mod.so" "$out/test_mod"
cargo run --quiet -p qmerge-gen -- "$libraries/libtest_mod.so" --out "$out/test_mod"

cat > "$out/qmerge/mod.json" <<JSON
{
  "_QPVersion": "1.2.0",
  "name": "qmerge",
  "id": "qmerge",
  "author": "StackDoubleFlow",
  "version": "$version",
  "modloader": "Scotland2",
  "packageId": "$game",
  "description": "Adds the types of mods to il2cpp's metadata",
  "dependencies": [{
    "id": "paper2_scotland2",
    "version": "^4.8.1",
    "downloadIfMissing": "https://github.com/Fernthedev/paperlog/releases/download/v4.8.1/paper2_scotland2.qmod"
  }],
  "modFiles": ["libqmerge.so"],
  "lateModFiles": [],
  "libraryFiles": [],
  "fileCopies": []
}
JSON

copies=()
for manifest in "$out"/test_mod/libtest_mod*.json; do
    name=$(basename "$manifest")
    copies+=("{ \"name\": \"$name\", \"destination\": \"/sdcard/ModData/$game/Modloader/mods/$name\" }")
done
cat > "$out/test_mod/mod.json" <<JSON
{
  "_QPVersion": "1.2.0",
  "name": "qmerge example",
  "id": "test_mod",
  "author": "qmerge",
  "version": "$version",
  "modloader": "Scotland2",
  "packageId": "$game",
  "description": "Every kind of type that merge_type! can declare",
  "dependencies": [{ "id": "qmerge", "version": "^$version" }],
  "modFiles": [],
  "lateModFiles": ["libtest_mod.so"],
  "libraryFiles": [],
  "fileCopies": [$(IFS=,; echo "${copies[*]}")]
}
JSON

for name in qmerge test_mod; do
    (cd "$out/$name" && zip --quiet "../$name.qmod" ./*)
    echo "$out/$name.qmod"
done
