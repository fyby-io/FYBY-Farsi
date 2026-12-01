#!/usr/bin/env bash
# Fetches macOS runtime sidecars for FYBY (فای بای):
#   1. llama.cpp macOS Metal + CPU release (llama-server + *.dylib + *.metal)
#   2. Piper macOS native ONNX TTS binary (piper + *.dylib + espeak-ng-data/)
#      - arm64: built natively from OHF-Voice/piper1-gpl (libpiper) with Apple Silicon
#        ONNX Runtime 1.22.0 because rhasspy/piper 2023.11.14-2's aarch64 archive
#        mislabels x86_64 binaries.
#      - x64: fetched from rhasspy/piper 2023.11.14-2 and supplemented with missing
#        runtime .dylib files from rhasspy/piper-phonemize 2023.11.14-4.
#   3. whisper.cpp macOS Speech-to-Text binary into isolated bin/whisper/ (from Homebrew whisper-cpp when arch matches)
#   4. stable-diffusion.cpp macOS arm64 Metal image generator into isolated bin/sd/

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LLAMA_RELEASE="b12867"
PIPER_RELEASE="2023.11.14-2"
PIPER_PHONEMIZE_RELEASE="2023.11.14-4"
PIPER1_GPL_COMMIT="a95d40da48580e4052988dd1cdc87e6873ec6c8c"
SD_RELEASE="master-1163-0915ceb"
SD_COMMIT="0915ceb"
SKIP_IMAGE_ENGINE="false"
SKIP_WHISPER_ENGINE="false"
DEST_DIR="${SCRIPT_DIR}/../src-tauri/resources/bin"
ARCH=""

usage() {
  cat <<EOF
Usage: $(basename "$0") [options]

Options:
  --arch <arm64|x64>                Target macOS architecture (default: host uname -m)
  --llama-release <tag>             llama.cpp release tag (default: ${LLAMA_RELEASE})
  --piper-release <tag>             rhasspy/piper release tag for x64 (default: ${PIPER_RELEASE})
  --piper-phonemize-release <tag>   rhasspy/piper-phonemize tag for x64 dylibs (default: ${PIPER_PHONEMIZE_RELEASE})
  --piper1-gpl-commit <sha>         OHF-Voice/piper1-gpl commit for native arm64 build (default: ${PIPER1_GPL_COMMIT})
  --dest-dir <path>                 Destination directory (default: src-tauri/resources/bin)
  -h, --help                        Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --arch)
      ARCH="${2:-}"
      shift 2
      ;;
    --llama-release)
      LLAMA_RELEASE="${2:-}"
      shift 2
      ;;
    --piper-release)
      PIPER_RELEASE="${2:-}"
      shift 2
      ;;
    --piper-phonemize-release)
      PIPER_PHONEMIZE_RELEASE="${2:-}"
      shift 2
      ;;
    --piper1-gpl-commit)
      PIPER1_GPL_COMMIT="${2:-}"
      shift 2
      ;;
    --sd-release)
      SD_RELEASE="${2:-}"
      shift 2
      ;;
    --sd-commit)
      SD_COMMIT="${2:-}"
      shift 2
      ;;
    --skip-image-engine)
      SKIP_IMAGE_ENGINE="true"
      shift 1
      ;;
    --skip-whisper-engine)
      SKIP_WHISPER_ENGINE="true"
      shift 1
      ;;
    --dest-dir)
      DEST_DIR="${2:-}"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Error: unknown argument '$1'" >&2
      usage >&2
      exit 1
      ;;
  esac
done

if [[ -z "${ARCH}" ]]; then
  case "$(uname -m)" in
    arm64|aarch64) ARCH="arm64" ;;
    x86_64|amd64)  ARCH="x64" ;;
    *)
      echo "Error: unsupported host architecture '$(uname -m)'. Pass --arch arm64 or --arch x64." >&2
      exit 1
      ;;
  esac
fi

case "${ARCH}" in
  arm64) PIPER_ARCH="aarch64" ;;
  x64)   PIPER_ARCH="x64" ;;
  *)
    echo "Error: invalid --arch '${ARCH}' (expected 'arm64' or 'x64')." >&2
    exit 1
    ;;
esac

mkdir -p "${DEST_DIR}"
DEST_DIR="$(cd "${DEST_DIR}" && pwd)"

echo "==> Cleaning stale sidecars in ${DEST_DIR} (preserving README.txt)..."
find "${DEST_DIR}" -mindepth 1 -maxdepth 1 ! -name 'README.txt' -exec rm -rf {} +

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/fyby-sidecars-mac.XXXXXX")"
trap 'rm -rf "${TMP_DIR}"' EXIT

download_archive() {
  local url="$1"
  local out="$2"
  curl -fSL --retry 3 --retry-delay 2 -o "${out}" "${url}"
}

copy_dylibs_from() {
  local search_root="$1"
  while IFS= read -r -d '' item; do
    cp -RPf "${item}" "${DEST_DIR}/$(basename "${item}")"
  done < <(find "${search_root}" \( -type f -o -type l \) -name '*.dylib' ! -path '*.dSYM*' -print0)
}

echo "==> Fetching llama.cpp (${LLAMA_RELEASE}) macOS ${ARCH} Metal + CPU bundle..."
LLAMA_URL="https://github.com/ggml-org/llama.cpp/releases/download/${LLAMA_RELEASE}/llama-${LLAMA_RELEASE}-bin-macos-${ARCH}.tar.gz"
LLAMA_TAR="${TMP_DIR}/llama-macos-${ARCH}.tar.gz"
LLAMA_EXTRACT="${TMP_DIR}/llama"
mkdir -p "${LLAMA_EXTRACT}"
download_archive "${LLAMA_URL}" "${LLAMA_TAR}"
tar -xzf "${LLAMA_TAR}" -C "${LLAMA_EXTRACT}"

LLAMA_SERVER_SRC="$(find "${LLAMA_EXTRACT}" -type f -name 'llama-server' | head -n 1 || true)"
if [[ -z "${LLAMA_SERVER_SRC}" ]]; then
  echo "Error: llama-server binary not found inside ${LLAMA_URL}" >&2
  exit 1
fi
cp -f "${LLAMA_SERVER_SRC}" "${DEST_DIR}/llama-server"
copy_dylibs_from "${LLAMA_EXTRACT}"

while IFS= read -r -d '' metal_file; do
  cp -f "${metal_file}" "${DEST_DIR}/$(basename "${metal_file}")"
done < <(find "${LLAMA_EXTRACT}" -type f -name '*.metal' -print0)

if [[ "${ARCH}" == "arm64" ]]; then
  echo "==> Building native macOS arm64 Piper TTS from OHF-Voice/piper1-gpl (${PIPER1_GPL_COMMIT:0:10})..."
  if ! command -v cmake >/dev/null 2>&1; then
    echo "Error: cmake is required to build native macOS arm64 Piper. Install with 'brew install cmake'." >&2
    exit 1
  fi

  PIPER1_TAR="${TMP_DIR}/piper1-gpl.tar.gz"
  PIPER1_EXTRACT="${TMP_DIR}/piper1-gpl"
  PIPER1_BUILD="${TMP_DIR}/piper1-build"
  PIPER1_INSTALL="${TMP_DIR}/piper1-install"
  mkdir -p "${PIPER1_EXTRACT}"
  download_archive "https://github.com/OHF-Voice/piper1-gpl/archive/${PIPER1_GPL_COMMIT}.tar.gz" "${PIPER1_TAR}"
  tar -xzf "${PIPER1_TAR}" -C "${PIPER1_EXTRACT}"

  PIPER1_SRC="${PIPER1_EXTRACT}/piper1-gpl-${PIPER1_GPL_COMMIT}"
  if [[ ! -f "${PIPER1_SRC}/libpiper/CMakeLists.txt" ]]; then
    echo "Error: libpiper/CMakeLists.txt not found inside extracted piper1-gpl archive" >&2
    exit 1
  fi

  NCPU="$(sysctl -n hw.ncpu 2>/dev/null || echo 4)"
  cmake -S "${PIPER1_SRC}/libpiper" -B "${PIPER1_BUILD}" \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_OSX_ARCHITECTURES=arm64 \
    -DCMAKE_INSTALL_PREFIX="${PIPER1_INSTALL}" \
    -DCMAKE_INSTALL_RPATH="@executable_path;@loader_path" \
    -DCMAKE_BUILD_WITH_INSTALL_RPATH=ON \
    -DPIPER_BUILD_TESTS=OFF
  cmake --build "${PIPER1_BUILD}" --config Release --parallel "${NCPU}"
  cmake --install "${PIPER1_BUILD}" --config Release

  PIPER_BIN_SRC="${PIPER1_INSTALL}/bin/piper_exe"
  if [[ ! -f "${PIPER_BIN_SRC}" ]]; then
    echo "Error: built piper_exe binary not found in ${PIPER1_INSTALL}/bin" >&2
    exit 1
  fi
  cp -f "${PIPER_BIN_SRC}" "${DEST_DIR}/piper"
  copy_dylibs_from "${PIPER1_INSTALL}/lib"

  ESPEAK_SRC="${PIPER1_INSTALL}/share/espeak-ng-data"
  if [[ -d "${ESPEAK_SRC}" ]]; then
    cp -RPf "${ESPEAK_SRC}" "${DEST_DIR}/espeak-ng-data"
  fi
else
  echo "==> Fetching Piper (${PIPER_RELEASE}) macOS ${PIPER_ARCH} ONNX CPU TTS bundle..."
  PIPER_URL="https://github.com/rhasspy/piper/releases/download/${PIPER_RELEASE}/piper_macos_${PIPER_ARCH}.tar.gz"
  PIPER_TAR="${TMP_DIR}/piper-macos-${PIPER_ARCH}.tar.gz"
  PIPER_EXTRACT="${TMP_DIR}/piper"
  mkdir -p "${PIPER_EXTRACT}"
  download_archive "${PIPER_URL}" "${PIPER_TAR}"
  tar -xzf "${PIPER_TAR}" -C "${PIPER_EXTRACT}"

  PIPER_BIN_SRC="$(find "${PIPER_EXTRACT}" -type f -name 'piper' | head -n 1 || true)"
  if [[ -z "${PIPER_BIN_SRC}" ]]; then
    echo "Error: piper binary not found inside ${PIPER_URL}" >&2
    exit 1
  fi
  cp -f "${PIPER_BIN_SRC}" "${DEST_DIR}/piper"
  copy_dylibs_from "${PIPER_EXTRACT}"

  while IFS= read -r -d '' ort_file; do
    cp -f "${ort_file}" "${DEST_DIR}/$(basename "${ort_file}")"
  done < <(find "${PIPER_EXTRACT}" -type f -name '*.ort' -print0)

  ESPEAK_SRC="$(find "${PIPER_EXTRACT}" -type d -name 'espeak-ng-data' | head -n 1 || true)"
  if [[ -n "${ESPEAK_SRC}" ]]; then
    cp -RPf "${ESPEAK_SRC}" "${DEST_DIR}/espeak-ng-data"
  fi

  # Upstream rhasspy/piper 2023.11.14-2 macOS archives omit the runtime .dylib libraries;
  # supplement them automatically from rhasspy/piper-phonemize if absent.
  if ! compgen -G "${DEST_DIR}/libonnxruntime*.dylib" >/dev/null \
     || ! compgen -G "${DEST_DIR}/libpiper_phonemize*.dylib" >/dev/null \
     || ! compgen -G "${DEST_DIR}/libespeak-ng*.dylib" >/dev/null; then
    echo "==> Supplementing Piper macOS runtime dylibs from piper-phonemize (${PIPER_PHONEMIZE_RELEASE})..."
    PHONEMIZE_URL="https://github.com/rhasspy/piper-phonemize/releases/download/${PIPER_PHONEMIZE_RELEASE}/piper-phonemize_macos_${PIPER_ARCH}.tar.gz"
    PHONEMIZE_TAR="${TMP_DIR}/piper-phonemize-macos-${PIPER_ARCH}.tar.gz"
    PHONEMIZE_EXTRACT="${TMP_DIR}/piper-phonemize"
    mkdir -p "${PHONEMIZE_EXTRACT}"
    download_archive "${PHONEMIZE_URL}" "${PHONEMIZE_TAR}"
    tar -xzf "${PHONEMIZE_TAR}" -C "${PHONEMIZE_EXTRACT}"
    copy_dylibs_from "${PHONEMIZE_EXTRACT}"
  fi
fi

chmod +x "${DEST_DIR}/llama-server" "${DEST_DIR}/piper"

if [[ "${SKIP_WHISPER_ENGINE}" != "true" ]]; then
  WHISPER_SRC=""
  if command -v brew >/dev/null 2>&1; then
    BREW_WHISPER_PREFIX="$(brew --prefix whisper-cpp 2>/dev/null || true)"
    if [[ -n "${BREW_WHISPER_PREFIX}" && -x "${BREW_WHISPER_PREFIX}/bin/whisper-cli" ]]; then
      WHISPER_SRC="${BREW_WHISPER_PREFIX}/bin/whisper-cli"
    fi
  fi
  if [[ -z "${WHISPER_SRC}" ]] && command -v whisper-cli >/dev/null 2>&1; then
    WHISPER_SRC="$(command -v whisper-cli)"
  fi
  if [[ -n "${WHISPER_SRC}" ]]; then
    EXPECTED_MACHO="arm64"
    [[ "${ARCH}" == "x64" ]] && EXPECTED_MACHO="x86_64"
    if file "${WHISPER_SRC}" | grep -q "${EXPECTED_MACHO}"; then
      WHISPER_DEST_DIR="${DEST_DIR}/whisper"
      mkdir -p "${WHISPER_DEST_DIR}"
      echo "==> Bundling whisper-cli (${ARCH}) into isolated bin/whisper/..."
      cp -f "${WHISPER_SRC}" "${WHISPER_DEST_DIR}/whisper-cli"
      chmod +x "${WHISPER_DEST_DIR}/whisper-cli"
      WHISPER_ROOT="$(cd "$(dirname "${WHISPER_SRC}")/.." && pwd)"
      if [[ -d "${WHISPER_ROOT}/lib" ]]; then
        while IFS= read -r -d '' w_lib; do
          cp -RPf "${w_lib}" "${WHISPER_DEST_DIR}/$(basename "${w_lib}")"
        done < <(find "${WHISPER_ROOT}/lib" \( -type f -o -type l \) \( -name 'libwhisper*.dylib' -o -name 'libggml*.dylib' \) ! -path '*.dSYM*' -print0)
      fi
      if [[ -d "${WHISPER_ROOT}/libexec" ]]; then
        while IFS= read -r -d '' w_lib; do
          cp -RPf "${w_lib}" "${WHISPER_DEST_DIR}/$(basename "${w_lib}")"
        done < <(find "${WHISPER_ROOT}/libexec" \( -type f -o -type l \) \( -name 'libwhisper*.dylib' -o -name 'libggml*.dylib' \) ! -path '*.dSYM*' -print0)
      fi
    else
      echo "==> Skipping whisper-cli bundle: local binary architecture does not match target ${ARCH}"
    fi
  fi
fi

if [[ "${SKIP_IMAGE_ENGINE}" != "true" && "${ARCH}" == "arm64" ]]; then
  SD_DEST_DIR="${DEST_DIR}/sd"
  mkdir -p "${SD_DEST_DIR}"
  echo "==> Fetching stable-diffusion.cpp (${SD_RELEASE}) macOS arm64 Metal bundle into isolated bin/sd/..."
  SD_URL="https://github.com/leejet/stable-diffusion.cpp/releases/download/${SD_RELEASE}/sd-master-${SD_COMMIT}-bin-Darwin-macOS-26.7.2-arm64.zip"
  SD_ZIP="${TMP_DIR}/sd-macos-arm64.zip"
  SD_EXTRACT="${TMP_DIR}/sd"
  mkdir -p "${SD_EXTRACT}"
  download_archive "${SD_URL}" "${SD_ZIP}"
  unzip -qo "${SD_ZIP}" -d "${SD_EXTRACT}"
  SD_BIN_SRC="$(find "${SD_EXTRACT}" -type f -name 'sd-cli' | head -n 1 || true)"
  if [[ -n "${SD_BIN_SRC}" ]]; then
    cp -f "${SD_BIN_SRC}" "${SD_DEST_DIR}/sd-cli"
    chmod +x "${SD_DEST_DIR}/sd-cli"
    while IFS= read -r -d '' sd_lib; do
      cp -RPf "${sd_lib}" "${SD_DEST_DIR}/$(basename "${sd_lib}")"
    done < <(find "${SD_EXTRACT}" \( -type f -o -type l \) \( -name '*.dylib' -o -name '*.metal' \) ! -path '*.dSYM*' -print0)
  fi
fi

if command -v xattr >/dev/null 2>&1; then
  xattr -dr com.apple.quarantine "${DEST_DIR}" 2>/dev/null || true
fi

# Verify all required sidecar artifacts exist
MISSING=()
[[ -x "${DEST_DIR}/llama-server" ]] || MISSING+=("llama-server")
[[ -x "${DEST_DIR}/piper" ]] || MISSING+=("piper")
if [[ ! -d "${DEST_DIR}/espeak-ng-data" ]] || [[ -z "$(ls -A "${DEST_DIR}/espeak-ng-data" 2>/dev/null)" ]]; then
  MISSING+=("espeak-ng-data/")
fi
compgen -G "${DEST_DIR}/libllama*.dylib" >/dev/null || MISSING+=("libllama*.dylib")
compgen -G "${DEST_DIR}/libonnxruntime*.dylib" >/dev/null || MISSING+=("libonnxruntime*.dylib")

if [[ ${#MISSING[@]} -gt 0 ]]; then
  echo "Error: sidecar verification failed. Missing in ${DEST_DIR}: ${MISSING[*]}" >&2
  exit 1
fi

EXPECTED_MACHO="arm64"
[[ "${ARCH}" == "x64" ]] && EXPECTED_MACHO="x86_64"
if command -v lipo >/dev/null 2>&1; then
  for bin_tool in "${DEST_DIR}/llama-server" "${DEST_DIR}/piper"; do
    if ! lipo "${bin_tool}" -verify_arch "${EXPECTED_MACHO}"; then
      echo "Error: $(basename "${bin_tool}") does not contain ${EXPECTED_MACHO} slice (found: $(file "${bin_tool}"))" >&2
      exit 1
    fi
  done
fi

if [[ "$(uname -m)" == "${EXPECTED_MACHO}" ]]; then
  DYLD_LIBRARY_PATH="${DEST_DIR}" "${DEST_DIR}/piper" --help >/dev/null 2>&1
fi

echo "==> macOS (${ARCH}) sidecars verified and ready in ${DEST_DIR}"
ls -lh "${DEST_DIR}"
