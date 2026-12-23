#!/bin/sh
# Build the embedded viewer with trunk first, as for other release packages.
set -eu
cd "$(dirname "$0")/.."
./macos/build.sh --features sigmund-server/embed-web

venv=target/dmg-venv
python3 -m venv "$venv"
"$venv/bin/python" -m pip install --disable-pip-version-check --require-hashes \
    --only-binary=:all: -r macos/dmg-requirements.txt
swift -module-cache-path "$PWD/target/SwiftCache" macos/dmg-background.swift
dmg=target/release/Sigmund.dmg
"$venv/bin/dmgbuild" -s macos/dmg.py Sigmund "$dmg"
hdiutil verify "$dmg"

# Verify the shipped copy too. Finder metadata can invalidate a signed bundle.
volume=$(mktemp -d)
trap 'rmdir "$volume"' EXIT
hdiutil attach -readonly -nobrowse -mountpoint "$volume" "$dmg"
trap 'hdiutil detach "$volume" && rmdir "$volume"' EXIT
test "$(readlink "$volume/Applications")" = /Applications
codesign --verify --deep --strict "$volume/Sigmund.app"
