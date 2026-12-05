#!/usr/bin/env bash
# Builds the Rust recorder as a static library for the Swift app:
#   target/podcasto-ffi/libpodcasto_ffi.a
# Host architecture by default; --universal builds Apple silicon + Intel and joins them.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${ROOT}/target/podcasto-ffi"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.0}"
cd "${ROOT}"
mkdir -p "${OUT}"

case "${1:-}" in
    --universal)
        LIBS=()
        for target in aarch64-apple-darwin x86_64-apple-darwin; do
            rustup target add "${target}" >/dev/null
            cargo build --release --locked -p podcasto-ffi --target "${target}"
            LIBS+=("target/${target}/release/libpodcasto_ffi.a")
        done
        lipo -create -output "${OUT}/libpodcasto_ffi.a" "${LIBS[@]}"
        ;;
    "")
        cargo build --release --locked -p podcasto-ffi
        cp target/release/libpodcasto_ffi.a "${OUT}/libpodcasto_ffi.a"
        ;;
    *)
        echo "usage: $0 [--universal]" >&2
        exit 2
        ;;
esac
echo "${OUT}/libpodcasto_ffi.a ($(lipo -archs "${OUT}/libpodcasto_ffi.a"))"
