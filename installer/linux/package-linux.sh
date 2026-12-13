#!/usr/bin/env bash
set -euo pipefail

ARCH="${1:-amd64}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DIST="$ROOT/dist"
mkdir -p "$DIST"

cd "$ROOT"

LABEL="x64"
TARGET="x86_64-unknown-linux-musl"
if [ "$ARCH" = "arm64" ]; then
  LABEL="arm64"
  TARGET="aarch64-unknown-linux-gnu"
fi

STAGE="$DIST/forgellama-studio-linux-${LABEL}"
rm -rf "$STAGE"
mkdir -p "$STAGE"

cargo build --release --target "$TARGET"
cp "target/$TARGET/release/ForgeLlamaStudio" "$STAGE/forgellama-studio"
chmod +x "$STAGE/forgellama-studio"
cp "$ROOT/ui/assets/forgellama.png" "$STAGE/forgellama.png"
cp "$ROOT/installer/linux/install.sh" "$STAGE/install.sh"
chmod +x "$STAGE/install.sh"

TAR_PATH="$DIST/ForgeLlama-Studio-Linux-${LABEL}.tar.gz"
tar -C "$DIST" -czf "$TAR_PATH" "forgellama-studio-linux-${LABEL}"
rm -rf "$STAGE"
echo "Created $TAR_PATH"
