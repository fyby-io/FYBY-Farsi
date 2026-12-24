Place bundled runtime sidecar binaries here before running `pnpm tauri build`,
or populate this directory automatically using the platform sidecar scripts
(every upstream archive is SHA-256-verified against `scripts/sidecars.lock.json`):

- Windows x64: `.\scripts\fetch-sidecars.ps1` (or `pnpm build:win`)
- macOS (Apple Silicon arm64 / Intel x64): `bash ./scripts/fetch-sidecars.sh [--arch arm64|x64]` (or `pnpm build:mac`)

Bundled payloads:
1. Local LLM Inference (`llama.cpp`):
   - Windows: `llama-server.exe` + ggml / Vulkan / CPU runtime DLLs (`ggml.dll`, `ggml-base.dll`, `ggml-cpu-*.dll`, `ggml-vulkan.dll`, `llama.dll`, `llama-server-impl.dll`, `llama-common.dll`, etc.)
   - macOS:   `llama-server` + transitive runtime `.dylib` libraries (`arm64`: Metal + CPU; `x64`: CPU + BLAS; `libllama*.dylib`, `libggml*.dylib`, `libllama-server-impl.dylib`, and `*.metal` if present)

2. Local Persian TTS (zero-Python CPU-only Piper ONNX):
   - Windows: `piper.exe`, `onnxruntime.dll`, `piper_phonemize.dll`, `espeak-ng.dll`, `libtashkeel_model.ort`, and `espeak-ng-data/`
   - macOS:   `piper`, `libonnxruntime*.dylib`, `libpiper*.dylib` / `libespeak-ng*.dylib`, and `espeak-ng-data/`
   - FYBY automatically passes `--espeak_data` pointing to `espeak-ng-data/`.

3. Offline Persian & Bilingual STT (`whisper.cpp`, isolated under `bin/whisper/`):
   - Windows: `whisper/whisper-server.exe` (warm daemon) + `whisper/whisper-cli.exe` (one-shot fallback),
     `whisper/whisper.dll`, and isolated `whisper/ggml*.dll` (prebuilt `b5907` portable CPU)
   - macOS (`arm64`): standalone static Metal `whisper/whisper-server` + `whisper/whisper-cli` built from
     pinned `whisper.cpp v1.9.6` (zero Homebrew dylib dependencies)
   - macOS (`x64`): standalone static CPU `whisper/whisper-server` + `whisper/whisper-cli` built from
     pinned `whisper.cpp v1.9.6`
   - FYBY prefers the warm `whisper-server` (loopback, per-launch random `--request-path`) and falls back
     to `whisper-cli` automatically.

4. Offline Image Studio (`stable-diffusion.cpp`, isolated under `bin/sd/`):
   - Windows: `sd/sd-server.exe` (warm daemon) + `sd/sd-cli.exe` (one-shot fallback) + isolated Vulkan/CPU runtime DLLs
   - macOS (`arm64`): standalone static single-arch Metal `sd/sd-server` + `sd/sd-cli` built from pinned
     `stable-diffusion.cpp` + `ggml` source (zero `.dylib` / `.metal` files)
   - macOS (`x64`): not bundled; optional user-local override under `backends/sd/`
   - FYBY prefers the warm `sd-server` (loopback, per-launch random `--api-key`) and falls back to
     `sd-cli` automatically.

Runtime user data directories (relocatable via `FYBY_DATA_DIR`):
- Windows default: `%LOCALAPPDATA%\FYBY\`
- macOS default:   `~/Library/Application Support/FYBY/`

Subdirectories inside the runtime data folder:
- `bin/`              Local override directory for `llama-server(.exe)`, `piper(.exe)`, `espeak-ng-data/`, `whisper/`, and `sd/`
- `backends/cuda/`    Windows-only on-demand NVIDIA CUDA 12.4 pack (requires NVIDIA driver >= 550.54; no CUDA Toolkit needed):
                      includes BOTH CUDA runtime DLLs (`cudart64_12.dll`, `cublas64_12.dll`, `cublasLt64_12.dll`)
                      AND the matching CUDA-compiled `llama-server.exe` + `ggml-cuda.dll` + `manifest.json`.
                      Used exclusively when the CUDA backend is selected; Vulkan/CPU launches remain isolated.
- `backends/whisper/` Optional user-local override for `whisper-server` / `whisper-cli`
- `backends/sd/`      Optional user-local override for `sd-server` / `sd-cli`
- `tts/`              Downloadable Persian ONNX voice models (`fa_IR-mana-medium`, `amir`, `ganji`, `gyro`).
