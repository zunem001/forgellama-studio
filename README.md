# ForgeLlama Studio (v2.3.0 — Pure Rust)

A high-efficiency, native workstation UI, local video studio, and personal AI cloud gateway for [`llama.cpp`](https://github.com/ggml-org/llama.cpp) and [`stable-diffusion.cpp`](https://github.com/leejet/stable-diffusion.cpp), written in **pure Rust (Tokio + Axum)** with embedded static assets, zero Electron bloat, and zero GC overhead.

## Key Capabilities

- **Ultra-Low Footprint Pure Rust Core:** Async Tokio + Axum 0.8 + `rustls` backend with `include_bytes!` embedded web assets and system tray (`Shell_NotifyIconW` / macOS / Linux).
- **Zero-Subprocess Hardware Telemetry:** Direct FFI NVML (`nvml.dll` / `libnvidia-ml.so.1`) polling for VRAM, clocks, thermals, and power draw, plus native Windows `NtQueryInformationProcess` flag inspection and unified-memory detection for Apple Silicon, NVIDIA RTX/DGX Spark (GB10/N1X), and Snapdragon X/X2 Elite.
- **Hardware Advisor & Model Presets:** Automatic GGUF header inspection (`maxContext`, KV bytes/token, MoE expert counts), `--fit on` auto-fit defaults, up to 1M context support, and persistent per-preset overrides with factory reset.
- **1-Click Engine & CUDA (`cudart`) Dependency Doctor:** Matches your GPU driver and CUDA capability against official `ggml-org/llama.cpp` releases, installs `llama-server` alongside matching `cudart`/`cuBLAS` libraries, and verifies binary health.
- **Hugging Face Hub Browser & Resumable Downloader:** Multi-shard GGUF grouping, collision-safe `mmproj` attachment, and pause/resume/cancel Range transfers.
- **Native Local Video Studio:** Built-in `stable-diffusion.cpp` (`sd-cli -M vid_gen`) 1-click runtime installer, hardware-fitted GGUF/Safetensors packs (FastWan 2.2 Turbo 5B, Wan 2.1 VACE 1.3B, Wan 2.2 Cinema 5B, LTX-2.3 Distilled 22B Audio+Video, MiniMax-H3 FL2VA), Text-to-Video / Image-to-Video / First→Last Frame interpolation, AI Prompt Enhancer, Smart VRAM Guard, and HTTP `Range`-streaming clip gallery.
- **Personal AI Cloud Gateway & Cloud GPU SSH Tunnel:** OpenAI-compatible `/v1/*` proxy over LAN, Tailscale, or encrypted Cloudflare Quick/Named Tunnels with constant-time API keys, QR phone pairing, Auto-Wake, Sleep Prevention, and SSH ED25519 Cloud GPU workstation forwarding.

## Platforms & Installers

Download prebuilt installers from [GitHub Releases](https://github.com/zunem001/forgellama-studio/releases/latest):

| Platform | Installer / Package |
|---|---|
| Windows x64 | `ForgeLlama-Studio-Setup.exe` / `ForgeLlamaStudio-portable-windows-amd64.exe` |
| Windows ARM64 (Snapdragon / RTX Spark) | `ForgeLlama-Studio-Setup-arm64.exe` / `ForgeLlamaStudio-portable-windows-arm64.exe` |
| macOS Apple Silicon & Intel | `ForgeLlama-Studio-macOS-arm64.dmg` / `ForgeLlama-Studio-macOS-x64.dmg` |
| Linux x64 & ARM64 (Static musl / DGX Spark) | `ForgeLlama-Studio-Linux-x64.tar.gz` / `ForgeLlama-Studio-Linux-arm64.tar.gz` |

## Building from Source

Requires Rust `1.85+` (stable toolchain):

```bash
# Run full unit & integration test suite
cargo test

# Self-test hardware & config detection
cargo run -- --self-test

# Build Windows release installer & portable executable
powershell -ExecutionPolicy Bypass -File .\installer\windows\build-windows.ps1 -Arch x64
```
