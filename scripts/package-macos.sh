#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-${ROOT_DIR}/target}"
TARGET=""
VERSION=""
OUT_DIR="${ROOT_DIR}/dist"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --target)
            TARGET="$2"
            shift 2
            ;;
        --version)
            VERSION="$2"
            shift 2
            ;;
        --out-dir)
            OUT_DIR="$2"
            shift 2
            ;;
        *)
            echo "Unknown argument: $1" >&2
            exit 1
            ;;
    esac
done

if [[ -z "${TARGET}" ]]; then
    TARGET="$(rustc -vV | awk '/^host:/ { print $2 }')"
fi

if [[ -z "${VERSION}" ]]; then
    VERSION="$(awk -F'"' '/^version = / { print $2; exit }' "${ROOT_DIR}/Cargo.toml")"
fi
VERSION="${VERSION#v}"
BUNDLE_VERSION="${VERSION%%[-+]*}"

case "${TARGET}" in
    aarch64-apple-darwin)
        ARCH_LABEL="macos-arm64"
        ;;
    x86_64-apple-darwin)
        ARCH_LABEL="macos-x86_64"
        ;;
    *)
        ARCH_LABEL="${TARGET}"
        ;;
esac

echo "==> Building Flux v${VERSION} for ${TARGET} (${ARCH_LABEL})"
cargo build --manifest-path "${ROOT_DIR}/Cargo.toml" --release --locked -p flux_app --bin Flux --target "${TARGET}"

BIN_PATH="${TARGET_DIR}/${TARGET}/release/Flux"
if [[ ! -f "${BIN_PATH}" ]]; then
    echo "Expected release binary not found at ${BIN_PATH}" >&2
    exit 1
fi

WORK_DIR="$(mktemp -d)"
trap 'rm -rf "${WORK_DIR}"' EXIT

APP_BUNDLE="${WORK_DIR}/Flux.app"
CONTENTS_DIR="${APP_BUNDLE}/Contents"
mkdir -p "${CONTENTS_DIR}/MacOS" "${CONTENTS_DIR}/Resources" "${OUT_DIR}"

cp "${ROOT_DIR}/assets/macos/Info.plist" "${CONTENTS_DIR}/Info.plist"
cp "${ROOT_DIR}/assets/macos/AppIcon.icns" "${CONTENTS_DIR}/Resources/AppIcon.icns"
cp "${BIN_PATH}" "${CONTENTS_DIR}/MacOS/Flux"
chmod +x "${CONTENTS_DIR}/MacOS/Flux"

/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString ${VERSION}" "${CONTENTS_DIR}/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion ${BUNDLE_VERSION}" "${CONTENTS_DIR}/Info.plist"

if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
    echo "==> Signing Flux.app with Developer ID identity"
    codesign --force --deep --options runtime --timestamp \
        --sign "${APPLE_SIGNING_IDENTITY}" "${APP_BUNDLE}"
else
    echo "==> Ad-hoc signing Flux.app"
    codesign --force --deep --sign - "${APP_BUNDLE}"
fi

ARTIFACT_BASE="Flux-${VERSION}-${ARCH_LABEL}"
ZIP_PATH="${OUT_DIR}/${ARTIFACT_BASE}.zip"
DMG_PATH="${OUT_DIR}/${ARTIFACT_BASE}.dmg"

echo "==> Creating ${ZIP_PATH}"
rm -f "${ZIP_PATH}"
ditto -c -k --sequesterRsrc --keepParent "${APP_BUNDLE}" "${ZIP_PATH}"

echo "==> Creating ${DMG_PATH}"
DMG_STAGE="${WORK_DIR}/dmg-stage"
mkdir -p "${DMG_STAGE}"
cp -R "${APP_BUNDLE}" "${DMG_STAGE}/Flux.app"
ln -s /Applications "${DMG_STAGE}/Applications"

rm -f "${DMG_PATH}"
hdiutil create \
    -volname "Flux ${VERSION}" \
    -srcfolder "${DMG_STAGE}" \
    -ov \
    -format UDZO \
    "${DMG_PATH}"

echo "==> Packaged artifacts:"
ls -lh "${ZIP_PATH}" "${DMG_PATH}"
