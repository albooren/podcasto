#!/usr/bin/env bash
# Builds a signed, notarized DMG with Podcasto.app (Apple silicon + Intel) that opens
# on any Mac without Gatekeeper warnings: drag the app to Applications.
#
#   DEVELOPER_ID="Developer ID Application: Your Name (TEAMID)" \
#   NOTARY_PROFILE=<profile from `xcrun notarytool store-credentials`> \
#   scripts/release.sh
#
# Output: dist/Podcasto-<version>.dmg, its .sha256 and dist/appcast.xml (automatic updates).
# The appcast is signed with the "podcasto" EdDSA key in this Mac's Keychain
# (created once with: generate_keys --account podcasto).
set -euo pipefail

: "${DEVELOPER_ID:?Set DEVELOPER_ID to your 'Developer ID Application: …' identity}"
: "${NOTARY_PROFILE:?Set NOTARY_PROFILE to your notarytool keychain profile name}"

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST="${ROOT}/dist"
APP="${DIST}/Podcasto.app"
cd "${ROOT}"
VERSION="$(cargo metadata --no-deps --format-version 1 \
    | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "podcasto-cli"))')"
NAME="Podcasto-${VERSION}"
DMG="${DIST}/${NAME}.dmg"
WORK="$(mktemp -d)"
trap 'hdiutil detach -quiet "${WORK}/mnt" 2>/dev/null || true; rm -rf "${WORK}"' EXIT

notarize() {
    xcrun notarytool submit "$1" --keychain-profile "${NOTARY_PROFILE}" --wait | tee "${WORK}/notary.log"
    if ! grep -q "status: Accepted" "${WORK}/notary.log"; then
        echo "error: notarization of $1 was not accepted; see: xcrun notarytool log <id> --keychain-profile ${NOTARY_PROFILE}" >&2
        exit 1
    fi
}

echo "==> Building and signing Podcasto.app (Developer ID, hardened runtime, secure timestamp)"
SIGN_IDENTITY="${DEVELOPER_ID}" SIGN_TIMESTAMP=1 RELEASE_BUILD=1 "${ROOT}/scripts/bundle-app.sh"
for code in "${APP}" "${APP}/Contents/Helpers/podcasto"; do
    TEAM_ID="$(codesign -dvv "${code}" 2>&1 | sed -n 's/^TeamIdentifier=//p')"
    if [[ -z "${TEAM_ID}" || "${TEAM_ID}" == "not set" ]]; then
        echo "error: ${code} has no Team ID (not Developer ID–signed); refusing to ship" >&2
        exit 1
    fi
done

echo "==> Notarizing the app (so it is stapled even outside the DMG)"
ditto -c -k --keepParent "${APP}" "${WORK}/Podcasto.zip"
notarize "${WORK}/Podcasto.zip"
xcrun stapler staple "${APP}"
spctl --assess --type execute --verbose=2 "${APP}"

echo "==> Building DMG (Podcasto.app + Applications link, Podcasto volume icon)"
STAGE="${WORK}/${NAME}"
mkdir -p "${STAGE}"
ditto "${APP}" "${STAGE}/Podcasto.app"
ln -s /Applications "${STAGE}/Applications"
cp "${ROOT}/assets/icon/AppIcon.icns" "${STAGE}/.VolumeIcon.icns"
hdiutil create -quiet -volname "${NAME}" -srcfolder "${STAGE}" -ov -format UDRW "${WORK}/rw.dmg"
mkdir -p "${WORK}/mnt"
hdiutil attach -quiet -nobrowse -mountpoint "${WORK}/mnt" "${WORK}/rw.dmg"
SetFile -a C "${WORK}/mnt"
hdiutil detach -quiet "${WORK}/mnt"
rm -f "${DMG}"
hdiutil convert -quiet "${WORK}/rw.dmg" -format UDZO -o "${DMG}"
codesign --force --timestamp --sign "${DEVELOPER_ID}" "${DMG}"

echo "==> Notarizing the DMG"
notarize "${DMG}"
xcrun stapler staple "${DMG}"

echo "==> Verifying Gatekeeper acceptance"
xcrun stapler validate "${DMG}"
spctl --assess --type open --context context:primary-signature --verbose=2 "${DMG}"
# Bare file name, so `shasum -c` works wherever the two files are downloaded.
(cd "${DIST}" && shasum -a 256 "${NAME}.dmg" | tee "${NAME}.dmg.sha256")

# Installed copies read releases/latest/download/appcast.xml: attach appcast.xml to the
# GitHub release, and publish it as a normal release (GitHub's "latest" skips pre-releases).
echo "==> Writing the update feed (Sparkle appcast, EdDSA-signed)"
APPCAST_DIR="${WORK}/appcast"
mkdir -p "${APPCAST_DIR}"
cp "${DMG}" "${APPCAST_DIR}/"
"${ROOT}/apps/podcasto-mac/.build/artifacts/sparkle/Sparkle/bin/generate_appcast" \
    --account podcasto \
    --download-url-prefix "https://github.com/albooren/podcasto/releases/download/v${VERSION}/" \
    --link "https://github.com/albooren/podcasto/releases/tag/v${VERSION}" \
    "${APPCAST_DIR}"
cp "${APPCAST_DIR}/appcast.xml" "${DIST}/appcast.xml"
grep -q "sparkle:edSignature" "${DIST}/appcast.xml" \
    || { echo "error: appcast.xml has no EdDSA signature" >&2; exit 1; }

echo "Done: ${DMG} + ${DIST}/appcast.xml"
echo "Publish all three as a normal (not pre-) release:"
echo "  gh release create v${VERSION} \"${DMG}\" \"${DMG}.sha256\" \"${DIST}/appcast.xml\" --title \"Podcasto ${VERSION}\" --notes-file <notlar.md>"
