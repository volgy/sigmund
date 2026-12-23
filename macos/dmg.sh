#!/bin/sh
# Build the embedded viewer with trunk first, as for other release packages.
set -eu
cd "$(dirname "$0")/.."
case ${1-} in
    '') ./macos/build.sh --features sigmund-server/embed-web ;;
    --from-bundle) codesign --verify --deep --strict target/release/Sigmund.app ;;
    *) echo "Usage: $0 [--from-bundle]" >&2; exit 2 ;;
esac

venv=target/dmg-venv
python3 -m venv "$venv"
"$venv/bin/python" -m pip install --disable-pip-version-check --require-hashes \
    --only-binary=:all: -r macos/dmg-requirements.txt
swift -module-cache-path "$PWD/target/SwiftCache" macos/dmg-background.swift
"$venv/bin/dmgbuild" -s macos/dmg.py Sigmund target/release/Sigmund.dmg
./macos/verify-dmg.sh
