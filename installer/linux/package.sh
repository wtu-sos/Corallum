#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:-0.1.0}"
BIN="target/release/corallum"
OUT_DIR="dist"
STAGE="${OUT_DIR}/corallum-${VERSION}-x86_64-linux"

rm -rf "${STAGE}"
mkdir -p "${STAGE}/bin" "${STAGE}/share/applications"
cp "${BIN}" "${STAGE}/bin/corallum"
chmod +x "${STAGE}/bin/corallum"
cp LICENSE README.md "${STAGE}/" 2>/dev/null || true

cat > "${STAGE}/share/applications/corallum.desktop" <<EOF
[Desktop Entry]
Name=Corallum
Comment=Fast Git desktop client built with Rust and GPUI
Exec=corallum %f
Terminal=false
Type=Application
Categories=Development;RevisionControl;
EOF

TAR_NAME="corallum-${VERSION}-x86_64-linux.tar.gz"
TAR="${OUT_DIR}/${TAR_NAME}"
tar -czf "${TAR}" -C "${OUT_DIR}" "corallum-${VERSION}-x86_64-linux"
(cd "${OUT_DIR}" && sha256sum "${TAR_NAME}" > "${TAR_NAME}.sha256")
echo "Built ${TAR}"
