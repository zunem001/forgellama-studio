#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'HELP'
Usage: HF_REPO=owner/repo HF_FILE=model.gguf [MODEL_ALIAS=cloud-model] bash cloud-gpu-setup.sh [--restart]

Optional environment variables: HF_TOKEN, CTX (65536), REMOTE_PORT (18080),
FORGELLAMA_CLOUD_DIR ($HOME/.local/share/forgellama-cloud), READY_TIMEOUT (300),
BUILD_JOBS (up to 8 CPUs by default).
Use a CUDA development image with nvcc and a working NVIDIA driver.
HELP
}

restart=false
case "${1:-}" in
  '') ;;
  --restart) restart=true ;;
  -h|--help) usage; exit 0 ;;
  *) usage >&2; exit 2 ;;
esac
[[ $# -le 1 ]] || { usage >&2; exit 2; }

root="${FORGELLAMA_CLOUD_DIR:-$HOME/.local/share/forgellama-cloud}"
mkdir -p "$root"
root="$(cd "$root" && pwd -P)"
engine="$root/llama.cpp/build/bin/llama-server"
pid_file="$root/llama-server.pid"
log="$root/llama-server.log"
ctx="${CTX:-65536}"
port="${REMOTE_PORT:-18080}"
timeout="${READY_TIMEOUT:-300}"

fail() { printf '%s\n' "$*" >&2; exit 1; }

install_packages() {
  local -a apt=(apt-get)
  command -v apt-get >/dev/null || fail "Install the required packages: $*"
  if (( EUID != 0 )); then
    command -v sudo >/dev/null && sudo -n true 2>/dev/null || fail "Install the required packages: $*"
    apt=(sudo -n apt-get)
  fi
  "${apt[@]}" update
  "${apt[@]}" install -y "$@"
}

valid_positive() { [[ "$1" =~ ^[1-9][0-9]{0,8}$ ]]; }
valid_positive "$ctx" || fail "CTX must be a positive integer."
valid_positive "$port" && (( port <= 65535 )) || fail "REMOTE_PORT must be 1–65535."
valid_positive "$timeout" || fail "READY_TIMEOUT must be a positive integer."
command -v flock >/dev/null || install_packages util-linux
command -v curl >/dev/null || install_packages curl
exec 9>"$root/setup.lock"
flock -n 9 || fail "Another Cloud GPU setup is running."

server_pid() {
  local pid
  [[ -f "$pid_file" ]] || return 1
  read -r pid < "$pid_file" || return 1
  valid_positive "$pid" || return 1
  [[ "$(readlink "/proc/$pid/exe" 2>/dev/null)" == "$engine" ]] || return 1
  printf '%s' "$pid"
}

wait_ready() {
  local started=$SECONDS
  while (( SECONDS - started < timeout )); do
    server_pid >/dev/null || fail "llama-server exited. Check $log"
    if curl --noproxy '*' -fsS --max-time 2 "http://127.0.0.1:$port/v1/models" >/dev/null; then
      printf 'Ready at http://127.0.0.1:%s/v1\nLog: %s\n' "$port" "$log"
      return 0
    fi
    sleep 2
  done
  fail "llama-server did not answer within ${timeout}s. Check $log"
}

old_pid="$(server_pid || true)"
if [[ -n "$old_pid" && "$restart" == false ]]; then
  read -r port < "$root/server.port"
  wait_ready
  exit
fi

repo="${HF_REPO:-}"
file="${HF_FILE:-}"
alias="${MODEL_ALIAS:-cloud-model}"
[[ "$repo" =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ && "$repo" != -* && "$file" =~ ^[A-Za-z0-9_][A-Za-z0-9_./+-]*\.gguf$ && "$file" != *..* ]] || {
  usage >&2
  fail "Set HF_REPO and HF_FILE to a Hugging Face repository and GGUF filename."
}

if [[ ! -x "$engine" ]]; then
  command -v nvcc >/dev/null || fail "Missing nvcc. Start from a CUDA development image."
  command -v nvidia-smi >/dev/null || fail "Missing nvidia-smi. Check the NVIDIA driver."
  nvidia-smi >/dev/null || fail "The NVIDIA GPU is unavailable. Check the instance's GPU and driver."
  if ! command -v git >/dev/null || ! command -v cmake >/dev/null || ! command -v c++ >/dev/null; then
    install_packages git cmake build-essential libcurl4-openssl-dev
  fi
  if [[ ! -d "$root/llama.cpp/.git" ]]; then
    git clone --depth 1 https://github.com/ggml-org/llama.cpp.git "$root/llama.cpp"
  fi
  jobs="$(nproc)"
  (( jobs <= 8 )) || jobs=8
  jobs="${BUILD_JOBS:-$jobs}"
  valid_positive "$jobs" || fail "BUILD_JOBS must be a positive integer."
  cmake -S "$root/llama.cpp" -B "$root/llama.cpp/build" -DGGML_CUDA=ON -DCMAKE_BUILD_TYPE=Release
  cmake --build "$root/llama.cpp/build" --config Release --target llama-server -j "$jobs"
fi

hf="$(command -v hf || true)"
if [[ -z "$hf" ]]; then
  if [[ ! -x "$root/hf/bin/hf" ]]; then
    python3 -c 'import ensurepip' >/dev/null 2>&1 || install_packages python3-venv
    python3 -m venv "$root/hf" || fail "Install Python 3 and its venv package."
    "$root/hf/bin/python" -m pip install huggingface_hub
  fi
  hf="$root/hf/bin/hf"
fi

model_dir="$root/models/$repo"
model="$model_dir/$file"
if [[ -z "${HF_TOKEN:-}" ]]; then
  printf 'HF_TOKEN is unset. Anonymous downloads can be throttled.\n' >&2
fi
if [[ "$file" =~ ^(.*)-00001-of-([0-9]{5})\.gguf$ ]]; then
  "$hf" download "$repo" --include "${BASH_REMATCH[1]}-?????-of-${BASH_REMATCH[2]}.gguf" --local-dir "$model_dir"
else
  "$hf" download "$repo" "$file" --local-dir "$model_dir"
fi
[[ -s "$model" ]] || fail "Model file is missing after download: $model"

if [[ -n "$old_pid" ]] && [[ "$(server_pid || true)" == "$old_pid" ]]; then
  kill "$old_pid"
  for ((i=0; i<15; i++)); do
    server_pid >/dev/null || break
    sleep 1
  done
  server_pid >/dev/null && fail "The old llama-server is still running. Check $log"
fi

printf '%s\n' "$port" > "$root/server.port"
env -u HF_TOKEN nohup "$engine" -m "$model" --host 127.0.0.1 --port "$port" --alias "$alias" \
  -ngl 99 -fa on --jinja -c "$ctx" --parallel 1 </dev/null >"$log" 2>&1 9>&- &
printf '%s\n' "$!" > "$pid_file"
sleep 1
wait_ready
