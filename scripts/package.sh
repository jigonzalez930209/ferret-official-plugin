#!/usr/bin/env bash
# Packs the plugins of target/release as they are published, one file for each.
#
#   scripts/package.sh <version> <linux-x86_64|windows-x86_64> [folder, or dist]
set -euo pipefail
cd "$(dirname "$0")/.."
version=${1:?version} platform=${2:?platform} dist=${3:-dist}
exe=""
[[ $platform == windows-* ]] && exe=.exe
mkdir -p "$dist"
dist=$(cd "$dist" && pwd)
for manifest in crates/*/plugin.toml; do
    crate=$(basename "$(dirname "$manifest")")
    id=$(sed -nE 's/^id = "(.*)"/\1/p' "$manifest" | head -1)
    stage=$(mktemp -d)
    cp "target/release/$crate$exe" "crates/$crate"/help*.md "$stage/"
    for each in "crates/$crate"/plugin*.toml; do
        # Ferret compares this version with the catalog's to offer updates.
        sed -E -e "s/^version = \".*\"/version = \"$version\"/" \
            -e "s/^command = \[\"$crate\"\]/command = [\"$crate$exe\"]/" \
            "$each" >"$stage/$(basename "$each")"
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
