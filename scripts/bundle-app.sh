#!/usr/bin/env bash
# Builds dist/Podcasto.app: the SwiftUI studio (Apple silicon + Intel) with the Rust
# recorder linked in and the `podcasto` command-line tool in Contents/Helpers.
#
#   scripts/bundle-app.sh                       # ad-hoc signed, for this Mac
#   SIGN_IDENTITY="Developer ID Application: …" SIGN_TIMESTAMP=1 scripts/bundle-app.sh
set -euo pipefail

APP_NAME="Podcasto"
BUNDLE_ID="com.alperenkisi.podcasto"
CLI_ID="com.alperenkisi.podcasto.cli"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PKG="${ROOT}/apps/podcasto-mac"
DIST="${ROOT}/dist"
APP="${DIST}/${APP_NAME}.app"
ENTITLEMENTS="${ROOT}/packaging/podcasto.entitlements"
SIGN_IDENTITY="${SIGN_IDENTITY:--}"
TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
cd "${ROOT}"

VERSION="$(cargo metadata --no-deps --format-version 1 \
    | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "podcasto-cli"))')"

require_archs() {
    local archs
    archs="$(lipo -archs "$1")"
    for arch in arm64 x86_64; do
        [[ " ${archs} " == *" ${arch} "* ]] || { echo "error: $1 lacks ${arch} (has: ${archs})" >&2; exit 1; }
    done
}

echo "==> Rust recorder library (universal)"
"${ROOT}/scripts/build-ffi.sh" --universal

echo "==> Command-line tool (universal, macOS 11+)"
BINS=()
for target in "${TARGETS[@]}"; do
    MACOSX_DEPLOYMENT_TARGET=11.0 cargo build --release --locked -p podcasto-cli --target "${target}"
    BINS+=("target/${target}/release/podcasto")
done

echo "==> Studio app (universal, macOS 14+)"
SWIFT_ARGS=(-c release --arch arm64 --arch x86_64 --package-path "${PKG}")
swift build "${SWIFT_ARGS[@]}"
BIN="$(swift build "${SWIFT_ARGS[@]}" --show-bin-path)/${APP_NAME}"
[[ -x "${BIN}" ]] || { echo "error: built app executable not found at ${BIN}" >&2; exit 1; }

echo "==> Assembling ${APP}"
rm -rf "${APP}"
mkdir -p "${APP}/Contents/MacOS" "${APP}/Contents/Helpers" "${APP}/Contents/Resources"
cp "${BIN}" "${APP}/Contents/MacOS/${APP_NAME}"
# Sparkle (automatic updates). ditto keeps the framework's Versions/ symlinks; the app
# finds it through its @executable_path/../Frameworks rpath.
mkdir -p "${APP}/Contents/Frameworks"
ditto "$(dirname "${BIN}")/Sparkle.framework" "${APP}/Contents/Frameworks/Sparkle.framework"
lipo -create -output "${APP}/Contents/Helpers/podcasto" "${BINS[@]}"
sed "s/__VERSION__/${VERSION}/g" "${PKG}/Resources/Info.plist" > "${APP}/Contents/Info.plist"
cp "${ROOT}/assets/icon/AppIcon.icns" "${APP}/Contents/Resources/AppIcon.icns"
cp "${ROOT}/LICENSE-MIT" "${ROOT}/LICENSE-APACHE" "${APP}/Contents/Resources/"
plutil -lint "${APP}/Contents/Info.plist"
require_archs "${APP}/Contents/MacOS/${APP_NAME}"
require_archs "${APP}/Contents/Helpers/podcasto"

echo "==> Signing with ${SIGN_IDENTITY} (hardened runtime, microphone and camera entitlements)"
if [[ "${SIGN_TIMESTAMP:-0}" == "1" ]]; then TIMESTAMP="--timestamp"; else TIMESTAMP="--timestamp=none"; fi
codesign_runtime() { codesign --force --options runtime ${TIMESTAMP} --sign "${SIGN_IDENTITY}" "$@"; }
# Library validation lets the app load Sparkle.framework only when both carry the same
# Team ID. Developer ID builds have one; ad-hoc builds have none, so this Mac's local
# builds get disable-library-validation. Release builds (RELEASE_BUILD=1) never do.
APP_ENTITLEMENTS="${ENTITLEMENTS}"
if [[ "${RELEASE_BUILD:-0}" != "1" && "${SIGN_IDENTITY}" != "Developer ID Application:"* ]]; then
    APP_ENTITLEMENTS="$(mktemp -d)/dev.entitlements"
    cp "${ENTITLEMENTS}" "${APP_ENTITLEMENTS}"
    /usr/libexec/PlistBuddy -c "Add :com.apple.security.cs.disable-library-validation bool true" "${APP_ENTITLEMENTS}"
    echo "    local build: library validation disabled (never for Developer ID builds)"
fi
sign() { codesign_runtime --entitlements "${APP_ENTITLEMENTS}" "$@"; }
# Inside-out, never --deep (it would strip the entitlements Sparkle's helpers ship with):
# Sparkle's nested code, the command-line tool, then the bundle.
SPARKLE="${APP}/Contents/Frameworks/Sparkle.framework"
codesign_runtime "${SPARKLE}/Versions/B/XPCServices/Installer.xpc"
codesign_runtime --preserve-metadata=entitlements "${SPARKLE}/Versions/B/XPCServices/Downloader.xpc"
codesign_runtime "${SPARKLE}/Versions/B/Autoupdate"
codesign_runtime "${SPARKLE}/Versions/B/Updater.app"
codesign_runtime "${SPARKLE}"
sign --identifier "${CLI_ID}" "${APP}/Contents/Helpers/podcasto"
sign --identifier "${BUNDLE_ID}" "${APP}"
if [[ "${RELEASE_BUILD:-0}" == "1" ]] && codesign -d --entitlements - "${APP}" 2>/dev/null | grep -q "disable-library-validation"; then
    echo "error: a release build must not disable library validation" >&2
    exit 1
fi
codesign --verify --deep --strict --verbose=2 "${APP}"
codesign -d --entitlements - "${APP}" 2>/dev/null | grep -q "device.audio-input" \
    || { echo "error: microphone entitlement missing from the app" >&2; exit 1; }
codesign -d --entitlements - "${APP}" 2>/dev/null | grep -q "device.camera" \
    || { echo "error: camera entitlement missing from the app" >&2; exit 1; }
/usr/libexec/PlistBuddy -c "Print :NSCameraUsageDescription" "${APP}/Contents/Info.plist" >/dev/null \
    || { echo "error: NSCameraUsageDescription missing from Info.plist" >&2; exit 1; }
"${APP}/Contents/Helpers/podcasto" --version >/dev/null

echo "Built: ${APP} (${VERSION})"
