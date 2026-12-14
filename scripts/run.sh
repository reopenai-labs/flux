#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_BUNDLE="${ROOT_DIR}/target/debug/Flux.app"
CONTENTS_DIR="${APP_BUNDLE}/Contents"

cargo build -p flux_app --bin Flux

mkdir -p "${CONTENTS_DIR}/MacOS" "${CONTENTS_DIR}/Resources"
cp "${ROOT_DIR}/assets/macos/Info.plist" "${CONTENTS_DIR}/Info.plist"
cp "${ROOT_DIR}/assets/macos/AppIcon.icns" "${CONTENTS_DIR}/Resources/AppIcon.icns"
cp "${ROOT_DIR}/target/debug/Flux" "${CONTENTS_DIR}/MacOS/Flux"

open -n "${APP_BUNDLE}"
