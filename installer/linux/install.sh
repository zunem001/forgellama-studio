#!/usr/bin/env bash
set -euo pipefail

PREFIX="${HOME}/.local/opt/forgellama-studio"
MODELS_DIR="${HOME}/ForgeLlama/models"
NON_INTERACTIVE=0

while [ $# -gt 0 ]; do
  case "$1" in
    --prefix) PREFIX="$2"; shift 2 ;;
    --prefix=*) PREFIX="${1#*=}"; shift ;;
    --models-dir) MODELS_DIR="$2"; shift 2 ;;
    --models-dir=*) MODELS_DIR="${1#*=}"; shift ;;
    --yes|-y) NON_INTERACTIVE=1; shift ;;
    *) shift ;;
  esac
done

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"

if [ "$NON_INTERACTIVE" -eq 0 ] && [ -t 0 ]; then
  echo "=== ForgeLlama Studio Linux Installer ==="
  read -r -p "Install directory [$PREFIX]: " ans_prefix
  if [ -n "$ans_prefix" ]; then PREFIX="$ans_prefix"; fi
  read -r -p "Models storage directory [$MODELS_DIR]: " ans_models
  if [ -n "$ans_models" ]; then MODELS_DIR="$ans_models"; fi
fi

mkdir -p "$PREFIX" "$MODELS_DIR" "${HOME}/.local/bin" "${HOME}/.local/share/applications"

cp "$SCRIPT_DIR/forgellama-studio" "$PREFIX/forgellama-studio"
chmod +x "$PREFIX/forgellama-studio"
if [ -f "$SCRIPT_DIR/forgellama.png" ]; then
  cp "$SCRIPT_DIR/forgellama.png" "$PREFIX/forgellama.png"
fi

AUTO_ENGINE="true"
if command -v nvidia-smi >/dev/null 2>&1; then
  echo "Detected NVIDIA GPU — ForgeLlama Studio will pair llama.cpp + CUDA runtime (cudart) automatically."
fi

cat > "$PREFIX/install-defaults.json" <<JSON
{
  "modelDir": "${MODELS_DIR}",
  "autoInstallEngine": ${AUTO_ENGINE}
}
JSON

ln -sf "$PREFIX/forgellama-studio" "${HOME}/.local/bin/forgellama-studio"

cat > "${HOME}/.local/share/applications/forgellama-studio.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=ForgeLlama Studio
Comment=Native Local LLM Workstation for llama.cpp
Exec=${PREFIX}/forgellama-studio
Icon=${PREFIX}/forgellama.png
Terminal=false
Categories=Development;Utility;Science;
DESKTOP

cat > "$PREFIX/uninstall.sh" <<UNINST
#!/usr/bin/env bash
set -e
rm -f "${HOME}/.local/bin/forgellama-studio" "${HOME}/.local/share/applications/forgellama-studio.desktop"
rm -rf "${PREFIX}"
echo "Uninstalled ForgeLlama Studio (your downloaded GGUF models in ${MODELS_DIR} were kept safe)."
UNINST
chmod +x "$PREFIX/uninstall.sh"

echo "Installed ForgeLlama Studio to $PREFIX"
echo "Run 'forgellama-studio' (or open ForgeLlama Studio from your Applications menu)."
