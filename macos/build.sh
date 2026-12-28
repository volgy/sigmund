#!/bin/sh
# Pass --features sigmund-server/embed-web for the self-contained release.
set -eu
cd "$(dirname "$0")/.."
cargo build -p sigmund -p sigmund-server --release --locked --target-dir target "$@"
bundle=target/release/Sigmund.app
contents=$bundle/Contents
mkdir -p "$contents/MacOS" "$contents/Resources" target/sigmund.iconset
cp target/release/sigmund target/release/sigmund-server "$contents/MacOS/"
cp macos/Info.plist "$contents/Info.plist"
cp LICENSE "$contents/Resources/LICENSE"
version=$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="sigmund"))')
# Keep bundle versions numeric. About shows the full pre-release or development ID.
plutil -replace CFBundleShortVersionString -string "${version%%-*}" "$contents/Info.plist"
plutil -replace CFBundleVersion -string "${version%%-*}" "$contents/Info.plist"
swift -module-cache-path "$PWD/target/SwiftCache" macos/icon.swift
iconutil --convert icns target/sigmund.iconset --output "$contents/Resources/sigmund.icns"
codesign --force --sign - "$contents/MacOS/sigmund-server"
codesign --force --sign - "$bundle"
codesign --verify --deep --strict "$bundle"
