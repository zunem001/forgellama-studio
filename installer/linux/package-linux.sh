#!/usr/bin/env bash
set -euo pipefail

ARCH="${1:-amd64}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DIST="$ROOT/dist"
mkdir -p "$DIST"

cd "$ROOT"
go run ./cmd/genassets

LABEL="x64"
if [ "$ARCH" = "arm64" ]; then LABEL="arm64"; fi

STAGE="$DIST/forgellama-studio-linux-${LABEL}"
rm -rf "$STAGE"
mkdir -p "$STAGE"

GOOS=linux GOARCH="$ARCH" CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o "$STAGE/forgellama-studio" .
chmod +x "$STAGE/forgellama-studio"
cp "$ROOT/ui/assets/forgellama.png" "$STAGE/forgellama.png"
cp "$ROOT/installer/linux/install.sh" "$STAGE/install.sh"
chmod +x "$STAGE/install.sh"

TAR_PATH="$DIST/ForgeLlama-Studio-Linux-${LABEL}.tar.gz"
tar -C "$DIST" -czf "$TAR_PATH" "forgellama-studio-linux-${LABEL}"
rm -rf "$STAGE"
echo "Created $TAR_PATH"
