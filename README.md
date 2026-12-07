# ForgeLlama Studio

**Native, zero-bloat local LLM workstation for `llama.cpp` — built in pure Go for Windows, macOS (Apple Silicon & Intel), and Linux.**

Run any GGUF model (Qwen, Gemma, Llama, DeepSeek, Mistral, MoE hybrids, and multimodal vision models) at 100% bare-metal `llama-server` speed with live GPU/CPU/VRAM telemetry, a built-in **Hardware Advisor**, **direct Hugging Face downloads**, and a **1-click official `llama.cpp` engine installer**.

![ForgeLlama Studio](docs/preview.png)

## Download & Install

Grab the installer for your platform from the [Latest Release](https://github.com/zunem001/forgellama-studio/releases/latest) or visit the [Download Page](https://zunem001.github.io/forgellama-studio/):

| Platform | Package | Install Experience |
|---|---|---|
| **Windows (x64 / ARM64)** | `ForgeLlama-Studio-Setup.exe` / `ForgeLlama-Studio-Setup-arm64.exe` | Choose your install and model folders, with optional shortcuts. |
| **Windows Portable (x64 / ARM64)** | `ForgeLlamaStudio-portable-windows-amd64.exe` / `ForgeLlamaStudio-portable-windows-arm64.exe` | Run the executable directly. |
| **macOS Apple Silicon (M1–M5)** | `ForgeLlama-Studio-macOS-arm64.dmg` | Drag `ForgeLlama Studio.app` to Applications. Full Metal Unified Memory profiling & 1-click `llama.cpp` Metal install. |
| **macOS Intel (x64)** | `ForgeLlama-Studio-macOS-x64.dmg` | Drag `ForgeLlama Studio.app` to Applications. |
| **Linux (x64 / ARM64)** | `ForgeLlama-Studio-Linux-x64.tar.gz` / `arm64.tar.gz` | Run `./install.sh` (interactive or `--prefix /any/path`) for custom path install + `.desktop` launcher entry. |

## Key Features

- **Zero Overhead & Bare-Metal Speed:** Single compiled static Go binary (`CGO_ENABLED=0`, ~10 MB, ~12 MB RAM) driving upstream `llama-server` directly with kernel file-handle log redirection (zero pipe deadlocks even if you exit the tray while a model runs).
- **Hardware Advisor ("What Runs Easily on My Hardware"):** Automatically profiles your NVIDIA CUDA GPU, Apple Silicon Unified Memory (Metal), AMD/Intel Vulkan GPU, or CPU + System RAM, computes fast GPU and hybrid MoE budgets, and recommends the best models, quantizations, and estimated `tok/s` for your exact machine.
- **Direct Hugging Face Hub & Resumable Downloader:** Search GGUF repos or paste any `owner/repo` URL, view grouped multi-shard quantizations with Hardware Fit badges (`⚡ Full GPU`, `◐ GPU + RAM`, `⚠ Exceeds RAM`), pair `mmproj` vision projectors safely without collisions, and download at full wire speed with HTTP `Range` Pause/Resume and GGUF header validation.
- **Safe Model Library & Multi-Shard Deletion:** Automatically groups split GGUF shards (`-00001-of-0000N`), blocks accidental deletion of currently loaded models (with an explicit *Stop Server & Delete* option), and tracks live free disk space.
- **Complete `llama.cpp` + GPU/CUDA (`cudart`) Runtime Manager & Dependency Doctor:** Automatically reads your NVIDIA Driver & max supported CUDA version (e.g., matching `win-cuda-12.4-x64` + `cudart-llama-bin-win-cuda-12.4-x64.zip` while blocking incompatible CUDA builds), downloads & verifies BOTH `llama.cpp` and companion CUDA runtime libraries together, checks all installed DLLs/dylibs/`.so` files with 1-click missing-`cudart` repair, and supports Apple Silicon Metal, AMD ROCm, Vulkan, and CPU multi-ISA runtimes.
- **Studio Chat:** Switch between local inference and Cloud GPU, stream responses with per-reply speed, and enable reasoning under Chat Options. The model library, runtime controls, hardware metrics, and API settings are available from the same workspace.


## Cloud GPU

With the OpenSSH client installed, open **Cloud GPU** and select **SSH key**. Add the public key in your GPU provider's SSH keys page, then start a CUDA Linux instance with SSH access and the CUDA development toolkit. The default private key stays in `~/.ssh/forgellama_cloud_ed25519`.

Download the setup script from Studio, copy it to the instance, and run it there. Set `HF_TOKEN` in the remote environment for gated repositories or authenticated downloads.

```bash
HF_REPO=owner/repo HF_FILE=model.gguf MODEL_ALIAS=my-model bash cloud-gpu-setup.sh
```

For split GGUFs, set `HF_FILE` to the first shard. The script downloads the remaining shards and waits for `/v1/models` before reporting readiness. Set `CTX` to a context size your GPU can handle. The default is 65,536 tokens. Reuse the same command with `--restart` to reload after a change. The remote PID and log are under `~/.local/share/forgellama-cloud` by default.

Import the SSH command your provider gives you, check the key path, then select **Connect**. The app forwards local port `9932` to the remote loopback port `18080` by default. Studio Chat and the authenticated API gateway use the selected backend. Select **Use local model** to switch back. Start a new chat when switching between local and rented GPUs.

The timer and cost are estimates from when you select Connect. Prefer SSH rather than opening the inference port on your instance. Verify a changed host key with your provider. Studio records accepted host keys in `cloud-known-hosts` in its data directory.

**Disconnect** closes the SSH tunnel. End the rental in your provider's console to stop billing.

## Building From Source

Requires **Go 1.25+** (pure standard library — zero external Go dependencies):

```bash
go run ./cmd/genassets
go test -v ./...
go build -trimpath -ldflags="-s -w" -o ForgeLlamaStudio .
```

- **Windows Setup `.exe`:** `powershell -ExecutionPolicy Bypass -File installer/windows/build-windows.ps1`
- **macOS `.app` & `.dmg`:** `./installer/macos/package-macos.sh arm64`
- **Linux `.tar.gz`:** `./installer/linux/package-linux.sh amd64`
