# ForgeLlama Studio

**Native, zero-bloat local LLM workstation for `llama.cpp` — built in pure Go for Windows, macOS (Apple Silicon & Intel), and Linux.**

Run any GGUF model (Qwen, Gemma, Llama, DeepSeek, Mistral, MoE hybrids, and multimodal vision models) at 100% bare-metal `llama-server` speed with live GPU/CPU/VRAM telemetry, a built-in **Hardware Advisor**, **direct Hugging Face downloads**, and a **1-click official `llama.cpp` engine installer**.

![ForgeLlama Studio](docs/preview.png)

## Download & Install

Grab the installer for your platform from the [Latest Release](https://github.com/zunem001/forgellama-studio/releases/latest) or visit the [Download Page](https://zunem001.github.io/forgellama-studio/):

| Platform | Package | Install Experience |
|---|---|---|
| **Windows (x64)** | `ForgeLlama-Studio-Setup.exe` | Native GUI Setup Wizard — pick **any install folder** and **any models folder**, optional Desktop/Start Menu shortcuts, and clean Add/Remove Programs uninstaller. |
| **Windows Portable** | `ForgeLlamaStudio-portable-windows-amd64.exe` | Single zero-dependency executable (~10 MB) — drop anywhere and run. |
| **macOS Apple Silicon (M1–M5)** | `ForgeLlama-Studio-macOS-arm64.dmg` | Drag `ForgeLlama Studio.app` to Applications. Full Metal Unified Memory profiling & 1-click `llama.cpp` Metal install. |
| **macOS Intel (x64)** | `ForgeLlama-Studio-macOS-x64.dmg` | Drag `ForgeLlama Studio.app` to Applications. |
| **Linux (x64 / ARM64)** | `ForgeLlama-Studio-Linux-x64.tar.gz` / `arm64.tar.gz` | Run `./install.sh` (interactive or `--prefix /any/path`) for custom path install + `.desktop` launcher entry. |

## Key Features

- **Zero Overhead & Bare-Metal Speed:** Single compiled static Go binary (`CGO_ENABLED=0`, ~10 MB, ~12 MB RAM) driving upstream `llama-server` directly with kernel file-handle log redirection (zero pipe deadlocks even if you exit the tray while a model runs).
- **Hardware Advisor ("What Runs Easily on My Hardware"):** Automatically profiles your NVIDIA CUDA GPU, Apple Silicon Unified Memory (Metal), AMD/Intel Vulkan GPU, or CPU + System RAM, computes fast GPU and hybrid MoE budgets, and recommends the best models, quantizations, and estimated `tok/s` for your exact machine.
- **Direct Hugging Face Hub & Resumable Downloader:** Search GGUF repos or paste any `owner/repo` URL, view grouped multi-shard quantizations with Hardware Fit badges (`⚡ Full GPU`, `◐ GPU + RAM`, `⚠ Exceeds RAM`), pair `mmproj` vision projectors safely without collisions, and download at full wire speed with HTTP `Range` Pause/Resume and GGUF header validation.
- **Safe Model Library & Multi-Shard Deletion:** Automatically groups split GGUF shards (`-00001-of-0000N`), blocks accidental deletion of currently loaded models (with an explicit *Stop Server & Delete* option), and tracks live free disk space.
- **Complete `llama.cpp` + GPU/CUDA (`cudart`) Runtime Manager & Dependency Doctor:** Automatically reads your NVIDIA Driver & max supported CUDA version (e.g., matching `win-cuda-12.4-x64` + `cudart-llama-bin-win-cuda-12.4-x64.zip` while blocking incompatible CUDA builds), downloads & verifies BOTH `llama.cpp` and companion CUDA runtime libraries together, checks all installed DLLs/dylibs/`.so` files with 1-click missing-`cudart` repair, and supports Apple Silicon Metal, AMD ROCm, Vulkan, and CPU multi-ISA runtimes.
- **Understandable Studio UI + Built-in Multi-Turn Chat & Speed Studio:** Clean left-sidebar navigation, 3-step live **System Readiness** tracker (`Engine & GPU → Model Library → AI Server`), multi-turn local AI chat with reasoning traces and per-reply `tok/s` + `≈ words/sec`, **Quantization Quick-Guide**, 1-click **Load & Launch** on installed models, 4 **Smart Tuning Profiles**, and ready-to-copy OpenAI API snippets for Cursor, Cline, Continue, Python, and Node.js.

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
