#!/usr/bin/env bash
# Build a standards-compliant Linux AppImage for myjdowngui-rust.
#
#   ./scripts/build-appimage.sh
#
# Always rebuilds the release binary (skipping that when target/release
# already exists silently repackaged an old binary under a new version).
# linuxdeploy and appimagetool are downloaded into target/appimage-tools on
# first use. For best glibc compatibility run this on an older distribution
# (CI uses Ubuntu 22.04).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

APP_ID="io.github.alarez.myjdownguirust"
ARCH="${ARCH:-$(uname -m)}"
case "$ARCH" in
  x86_64|amd64)  LD_ARCH=x86_64;  AT_ARCH=x86_64 ;;
  aarch64|arm64) LD_ARCH=aarch64; AT_ARCH=aarch64 ;;
  *) echo "unsupported architecture: $ARCH" >&2; exit 1 ;;
esac

VERSION="$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import sys,json; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "myjdowngui-rust"))')"
BIN="$ROOT/target/release/myjdowngui-rust"
TOOLS="$ROOT/target/appimage-tools"
APPDIR="$ROOT/target/AppDir"
DIST="$ROOT/dist"
ICONS="$ROOT/packaging/icons/hicolor"
mkdir -p "$TOOLS" "$DIST"

echo "building release binary $VERSION"
cargo build --release --locked -p myjdowngui-rust
if [[ ! -x "$BIN" ]]; then
  echo "release binary was not produced at $BIN" >&2
  exit 1
fi

fetch() {
  local url="$1" out="$2"
  if [[ ! -x "$out" ]]; then
    echo "downloading $(basename "$out")"
    curl -fsSL "$url" -o "$out"
    chmod +x "$out"
  fi
}

fetch "https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-${LD_ARCH}.AppImage" \
      "$TOOLS/linuxdeploy-${LD_ARCH}.AppImage"
fetch "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-${AT_ARCH}.AppImage" \
      "$TOOLS/appimagetool-${AT_ARCH}.AppImage"

# --- AppDir layout -----------------------------------------------------------
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" \
         "$APPDIR/usr/share/applications" \
         "$APPDIR/usr/share/metainfo" \
         "$APPDIR/usr/share/doc/myjdowngui-rust"
install -m 755 "$BIN" "$APPDIR/usr/bin/myjdowngui-rust"
install -m 644 LICENSE "$APPDIR/usr/share/doc/myjdowngui-rust/LICENSE"
install -m 644 THIRD_PARTY.md "$APPDIR/usr/share/doc/myjdowngui-rust/THIRD_PARTY.md"

# Desktop entry: resolve the version placeholder so AppImage tools can read it.
sed "s/@VERSION@/${VERSION}/g" "packaging/${APP_ID}.desktop" \
  > "$APPDIR/usr/share/applications/${APP_ID}.desktop"
chmod 644 "$APPDIR/usr/share/applications/${APP_ID}.desktop"
install -m 644 "packaging/${APP_ID}.metainfo.xml" \
  "$APPDIR/usr/share/metainfo/${APP_ID}.metainfo.xml"

# Icons in every standard hicolor size plus scalable SVG.
for size in 16 32 64 128 256 512; do
  dir="$APPDIR/usr/share/icons/hicolor/${size}x${size}/apps"
  mkdir -p "$dir"
  install -m 644 "$ICONS/${size}x${size}/apps/${APP_ID}.png" "$dir/${APP_ID}.png"
done
mkdir -p "$APPDIR/usr/share/icons/hicolor/scalable/apps"
install -m 644 "$ICONS/scalable/apps/${APP_ID}.svg" \
  "$APPDIR/usr/share/icons/hicolor/scalable/apps/${APP_ID}.svg"
# Root icon (512 px) and .DirIcon for file managers and desktop integration.
install -m 644 "packaging/${APP_ID}.png" "$APPDIR/${APP_ID}.png"

# Local validation before linuxdeploy/appimagetool touch the directory.
command -v desktop-file-validate >/dev/null || {
  echo "desktop-file-validate is required (package desktop-file-utils)" >&2
  exit 1
}
command -v appstreamcli >/dev/null || {
  echo "appstreamcli is required (package appstream)" >&2
  exit 1
}
desktop-file-validate "$APPDIR/usr/share/applications/${APP_ID}.desktop"
appstreamcli validate --no-net "$APPDIR/usr/share/metainfo/${APP_ID}.metainfo.xml"

export APPIMAGE_EXTRACT_AND_RUN=1
export NO_STRIP=1

"$TOOLS/linuxdeploy-${LD_ARCH}.AppImage" \
  --appdir "$APPDIR" \
  --executable "$APPDIR/usr/bin/myjdowngui-rust" \
  --desktop-file "$APPDIR/usr/share/applications/${APP_ID}.desktop" \
  --icon-file "$ICONS/512x512/apps/${APP_ID}.png"

# linuxdeploy makes AppRun a symlink to the binary. Use a small script
# instead, and make sure the root desktop/icon files and .DirIcon exist.
rm -f "$APPDIR/AppRun"
cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/myjdowngui-rust" "$@"
EOF
chmod 755 "$APPDIR/AppRun"
ln -sfn "usr/share/applications/${APP_ID}.desktop" "$APPDIR/${APP_ID}.desktop"
if [[ ! -e "$APPDIR/${APP_ID}.png" ]]; then
  ln -sfn "usr/share/icons/hicolor/512x512/apps/${APP_ID}.png" "$APPDIR/${APP_ID}.png"
fi
ln -sfn "${APP_ID}.png" "$APPDIR/.DirIcon"
# Remove duplicates linuxdeploy may copy when an icon is passed twice.
find "$APPDIR/usr/share/icons" -name "${APP_ID}-512.png" -delete

# Final structure checks required by the AppImage specification.
[[ -x "$APPDIR/AppRun" ]] || { echo "AppDir is missing executable AppRun" >&2; exit 1; }
[[ -e "$APPDIR/${APP_ID}.desktop" ]] || { echo "AppDir is missing root desktop entry" >&2; exit 1; }
[[ -e "$APPDIR/${APP_ID}.png" ]] || { echo "AppDir is missing root icon" >&2; exit 1; }
[[ -L "$APPDIR/.DirIcon" || -f "$APPDIR/.DirIcon" ]] || { echo "AppDir is missing .DirIcon" >&2; exit 1; }
[[ -f "$APPDIR/usr/share/metainfo/${APP_ID}.metainfo.xml" ]] || { echo "AppDir is missing AppStream metadata" >&2; exit 1; }

OUT="$DIST/myjdowngui-rust-${VERSION}-${ARCH}.AppImage"
# No --no-appstream: let appimagetool validate the metadata too.
"$TOOLS/appimagetool-${AT_ARCH}.AppImage" "$APPDIR" "$OUT"
echo "built: $OUT"
