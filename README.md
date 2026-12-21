<p align="center">
  <img width="3200" height="1600" alt="FYBY-Farsi" src="https://github.com/user-attachments/assets/b13ca691-d000-487e-86ee-d0928d89d769" />
</p>

<h1 align="center">فای بای فارسی · FYBY Farsi</h1>

<p align="center">
  <strong>ایستگاه هوش مصنوعی آفلاین و فارسی‌محور برای ویندوز و مک</strong><br />
  A Farsi-first, offline-capable desktop AI workstation for <strong>Windows</strong> and <strong>macOS</strong> — built with <strong>Tauri v2</strong>, <strong>Rust</strong>, and <strong>React 19</strong>, uniting local GGUF LLMs with a built-in HuggingFace GGUF browser, multi-provider remote profiles, multimodal vision, offline image generation, zero-embedding local document search with context-aware PDF/DOCX chat attachments, Persian speech-to-text &amp; text-to-speech, MCP tool servers, and live interactive artifacts in one zero-Python native app.
</p>

<p align="center">
  <a href="https://farsi.fyby.ai/">
    <img alt="Official Website" src="https://img.shields.io/badge/Website-farsi.fyby.ai-B8864E?style=for-the-badge&labelColor=2B1B1D" />
  </a>
  <a href="https://github.com/fyby-io/FYBY-Farsi/releases/latest">
    <img alt="Latest Release" src="https://img.shields.io/github/v/release/fyby-io/FYBY-Farsi?sort=semver&label=Release&color=8E1928&labelColor=2B1B1D&style=for-the-badge" />
  </a>
  <a href="https://github.com/fyby-io/FYBY-Farsi/actions/workflows/windows-build.yml">
    <img alt="CI & Installers" src="https://img.shields.io/github/actions/workflow/status/fyby-io/FYBY-Farsi/windows-build.yml?branch=main&label=Build%20%26%20Tests&labelColor=2B1B1D&style=for-the-badge" />
  </a>
  <img alt="Platforms" src="https://img.shields.io/badge/Platforms-Windows%20x64%20%7C%20macOS%20arm64%20%26%20x64-1C6A75?style=for-the-badge&labelColor=2B1B1D" />
  <img alt="Tech Stack" src="https://img.shields.io/badge/Stack-Tauri%20v2%20%C2%B7%20Rust%20%C2%B7%20React%2019-5A2328?style=for-the-badge&labelColor=2B1B1D" />
  <a href="#license--brand-policy">
    <img alt="License: Non-Commercial + Brand Protected" src="https://img.shields.io/badge/License-Non--Commercial%20%2B%20Brand%20Protected-8E1928?style=for-the-badge&labelColor=2B1B1D" />
  </a>
</p>

<p align="center">
  <a href="https://farsi.fyby.ai/">Website</a> &nbsp;·&nbsp;
  <a href="#download">Download</a> &nbsp;·&nbsp;
  <a href="#core-capabilities">Capabilities</a> &nbsp;·&nbsp;
  <a href="#bundled-engines--hardware-matrix">Engines &amp; Models</a> &nbsp;·&nbsp;
  <a href="#visual-identity-themes--icon-packs">Themes &amp; Craft</a> &nbsp;·&nbsp;
  <a href="#architecture--technical-overview">Architecture</a> &nbsp;·&nbsp;
  <a href="#local-openai-compatible-api">Local API</a> &nbsp;·&nbsp;
  <a href="#build-from-source">Build</a> &nbsp;·&nbsp;
  <a href="#dedication">Dedication</a> &nbsp;·&nbsp;
  <a href="#license--brand-policy">License</a>
</p>

---

## Download

Click your platform below to download the latest one-file installer directly from [GitHub Releases](https://github.com/fyby-io/FYBY-Farsi/releases/latest) (or visit **[farsi.fyby.ai](https://farsi.fyby.ai/)**). Every installer ships **zero-Python** with all core offline engines pre-bundled.

<div align="center">
  <table>
    <tr>
      <td align="center" valign="middle" width="270">
        <a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.1/FYBY_0.2.1_x64-setup.exe" title="Download FYBY Farsi for Windows x64">
          <img src="design/icon-packs/08-plush-kashan/artwork/windows.webp" width="96" height="96" alt="Download FYBY Farsi for Windows" />
        </a>
      </td>
      <td align="center" valign="middle" width="270">
        <a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.1/FYBY_0.2.1_aarch64.dmg" title="Download FYBY Farsi for macOS Apple Silicon (M1–M4)">
          <img src="design/icon-packs/08-plush-kashan/artwork/mac.webp" width="96" height="96" alt="Download FYBY Farsi for macOS Apple Silicon" />
        </a>
      </td>
      <td align="center" valign="middle" width="270">
        <a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.1/FYBY_0.2.1_x64.dmg" title="Download FYBY Farsi for macOS Intel (x86_64)">
          <img src="design/icon-packs/08-plush-kashan/artwork/mac.webp" width="96" height="96" alt="Download FYBY Farsi for macOS Intel" />
        </a>
      </td>
    </tr>
    <tr>
      <td align="center" valign="top" width="270">
        <a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.1/FYBY_0.2.1_x64-setup.exe" title="Download FYBY Farsi for Windows x64">
          <strong>Windows (x64)</strong>
        </a><br />
        <sub>Windows 10 / 11 · NSIS Installer</sub><br />
        <sub><code>FYBY_0.2.1_x64-setup.exe</code></sub><br />
        <sub>Vulkan · CPU · Optional CUDA 12.4</sub>
      </td>
      <td align="center" valign="top" width="270">
        <a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.1/FYBY_0.2.1_aarch64.dmg" title="Download FYBY Farsi for macOS Apple Silicon (M1–M4)">
          <strong>macOS (Apple Silicon)</strong>
        </a><br />
        <sub>macOS 13.3+ · M1 / M2 / M3 / M4 (arm64)</sub><br />
        <sub><code>FYBY_0.2.1_aarch64.dmg</code></sub><br />
        <sub>Native Metal · Piper · Whisper · SD</sub>
      </td>
      <td align="center" valign="top" width="270">
        <a href="https://github.com/fyby-io/FYBY-Farsi/releases/download/v0.2.1/FYBY_0.2.1_x64.dmg" title="Download FYBY Farsi for macOS Intel (x86_64)">
          <strong>macOS (Intel)</strong>
        </a><br />
        <sub>macOS 13.3+ · Intel (x86_64)</sub><br />
        <sub><code>FYBY_0.2.1_x64.dmg</code></sub><br />
        <sub>CPU · BLAS · Piper ONNX TTS</sub>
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
> **Pre-bundled zero-Python offline engines:** Windows x64 and macOS Apple Silicon ship with all 4 native engines pre-bundled — `llama-server` (`llama.cpp b12867`), **Piper ONNX TTS** + `espeak-ng-data/`, **`whisper-cli`** STT, and **`sd-cli`** (`stable-diffusion.cpp master-1163-0915ceb`); macOS Intel ships with `llama-server` and Piper ONNX TTS pre-bundled (see the [Bundled Engines &amp; Hardware Matrix](#bundled-engines--hardware-matrix)). Install, pick or import a model, and work 100% offline.

> [!NOTE]
> - **Windows:** Per-user NSIS installer (`installMode: currentUser`) — no Administrator privileges required, featuring a Farsi/English language selector and HiDPI Plush Kashan artwork resampled via Win32 GDI+ `HighQualityBicubic`. NVIDIA GPU users (driver `>= 550.54`) can install the verified **CUDA 12.4** runtime pack in 1 click inside **Settings → Hardware**.
> - **macOS Gatekeeper (Unsigned Community Build):** Requires **macOS 13.3 (Ventura) or later**. Open the `.dmg`, drag **`FYBY.app`** to **`Applications`**, then on first launch **right-click (or Control-click) `FYBY.app` → Open** (or approve under **System Settings → Privacy & Security → Open Anyway**).
> - **Verify Your Download:** Download `SHA256SUMS.txt` next to your installer, then run `grep <installer> SHA256SUMS.txt | shasum -a 256 -c` (macOS), `sha256sum -c SHA256SUMS.txt --ignore-missing` (Linux), or compare `Get-FileHash .\<installer> -Algorithm SHA256` against `SHA256SUMS.txt` (Windows PowerShell). Sigstore build provenance: `gh attestation verify <installer> --repo fyby-io/FYBY-Farsi`.

---

## Why FYBY Farsi?

Most AI desktop apps treat Persian as an afterthought — broken RTL punctuation, mangled bidi code blocks, Arabic `ك`/`ي` search misses, missing offline Persian voice engines, and cloud telemetry by default.

**FYBY Farsi** is engineered from the ground up for **Persian-first and bilingual (`FA` ↔ `EN`)** local AI workflows:

> [!IMPORTANT]
> **100% Local & Privacy-First by Default:** Conversations, the SQLite FTS5 index, knowledge collections, generated images, voice recordings, and models stay strictly on your machine. Loopback inference uses a dedicated `.no_proxy()` HTTP client so active VPNs and system proxies (Clash, v2ray, etc.) never hijack local models, and opt-in **Privacy Web Search** stays strictly **OFF** until toggled per message.

---

## Core Capabilities

| Workstation Pillar | What Ships Out of the Box |
| --- | --- |
| **Local LLMs & Vision (`llama.cpp`)** | Isolated `llama-server` (`b12867`) on **Apple Silicon Metal**, **Vulkan**, **NVIDIA CUDA 12.4**, and **CPU**; built-in **HuggingFace GGUF browser** (live search or `owner/repo` / URL paste, quantization picker with GPU-fit badges, grouped multi-shard resumable downloads, companion `mmproj` detection, HF token & mirror support); binary GGUF v1–v3 metadata + multi-shard (`*-00001-of-0000N.gguf`) inspection; exact GQA-aware **attention KV-cache math** driving dynamic partial GPU offload, hardware-aware `llama-server` tuning (`-b`/`-ub`, `--kv-unified` slots, `--cache-reuse`), and automatic VRAM fitting (`--fit on`) with hybrid SSM/`rs cache` headroom (`1536 MiB`) and a 3-step OOM recovery ladder; **KV prompt-cache reuse** (`cache_prompt`) with 70% low-water hysteresis history trimming; up to **4** multimodal vision images per turn (`--mmproj` + remote vision). |
| **Offline Image Studio (`Ctrl+Shift+I`)** | Powered by bundled **`stable-diffusion.cpp` (`sd-cli`)** & Apache-2.0 **`Z-Image-Turbo`** (`Q3_K` 6 GB VRAM, `Q4_0` default, `Q6_K` studio) sharing one `Qwen3-4B` text encoder and `ae.safetensors` VAE, plus custom local GGUF/safetensors (`FLUX.2`, `Qwen-Image`). Includes 8-step 1024px generation, `--diffusion-fa` / `--offload-to-cpu` / `--vae-tiling` auto-tuning, smart LLM VRAM handoff, AI Persian→English prompt enhancement, 7 style presets, SQLite gallery, and 1-click **"Discuss in Chat"**. |
| **Zero-Embedding Local Knowledge Base (`Ctrl+Shift+K`)** | Index **PDF**, **DOCX**, **Markdown**, plain text, and entire local code folders with incremental SHA-256 re-sync and **0 MB VRAM overhead**. Persian-normalized SQLite **FTS5 BM25** (`ك→ک`, `ي→ی`, diacritic stripping, ZWNJ dual-form indexing) with hybrid full-read (`< 30%` context) / BM25 + neighbor expansion grounding and persisted collapsible **Grounded Local Sources** citations. Drop **PDF** or **DOCX** files straight into chat (up to 15 MiB each): small documents are injected inline within a 30% context budget (1.6k–10k tokens, ZWNJ-preserving), while oversized ones auto-index into a hidden, conversation-scoped **ephemeral FTS5 BM25** collection that is cleaned up automatically. |
| **Offline Persian Voice (STT + TTS · `Ctrl+Shift+V`)** | Pre-bundled **`whisper.cpp` (`whisper-cli`)** dictation (echo-free, off-main-thread **`AudioWorkletNode`** 16 kHz mono PCM16 capture, `whisper-large-v3-turbo-q5_0` recommended for Persian, pure UTF-8 `-otxt` output) paired with CPU-only **Piper ONNX TTS** (`Mana`, `Amir`, `Ganji`, `Gyro` voices, `ORT_DISABLE_CUDA=1`) served by a persistent warm **`piper --json-input`** worker (no per-sentence ONNX cold start, 120s idle teardown, automatic one-shot fallback) — leaving 100% of GPU VRAM free for the LLM. |
| **MCP Tool Client (`Ctrl+Shift+T`)** | Native JSON-RPC 2.0 **Model Context Protocol** client supporting local **`stdio`** servers (with Windows `.cmd`/`.bat`/`npx` resolution & Win32 Job Object subtree cleanup) and **Streamable HTTP / SSE**, 1-click Claude Desktop / Codex `mcpServers` JSON import, and mandatory human-in-the-loop **Approve & Run / Deny** cards (with optional per-server read-only auto-approval). |
| **Live Interactive Artifacts Canvas** | Every `html`, `svg`, and `mermaid` block gets a **Live Preview** split pane inside a strictly sandboxed `<iframe sandbox="allow-scripts">` with an air-gapped inner CSP (`default-src 'none'`, zero IPC/storage/network access), offline zero-CDN Mermaid renderer, Preview/Code toggle, Export, and Print/PDF. |
| **Custom Assistants, Local API & Web Search** | 4 built-in Persian/bilingual personas + custom CRUD (`Ctrl+Shift+A`); **SQLite multi-provider profile registry** (named OpenAI-compatible & Anthropic endpoints — OpenAI, Anthropic, OpenRouter, Ollama, LM Studio presets — with isolated per-profile API keys and 1-click switching); opt-in loopback **OpenAI-Compatible API Server** (`127.0.0.1:1234/v1`) sharing the active model at **0 MB duplicate VRAM** with slot-bounded backpressure for VS Code / Continue / scripts; opt-in **Privacy Web Search** (Open Zero-Key DDG + FA/EN Wikipedia, SearXNG, Brave, Tavily). |
| **Persian Typography, Branching & LoRA Export** | Bundled offline **Vazirmatn**, **Gulzar**, and **JetBrains Mono** fonts; instant **FA (RTL) ↔ EN (LTR)** layout mirroring with offline Solar Hijri (Jalali / شمسی) & Gregorian dates; 60fps `rAF`-coalesced streaming; `<think>` reasoning disclosure blocks; `parent_id` conversation tree branching; zero-WASM Shiki syntax highlighting & KaTeX math; **ShareGPT / ChatML `.jsonl`** dataset export for Unsloth & `--lora` adapters. |

---

## Bundled Engines & Hardware Matrix

### Pre-Bundled Sidecar Runtime Versions

Every native binary is isolated in its own directory under `Contents/Resources/bin/` (macOS) or `resources/bin/` (Windows) so `ggml` shared libraries (`ggml*.dll` / `libggml*.dylib`) never conflict across engines. Every upstream archive is pinned by SHA-256 in [`scripts/sidecars.lock.json`](scripts/sidecars.lock.json), verified by the fetch scripts before extraction, and re-checked in CI:

| Engine | Role | Pinned Release | Isolation Path | Windows (x64) | macOS (`arm64`) | macOS (`x64`) |
| --- | --- | --- | --- | --- | --- | --- |
| **`llama-server`** | Local LLM + Vision (`mmproj`) | `llama.cpp b12867` | `bin/` | Vulkan + CPU *(CUDA 12.4 pack on-demand)* | Native Metal + CPU | CPU + BLAS |
| **`sd-cli`** | Offline Image Studio (`Z-Image-Turbo`) | `stable-diffusion.cpp master-1163-0915ceb` | `bin/sd/` | Vulkan + CPU | Native `arm64` static + Metal (built from pinned source) | Local override (`backends/sd/`) |
| **`whisper-cli`** | Offline Persian & Bilingual STT | `whisper.cpp b5907` (Win) / `v1.9.6` (macOS) | `bin/whisper/` | x64 CPU | Native `arm64` static + Metal (`whisper.cpp v1.9.6`) | Local override (`backends/whisper/`) |
| **`piper`** | CPU-Only Persian ONNX TTS | `piper 2023.11.14-2` / `piper1-gpl a95d40d` | `bin/` + `espeak-ng-data/` | x64 CPU (`onnxruntime.dll`) | Native `arm64` (`piper1-gpl` + ORT `1.22.0`) | x64 CPU (`piper-phonemize 2023.11.14-4`) |

### Curated Farsi Starter Model Catalog

Download any starter model in 1 click inside **Models & Hardware** (`Ctrl+Shift+M`) with resumable `.part` downloads and SHA-256 verification, or import any local `.gguf` (including multi-part split shards, `--lora` adapters, and `mmproj` vision projectors):

| Model | Params | Quant | Size | Min VRAM | Recommended RAM | Best For |
| --- | --- | --- | --- | --- | --- | --- |
| **Qwen2.5-7B-Instruct** *(Recommended)* | 7.6B | `Q4_K_M` | ~4.4 GB | 6 GB | 16 GB | Balanced Persian prose, coding & technical analysis |
| **Qwen2.5-3B-Instruct** | 3.1B | `Q4_K_M` | ~1.8 GB | 3 GB | 8 GB | 4 GB GPUs & fast CPU-only laptops |
| **Gemma-3-4B-Instruct** | 4.3B | `Q4_K_M` | ~2.3 GB | 4 GB | 8 GB | Compact long-context & multimodal vision (`mmproj`) |
| **Aya-Expanse-8B** | 8.0B | `Q4_K_M` | ~4.7 GB | 8 GB | 16 GB | Purpose-built multilingual & native Persian nuance |
| **Gemma-2-9B-Instruct** | 9.2B | `Q4_K_M` | ~5.4 GB | 8 GB | 16 GB | Literary Persian writing, translation & summaries |

Beyond the curated starters, the live **HuggingFace GGUF** tab in the same manager searches the Hub (sorted by downloads, likes, or last update) with a quantization picker, GPU-fit badges, and grouped multi-shard + companion `mmproj` downloads.

---

## Visual Identity, Themes & Icon Packs

FYBY pairs a full-window responsive Persian carpet backdrop (real-time WebGL wool relief shader with raster fallbacks) with **three complete themes**, an interactive **Material Studio** with live A/B comparison, and **5 handcrafted Persian icon packs** switchable instantly in **Settings → Appearance**.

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

## Architecture & Technical Overview

FYBY is a single native **Tauri v2** desktop binary (`io.fyby.farsi`) pairing a **React 19 + TypeScript + Tailwind CSS v4 + Zustand** frontend with a **17-module async Rust core** (`Tokio` + `rusqlite` WAL + `reqwest`) exposing **100+ typed IPC commands** and managing SQLite and isolated local sidecars:

```mermaid
flowchart LR
  subgraph UI["Frontend (React 19 · TypeScript · Tailwind v4 · Zustand)"]
    Chat["Chat, Tree Branching & 60fps rAF Stream"]
    Studio["Image Studio & Sandboxed Live Artifacts"]
    Tools["Knowledge Base, Voice & MCP Approval UI"]
  end

  subgraph Core["Rust Core (Tauri v2 · Tokio · SQLite WAL + Persian FTS5)"]
    IPC["100+ Typed Tauri IPC Commands & Event Streams"]
    DB[("fyby.db\nWAL · FTS5 BM25 · Branches")]
    HW["Hardware Probe\nDXGI / NVML / Metal · Auto-Fit"]
    Net["Dual HTTP Clients\nLoopback no_proxy + External"]
  end

  subgraph Sidecars["Isolated Zero-Orphan Sidecars (127.0.0.1)"]
    LLM["llama-server\nGGUF LLM + Vision mmproj"]
    SD["sd-cli\nZ-Image-Turbo (bin/sd/)"]
    STT["whisper-cli\nPersian STT (bin/whisper/)"]
    TTS["piper\nCPU Persian ONNX TTS"]
  end

  subgraph Optional["Opt-In Integrations"]
    MCP["MCP Servers\nstdio / Streamable HTTP"]
    API["Local OpenAI Proxy\n127.0.0.1:1234/v1"]
    Web["Privacy Web Search\nOFF by default"]
    Remote["Remote Provider Profiles\nOllama · OpenAI · Anthropic"]
    HF["HuggingFace Hub\nGGUF Search & Downloads"]
  end

  UI <--> IPC
  IPC <--> DB
  IPC <--> HW
  IPC --> Sidecars
  Net <--> LLM
  Net <--> Remote
  Net <--> Web
  Net <--> HF
  IPC <--> MCP
  API --> LLM
```

### Engineering Highlights

| Subsystem | Implementation Details |
| --- | --- |
| **Rust Core Modules (`src-tauri/src/`)** | Modular separation across `commands/` (`chat`, `hardware`, `models`, `tts`, `stt`, `imagegen`, `knowledge`, `mcp`, `assistants`, `settings`), `db/`, `hardware/` (`dxgi`, `nvml`, `cuda_pack`), `models/` (`huggingface`, `downloader`), `providers/` (`llama_cpp`, `openai_compat`, `sse`), `sidecar/` (`job_object`), `normalization/` (`tts_preprocess`), `knowledge/`, `imagegen/`, `mcp/`, `stt/`, `tts/`, `websearch/`, and `api_server/`. |
| **SQLite WAL & Persian FTS5** | Embedded `fyby.db` initialized with `PRAGMA journal_mode = WAL`, `foreign_keys = ON`, `synchronous = NORMAL`, and `16 MB` page cache. Stores conversation trees (`parent_id`, `active_leaf_id`), `model_profiles`, `remote_providers`, `generated_images`, `message_attachments`, `knowledge_collections`/`documents`/`sections`, `mcp_servers`, `assistants`, and dual **external-content** FTS5 virtual tables (`messages_fts` over `content='messages'`, `knowledge_sections_fts` over `content='knowledge_sections'` — no duplicated text) using `unicode61 remove_diacritics 2` over Persian-normalized, ZWNJ-tolerant text. FTS5 writes are deferred while a reply streams and backfilled from crash checkpoints on startup. |
| **GPU Probe & VRAM Auto-Fit** | Probes adapters natively (and caches the results) via Win32 **DXGI** + runtime **`nvml.dll`** (no CUDA Toolkit required) or macOS **`sysctl` / `system_profiler`** (Apple Silicon unified memory). Parses GGUF v1–v3 headers with buffered `seek_relative` skipping (`architecture`, `block_count`, `context_length`, `head_count_kv`, `key_length`/`value_length`, hybrid SSM/DeltaNet `rs cache`) to compute exact attention KV-cache size and plan dynamic partial GPU offload, tunes `llama-server` per machine (`-tb`, `-b`/`-ub`, `-np` + `--kv-unified`, `--cache-reuse`), launches `llama-server` with `--fit on --fit-target <MiB>` (`1536 MiB` reserve for vision/hybrid models), and executes a **3-step startup VRAM OOM recovery ladder** (tight Auto-Fit + `q8_0` KV cache → layer-aware hybrid offload → safe CPU fallback). |
| **Streaming & Frontend Performance** | Cursor-scanned, byte-buffered UTF-8 SSE parser shared by `llama.cpp`, OpenAI-compatible & Anthropic streams accumulates raw bytes to `\n` before decoding (zero `U+FFFD` corruption when multi-byte Persian UTF-8 or ZWNJ `E2 80 8C` splits across TCP chunks), with a 180s prefill watchdog and accurate **TTFT & decode `tok/s`** metrics; blocking SQLite/file work runs on `spawn_blocking`. Frontend `streamStore` coalesces tokens via `requestAnimationFrame` (~60fps) with incremental token accumulation, bounded LRU caches (`200` prose HTML + `100` Shiki code blocks), a bounded Image Studio gallery cache (`36` image URLs, max `4` concurrent loads), split critical/background startup hydration, and Persian/Arabic BPE-weighted token budgeting (~1.9 chars/token FA vs ~3.6 chars/token Latin). |
| **Security & Sandboxing** | Strict Tauri CSP (`default-src 'self'`, loopback-only `connect-src`); air-gapped Live Artifacts `<iframe sandbox="allow-scripts">` with inner `default-src 'none'` CSP; per-launch 256-bit random sidecar `--api-key`; Win32 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` kernel subtree cleanup; API keys stored exclusively in local SQLite, isolated per remote provider profile (never `localStorage`, redacted from JSON backups); explicit user approval for every MCP tool invocation; SHA-256-locked sidecar manifest (`scripts/sidecars.lock.json`); read-only default CI permissions with Sigstore build-provenance attestations (`actions/attest-build-provenance`) and a deterministic `SHA256SUMS.txt` on every published release. |

---

## Local OpenAI-Compatible API

Enable the opt-in loopback proxy under **Settings → Hardware & Remote** to connect **VS Code**, **Continue**, **Cursor**, or Python research scripts directly to FYBY's already-loaded model at **0 MB duplicate VRAM**:

- **Bind address:** `127.0.0.1:<port>` (strictly loopback, default `1234`, `4 MiB` max request size, CORS preflight enabled)
- **Authentication:** Ephemeral Bearer key (`fyby-<uuid>`) verified on every request
- **Endpoints:** `GET /v1/models` and streaming/non-streaming `POST /v1/chat/completions`
- **Backpressure:** Concurrency is bounded to the active `llama-server` parallel slots (up to `2` with `--kv-unified` on capable GPUs, `1` on CPU, low-VRAM, or hybrid SSM models); extra requests queue for up to 5s, then receive `HTTP 429` with `Retry-After`

```python
from openai import OpenAI

client = OpenAI(
    base_url="http://127.0.0.1:1234/v1",
    api_key="fyby-your-ephemeral-key",
)

reply = client.chat.completions.create(
    model="local-active-model",
    messages=[{"role": "user", "content": "چکیدهٔ این مقاله را به فارسی روان بازنویسی کن"}],
)
print(reply.choices[0].message.content)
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
| `backends/cuda/` | Optional on-demand Windows NVIDIA CUDA 12.4 runtime &amp; backend pack (`cudart64_12`, `cublas64_12`, `cublasLt64_12`, `ggml-cuda.dll`) |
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

- **Zero-Orphan Process Lifecycle:** Local sidecars bind strictly to `127.0.0.1` with a per-launch 256-bit random `--api-key`. On Windows, every child process attaches to a **Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`)** so VRAM frees instantly even on crash; on macOS, bundled dylibs resolve cleanly from `Contents/Resources/bin/` via `@rpath` / `@loader_path` (no `DYLD_LIBRARY_PATH` required).
- **Automatic VRAM Auto-Fit &amp; OOM Recovery:** Inspects GGUF v1–v3 metadata (`architecture`, `block_count`, `context_length`, attention KV head/key/value dimensions, hybrid SSM/`rs cache` indicators) to compute exact KV-cache size and dynamic partial GPU offload, leverages `llama-server --fit on --fit-target <MiB>`, and runs a 3-step automatic startup OOM recovery ladder if VRAM is exhausted.
- **Stable KV Prompt-Cache Reuse:** Requests set `cache_prompt: true`, and long conversations are trimmed in hysteresis chunks (down to a 70% low-water mark) instead of one message per turn, so the shared prompt prefix — and its server-side KV cache — stays reusable.
- **Byte-Buffered UTF-8 SSE Framing:** Buffers raw TCP bytes until `\n` before UTF-8 decoding — eliminating `U+FFFD` corruption when multi-byte Persian glyphs or ZWNJ (`E2 80 8C`) split across packet boundaries — with a 180s idle timeout for large prefills.
- **Supply-Chain Integrity:** Every sidecar archive is verified against the SHA-256 lock in `scripts/sidecars.lock.json`, and published release installers ship with `SHA256SUMS.txt` plus Sigstore build provenance you can check with `gh attestation verify <installer> --repo fyby-io/FYBY-Farsi`.
- **Hardened Resumable Downloads:** Pre-flight disk space checks (`remaining + 512 MiB`), HuggingFace `X-Linked-ETag` SHA-256 verification across Xet-Bridge redirects, `If-Range` resume safety, Zip-Slip extraction guard, and 5× Windows Defender lock retry on atomic renames.
- **Unicode Windows Paths:** Translates non-ASCII Windows paths (e.g., Persian usernames) via Win32 `GetShortPathNameW` before invoking native C++ sidecars.
- **SQLite Integrity &amp; Secret Hygiene:** Automatic corruption quarantine on startup (`PRAGMA quick_check(1)`), hot `VACUUM INTO` SQLite backups, secret-redacted JSON backups, per-profile remote API key isolation, monitor-clamped window geometry restoration (`>= 120×80px` intersection), and zero plaintext API keys in `localStorage`.

</details>

---

## Build from Source

### Prerequisites

- **Node.js** 22+ and **pnpm** 10+
- **Rust** 1.83+ (`rustup` with the `rustfmt` &amp; `clippy` components)
- **Windows:** Visual Studio C++ Build Tools (MSVC) &amp; Microsoft Edge WebView2 Runtime
- **macOS:** Xcode Command Line Tools (`xcode-select --install`), macOS 13.3+, and `cmake` (for native `arm64` Piper, `whisper-cli` & `sd-cli` builds)

### Commands

```sh
# 1. Clone the repository
git clone https://github.com/fyby-io/FYBY-Farsi.git
cd FYBY-Farsi

# 2. Install frontend dependencies (also installs Lefthook pre-commit hooks: Biome, rustfmt, clippy)
pnpm install

# 3. Fetch runtime sidecars (llama.cpp b12867 + Piper ONNX + whisper-cli b5907/v1.9.6 + sd-cli),
#    each archive SHA-256-verified against scripts/sidecars.lock.json
# Windows (PowerShell):
.\scripts\fetch-sidecars.ps1
# macOS (Apple Silicon arm64 or Intel x64):
# bash ./scripts/fetch-sidecars.sh [--arch arm64|x64]

# 4. Run in desktop development mode (Vite on http://localhost:1420 + native Tauri shell)
pnpm tauri dev

# 5. Run the full verification suite (mirrors CI)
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
