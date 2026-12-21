# Repository Guidelines (`AGENTS.md`)

## Project Overview

FYBY (فای بای) is a Farsi-first, offline-capable Tauri v2 desktop application with a React + TypeScript + Vite frontend (`src/`) and a Rust backend (`src-tauri/`).

## Prerequisites & Git Hooks Setup

- **Node.js 22+** and **pnpm 10+** (installed via `pnpm install`)
- **Rust 1.83+ stable toolchain** with `rustfmt` and `clippy` components (`rustup component add rustfmt clippy`)
- **Linux development libraries** (when building/testing Rust on Linux): `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `libssl-dev`, `pkg-config`, `patchelf`

See [CONTRIBUTING.md](CONTRIBUTING.md) for platform setup, design conventions, and license guidelines.

### Automatic Pre-Commit Hooks (Lefthook)

Running `pnpm install` automatically executes the `prepare` script (`lefthook install`), which installs cross-platform Git hooks configured in `lefthook.yml`.

On `git commit`, Lefthook runs the following checks in parallel on staged files:
- **Biome (`biome-check`)**: Runs `pnpm exec biome check --no-errors-on-unmatched --files-ignore-unknown=true {staged_files}` on staged `**/*.{js,jsx,ts,tsx,json,jsonc,css}` files.
- **Rust formatting (`rust-fmt`)**: Runs `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check` when any `src-tauri/**/*.rs` file is staged (including `src-tauri/build.rs`).
- **Rust linting (`rust-clippy`)**: Runs `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` when any `src-tauri/**/*.rs` file is staged.

Do not bypass hooks with `--no-verify`. Fix formatting or lint errors before committing.

## Verification Commands

Run these commands locally before opening a pull request. They mirror the `test-frontend-and-rust` job in `.github/workflows/windows-build.yml` (runs automatically on `push` and `pull_request` to `main`, plus `workflow_dispatch`) and `.github/workflows/release.yml`.

### Frontend (TypeScript / React / Biome)

```bash
pnpm check                        # Biome lint + format + import organization check (CI check)
pnpm lint                         # Biome lint check only
pnpm format                       # Auto-format frontend files with Biome
pnpm format:check                 # Verify Biome formatting without modifying files
pnpm typecheck                    # TypeScript strict type-checking (tsc --noEmit)
pnpm test                         # Run Vitest unit tests once (vitest run)
node scripts/test-sidecars-lock.mjs    # Verify sidecar SHA-256 lockfile & fetch scripts
node scripts/check-version-parity.mjs  # Verify manifest & README version parity
node scripts/test-version-parity.mjs   # Run version parity guard self-tests
pnpm build                        # Typecheck and build production bundle (tsc --noEmit && vite build)
```

### Rust Backend (`src-tauri/`)

```bash
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

To auto-format Rust code:

```bash
cargo fmt --manifest-path src-tauri/Cargo.toml
```

## Configuration Files

- `biome.json` — Biome linter, formatter, and import sorting rules for frontend code (`src/` and root config files).
- `rustfmt.toml` — Rust formatting settings (Edition 2021, `max_width = 100`, Unix newlines).
- `lefthook.yml` — Cross-platform pre-commit hook definitions.
- `tsconfig.json` — Strict TypeScript compiler configuration (`strict`, `noUnusedLocals`, `noUnusedParameters`, `noFallthroughCasesInSwitch`). Do not weaken these flags.
