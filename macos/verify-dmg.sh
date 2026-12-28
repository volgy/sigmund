#!/bin/sh
# Verify the shipped copy too. Finder metadata can invalidate a signed bundle.
set -eu
cd "$(dirname "$0")/.."
case ${1-} in
    ''|--notarized) ;;
    *) echo "Usage: $0 [--notarized]" >&2; exit 2 ;;
esac
dmg=target/release/Sigmund.dmg
hdiutil verify "$dmg"
if [ "${1-}" = --notarized ]; then
    codesign --verify --strict "$dmg"
    xcrun stapler validate "$dmg"
    spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"
fi

volume=$(mktemp -d)
trap 'rmdir "$volume"' EXIT
hdiutil attach -readonly -nobrowse -mountpoint "$volume" "$dmg"
trap 'hdiutil detach "$volume" && rmdir "$volume"' EXIT
test "$(readlink "$volume/Applications")" = /Applications
app="$volume/Sigmund.app"
cmp LICENSE "$app/Contents/Resources/LICENSE"
codesign --verify --deep --strict "$app"
if [ "${1-}" = --notarized ]; then
    spctl --assess --type execute --verbose=2 "$app"
    codesign --verify --strict --check-notarization "$app/Contents/MacOS/sigmund-server"
fi
