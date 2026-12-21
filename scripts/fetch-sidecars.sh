#!/usr/bin/env bash
# Fetches macOS runtime sidecars for FYBY (فای بای):
#   1. llama.cpp macOS Metal + CPU release (llama-server + *.dylib + *.metal)
#   2. Piper macOS native ONNX TTS binary (piper + *.dylib + espeak-ng-data/)
#      - arm64: built natively from OHF-Voice/piper1-gpl (libpiper) with Apple Silicon
#        ONNX Runtime 1.22.0 because rhasspy/piper 2023.11.14-2's aarch64 archive
#        mislabels x86_64 binaries.
#      - x64: fetched from rhasspy/piper 2023.11.14-2 and supplemented with missing
#        runtime .dylib files from rhasspy/piper-phonemize 2023.11.14-4.
#   3. whisper.cpp macOS arm64 Speech-to-Text binary into isolated bin/whisper/
#      - arm64: built natively as a standalone static Metal-enabled binary from
#        SHA-256-pinned ggml-org/whisper.cpp (zero Homebrew dylib dependencies).
#   4. stable-diffusion.cpp macOS arm64 Metal image generator into isolated bin/sd/

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LOCK_FILE="${SCRIPT_DIR}/sidecars.lock.json"
LLAMA_RELEASE=""
LLAMA_SHA256=""
LLAMA_OVERRIDDEN="false"
PIPER_RELEASE=""
PIPER_SHA256=""
PIPER_OVERRIDDEN="false"
PIPER_PHONEMIZE_RELEASE=""
PIPER_PHONEMIZE_SHA256=""
PIPER_PHONEMIZE_OVERRIDDEN="false"
PIPER1_GPL_COMMIT=""
PIPER1_GPL_SHA256=""
PIPER1_GPL_OVERRIDDEN="false"
WHISPER_RELEASE=""
WHISPER_SHA256=""
WHISPER_OVERRIDDEN="false"
SD_RELEASE=""
SD_COMMIT=""
SD_SHA256=""
SD_OVERRIDDEN="false"
ALLOW_UNVERIFIED="false"
SKIP_IMAGE_ENGINE="false"
SKIP_WHISPER_ENGINE="false"
DEST_DIR="${SCRIPT_DIR}/../src-tauri/resources/bin"
ARCH=""

usage() {
  cat <<EOF
Usage: $(basename "$0") [options]

Options:
  --arch <arm64|x64>                  Target macOS architecture (default: host uname -m)
  --lock-file <path>                  Path to sidecars.lock.json (default: scripts/sidecars.lock.json)
  --llama-release <tag>               Override llama.cpp release tag (requires --llama-sha256 or --allow-unverified)
  --llama-sha256 <sha256>             Expected SHA-256 for llama.cpp archive
  --piper-release <tag>               Override rhasspy/piper release tag for x64 (requires --piper-sha256 or --allow-unverified)
  --piper-sha256 <sha256>             Expected SHA-256 for rhasspy/piper archive
  --piper-phonemize-release <tag>     Override rhasspy/piper-phonemize tag for x64 (requires --piper-phonemize-sha256 or --allow-unverified)
  --piper-phonemize-sha256 <sha256>   Expected SHA-256 for rhasspy/piper-phonemize archive
  --piper1-gpl-commit <sha>           Override OHF-Voice/piper1-gpl commit for arm64 (requires --piper1-gpl-sha256 or --allow-unverified)
  --piper1-gpl-sha256 <sha256>        Expected SHA-256 for OHF-Voice/piper1-gpl archive
  --whisper-release <tag>             Override ggml-org/whisper.cpp tag for arm64 (requires --whisper-sha256 or --allow-unverified)
  --whisper-sha256 <sha256>           Expected SHA-256 for ggml-org/whisper.cpp source archive
  --sd-release <tag>                  Override stable-diffusion.cpp release tag (requires --sd-sha256 or --allow-unverified)
  --sd-commit <sha>                   Override stable-diffusion.cpp commit sha (requires --sd-sha256 or --allow-unverified)
  --sd-sha256 <sha256>                Expected SHA-256 for stable-diffusion.cpp archive
  --allow-unverified                  Allow unverified downloads for overridden versions (local testing only)
  --skip-image-engine                 Skip fetching stable-diffusion.cpp
  --skip-whisper-engine               Skip building bundled macOS arm64 whisper-cli
  --dest-dir <path>                   Destination directory (default: src-tauri/resources/bin)
  -h, --help                          Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --arch)
      ARCH="${2:-}"
      shift 2
      ;;
    --lock-file)
      LOCK_FILE="${2:-}"
      shift 2
      ;;
    --llama-release)
      LLAMA_RELEASE="${2:-}"
      LLAMA_OVERRIDDEN="true"
      shift 2
      ;;
    --llama-sha256)
      LLAMA_SHA256="${2:-}"
      shift 2
      ;;
    --piper-release)
      PIPER_RELEASE="${2:-}"
      PIPER_OVERRIDDEN="true"
      shift 2
      ;;
    --piper-sha256)
      PIPER_SHA256="${2:-}"
      shift 2
      ;;
    --piper-phonemize-release)
      PIPER_PHONEMIZE_RELEASE="${2:-}"
      PIPER_PHONEMIZE_OVERRIDDEN="true"
      shift 2
      ;;
    --piper-phonemize-sha256)
      PIPER_PHONEMIZE_SHA256="${2:-}"
      shift 2
      ;;
    --piper1-gpl-commit)
      PIPER1_GPL_COMMIT="${2:-}"
      PIPER1_GPL_OVERRIDDEN="true"
      shift 2
      ;;
    --piper1-gpl-sha256)
      PIPER1_GPL_SHA256="${2:-}"
      shift 2
      ;;
    --whisper-release)
      WHISPER_RELEASE="${2:-}"
      WHISPER_OVERRIDDEN="true"
      shift 2
      ;;
    --whisper-sha256)
      WHISPER_SHA256="${2:-}"
      shift 2
      ;;
    --sd-release)
      SD_RELEASE="${2:-}"
      SD_OVERRIDDEN="true"
      shift 2
      ;;
    --sd-commit)
      SD_COMMIT="${2:-}"
      SD_OVERRIDDEN="true"
      shift 2
      ;;
    --sd-sha256)
      SD_SHA256="${2:-}"
      shift 2
      ;;
    --allow-unverified)
      ALLOW_UNVERIFIED="true"
      shift 1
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

if ! command -v node >/dev/null 2>&1; then
  echo "Error: node is required to read ${LOCK_FILE}." >&2
  exit 1
fi

if [[ ! -f "${LOCK_FILE}" ]]; then
  echo "Error: sidecar lock manifest not found at ${LOCK_FILE}." >&2
  exit 1
fi

read_lock_field() {
  local target="$1"
  local entry="$2"
  local field="$3"
  node -e '
    const fs = require("fs");
    const [lockPath, target, entry, field] = process.argv.slice(1);
    const manifest = JSON.parse(fs.readFileSync(lockPath, "utf8"));
    const val = manifest && manifest.targets && manifest.targets[target] && manifest.targets[target][entry] && manifest.targets[target][entry][field];
    if (typeof val === "string") {
      process.stdout.write(val);
    }
  ' "${LOCK_FILE}" "${target}" "${entry}" "${field}"
}

validate_override_guard() {
  local name="$1"
  local overridden="$2"
  local sha_flag="$3"
  local supplied_sha="$4"

  if [[ "${overridden}" == "true" && -z "${supplied_sha}" && "${ALLOW_UNVERIFIED}" != "true" ]]; then
    echo "Error: custom version override for '${name}' requires ${sha_flag} <sha256> or --allow-unverified for local testing." >&2
    exit 1
  fi
}

validate_override_guard "llama.cpp" "${LLAMA_OVERRIDDEN}" "--llama-sha256" "${LLAMA_SHA256}"
validate_override_guard "rhasspy/piper" "${PIPER_OVERRIDDEN}" "--piper-sha256" "${PIPER_SHA256}"
validate_override_guard "rhasspy/piper-phonemize" "${PIPER_PHONEMIZE_OVERRIDDEN}" "--piper-phonemize-sha256" "${PIPER_PHONEMIZE_SHA256}"
validate_override_guard "OHF-Voice/piper1-gpl" "${PIPER1_GPL_OVERRIDDEN}" "--piper1-gpl-sha256" "${PIPER1_GPL_SHA256}"
validate_override_guard "whisper.cpp" "${WHISPER_OVERRIDDEN}" "--whisper-sha256" "${WHISPER_SHA256}"
validate_override_guard "stable-diffusion.cpp" "${SD_OVERRIDDEN}" "--sd-sha256" "${SD_SHA256}"

LOCK_TARGET="macos-${ARCH}"

mkdir -p "${DEST_DIR}"
DEST_DIR="$(cd "${DEST_DIR}" && pwd)"

echo "==> Cleaning stale sidecars in ${DEST_DIR} (preserving README.txt)..."
find "${DEST_DIR}" -mindepth 1 -maxdepth 1 ! -name 'README.txt' -exec rm -rf {} +

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/fyby-sidecars-mac.XXXXXX")"
trap 'rm -rf "${TMP_DIR}"' EXIT

compute_sha256() {
  local file_path="$1"
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "${file_path}" | awk '{print $1}' | tr '[:upper:]' '[:lower:]'
  elif command -v sha256sum >/dev/null 2>&1; then
    sha256sum < "${file_path}" | awk '{print $1}' | tr '[:upper:]' '[:lower:]'
  else
    echo "Error: neither shasum nor sha256sum is available to verify SHA-256 digests." >&2
    return 1
  fi
}

download_archive() {
  local target_name="$1"
  local url="$2"
  local out="$3"
  local expected_sha="${4:-}"
  local unverified="${5:-false}"

  if [[ -z "${url}" ]]; then
    echo "Error: missing download URL for ${target_name}." >&2
    return 1
  fi

  local normalized_expected=""
  if [[ -n "${expected_sha}" ]]; then
    normalized_expected="$(printf '%s' "${expected_sha}" | tr '[:upper:]' '[:lower:]')"
  fi

  if [[ "${unverified}" != "true" || -n "${normalized_expected}" ]]; then
    if [[ -z "${normalized_expected}" || ! "${normalized_expected}" =~ ^[0-9a-f]{64}$ ]]; then
      rm -f "${out}"
      echo "Error: missing or invalid SHA-256 digest for ${target_name}." >&2
      echo "  Target:   ${target_name}" >&2
      echo "  Expected: ${normalized_expected:-<missing>}" >&2
      echo "  Actual:   <not downloaded>" >&2
      return 1
    fi
  fi

  curl -fSL --retry 3 --retry-delay 2 -o "${out}" "${url}"

  if [[ "${unverified}" == "true" && -z "${normalized_expected}" ]]; then
    echo "Warning: skipping SHA-256 verification for ${target_name} (--allow-unverified)." >&2
    return 0
  fi

  local actual_sha
  actual_sha="$(compute_sha256 "${out}")"
  if [[ "${actual_sha}" != "${normalized_expected}" ]]; then
    rm -f "${out}"
    echo "Error: SHA-256 checksum mismatch for ${target_name}!" >&2
    echo "  Target:   ${target_name}" >&2
    echo "  URL:      ${url}" >&2
    echo "  Expected: ${normalized_expected}" >&2
    echo "  Actual:   ${actual_sha}" >&2
    return 1
  fi

  echo "    Verified SHA-256 (${target_name}): ${actual_sha}"
}

copy_dylibs_from() {
  local search_root="$1"
  while IFS= read -r -d '' item; do
    cp -RPf "${item}" "${DEST_DIR}/$(basename "${item}")"
  done < <(find "${search_root}" \( -type f -o -type l \) -name '*.dylib' ! -path '*.dSYM*' -print0)
}

if [[ "${LLAMA_OVERRIDDEN}" == "true" ]]; then
  LLAMA_URL="https://github.com/ggml-org/llama.cpp/releases/download/${LLAMA_RELEASE}/llama-${LLAMA_RELEASE}-bin-macos-${ARCH}.tar.gz"
  LLAMA_EXPECTED_SHA="${LLAMA_SHA256}"
  LLAMA_UNVERIFIED="${ALLOW_UNVERIFIED}"
else
  LLAMA_RELEASE="$(read_lock_field "${LOCK_TARGET}" "llama" "release")"
  LLAMA_URL="$(read_lock_field "${LOCK_TARGET}" "llama" "url")"
  LLAMA_EXPECTED_SHA="${LLAMA_SHA256:-$(read_lock_field "${LOCK_TARGET}" "llama" "sha256")}"
  LLAMA_UNVERIFIED="false"
fi

echo "==> Fetching llama.cpp (${LLAMA_RELEASE}) macOS ${ARCH} Metal + CPU bundle..."
LLAMA_TAR="${TMP_DIR}/llama-macos-${ARCH}.tar.gz"
LLAMA_EXTRACT="${TMP_DIR}/llama"
mkdir -p "${LLAMA_EXTRACT}"
download_archive "${LOCK_TARGET}/llama" "${LLAMA_URL}" "${LLAMA_TAR}" "${LLAMA_EXPECTED_SHA}" "${LLAMA_UNVERIFIED}"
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
  if [[ "${PIPER1_GPL_OVERRIDDEN}" == "true" ]]; then
    PIPER1_URL="https://github.com/OHF-Voice/piper1-gpl/archive/${PIPER1_GPL_COMMIT}.tar.gz"
    PIPER1_EXPECTED_SHA="${PIPER1_GPL_SHA256}"
    PIPER1_UNVERIFIED="${ALLOW_UNVERIFIED}"
  else
    PIPER1_GPL_COMMIT="$(read_lock_field "${LOCK_TARGET}" "piper1-gpl" "commit")"
    PIPER1_URL="$(read_lock_field "${LOCK_TARGET}" "piper1-gpl" "url")"
    PIPER1_EXPECTED_SHA="${PIPER1_GPL_SHA256:-$(read_lock_field "${LOCK_TARGET}" "piper1-gpl" "sha256")}"
    PIPER1_UNVERIFIED="false"
  fi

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
  download_archive "${LOCK_TARGET}/piper1-gpl" "${PIPER1_URL}" "${PIPER1_TAR}" "${PIPER1_EXPECTED_SHA}" "${PIPER1_UNVERIFIED}"
  tar -xzf "${PIPER1_TAR}" -C "${PIPER1_EXTRACT}"

  PIPER1_SRC="${PIPER1_EXTRACT}/piper1-gpl-${PIPER1_GPL_COMMIT}"
  if [[ ! -f "${PIPER1_SRC}/libpiper/CMakeLists.txt" ]]; then
    echo "Error: libpiper/CMakeLists.txt not found inside extracted piper1-gpl archive" >&2
    exit 1
  fi

  NCPU="$(sysctl -n hw.ncpu 2>/dev/null || echo 4)"
  export MACOSX_DEPLOYMENT_TARGET="11.3"
  cmake -S "${PIPER1_SRC}/libpiper" -B "${PIPER1_BUILD}" \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_OSX_ARCHITECTURES=arm64 \
    -DCMAKE_OSX_DEPLOYMENT_TARGET=11.3 \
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
  if [[ "${PIPER_OVERRIDDEN}" == "true" ]]; then
    PIPER_URL="https://github.com/rhasspy/piper/releases/download/${PIPER_RELEASE}/piper_macos_${PIPER_ARCH}.tar.gz"
    PIPER_EXPECTED_SHA="${PIPER_SHA256}"
    PIPER_UNVERIFIED="${ALLOW_UNVERIFIED}"
  else
    PIPER_RELEASE="$(read_lock_field "${LOCK_TARGET}" "piper" "release")"
    PIPER_URL="$(read_lock_field "${LOCK_TARGET}" "piper" "url")"
    PIPER_EXPECTED_SHA="${PIPER_SHA256:-$(read_lock_field "${LOCK_TARGET}" "piper" "sha256")}"
    PIPER_UNVERIFIED="false"
  fi

  echo "==> Fetching Piper (${PIPER_RELEASE}) macOS ${PIPER_ARCH} ONNX CPU TTS bundle..."
  PIPER_TAR="${TMP_DIR}/piper-macos-${PIPER_ARCH}.tar.gz"
  PIPER_EXTRACT="${TMP_DIR}/piper"
  mkdir -p "${PIPER_EXTRACT}"
  download_archive "${LOCK_TARGET}/piper" "${PIPER_URL}" "${PIPER_TAR}" "${PIPER_EXPECTED_SHA}" "${PIPER_UNVERIFIED}"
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
    if [[ "${PIPER_PHONEMIZE_OVERRIDDEN}" == "true" ]]; then
      PHONEMIZE_URL="https://github.com/rhasspy/piper-phonemize/releases/download/${PIPER_PHONEMIZE_RELEASE}/piper-phonemize_macos_${PIPER_ARCH}.tar.gz"
      PHONEMIZE_EXPECTED_SHA="${PIPER_PHONEMIZE_SHA256}"
      PHONEMIZE_UNVERIFIED="${ALLOW_UNVERIFIED}"
    else
      PIPER_PHONEMIZE_RELEASE="$(read_lock_field "${LOCK_TARGET}" "piper-phonemize" "release")"
      PHONEMIZE_URL="$(read_lock_field "${LOCK_TARGET}" "piper-phonemize" "url")"
      PHONEMIZE_EXPECTED_SHA="${PIPER_PHONEMIZE_SHA256:-$(read_lock_field "${LOCK_TARGET}" "piper-phonemize" "sha256")}"
      PHONEMIZE_UNVERIFIED="false"
    fi

    echo "==> Supplementing Piper macOS runtime dylibs from piper-phonemize (${PIPER_PHONEMIZE_RELEASE})..."
    PHONEMIZE_TAR="${TMP_DIR}/piper-phonemize-macos-${PIPER_ARCH}.tar.gz"
    PHONEMIZE_EXTRACT="${TMP_DIR}/piper-phonemize"
    mkdir -p "${PHONEMIZE_EXTRACT}"
    download_archive "${LOCK_TARGET}/piper-phonemize" "${PHONEMIZE_URL}" "${PHONEMIZE_TAR}" "${PHONEMIZE_EXPECTED_SHA}" "${PHONEMIZE_UNVERIFIED}"
    tar -xzf "${PHONEMIZE_TAR}" -C "${PHONEMIZE_EXTRACT}"
    copy_dylibs_from "${PHONEMIZE_EXTRACT}"
  fi
fi

chmod +x "${DEST_DIR}/llama-server" "${DEST_DIR}/piper"

if [[ "${SKIP_WHISPER_ENGINE}" != "true" && "${ARCH}" == "arm64" ]]; then
  if [[ "${WHISPER_OVERRIDDEN}" == "true" ]]; then
    WHISPER_URL="https://github.com/ggml-org/whisper.cpp/archive/refs/tags/${WHISPER_RELEASE}.tar.gz"
    WHISPER_EXPECTED_SHA="${WHISPER_SHA256}"
    WHISPER_UNVERIFIED="${ALLOW_UNVERIFIED}"
  else
    WHISPER_RELEASE="$(read_lock_field "${LOCK_TARGET}" "whisper" "release")"
    WHISPER_URL="$(read_lock_field "${LOCK_TARGET}" "whisper" "url")"
    WHISPER_EXPECTED_SHA="${WHISPER_SHA256:-$(read_lock_field "${LOCK_TARGET}" "whisper" "sha256")}"
    WHISPER_UNVERIFIED="false"
  fi

  echo "==> Building standalone macOS arm64 whisper-cli from ggml-org/whisper.cpp (${WHISPER_RELEASE})..."
  if ! command -v cmake >/dev/null 2>&1; then
    echo "Error: cmake is required to build native macOS arm64 whisper-cli. Install with 'brew install cmake'." >&2
    exit 1
  fi

  WHISPER_TAR="${TMP_DIR}/whisper-cpp.tar.gz"
  WHISPER_EXTRACT="${TMP_DIR}/whisper-src"
  WHISPER_BUILD="${TMP_DIR}/whisper-build"
  mkdir -p "${WHISPER_EXTRACT}"
  download_archive "${LOCK_TARGET}/whisper" "${WHISPER_URL}" "${WHISPER_TAR}" "${WHISPER_EXPECTED_SHA}" "${WHISPER_UNVERIFIED}"
  tar -xzf "${WHISPER_TAR}" -C "${WHISPER_EXTRACT}"

  WHISPER_SRC_DIR="${WHISPER_EXTRACT}/whisper.cpp-${WHISPER_RELEASE#v}"
  if [[ ! -f "${WHISPER_SRC_DIR}/CMakeLists.txt" ]]; then
    WHISPER_CMAKE="$(find "${WHISPER_EXTRACT}" -mindepth 1 -maxdepth 2 -type f -name 'CMakeLists.txt' | head -n 1 || true)"
    if [[ -n "${WHISPER_CMAKE}" ]]; then
      WHISPER_SRC_DIR="$(dirname "${WHISPER_CMAKE}")"
    fi
  fi
  if [[ -z "${WHISPER_SRC_DIR}" || ! -f "${WHISPER_SRC_DIR}/CMakeLists.txt" ]]; then
    echo "Error: CMakeLists.txt not found inside extracted whisper.cpp archive" >&2
    exit 1
  fi

  NCPU="$(sysctl -n hw.ncpu 2>/dev/null || echo 4)"
  export MACOSX_DEPLOYMENT_TARGET="11.3"
  cmake -S "${WHISPER_SRC_DIR}" -B "${WHISPER_BUILD}" \
    -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_OSX_ARCHITECTURES=arm64 \
    -DCMAKE_OSX_DEPLOYMENT_TARGET=11.3 \
    -DBUILD_SHARED_LIBS=OFF \
    -DWHISPER_BUILD_IS_DEV=OFF \
    -DWHISPER_BUILD_EXAMPLES=ON \
    -DWHISPER_BUILD_TESTS=OFF \
    -DWHISPER_BUILD_SERVER=OFF \
    -DWHISPER_SDL2=OFF \
    -DWHISPER_CURL=OFF \
    -DWHISPER_USE_SYSTEM_GGML=OFF \
    -DWHISPER_USE_SYSTEM_LLAMA=OFF \
    -DGGML_NATIVE=OFF \
    -DGGML_OPENMP=OFF \
    -DGGML_CCACHE=OFF \
    -DGGML_METAL=ON \
    -DGGML_METAL_EMBED_LIBRARY=ON \
    -DGGML_METAL_MACOSX_VERSION_MIN=11.3
  cmake --build "${WHISPER_BUILD}" --config Release --target whisper-cli --parallel "${NCPU}"

  WHISPER_BIN_SRC="${WHISPER_BUILD}/bin/whisper-cli"
  if [[ ! -f "${WHISPER_BIN_SRC}" ]]; then
    WHISPER_BIN_SRC="$(find "${WHISPER_BUILD}" -type f -name 'whisper-cli' | head -n 1 || true)"
  fi
  if [[ -z "${WHISPER_BIN_SRC}" || ! -f "${WHISPER_BIN_SRC}" ]]; then
    echo "Error: built whisper-cli binary not found in ${WHISPER_BUILD}" >&2
    exit 1
  fi

  WHISPER_DEST_DIR="${DEST_DIR}/whisper"
  mkdir -p "${WHISPER_DEST_DIR}"
  echo "==> Installing standalone whisper-cli (arm64) into isolated bin/whisper/..."
  cp -f "${WHISPER_BIN_SRC}" "${WHISPER_DEST_DIR}/whisper-cli"
  chmod +x "${WHISPER_DEST_DIR}/whisper-cli"
fi

if [[ "${SKIP_IMAGE_ENGINE}" != "true" && "${ARCH}" == "arm64" ]]; then
  if [[ "${SD_OVERRIDDEN}" == "true" ]]; then
    SD_RELEASE="${SD_RELEASE:-$(read_lock_field "${LOCK_TARGET}" "sd" "release")}"
    SD_COMMIT="${SD_COMMIT:-$(read_lock_field "${LOCK_TARGET}" "sd" "commit")}"
    SD_URL="https://github.com/leejet/stable-diffusion.cpp/releases/download/${SD_RELEASE}/sd-master-${SD_COMMIT}-bin-Darwin-macOS-26.7.2-arm64.zip"
    SD_EXPECTED_SHA="${SD_SHA256}"
    SD_UNVERIFIED="${ALLOW_UNVERIFIED}"
  else
    SD_RELEASE="$(read_lock_field "${LOCK_TARGET}" "sd" "release")"
    SD_COMMIT="$(read_lock_field "${LOCK_TARGET}" "sd" "commit")"
    SD_URL="$(read_lock_field "${LOCK_TARGET}" "sd" "url")"
    SD_EXPECTED_SHA="${SD_SHA256:-$(read_lock_field "${LOCK_TARGET}" "sd" "sha256")}"
    SD_UNVERIFIED="false"
  fi

  SD_DEST_DIR="${DEST_DIR}/sd"
  mkdir -p "${SD_DEST_DIR}"
  echo "==> Fetching stable-diffusion.cpp (${SD_RELEASE}) macOS arm64 Metal bundle into isolated bin/sd/..."
  SD_ZIP="${TMP_DIR}/sd-macos-arm64.zip"
  SD_EXTRACT="${TMP_DIR}/sd"
  mkdir -p "${SD_EXTRACT}"
  download_archive "${LOCK_TARGET}/sd" "${SD_URL}" "${SD_ZIP}" "${SD_EXPECTED_SHA}" "${SD_UNVERIFIED}"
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
if [[ "${ARCH}" == "arm64" && "${SKIP_WHISPER_ENGINE}" != "true" ]]; then
  [[ -x "${DEST_DIR}/whisper/whisper-cli" ]] || MISSING+=("whisper/whisper-cli")
fi

if [[ ${#MISSING[@]} -gt 0 ]]; then
  echo "Error: sidecar verification failed. Missing in ${DEST_DIR}: ${MISSING[*]}" >&2
  exit 1
fi

EXPECTED_MACHO="arm64"
[[ "${ARCH}" == "x64" ]] && EXPECTED_MACHO="x86_64"
if command -v lipo >/dev/null 2>&1; then
  VERIFY_BINS=("${DEST_DIR}/llama-server" "${DEST_DIR}/piper")
  if [[ "${ARCH}" == "arm64" && "${SKIP_WHISPER_ENGINE}" != "true" ]]; then
    VERIFY_BINS+=("${DEST_DIR}/whisper/whisper-cli")
  fi
  for bin_tool in "${VERIFY_BINS[@]}"; do
    if ! lipo "${bin_tool}" -verify_arch "${EXPECTED_MACHO}"; then
      echo "Error: $(basename "${bin_tool}") does not contain ${EXPECTED_MACHO} slice (found: $(file "${bin_tool}"))" >&2
      exit 1
    fi
  done
fi

if [[ "$(uname -s)" == "Darwin" && "$(uname -m)" == "${EXPECTED_MACHO}" ]]; then
  DYLD_LIBRARY_PATH="${DEST_DIR}" "${DEST_DIR}/piper" --help >/dev/null 2>&1
  if [[ "${ARCH}" == "arm64" && "${SKIP_WHISPER_ENGINE}" != "true" ]]; then
    "${DEST_DIR}/whisper/whisper-cli" --help >/dev/null 2>&1
    if command -v otool >/dev/null 2>&1; then
      LEAKED_DEPS="$(otool -L "${DEST_DIR}/whisper/whisper-cli" | tail -n +2 | grep -E '(/opt/homebrew|/usr/local/)' || true)"
      if [[ -n "${LEAKED_DEPS}" ]]; then
        echo "Error: whisper-cli references non-system host dylibs:" >&2
        echo "${LEAKED_DEPS}" >&2
        exit 1
      fi
    fi
  fi
fi

echo "==> macOS (${ARCH}) sidecars verified and ready in ${DEST_DIR}"
ls -lh "${DEST_DIR}"
