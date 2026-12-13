#!/usr/bin/env bash
set -euo pipefail

ARCH="${1:-arm64}"
VERSION="${2:-2.1.1}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DIST="$ROOT/dist"
mkdir -p "$DIST"

echo "=== Building ForgeLlama Studio v$VERSION for macOS ($ARCH) ==="
cd "$ROOT"

TARGET="aarch64-apple-darwin"
if [ "$ARCH" = "amd64" ] || [ "$ARCH" = "x86_64" ]; then
  TARGET="x86_64-apple-darwin"
fi

cargo build --release --target "$TARGET"
cp "target/$TARGET/release/ForgeLlamaStudio" "$DIST/ForgeLlamaStudio-darwin-$ARCH"

APP_DIR="$DIST/ForgeLlama Studio.app"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

cp "$DIST/ForgeLlamaStudio-darwin-$ARCH" "$APP_DIR/Contents/MacOS/ForgeLlamaStudio"
chmod +x "$APP_DIR/Contents/MacOS/ForgeLlamaStudio"

# Generate macOS .icns icon bundle using sips + iconutil on macOS
ICONSET="$DIST/AppIcon.iconset"
rm -rf "$ICONSET"
mkdir -p "$ICONSET"
SRC_PNG="$ROOT/ui/assets/forgellama-512.png"
if command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  sips -z 16 16     "$SRC_PNG" --out "$ICONSET/icon_16x16.png" >/dev/null
  sips -z 32 32     "$SRC_PNG" --out "$ICONSET/icon_16x16@2x.png" >/dev/null
  sips -z 32 32     "$SRC_PNG" --out "$ICONSET/icon_32x32.png" >/dev/null
  sips -z 64 64     "$SRC_PNG" --out "$ICONSET/icon_32x32@2x.png" >/dev/null
  sips -z 128 128   "$SRC_PNG" --out "$ICONSET/icon_128x128.png" >/dev/null
  sips -z 256 256   "$SRC_PNG" --out "$ICONSET/icon_128x128@2x.png" >/dev/null
  sips -z 256 256   "$SRC_PNG" --out "$ICONSET/icon_256x256.png" >/dev/null
  sips -z 512 512   "$SRC_PNG" --out "$ICONSET/icon_256x256@2x.png" >/dev/null
  sips -z 512 512   "$SRC_PNG" --out "$ICONSET/icon_512x512.png" >/dev/null
  sips -z 1024 1024 "$SRC_PNG" --out "$ICONSET/icon_512x512@2x.png" >/dev/null
  if ! iconutil -c icns "$ICONSET" -o "$APP_DIR/Contents/Resources/AppIcon.icns"; then
    cp "$SRC_PNG" "$APP_DIR/Contents/Resources/AppIcon.png"
  fi
  rm -rf "$ICONSET"
else
  cp "$SRC_PNG" "$APP_DIR/Contents/Resources/AppIcon.png"
fi

cat > "$APP_DIR/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>ForgeLlama Studio</string>
  <key>CFBundleDisplayName</key>
  <string>ForgeLlama Studio</string>
  <key>CFBundleIdentifier</key>
  <string>studio.forgellama.app</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleExecutable</key>
  <string>ForgeLlamaStudio</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
PLIST

if command -v codesign >/dev/null 2>&1; then
  codesign --force --deep --sign - "$APP_DIR" || true
fi

DMG_LABEL="arm64"
if [ "$ARCH" = "amd64" ]; then DMG_LABEL="x64"; fi
DMG_PATH="$DIST/ForgeLlama-Studio-macOS-${DMG_LABEL}.dmg"
rm -f "$DMG_PATH"

if command -v hdiutil >/dev/null 2>&1; then
  STAGING="$DIST/dmg-staging-$ARCH"
  rm -rf "$STAGING"
  mkdir -p "$STAGING"
  cp -R "$APP_DIR" "$STAGING/"
  ln -s /Applications "$STAGING/Applications"
  for attempt in 1 2 3; do
    if hdiutil create -volname "ForgeLlama Studio" -srcfolder "$STAGING" -ov -format UDZO "$DMG_PATH"; then
      break
    fi
    echo "Retrying hdiutil create (attempt $attempt)..."
    sleep 3
  done
  test -f "$DMG_PATH"
  rm -rf "$STAGING"
  echo "Created $DMG_PATH"
else
  ZIP_PATH="$DIST/ForgeLlama-Studio-macOS-${DMG_LABEL}.zip"
  (cd "$DIST" && zip -qry "$ZIP_PATH" "ForgeLlama Studio.app")
  echo "Created $ZIP_PATH"
fi
