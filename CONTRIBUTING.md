# Contributing to FYBY Farsi (فای بای فارسی)

Thank you for your interest in contributing to **FYBY Farsi**! Community bug reports, Persian typography/RTL refinements, hardware compatibility improvements, and non-commercial feature contributions are warmly welcomed.

## Before You Start

- Please review [`LICENSE`](LICENSE) first. FYBY Farsi is licensed strictly for **Non-Commercial Purposes**, and the FYBY name, logos, icon packs, carpet artwork, and dedication imagery are protected against unauthorized or inappropriate use.
- By submitting a Pull Request, you agree that your contributions may be distributed under the project's [`LICENSE`](LICENSE).

## Local Development Setup

### Prerequisites
- **Node.js** 22+ and **pnpm** 10+
- **Rust** 1.83+ (`rustup`) with the `rustfmt` and `clippy` components (`rustup component add rustfmt clippy`)
- **Windows:** Visual Studio C++ Build Tools (MSVC) + Microsoft Edge WebView2 Runtime
- **macOS:** macOS 13.3+ (Ventura) + Xcode Command Line Tools (`xcode-select --install`) + `cmake` (builds `whisper-server` / `whisper-cli` on both Macs, plus Piper and `sd-server` / `sd-cli` on Apple Silicon)

### Getting Started

```sh
# 1. Install frontend dependencies (also installs Lefthook pre-commit hooks)
pnpm install

# 2. Fetch local runtime sidecars (llama-server, piper, whisper-server/cli, sd-server/cli),
#    each archive SHA-256-verified against scripts/sidecars.lock.json
# Windows (PowerShell):
.\scripts\fetch-sidecars.ps1
# macOS (Apple Silicon arm64 or Intel x64):
# bash ./scripts/fetch-sidecars.sh

# 3. Launch desktop dev mode (Vite on http://localhost:1420 + Tauri native window)
pnpm tauri dev
```

## Verification Checklist (Required Before Opening a PR)

Every PR should pass all checks cleanly with zero warnings (these mirror CI):

```sh
pnpm check                              # Biome lint, format & import order
pnpm typecheck
pnpm test
node scripts/test-sidecars-lock.mjs     # Sidecar SHA-256 lock integrity
node scripts/check-version-parity.mjs   # Manifest & README version parity
node scripts/test-version-parity.mjs    # Version parity guard self-tests
pnpm build
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

Use `pnpm format` and `cargo fmt --manifest-path src-tauri/Cargo.toml` to auto-fix formatting.

### Pre-Commit Hooks (Lefthook)

`pnpm install` runs `lefthook install`, which registers a pre-commit hook that checks staged files in parallel: Biome on staged JS/TS/JSON/CSS files, plus `cargo fmt --check` and `cargo clippy -D warnings` whenever Rust files under `src-tauri/` are staged. Fix any reported issues instead of bypassing the hook with `--no-verify`.

## Design & Code Conventions

- **RTL-First & Bilingual (`fa` / `en`):** Use CSS logical properties (`margin-inline`, `padding-inline`, `inset-inline-start`) so Farsi RTL and English LTR mirror cleanly. Never hardcode directional `left`/`right` margins for structural chat chrome.
- **Three-Theme Discipline:** Verify UI changes across all three themes — **Black carpet** (`dark`), **Cream carpet** (`light`), and **Plain dark** (`plain-dark`). Carpet overlays use `<WoolSurface />` with stitched carpet welts; Plain dark stays strictly OLED obsidian with crisp hairlines and zero wool textures.
- **Zero-Orphan Processes & Offline-First:** Every local sidecar spawned by Rust must bind strictly to `127.0.0.1`, attach to the Win32 Job Object on Windows, and never require network access when offline features are used.
- **Brand Assets:** Do not alter or replace the official FYBY wordmark, Plush Kashan launcher marks, or the memorial dedication without explicit maintainer approval.
