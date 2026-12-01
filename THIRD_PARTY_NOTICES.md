# Third-Party Open-Source Notices

FYBY Farsi bundles, fetches, or links against the following independent open-source engines, libraries, and typefaces. Each component remains governed by its own upstream license.

## Offline AI & Media Sidecar Engines

| Component | Purpose in FYBY | Upstream Project | License |
| --- | --- | --- | --- |
| **llama.cpp** (`llama-server`) | Local GGUF LLM & multimodal vision inference (Metal / Vulkan / CUDA / CPU) | https://github.com/ggml-org/llama.cpp | MIT |
| **stable-diffusion.cpp** (`sd-cli`) | Offline local image generation (`Z-Image-Turbo`, Flux, etc.) | https://github.com/leejet/stable-diffusion.cpp | MIT |
| **whisper.cpp** (`whisper-cli`) | Offline Persian & bilingual Speech-to-Text (STT) | https://github.com/ggml-org/whisper.cpp | MIT |
| **Piper TTS** (`rhasspy/piper` on Windows & macOS x64) | CPU-only neural Text-to-Speech | https://github.com/rhasspy/piper | MIT |
| **Piper 1 (`OHF-Voice/piper1-gpl` / `libpiper` on macOS arm64)** | Native Apple Silicon CPU-only neural Text-to-Speech | https://github.com/OHF-Voice/piper1-gpl | GPL-3.0 |
| **eSpeak NG** (`espeak-ng-data`) | Phonemization data for Piper TTS | https://github.com/espeak-ng/espeak-ng | GPL-3.0 |
| **ONNX Runtime** | CPU neural inference runtime for Piper TTS | https://github.com/microsoft/onnxruntime | MIT |

> **Note on GPL-3.0 sidecar executables:** On macOS Apple Silicon (`arm64`), `piper` is launched by FYBY strictly as a separate, standalone OS child process (`Contents/Resources/bin/piper`) communicating over standard I/O and temporary WAV files. The exact pinned upstream commit (`a95d40da48580e4052988dd1cdc87e6873ec6c8c`) and build recipe are documented in [`scripts/fetch-sidecars.sh`](scripts/fetch-sidecars.sh).

## Curated Downloadable Models & Voices (Downloaded On Demand by the User)

- **Z-Image-Turbo** (Tongyi-MAI / Alibaba) — Apache-2.0
- **Mana Persian Piper Voice** (`MahtaFetrat/Mana-Persian-Piper`) & **rhasspy/piper-voices** — see upstream HuggingFace model cards
- **Whisper GGML Models** (`ggerganov/whisper.cpp`) — MIT

## Core Application Frameworks, Libraries & Fonts

| Component | Role | License |
| --- | --- | --- |
| **Tauri v2** | Native Rust desktop shell & IPC bridge | Apache-2.0 / MIT |
| **React 19** | UI rendering | MIT |
| **Tailwind CSS v4** | Styling utilities | MIT |
| **Zustand** | Frontend state management | MIT |
| **SQLite / `rusqlite`** | Embedded WAL database & FTS5 search | Public Domain / MIT |
| **Shiki** | Pure-JS syntax highlighting | MIT |
| **KaTeX** | Offline mathematical typesetting | MIT |
| **markdown-it** & **DOMPurify** | Markdown parsing & HTML sanitization | MIT / Apache-2.0 / MPL-2.0 |
| **Vazirmatn** (`@fontsource-variable/vazirmatn`) | Persian/Arabic/Latin UI typography | SIL Open Font License 1.1 |
| **Gulzar** (`@fontsource/gulzar`) | Persian Nastaliq display typography | SIL Open Font License 1.1 |
| **JetBrains Mono** (`@fontsource-variable/jetbrains-mono`) | Monospace code typography | SIL Open Font License 1.1 |
