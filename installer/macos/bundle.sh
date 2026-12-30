#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:-0.1.0}"
ARCH="$(uname -m)"
BIN="target/release/corallum"
OUT_DIR="dist"
APP_DIR="${OUT_DIR}/Corallum.app"

mkdir -p "${APP_DIR}/Contents/MacOS" "${APP_DIR}/Contents/Resources"
cp "${BIN}" "${APP_DIR}/Contents/MacOS/corallum"
chmod +x "${APP_DIR}/Contents/MacOS/corallum"

cat > "${APP_DIR}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Corallum</string>
  <key>CFBundleIdentifier</key><string>io.corallum.app</string>
  <key>CFBundleExecutable</key><string>corallum</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF

DMG="${OUT_DIR}/corallum-${VERSION}-${ARCH}-macos.dmg"
hdiutil create -volname "Corallum" -srcfolder "${APP_DIR}" -ov -format UDZO "${DMG}"
shasum -a 256 "${DMG}" > "${DMG}.sha256"
echo "Built ${DMG}"
