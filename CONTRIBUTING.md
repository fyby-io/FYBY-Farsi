# Contributing to FYBY Farsi (فای بای فارسی)

Thank you for your interest in contributing to **FYBY Farsi**! Community bug reports, Persian typography/RTL refinements, hardware compatibility improvements, and non-commercial feature contributions are warmly welcomed.

## Before You Start

- Please review [`LICENSE`](LICENSE) first. FYBY Farsi is licensed strictly for **Non-Commercial Purposes**, and the FYBY name, logos, icon packs, carpet artwork, and dedication imagery are protected against unauthorized or inappropriate use.
- By submitting a Pull Request, you agree that your contributions may be distributed under the project's [`LICENSE`](LICENSE).

## Local Development Setup

### Prerequisites
- **Node.js** 22+ and **pnpm** 10+
- **Rust** 1.77+ (`rustup`)
- **Windows:** Visual Studio C++ Build Tools (MSVC) + Microsoft Edge WebView2 Runtime
- **macOS:** Xcode Command Line Tools (`xcode-select --install`) + `cmake` (for native `arm64` Piper builds) + `brew install whisper-cpp` (optional, for bundled STT)

### Getting Started

```sh
# 1. Install frontend dependencies
pnpm install

# 2. Fetch local runtime sidecars (llama-server, piper, whisper-cli, sd-cli)
# Windows (PowerShell):
.\scripts\fetch-sidecars.ps1
# macOS (Apple Silicon arm64 or Intel x64):
# bash ./scripts/fetch-sidecars.sh

# 3. Launch desktop dev mode (Vite on http://localhost:1420 + Tauri native window)
pnpm tauri dev
```

## Verification Checklist (Required Before Opening a PR)

Every PR should pass all checks cleanly with zero warnings:

```sh
pnpm typecheck
pnpm test
pnpm build
cargo test --manifest-path src-tauri/Cargo.toml
```

## Design & Code Conventions

- **RTL-First & Bilingual (`fa` / `en`):** Use CSS logical properties (`margin-inline`, `padding-inline`, `inset-inline-start`) so Farsi RTL and English LTR mirror cleanly. Never hardcode directional `left`/`right` margins for structural chat chrome.
- **Three-Theme Discipline:** Verify UI changes across all three themes — **Black carpet** (`dark`), **Cream carpet** (`light`), and **Plain dark** (`plain-dark`). Carpet overlays use `<WoolSurface />` with stitched carpet welts; Plain dark stays strictly OLED obsidian with crisp hairlines and zero wool textures.
- **Zero-Orphan Processes & Offline-First:** Every local sidecar spawned by Rust must bind strictly to `127.0.0.1`, attach to the Win32 Job Object on Windows, and never require network access when offline features are used.
- **Brand Assets:** Do not alter or replace the official FYBY wordmark, Plush Kashan launcher marks, or the memorial dedication without explicit maintainer approval.
