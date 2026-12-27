#!/usr/bin/env bash
# Packs the plugins of target/release as they are published, one file for each, with the
# version of its manifest.
#
#   scripts/package.sh <linux-x86_64|windows-x86_64> <folder> [crate…, or all of them]
set -euo pipefail
cd "$(dirname "$0")/.."
platform=${1:?platform} dist=${2:?folder}
shift 2
[ $# -gt 0 ] || set -- $(for each in crates/*/plugin.toml; do basename "$(dirname "$each")"; done)
exe=""
[[ $platform == windows-* ]] && exe=.exe
mkdir -p "$dist"
dist=$(cd "$dist" && pwd)
for crate in "$@"; do
    manifest="crates/$crate/plugin.toml"
    id=$(sed -nE 's/^id = "(.*)"/\1/p' "$manifest" | head -1)
    version=$(sed -nE 's/^version = "(.*)"/\1/p' "$manifest" | head -1)
    stage=$(mktemp -d)
    cp "target/release/$crate$exe" "crates/$crate"/help*.md "$stage/"
    for each in "crates/$crate"/plugin*.toml; do
        sed -E "s/^command = \[\"$crate\"\]/command = [\"$crate$exe\"]/" "$each" >"$stage/$(basename "$each")"
    done
    file="$dist/$id-$version-$platform"
    if [ -n "$exe" ]; then
        rm -f "$file.zip"
        (cd "$stage" && 7z a -tzip "$file.zip" ./* >/dev/null)
    else
        (cd "$stage" && tar -czf "$file.tar.gz" ./*)
    fi
    rm -rf "$stage"
done
