#!/bin/bash
# Each signing step owns its keychain. Packaging runs without the private key.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${BUILD_CERTIFICATE_BASE64:?Missing signing identity}" "${P12_PASSWORD:?Missing certificate password}"
umask 077
tmp=$(mktemp -d "${RUNNER_TEMP:?}/sigmund-sign.XXXXXX")
keychain="$tmp/signing.keychain-db"
original=()
while read -r path; do
    original+=("${path//\"/}")
done < <(security list-keychains -d user)
cleanup() {
    rm -f "$tmp/signing.p12"
    if [[ -f "$keychain" ]]; then
        security list-keychains -d user -s "${original[@]}"
        security delete-keychain "$keychain"
    fi
    rmdir "$tmp"
}
trap cleanup EXIT

printf '%s' "$BUILD_CERTIFICATE_BASE64" | base64 -D > "$tmp/signing.p12"
unset BUILD_CERTIFICATE_BASE64
password=$(openssl rand -hex 32)
echo "Creating temporary signing keychain"
security create-keychain -p "$password" "$keychain"
security unlock-keychain -p "$password" "$keychain"
# codesign also searches for the private key via the user search list.
security list-keychains -d user -s "$keychain" "${original[@]}"
echo "Importing Developer ID certificate and private key"
security import "$tmp/signing.p12" -k "$keychain" -f pkcs12 -P "$P12_PASSWORD" -x -T /usr/bin/codesign
unset P12_PASSWORD
rm "$tmp/signing.p12"
# Some PKCS#12 exports already include Apple's Developer ID G2 intermediate.
g2=f16cd3c54c7f83cea4bf1a3e6a0819c8aaa8e4a1528fd144715f350643d2df3a
if ! security find-certificate -a -Z "$keychain" | grep -Fi "$g2" >/dev/null; then
    echo "$g2  target/DeveloperIDG2CA.cer" | shasum -a 256 -c -
    security add-certificates -k "$keychain" target/DeveloperIDG2CA.cer
fi
echo "Configuring codesign access"
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
identity=$(security find-identity -v -p codesigning "$keychain" | awk '/"Developer ID Application: / {print $2}')
if [[ ! "$identity" =~ ^[[:xdigit:]]{40}$ ]]; then
    echo "Expected exactly one valid Developer ID Application identity" >&2
    exit 1
fi

echo "Signing $1 with Developer ID"
sign=(codesign --force --keychain "$keychain" --sign "$identity" --timestamp)
case "$1" in
    app)
        app=target/release/Sigmund.app
        "${sign[@]}" --options runtime --identifier com.volgy.sigmund.server "$app/Contents/MacOS/sigmund-server"
        "${sign[@]}" --options runtime "$app"
        codesign --verify --deep --strict "$app"
        ;;
    dmg)
        "${sign[@]}" --identifier com.volgy.sigmund.dmg target/release/Sigmund.dmg
        codesign --verify --strict target/release/Sigmund.dmg
        ;;
    *) echo "Usage: $0 app|dmg" >&2; exit 2 ;;
esac
