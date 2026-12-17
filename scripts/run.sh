#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-${ROOT_DIR}/target}"
APP_BUNDLE="${TARGET_DIR}/debug/Flux.app"
CONTENTS_DIR="${APP_BUNDLE}/Contents"

cargo build --manifest-path "${ROOT_DIR}/Cargo.toml" -p flux_app --bin Flux

mkdir -p "${CONTENTS_DIR}/MacOS" "${CONTENTS_DIR}/Resources"
cp "${ROOT_DIR}/assets/macos/Info.plist" "${CONTENTS_DIR}/Info.plist"
cp "${ROOT_DIR}/assets/macos/AppIcon.icns" "${CONTENTS_DIR}/Resources/AppIcon.icns"
rm -f "${CONTENTS_DIR}/MacOS/Flux"
install -m 755 "${TARGET_DIR}/debug/Flux" "${CONTENTS_DIR}/MacOS/Flux"

open -n "${APP_BUNDLE}"
