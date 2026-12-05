#!/usr/bin/env bash
# Builds a signed, notarized universal (Apple silicon + Intel) Podcasto DMG that
# opens on any Mac without Gatekeeper warnings.
#
#   DEVELOPER_ID="Developer ID Application: Your Name (TEAMID)" \
#   NOTARY_PROFILE=<profile from `xcrun notarytool store-credentials`> \
#   scripts/release.sh
#
# Output: dist/Podcasto-<version>.dmg
set -euo pipefail

: "${DEVELOPER_ID:?Set DEVELOPER_ID to your 'Developer ID Application: …' identity}"
: "${NOTARY_PROFILE:?Set NOTARY_PROFILE to your notarytool keychain profile name}"

BUNDLE_ID="com.alperenkisi.podcasto"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="${ROOT}/dist"
TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
# Oldest macOS the binary is built for. It is only tested on the development Mac.
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"

cd "${ROOT}"
VERSION="$(cargo metadata --no-deps --format-version 1 \
    | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "podcasto-cli"))')"
NAME="Podcasto-${VERSION}"
DMG="${DIST}/${NAME}.dmg"
WORK="$(mktemp -d)"
trap 'hdiutil detach -quiet "${WORK}/mnt" 2>/dev/null || true; rm -rf "${WORK}"' EXIT

echo "==> Building ${NAME} for ${TARGETS[*]} (macOS ${MACOSX_DEPLOYMENT_TARGET}+)"
for target in "${TARGETS[@]}"; do
    rustup target add "${target}" >/dev/null
    cargo build --release --locked -p podcasto-cli --target "${target}"
done
mkdir -p "${DIST}"
STAGE="${WORK}/${NAME}"
mkdir -p "${STAGE}"
BINS=()
for target in "${TARGETS[@]}"; do BINS+=("target/${target}/release/podcasto"); done
lipo -create -output "${STAGE}/podcasto" "${BINS[@]}"
ARCHS="$(lipo -archs "${STAGE}/podcasto")"
for arch in arm64 x86_64; do
    [[ " ${ARCHS} " == *" ${arch} "* ]] || { echo "error: universal binary lacks ${arch} (has: ${ARCHS})" >&2; exit 1; }
done

echo "==> Signing (Developer ID, hardened runtime, secure timestamp)"
codesign --force --options runtime --timestamp \
    --entitlements "${ROOT}/packaging/podcasto.entitlements" \
    --identifier "${BUNDLE_ID}" \
    --sign "${DEVELOPER_ID}" "${STAGE}/podcasto"
codesign --verify --strict --verbose=2 "${STAGE}/podcasto"
TEAM_ID="$(codesign -dvv "${STAGE}/podcasto" 2>&1 | sed -n 's/^TeamIdentifier=//p')"
if [[ -z "${TEAM_ID}" || "${TEAM_ID}" == "not set" ]]; then
    echo "error: binary has no Team ID (not Developer ID–signed); refusing to ship" >&2
    exit 1
fi
if ! codesign -d --entitlements - "${STAGE}/podcasto" 2>/dev/null | grep -q "device.audio-input"; then
    echo "error: microphone entitlement missing; the signed binary could not record" >&2
    exit 1
fi
"${STAGE}/podcasto" --version >/dev/null

cp "${ROOT}/LICENSE-MIT" "${ROOT}/LICENSE-APACHE" "${STAGE}/"
cat > "${STAGE}/KURULUM.txt" <<EOF
Podcasto ${VERSION}: Apple silicon ve Intel Mac'ler için imzalı ve Apple tarafından onaylanmış (notarized) komut satırı aracı.

Kurulum (Terminal'de):
  sudo mkdir -p /usr/local/bin
  sudo cp "/Volumes/${NAME}/podcasto" /usr/local/bin/
  podcasto --help

İlk kayıtta macOS, Terminal uygulamanız için mikrofon izni ister.
Belgeler: https://github.com/albooren/podcasto
EOF

echo "==> Building DMG with the Podcasto volume icon"
cp "${ROOT}/assets/icon/AppIcon.icns" "${STAGE}/.VolumeIcon.icns"
hdiutil create -quiet -volname "${NAME}" -srcfolder "${STAGE}" -ov -format UDRW "${WORK}/rw.dmg"
mkdir -p "${WORK}/mnt"
hdiutil attach -quiet -nobrowse -mountpoint "${WORK}/mnt" "${WORK}/rw.dmg"
SetFile -a C "${WORK}/mnt"
hdiutil detach -quiet "${WORK}/mnt"
rm -f "${DMG}"
hdiutil convert -quiet "${WORK}/rw.dmg" -format UDZO -o "${DMG}"
codesign --force --timestamp --sign "${DEVELOPER_ID}" "${DMG}"

echo "==> Notarizing (this can take a few minutes)"
xcrun notarytool submit "${DMG}" --keychain-profile "${NOTARY_PROFILE}" --wait \
    | tee "${WORK}/notary.log"
if ! grep -q "status: Accepted" "${WORK}/notary.log"; then
    echo "error: notarization was not accepted; see: xcrun notarytool log <id> --keychain-profile ${NOTARY_PROFILE}" >&2
    exit 1
fi
xcrun stapler staple "${DMG}"

echo "==> Verifying Gatekeeper acceptance"
xcrun stapler validate "${DMG}"
spctl --assess --type open --context context:primary-signature --verbose=2 "${DMG}"
# Bare file name, so `shasum -c` works wherever the two files are downloaded.
(cd "${DIST}" && shasum -a 256 "${NAME}.dmg" | tee "${NAME}.dmg.sha256")

echo "Done: ${DMG}"
