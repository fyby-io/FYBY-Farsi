<p align="center">
  <img width="3200" height="1600" alt="FYBY-Farsi" src="https://github.com/user-attachments/assets/b13ca691-d000-487e-86ee-d0928d89d769" />
</p>

<h1 align="center">فای بای فارسی · FYBY Farsi</h1>

<p align="center">
  <strong>ایستگاه هوش مصنوعی آفلاین و فارسی‌محور برای ویندوز و مک</strong><br />
  A Farsi-first, offline-capable desktop AI workstation for <strong>Windows</strong> and <strong>macOS</strong> — uniting local GGUF LLMs, multimodal vision, offline image generation, zero-embedding local document search, Persian speech-to-text &amp; text-to-speech, MCP tool servers, and live interactive artifacts in one native app.
</p>

<p align="center">
  <a href="https://github.com/fyby-io/FYBY-Farsi/releases/latest">
    <img alt="Latest Release" src="https://img.shields.io/github/v/release/fyby-io/FYBY-Farsi?label=Release&color=8E1928&style=for-the-badge" />
  </a>
  <a href="https://github.com/fyby-io/FYBY-Farsi/actions/workflows/windows-build.yml">
    <img alt="CI & Installers" src="https://img.shields.io/github/actions/workflow/status/fyby-io/FYBY-Farsi/windows-build.yml?label=Build%20%26%20Tests&color=1C6A75&style=for-the-badge" />
  </a>
  <img alt="Platforms" src="https://img.shields.io/badge/Platforms-Windows%20x64%20%7C%20macOS%20arm64%20%26%20x64-B8864E?style=for-the-badge" />
  <img alt="Tech Stack" src="https://img.shields.io/badge/Stack-Tauri%20v2%20%C2%B7%20Rust%20%C2%B7%20React%2019-2B1B1D?style=for-the-badge" />
  <a href="#license--brand-policy">
    <img alt="License: Non-Commercial + Brand Protected" src="https://img.shields.io/badge/License-Non--Commercial%20%2B%20Brand%20Protected-8E1928?style=for-the-badge" />
  </a>
</p>

<p align="center">
  <a href="#download">Download</a> &nbsp;·&nbsp;
  <a href="#core-capabilities">Capabilities</a> &nbsp;·&nbsp;
  <a href="#visual-identity-themes--icon-packs">Themes &amp; Icon Packs</a> &nbsp;·&nbsp;
  <a href="#architecture">Architecture</a> &nbsp;·&nbsp;
  <a href="#build-from-source">Build from Source</a> &nbsp;·&nbsp;
  <a href="#dedication">Dedication</a> &nbsp;·&nbsp;
  <a href="#license--brand-policy">License</a>
</p>

---

## Download

Click your platform icon below to download the latest one-file installer directly from [GitHub Releases](https://github.com/fyby-io/FYBY-Farsi/releases/latest). Every installer ships **zero-Python** with all core offline engines pre-bundled.

<div align="center">
  <table>
    <tr>
      <td align="center" width="33%">
        <a href="https://github.com/fyby-io/FYBY-Farsi/releases/latest/download/FYBY_0.1.0_x64-setup.exe" title="Download FYBY Farsi for Windows x64">
          <img src="design/icon-packs/08-plush-kashan/artwork/windows.webp" width="92" height="140" alt="Download FYBY Farsi for Windows" /><br />
          <strong>Download for Windows</strong>
        </a><br />
        <sub>Windows 10/11 (x64 NSIS)</sub><br />
        <sub><code>FYBY_0.1.0_x64-setup.exe</code></sub><br />
        <sub>Vulkan · CPU · Optional CUDA 12.4</sub>
      </td>
      <td align="center" width="33%">
        <a href="https://github.com/fyby-io/FYBY-Farsi/releases/latest/download/FYBY_0.1.0_aarch64.dmg" title="Download FYBY Farsi for macOS Apple Silicon (M1–M4)">
          <img src="design/icon-packs/08-plush-kashan/artwork/mac.webp" width="92" height="140" alt="Download FYBY Farsi for macOS Apple Silicon" /><br />
          <strong>Download for macOS (Apple Silicon)</strong>
        </a><br />
        <sub>macOS 11+ (M1 / M2 / M3 / M4 · arm64)</sub><br />
        <sub><code>FYBY_0.1.0_aarch64.dmg</code></sub><br />
        <sub>Native Metal · Piper · Whisper · SD</sub>
      </td>
      <td align="center" width="33%">
        <a href="https://github.com/fyby-io/FYBY-Farsi/releases/latest/download/FYBY_0.1.0_x64.dmg" title="Download FYBY Farsi for macOS Intel (x86_64)">
          <img src="design/icon-packs/08-plush-kashan/artwork/mac.webp" width="92" height="140" alt="Download FYBY Farsi for macOS Intel" /><br />
          <strong>Download for macOS (Intel)</strong>
        </a><br />
        <sub>macOS 11+ (Intel x86_64)</sub><br />
        <sub><code>FYBY_0.1.0_x64.dmg</code></sub><br />
        <sub>Metal · CPU · Piper TTS</sub>
      </td>
    </tr>
  </table>
  <p>
    <a href="https://github.com/fyby-io/FYBY-Farsi/releases">
      <img src="design/icon-packs/08-plush-kashan/ui/github.webp" width="20" height="20" align="absmiddle" alt="GitHub Releases" />
      &nbsp;<strong>View all releases, release notes &amp; <code>SHA256SUMS.txt</code></strong>
    </a>
  </p>
</div>

> [!TIP]
> **All 4 offline engines come pre-bundled inside the installer** — no Python, no Conda, and no manual CLI setup required:
> `llama-server` (`llama.cpp b12867`), native **Piper ONNX TTS** + `espeak-ng-data/`, **`whisper-cli`** (`whisper.cpp b5907`), and **`sd-cli`** (`stable-diffusion.cpp`). Just install, pick or import a model, and start working completely offline.

> [!NOTE]
> - **Windows:** Per-user NSIS installer — no Administrator privileges required, featuring a Farsi/English language selector and HiDPI Plush Kashan artwork resampled via Win32 GDI+ `HighQualityBicubic`. NVIDIA GPU users can also install the verified **CUDA 12.4** pack in 1 click inside **Settings → Hardware**.
> - **macOS Gatekeeper (Unsigned Community Build):** Open the `.dmg`, drag **`FYBY.app`** to **`Applications`**, then on first launch **right-click (or Control-click) `FYBY.app` → Open** (or allow under **System Settings → Privacy & Security → Open Anyway**).

---

## Why FYBY Farsi?

Most AI desktop apps treat Persian as an afterthought — broken RTL punctuation, mangled bidi code blocks, Arabic `ك`/`ي` search misses, missing Persian voice engines, and cloud telemetry by default.

**FYBY Farsi** is engineered from the ground up for **Persian-first and bilingual (`FA` ↔ `EN`)** local AI work:

> [!IMPORTANT]
> **100% Local & Privacy-First by Default:** Your conversations, SQLite FTS5 index, knowledge collections, generated images, voice recordings, and models stay strictly on your machine. Loopback inference uses a `.no_proxy()` HTTP client so VPNs and system proxies never hijack local models, and optional **Privacy Web Search** is strictly **OFF** until you toggle it per message.

---

## Core Capabilities

| Workstation Pillar | What Ships Out of the Box |
| --- | --- |
| **Local LLMs & Vision (`llama.cpp`)** | Isolated `llama-server` (`b12867`) on **Apple Silicon Metal**, **Vulkan**, **NVIDIA CUDA 12.4**, and **CPU**; GGUF v2/v3 metadata + split-shard inspection; automatic VRAM fitting (`--fit on`) with hybrid SSM/`rs cache` headroom and a 3-step OOM recovery ladder; up to **4** multimodal vision images per turn (`mmproj` + remote vision). |
| **Offline Image Studio (`Ctrl+Shift+I`)** | Powered by bundled **`stable-diffusion.cpp` (`sd-cli`)** & Apache-2.0 **`Z-Image-Turbo`** (`Q4_0`, `Q3_K` 6 GB VRAM, `Q6_K` studio) plus custom local GGUF/safetensors (`FLUX.2`, `Qwen-Image`). Includes 8-step 1024px generation, hardware auto-tuning, smart LLM VRAM handoff, AI Persian-to-English prompt enhancement, 7 style presets, SQLite gallery, and 1-click **"Discuss in Chat"**. |
| **Zero-Embedding Local Knowledge Base (`Ctrl+Shift+K`)** | Index **PDF**, **DOCX**, **Markdown**, text, and entire local code folders with incremental SHA-256 re-sync and **0 MB VRAM overhead**. Persian-normalized SQLite **FTS5 BM25** (`ك→ک`, `ي→ی`, diacritic stripping, ZWNJ tolerance) with smart hybrid full-read/BM25 grounding and collapsible **Grounded Local Sources** citations. |
| **Offline Persian Voice (STT + TTS · `Ctrl+Shift+V`)** | Pre-bundled **`whisper.cpp` (`whisper-cli`)** dictation (echo-free 16 kHz WebAudio capture, `whisper-large-v3-turbo-q5_0` recommended for Persian, pure UTF-8 output) paired with CPU-only **Piper ONNX TTS** (`Mana`, `Amir`, `Ganji`, `Gyro` voices) leaving 100% of GPU VRAM free for the LLM. |
| **MCP Tool Client (`Ctrl+Shift+T`)** | Native JSON-RPC 2.0 **Model Context Protocol** client supporting local **`stdio`** servers (with Windows `.cmd`/`.bat`/`npx` shim handling & Job Object cleanup) and **Streamable HTTP / SSE**, 1-click Claude Desktop / Codex `mcpServers` JSON import, and mandatory human-in-the-loop **Approve & Run / Deny** cards. |
| **Live Interactive Artifacts Canvas** | Every `html`, `svg`, and `mermaid` block gets a **Live Preview** split pane inside a strictly sandboxed `<iframe sandbox="allow-scripts">` with an air-gapped CSP (`default-src 'none'`), offline zero-CDN Mermaid renderer, Preview/Code toggle, Export, and Print/PDF. |
| **Custom Assistants, Local API & Web Search** | 4 built-in Persian/bilingual personas + custom CRUD (`Ctrl+Shift+A`); opt-in loopback **OpenAI-Compatible API Server** (`127.0.0.1:1234/v1`) sharing the loaded model at **0 MB duplicate VRAM** for VS Code / Continue / scripts; opt-in **Privacy Web Search** (Open Zero-Key DDG + FA/EN Wikipedia, SearXNG, Brave, Tavily). |
| **Persian Typography, Branching & LoRA Export** | Bundled offline **Vazirmatn**, **Gulzar**, and **JetBrains Mono** fonts; instant **FA (RTL) ↔ EN (LTR)** layout mirroring with Jalali (شمسی) / Gregorian dates; 60fps `rAF`-coalesced streaming; `<think>` reasoning disclosure blocks; conversation tree branching; Shiki syntax highlighting & KaTeX math; **ShareGPT / ChatML `.jsonl`** dataset export for Unsloth & `--lora` adapters. |

### Shipped Feature Checklist

- [x] One-file zero-Python installers for Windows x64 (`.exe`) and macOS Apple Silicon (`arm64`) & Intel (`x64`) (`.dmg`)
- [x] Three full-window themes (**Black carpet**, **Cream carpet**, **Plain dark**) + live A/B **Material Studio** + **5 handcrafted Persian icon packs**
- [x] Automatic GPU VRAM fitting (`--fit on`), hybrid `rs cache` protection, and 3-step OOM recovery
- [x] Offline **Image Studio** (`Z-Image-Turbo` via bundled `sd-cli`) with smart VRAM handoff
- [x] **Zero-Embedding Local Knowledge Base** (PDF/DOCX/Markdown/code folders via Persian FTS5 BM25)
- [x] Bundled offline **Whisper STT** + **Piper ONNX Persian TTS** (including native Apple Silicon `arm64` `piper1-gpl`)
- [x] **MCP Tool Client** (`stdio` + Streamable HTTP) with per-call user approval
- [x] Air-gapped **Live Interactive Artifacts** split canvas (`HTML`, `SVG`, offline `Mermaid`)
- [x] Remote providers (**Ollama**, **LM Studio**, **OpenAI**, **Anthropic**, **OpenRouter**) + opt-in local `/v1` OpenAI proxy

---

## Visual Identity, Themes & Icon Packs

FYBY pairs a full-window responsive Persian carpet backdrop with **three complete themes**, an interactive **Material Studio** with live A/B comparison, and **5 handcrafted Persian icon packs** switchable instantly in **Settings → Appearance**.

### Theme Gallery

| Black carpet · فرش مشکی | Cream carpet · فرش کرم | Plain dark · تیرهٔ ساده |
| :---: | :---: | :---: |
| [![Black carpet Persian conversation](design/previews/theme-dark-chat.webp)](design/previews/theme-dark-chat.webp) | [![Cream carpet Persian conversation](design/previews/theme-light-chat.webp)](design/previews/theme-light-chat.webp) | [![Plain dark OLED Persian conversation](design/previews/theme-plain-chat.webp)](design/previews/theme-plain-chat.webp) |
| Photographed black Gabbeh wool, rosewood & coral stitched welts, gold-thread headings | Ivory wool shaded from the same relief map, espresso ink, antique bronze embroidery | Pitch-black OLED canvas (`#000000`), obsidian chrome, high-contrast hairlines & custom monochrome glyphs |

<p align="center">
  <a href="design/previews/material-studio.webp">
    <img src="design/previews/material-studio.webp" alt="FYBY Material Studio with live A/B comparison" width="820" />
  </a><br />
  <sub><strong>Material Studio</strong> — customize carpet pile, damascened copper / silver / chrome sidebar finishes, ornament mounts, stitched trims, and control relief with live A/B comparison.</sub>
</p>

### 5 Handcrafted Persian Icon Packs

| Pack ID | Name (EN / FA) | Materials & Motifs | Role |
| --- | --- | --- | --- |
| `08-plush-kashan` | **Plush Kashan** · کاشان مخملی | Raised coral embroidery on crimson carpet velvet with twisted gold braid | Default + Windows & macOS launcher/installer marks |
| `07-carpet-toranj` | **Carpet Toranj** · ترنج فرش | Reference carpet burgundy velvet, petrol-teal floral bands, madder roses & antique gold | Selectable in Settings |
| `03-shadow-khatam` | **Shadow Khatam** · خاتمِ سایه | Ebony & walnut khatam-kari marquetry, aged ivory triangles, dark rosewood & brass | Selectable in Settings |
| `04-carbon-and-cinnabar` | **Carbon & Cinnabar** · زغال و شنگرف | Cinnabar red & warm parchment cream woodcut prints on plum-black paper | Selectable in Settings |
| `06-midnight-brocade` | **Midnight Brocade** · زربفت نیمه‌شب | Blackberry velvet, dusty-rose silk embroidery & Persian cypress motifs | Selectable in Settings |

Explore full design documentation: [Interface Previews](design/previews/README.md) · [Icon Packs](design/icon-packs/README.md) · [Brand Masters](design/brand/README.md) · [Material Sources](design/materials.md)

---

## Architecture

FYBY is built as a single native **Tauri v2** desktop application with a **React 19 + TypeScript + Tailwind CSS v4** frontend communicating over Tauri IPC with an async **Rust** core managing SQLite and isolated local sidecars:

```mermaid
flowchart LR
  subgraph UI["Frontend (React 19 · TypeScript · Tailwind v4 · Zustand)"]
    Chat["Chat, Branching & 60fps Stream"]
    Studio["Image Studio & Live Artifacts"]
    Tools["Knowledge Base, Voice & MCP UI"]
  end

  subgraph Core["Rust Core (Tauri v2 · Tokio · SQLite WAL + Persian FTS5)"]
    IPC["Tauri IPC Commands & Event Streams"]
    DB[("fyby.db\nChats · Profiles · FTS5")]
    HW["Hardware Probe\nDXGI / NVML / Metal · Auto-Fit"]
    Net["Dual HTTP Clients\nLoopback no_proxy + External"]
  end

  subgraph Sidecars["Isolated Zero-Orphan Local Sidecars (127.0.0.1)"]
    LLM["llama-server\nGGUF LLM + Vision mmproj"]
    SD["sd-cli\nZ-Image-Turbo"]
    STT["whisper-cli\nOffline Persian STT"]
    TTS["piper\nCPU Persian ONNX TTS"]
  end

  subgraph Optional["Opt-In Integrations"]
    MCP["MCP Servers\nstdio / Streamable HTTP"]
    API["Local OpenAI Proxy\n127.0.0.1:1234/v1"]
    Web["Privacy Web Search\nOFF by default"]
    Remote["Remote Providers\nOllama · OpenAI · Anthropic"]
  end

  UI <--> IPC
  IPC <--> DB
  IPC <--> HW
  IPC --> Sidecars
  Net <--> LLM
  Net <--> Remote
  Net <--> Web
  IPC <--> MCP
  API --> LLM
```

---

## Reference & Deep Dives

<details>
<summary><strong>Keyboard Shortcuts (English &amp; Persian Layouts)</strong></summary>

All global shortcuts use physical `KeyboardEvent.code` matching so they work reliably on both **Persian** and **English** keyboard layouts without interrupting IME composition. On macOS, **`⌘` (Command)** replaces **`Ctrl`**.

| Shortcut | Scope | Action |
| --- | --- | --- |
| `Ctrl+K` / `⌘K` | Global | Open Command Palette (actions &amp; jump to conversation) |
| `Ctrl+N` / `⌘N` | Global | Start a new chat and focus the composer |
| `Ctrl+B` / `⌘B` | Global | Toggle conversations sidebar |
| `Ctrl+F` / `⌘F` | Global | Focus Persian-normalized full-text sidebar search |
| `Ctrl+,` / `⌘,` | Global | Open Settings |
| `Ctrl+Shift+M` | Global | Open Models &amp; Hardware Manager |
| `Ctrl+Shift+V` | Global | Open Persian Voices (TTS + Whisper STT) Manager |
| `Ctrl+Shift+I` | Global | Open Offline Image Studio (`Z-Image-Turbo`) |
| `Ctrl+Shift+K` | Global | Open Local Knowledge Base (Zero-Embedding FTS5 BM25) |
| `Ctrl+Shift+T` | Global | Open MCP Tool Servers (`stdio` &amp; Streamable HTTP) |
| `Ctrl+Shift+A` | Global | Open Custom Assistants &amp; Personas |
| `Ctrl+/` | Global | Open Keyboard Shortcuts reference in Settings |
| `Esc` | Global | Close active modal / palette / artifact canvas, or stop streaming |
| `Enter` / `Ctrl+Enter` | Composer | Send message (configurable in Settings → Chat) |
| `/` | Composer | Open Prompt Templates popover (at start of input or new line) |
| `ArrowUp` | Composer | Recall last sent prompt (when composer is empty) |

</details>

<details>
<summary><strong>Local Data Directory Layout &amp; Environment Variables</strong></summary>

FYBY stores all local state under **`%LOCALAPPDATA%\FYBY\`** on Windows and **`~/Library/Application Support/FYBY/`** on macOS (`~/.local/share/FYBY/` on Linux). Set **`FYBY_DATA_DIR`** to relocate the entire data folder.

| Path | Purpose |
| --- | --- |
| `fyby.db` | Embedded SQLite database (WAL mode, startup `PRAGMA quick_check` guard, Persian-normalized FTS5 search, conversation branches, model profiles, settings) |
| `models/` | Downloaded &amp; locally imported `.gguf` models plus resumable `.part` / `.part.meta` state |
| `loras/` | Custom GGUF LoRA adapters |
| `backends/cuda/` | Optional on-demand Windows NVIDIA CUDA 12.4 runtime &amp; backend pack |
| `backends/sd/` | Optional user-local override for `stable-diffusion.cpp` (`sd-cli`, also pre-bundled in `bin/sd/`) |
| `backends/whisper/` | Optional user-local override for `whisper.cpp` (`whisper-cli`, also pre-bundled in `bin/whisper/`) |
| `image-models/` | Downloaded `Z-Image-Turbo` diffusion packs &amp; shared `Qwen3-4B` / `ae.safetensors` components |
| `images/` &amp; `attachments/` | Locally generated PNG artwork and chat vision image attachments |
| `stt-models/` | Downloaded GGML Whisper speech models (`whisper-large-v3-turbo-q5_0`, etc.) |
| `tts/` | Downloadable Persian Piper ONNX voice packs (`fa_IR-mana-medium`, `amir`, `ganji`, `gyro`) |
| `bin/` | Local override directory for `llama-server`, `piper`, `espeak-ng-data/`, `whisper/`, and `sd/` |
| `exports/` | ShareGPT &amp; ChatML `.jsonl` fine-tuning exports, Markdown exports, and SQLite/JSON backups |

</details>

<details>
<summary><strong>Reliability, VRAM Safety &amp; Privacy Hardening Details</strong></summary>

- **Zero-Orphan Process Lifecycle:** Local sidecars bind strictly to `127.0.0.1` with a per-launch 256-bit random `--api-key`. On Windows, every child process attaches to a **Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`)** so VRAM frees instantly even on crash; on macOS, bundled dylibs resolve cleanly from `Contents/Resources/bin/`.
- **Automatic VRAM Auto-Fit &amp; OOM Recovery:** Inspects GGUF v2/v3 metadata (`architecture`, `block_count`, `context_length`, hybrid SSM/`rs cache` indicators), leverages `llama-server --fit on --fit-target <MiB>`, and runs a 3-step automatic startup OOM recovery ladder if VRAM is exhausted.
- **Byte-Buffered UTF-8 SSE Framing:** Buffers raw TCP bytes until `\n` before UTF-8 decoding — eliminating `U+FFFD` corruption when multi-byte Persian glyphs or ZWNJ (`E2 80 8C`) split across packet boundaries — with a 180s idle timeout for large prefills.
- **Hardened Resumable Downloads:** Pre-flight disk space checks (`remaining + 512 MiB`), HuggingFace `X-Linked-ETag` SHA-256 verification across Xet-Bridge redirects, `If-Range` resume safety, Zip-Slip extraction guard, and 5× Windows Defender lock retry on atomic renames.
- **Unicode Windows Paths:** Translates non-ASCII Windows paths (e.g., Persian usernames) via Win32 `GetShortPathNameW` before invoking native C++ sidecars.
- **SQLite Integrity &amp; Secret Hygiene:** Automatic corruption quarantine on startup, hot `VACUUM INTO` SQLite backups, secret-redacted JSON backups, and zero plaintext API keys in `localStorage`.

</details>

---

## Build from Source

### Prerequisites

- **Node.js** 22+ and **pnpm** 10+
- **Rust** 1.77+ (`rustup`)
- **Windows:** Visual Studio C++ Build Tools (MSVC) &amp; Microsoft Edge WebView2 Runtime
- **macOS:** Xcode Command Line Tools (`xcode-select --install`), macOS 11.0+, `cmake` (for native `arm64` Piper build), and optionally `brew install whisper-cpp`

### Commands

```sh
# 1. Clone the repository
git clone https://github.com/fyby-io/FYBY-Farsi.git
cd FYBY-Farsi

# 2. Install frontend dependencies
pnpm install

# 3. Fetch runtime sidecars (llama.cpp b12867 + Piper ONNX + whisper-cli + sd-cli)
# Windows (PowerShell):
.\scripts\fetch-sidecars.ps1
# macOS (Apple Silicon arm64 or Intel x64):
# bash ./scripts/fetch-sidecars.sh [--arch arm64|x64]

# 4. Run in desktop development mode (Vite on http://localhost:1420 + native Tauri shell)
pnpm tauri dev

# 5. Run full typecheck, frontend unit tests, production build & Rust test suite
pnpm typecheck
pnpm test
pnpm build
cargo test --manifest-path src-tauri/Cargo.toml

# 6. Build one-file installers
pnpm build:win          # Windows x64 NSIS (.exe)
pnpm build:mac          # macOS drag-to-Applications (.dmg, host arch)
pnpm build:mac:arm64    # macOS Apple Silicon (.dmg, aarch64-apple-darwin)
pnpm build:mac:x64      # macOS Intel (.dmg, x86_64-apple-darwin)
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for development guidelines, [CHANGELOG.md](CHANGELOG.md) for release history, [SECURITY.md](SECURITY.md) for security reporting, and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for upstream engine attributions.

---

## Dedication

<p align="center">
  <img width="3200" height="1600" alt="Badiozamani" src="https://github.com/user-attachments/assets/c7e1888b-56de-4dd0-96f4-9b8558f34a99" />
</p>

<p align="center">
  <strong>FYBY Farsi</strong> and its specialized Persian AI models are designed and developed by <strong>Shahab Mohi (شهاب محی)</strong> in loving memory of his grandfather, <strong>Ostad Abdolhamid Badi'ol-Zamani Kordestani (استاد عبدالحمید بدیع‌الزمانی کردستانی، ۱۲۸۴–۱۳۵۶ ه.ش / 1905–1977)</strong> — a towering scholar of Persian, Kurdish, and Arabic literature, lexicography, and jurisprudence, and former Dean of the University of Tehran's Faculty of Theology and Islamic Studies.
</p>

---

## License & Brand Policy

> [!CAUTION]
> **Non-Commercial Use Only &amp; Strict Brand Protection:** FYBY Farsi is released under the [**FYBY Farsi Non-Commercial &amp; Brand-Protected License v1.0**](LICENSE).
>
> - **Allowed:** Free personal, educational, academic research, non-profit, and open-source non-commercial use, study, modification, and non-commercial redistribution with attribution.
> - **Strictly Prohibited — Commercial Use:** You may **not** use FYBY Farsi, its installers, source code, or derivative works for any commercial purpose (including selling, SaaS/hosting, paid distribution, ad monetization, or for-profit business/enterprise deployment) without prior written commercial permission from **Shahab Mohi (`fyby-io`)**.
> - **Strictly Prohibited — Inappropriate or Unauthorized Use of FYBY Branding:** All rights in the **FYBY / فای بای / FYBY Farsi** names, wordmarks, floral **F** logos, all 5 Persian icon packs, embroidered platform marks, carpet artwork, and the dedication portrait of **Ostad Abdolhamid Badi'ol-Zamani Kordestani** are exclusively reserved. Any inappropriate, offensive, deceptive, unlawful, or unauthorized use — or reusing FYBY branding in modified forks or unrelated projects — is strictly banned.

Read the complete terms in [`LICENSE`](LICENSE) and upstream component attributions in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
