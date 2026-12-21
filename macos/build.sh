#!/bin/sh
# Local development bundle. Signing uses the ad hoc identity.
set -eu
cd "$(dirname "$0")/.."
cargo build -p sigmund --release --locked --target-dir target
contents=target/release/sigmund.app/Contents
mkdir -p "$contents/MacOS" "$contents/Resources" target/sigmund.iconset
cp target/release/sigmund "$contents/MacOS/sigmund"
cp macos/Info.plist "$contents/Info.plist"
swift -module-cache-path "$PWD/target/SwiftCache" macos/icon.swift
iconutil --convert icns target/sigmund.iconset --output "$contents/Resources/sigmund.icns"
codesign --force --sign - target/release/sigmund.app
codesign --verify --strict target/release/sigmund.app
