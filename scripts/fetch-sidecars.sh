#!/usr/bin/env bash
# Fetches macOS runtime sidecars for FYBY (فای بای):
#   1. llama.cpp macOS release (arm64: Metal + CPU, x64: CPU + BLAS; llama-server + transitive *.dylib)
#   2. Piper macOS native ONNX TTS binary (piper + transitive *.dylib + espeak-ng-data/)
#      - arm64: built natively from OHF-Voice/piper1-gpl (libpiper) with Apple Silicon
#        ONNX Runtime 1.22.0 (MACOSX_DEPLOYMENT_TARGET=13.3) because rhasspy/piper
#        2023.11.14-2's aarch64 archive mislabels x86_64 binaries.
#      - x64: fetched from rhasspy/piper 2023.11.14-2, supplemented with missing
#        runtime .dylib files from rhasspy/piper-phonemize 2023.11.14-4, and patched
#        with LC_RPATH + ad-hoc codesign so @rpath resolves without DYLD_LIBRARY_PATH.
#   3. whisper.cpp macOS arm64 Speech-to-Text binary into isolated bin/whisper/
#      - arm64: built natively as a standalone static Metal-enabled binary from
#        SHA-256-pinned ggml-org/whisper.cpp (MACOSX_DEPLOYMENT_TARGET=13.3).
#   4. stable-diffusion.cpp macOS arm64 Metal image generator into isolated bin/sd/
#      - arm64: built natively as a standalone static single-arch Metal sd-cli binary
#        from SHA-256-pinned leejet/stable-diffusion.cpp + leejet/ggml
#        (MACOSX_DEPLOYMENT_TARGET=13.3, avoiding upstream minos 26.0 and fat-binary bloat).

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
SD_GGML_COMMIT=""
SD_GGML_SHA256=""
SD_GGML_OVERRIDDEN="false"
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
  --sd-release <tag>                  Override stable-diffusion.cpp release label for arm64 (requires --sd-sha256 or --allow-unverified)
  --sd-commit <sha>                   Override stable-diffusion.cpp commit sha for arm64 (requires --sd-sha256 or --allow-unverified)
  --sd-sha256 <sha256>                Expected SHA-256 for stable-diffusion.cpp source archive
  --sd-ggml-commit <sha>              Override leejet/ggml submodule commit sha for arm64 (requires --sd-ggml-sha256 or --allow-unverified)
  --sd-ggml-sha256 <sha256>           Expected SHA-256 for leejet/ggml source archive
  --allow-unverified                  Allow unverified downloads for overridden versions (local testing only)
  --skip-image-engine                 Skip building bundled macOS arm64 sd-cli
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
    --sd-ggml-commit)
      SD_GGML_COMMIT="${2:-}"
      SD_GGML_OVERRIDDEN="true"
      shift 2
      ;;
    --sd-ggml-sha256)
      SD_GGML_SHA256="${2:-}"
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
validate_override_guard "leejet/ggml" "${SD_GGML_OVERRIDDEN}" "--sd-ggml-sha256" "${SD_GGML_SHA256}"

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

is_macho_file() {
  local file_path="$1"
  [[ -f "${file_path}" ]] || return 1
  command -v otool >/dev/null 2>&1 || return 1
  local hdr
  hdr="$(otool -hv "${file_path}" 2>/dev/null || true)"
  [[ "${hdr}" == *"Mach header"* ]]
}

# Lists LC_LOAD_DYLIB / LC_LOAD_WEAK_DYLIB / LC_REEXPORT_DYLIB / LC_LAZY_LOAD_DYLIB
# entries from a Mach-O binary (automatically excluding LC_ID_DYLIB on .dylib files).
list_macho_load_dylibs() {
  local macho_path="$1"
  otool -l "${macho_path}" 2>/dev/null | awk '
    /^[[:space:]]*cmd[[:space:]]+(LC_LOAD_DYLIB|LC_LOAD_WEAK_DYLIB|LC_REEXPORT_DYLIB|LC_LAZY_LOAD_DYLIB)[[:space:]]*$/ { want=1; next }
    /^[[:space:]]*cmd[[:space:]]+/ { want=0; next }
    want && /^[[:space:]]*name[[:space:]]+/ {
      line=$0
      sub(/^[[:space:]]*name[[:space:]]+/, "", line)
      sub(/[[:space:]]+\(offset[[:space:]]+[0-9]+\)[[:space:]]*$/, "", line)
      print line
      want=0
    }
  ' | sort -u
}

find_dylib_in_roots() {
  local target_name="$1"
  shift
  local root found
  for root in "$@"; do
    [[ -d "${root}" ]] || continue
    found="$(find "${root}" \( -type f -o -type l \) -name "${target_name}" ! -path '*.dSYM*' | head -n 1 || true)"
    if [[ -n "${found}" && -e "${found}" ]]; then
      printf '%s\n' "${found}"
      return 0
    fi
  done
  return 1
}

# Resolves ONLY the transitive non-system .dylib dependencies referenced by `entry_bin`
# (and its transitive .dylib deps) via `otool -l`, dereferencing symlinks once with `cp -Lf`
# so DEST_DIR contains zero symlink duplicates and zero unused sibling libraries.
copy_required_dylibs_for_binary() {
  local entry_bin="$1"
  shift
  local search_roots=("$@")

  if ! is_macho_file "${entry_bin}"; then
    # Fallback for non-Mach-O test fixtures (e.g. test-sidecars-lock.mjs synthetic stubs)
    local root item
    for root in "${search_roots[@]}"; do
      [[ -d "${root}" ]] || continue
      while IFS= read -r -d '' item; do
        cp -Lf "${item}" "${DEST_DIR}/$(basename "${item}")"
      done < <(find "${root}" -type f -name '*.dylib' ! -path '*.dSYM*' -print0)
    done
    return 0
  fi

  local queue=("${entry_bin}")
  local copied_names="|"
  local idx=0
  local current dep dep_name src_path dest_path

  while [[ ${idx} -lt ${#queue[@]} ]]; do
    current="${queue[${idx}]}"
    idx=$((idx + 1))

    while IFS= read -r dep; do
      [[ -z "${dep}" ]] && continue
      case "${dep}" in
        /usr/lib/*|/System/Library/*)
          continue
          ;;
        @rpath/*|@loader_path/*|@executable_path/*)
          dep_name="$(basename "${dep}")"
          ;;
        /*)
          echo "Error: Mach-O binary '${current}' references disallowed absolute dylib '${dep}'." >&2
          return 1
          ;;
        *.dylib)
          dep_name="$(basename "${dep}")"
          ;;
        *)
          continue
          ;;
      esac

      if [[ "${copied_names}" == *"|${dep_name}|"* ]]; then
        continue
      fi

      if ! src_path="$(find_dylib_in_roots "${dep_name}" "${search_roots[@]}")"; then
        echo "Error: required dylib '${dep_name}' (referenced by '$(basename "${current}")' as '${dep}') not found in extracted archive(s)." >&2
        return 1
      fi

      dest_path="${DEST_DIR}/${dep_name}"
      cp -Lf "${src_path}" "${dest_path}"
      chmod 755 "${dest_path}"
      copied_names="${copied_names}${dep_name}|"
      queue+=("${dest_path}")
    done < <(list_macho_load_dylibs "${current}")
  done
}

# Idempotently ensures `rpath_val` is present in `target_bin`'s LC_RPATH entries and
# re-applies an ad-hoc signature whenever `install_name_tool` modifies the Mach-O header.
ensure_macos_rpath() {
  local target_bin="$1"
  local rpath_val="$2"

  if ! is_macho_file "${target_bin}"; then
    return 0
  fi
  if ! command -v install_name_tool >/dev/null 2>&1; then
    echo "Error: install_name_tool is required to patch LC_RPATH on ${target_bin}." >&2
    return 1
  fi

  local existing_rpaths
  existing_rpaths="$(otool -l "${target_bin}" 2>/dev/null | awk '
    /^[[:space:]]*cmd[[:space:]]+LC_RPATH[[:space:]]*$/ { want=1; next }
    /^[[:space:]]*cmd[[:space:]]+/ { want=0; next }
    want && /^[[:space:]]*path[[:space:]]+/ {
      line=$0
      sub(/^[[:space:]]*path[[:space:]]+/, "", line)
      sub(/[[:space:]]+\(offset[[:space:]]+[0-9]+\)[[:space:]]*$/, "", line)
      print line
      want=0
    }
  ')"

  if [[ $'\n'"${existing_rpaths}"$'\n' != *$'\n'"${rpath_val}"$'\n'* ]]; then
    chmod u+w "${target_bin}"
    install_name_tool -add_rpath "${rpath_val}" "${target_bin}"
    if command -v codesign >/dev/null 2>&1; then
      codesign --force --sign - "${target_bin}"
    fi
  fi
}

verify_macho_deps_allowlist() {
  local target_bin="$1"
  local allow_bundled="$2"

  if ! is_macho_file "${target_bin}"; then
    return 0
  fi

  local dep
  while IFS= read -r dep; do
    [[ -z "${dep}" ]] && continue
    case "${dep}" in
      /usr/lib/*|/System/Library/*)
        ;;
      @rpath/*|@loader_path/*|@executable_path/*)
        if [[ "${allow_bundled}" != "true" ]]; then
          echo "Error: static Mach-O binary '${target_bin}' unexpectedly depends on bundled dylib '${dep}'." >&2
          return 1
        fi
        ;;
      *)
        echo "Error: Mach-O binary '${target_bin}' references disallowed dylib '${dep}'." >&2
        return 1
        ;;
    esac
  done < <(list_macho_load_dylibs "${target_bin}")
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

LLAMA_BACKEND_LABEL="Metal + CPU"
if [[ "${ARCH}" == "x64" ]]; then
  LLAMA_BACKEND_LABEL="CPU + BLAS"
fi

echo "==> Fetching llama.cpp (${LLAMA_RELEASE}) macOS ${ARCH} ${LLAMA_BACKEND_LABEL} bundle..."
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
copy_required_dylibs_for_binary "${DEST_DIR}/llama-server" "${LLAMA_EXTRACT}"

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
  export MACOSX_DEPLOYMENT_TARGET="13.3"
  cmake -S "${PIPER1_SRC}/libpiper" -B "${PIPER1_BUILD}" \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_OSX_ARCHITECTURES=arm64 \
    -DCMAKE_OSX_DEPLOYMENT_TARGET=13.3 \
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
  copy_required_dylibs_for_binary "${DEST_DIR}/piper" "${PIPER1_INSTALL}/lib"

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

  while IFS= read -r -d '' ort_file; do
    cp -f "${ort_file}" "${DEST_DIR}/$(basename "${ort_file}")"
  done < <(find "${PIPER_EXTRACT}" -type f -name '*.ort' -print0)

  ESPEAK_SRC="$(find "${PIPER_EXTRACT}" -type d -name 'espeak-ng-data' | head -n 1 || true)"
  if [[ -n "${ESPEAK_SRC}" ]]; then
    cp -RPf "${ESPEAK_SRC}" "${DEST_DIR}/espeak-ng-data"
  fi

  PIPER_DYLIB_ROOTS=("${PIPER_EXTRACT}")

  # Upstream rhasspy/piper 2023.11.14-2 macOS archives omit the runtime .dylib libraries;
  # supplement them automatically from rhasspy/piper-phonemize if absent.
  if [[ -z "$(find "${PIPER_EXTRACT}" \( -type f -o -type l \) -name 'libonnxruntime*.dylib' ! -path '*.dSYM*' | head -n 1 || true)" ]] \
     || [[ -z "$(find "${PIPER_EXTRACT}" \( -type f -o -type l \) -name 'libpiper_phonemize*.dylib' ! -path '*.dSYM*' | head -n 1 || true)" ]] \
     || [[ -z "$(find "${PIPER_EXTRACT}" \( -type f -o -type l \) -name 'libespeak-ng*.dylib' ! -path '*.dSYM*' | head -n 1 || true)" ]]; then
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
    PIPER_DYLIB_ROOTS+=("${PHONEMIZE_EXTRACT}")
  fi

  copy_required_dylibs_for_binary "${DEST_DIR}/piper" "${PIPER_DYLIB_ROOTS[@]}"

  # Upstream rhasspy/piper & piper-phonemize x64 binaries ship with LC_RPATH=NONE.
  # Add relocatable @executable_path / @loader_path rpaths + ad-hoc codesign so they
  # resolve sibling dylibs natively without DYLD_LIBRARY_PATH (including under Hardened Runtime).
  ensure_macos_rpath "${DEST_DIR}/piper" "@executable_path"
  for lib in "${DEST_DIR}"/libpiper_phonemize*.dylib; do
    if [[ -f "${lib}" && ! -L "${lib}" ]]; then
      ensure_macos_rpath "${lib}" "@loader_path"
    fi
  done
fi

chmod +x "${DEST_DIR}/llama-server" "${DEST_DIR}/piper"

if [[ "${SKIP_WHISPER_ENGINE}" != "true" ]]; then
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

  WHISPER_CMAKE_ARCH="arm64"
  WHISPER_METAL_FLAGS=(
    -DGGML_METAL=ON
    -DGGML_METAL_EMBED_LIBRARY=ON
    -DGGML_METAL_MACOSX_VERSION_MIN=13.3
  )
  if [[ "${ARCH}" == "x64" ]]; then
    WHISPER_CMAKE_ARCH="x86_64"
    WHISPER_METAL_FLAGS=(-DGGML_METAL=OFF)
  fi

  echo "==> Building standalone macOS ${ARCH} whisper-server & whisper-cli from ggml-org/whisper.cpp (${WHISPER_RELEASE})..."
  if ! command -v cmake >/dev/null 2>&1; then
    echo "Error: cmake is required to build native macOS ${ARCH} whisper binaries. Install with 'brew install cmake'." >&2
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
  export MACOSX_DEPLOYMENT_TARGET="13.3"
  cmake -S "${WHISPER_SRC_DIR}" -B "${WHISPER_BUILD}" \
    -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_OSX_ARCHITECTURES="${WHISPER_CMAKE_ARCH}" \
    -DCMAKE_OSX_DEPLOYMENT_TARGET=13.3 \
    -DBUILD_SHARED_LIBS=OFF \
    -DWHISPER_BUILD_IS_DEV=OFF \
    -DWHISPER_BUILD_EXAMPLES=ON \
    -DWHISPER_BUILD_TESTS=OFF \
    -DWHISPER_BUILD_SERVER=ON \
    -DWHISPER_SDL2=OFF \
    -DWHISPER_CURL=OFF \
    -DWHISPER_USE_SYSTEM_GGML=OFF \
    -DWHISPER_USE_SYSTEM_LLAMA=OFF \
    -DGGML_NATIVE=OFF \
    -DGGML_OPENMP=OFF \
    -DGGML_CCACHE=OFF \
    "${WHISPER_METAL_FLAGS[@]}"
  cmake --build "${WHISPER_BUILD}" --config Release --target whisper-cli whisper-server --parallel "${NCPU}"

  WHISPER_BIN_SRC="${WHISPER_BUILD}/bin/whisper-cli"
  if [[ ! -f "${WHISPER_BIN_SRC}" ]]; then
    WHISPER_BIN_SRC="$(find "${WHISPER_BUILD}" -type f -name 'whisper-cli' | head -n 1 || true)"
  fi
  if [[ -z "${WHISPER_BIN_SRC}" || ! -f "${WHISPER_BIN_SRC}" ]]; then
    echo "Error: built whisper-cli binary not found in ${WHISPER_BUILD}" >&2
    exit 1
  fi

  WHISPER_SERVER_SRC="${WHISPER_BUILD}/bin/whisper-server"
  if [[ ! -f "${WHISPER_SERVER_SRC}" ]]; then
    WHISPER_SERVER_SRC="$(find "${WHISPER_BUILD}" -type f -name 'whisper-server' | head -n 1 || true)"
  fi
  if [[ -z "${WHISPER_SERVER_SRC}" || ! -f "${WHISPER_SERVER_SRC}" ]]; then
    echo "Error: built whisper-server binary not found in ${WHISPER_BUILD}" >&2
    exit 1
  fi

  WHISPER_DEST_DIR="${DEST_DIR}/whisper"
  mkdir -p "${WHISPER_DEST_DIR}"
  echo "==> Installing standalone whisper-server & whisper-cli (${ARCH}) into isolated bin/whisper/..."
  cp -f "${WHISPER_BIN_SRC}" "${WHISPER_DEST_DIR}/whisper-cli"
  cp -f "${WHISPER_SERVER_SRC}" "${WHISPER_DEST_DIR}/whisper-server"
  chmod +x "${WHISPER_DEST_DIR}/whisper-cli" "${WHISPER_DEST_DIR}/whisper-server"
  rm -rf "${WHISPER_BUILD}" "${WHISPER_EXTRACT}" "${WHISPER_TAR}"
fi

if [[ "${SKIP_IMAGE_ENGINE}" != "true" && "${ARCH}" == "arm64" ]]; then
  if [[ "${SD_OVERRIDDEN}" == "true" ]]; then
    SD_COMMIT="${SD_COMMIT:-$(read_lock_field "${LOCK_TARGET}" "sd" "commit")}"
    SD_RELEASE="${SD_RELEASE:-${SD_COMMIT:0:10}}"
    SD_URL="https://github.com/leejet/stable-diffusion.cpp/archive/${SD_COMMIT}.tar.gz"
    SD_EXPECTED_SHA="${SD_SHA256}"
    SD_UNVERIFIED="${ALLOW_UNVERIFIED}"
  else
    SD_RELEASE="$(read_lock_field "${LOCK_TARGET}" "sd" "release")"
    SD_COMMIT="$(read_lock_field "${LOCK_TARGET}" "sd" "commit")"
    SD_URL="$(read_lock_field "${LOCK_TARGET}" "sd" "url")"
    SD_EXPECTED_SHA="${SD_SHA256:-$(read_lock_field "${LOCK_TARGET}" "sd" "sha256")}"
    SD_UNVERIFIED="false"
  fi

  if [[ "${SD_GGML_OVERRIDDEN}" == "true" ]]; then
    SD_GGML_COMMIT="${SD_GGML_COMMIT:-$(read_lock_field "${LOCK_TARGET}" "sd-ggml" "commit")}"
    SD_GGML_URL="https://github.com/leejet/ggml/archive/${SD_GGML_COMMIT}.tar.gz"
    SD_GGML_EXPECTED_SHA="${SD_GGML_SHA256}"
    SD_GGML_UNVERIFIED="${ALLOW_UNVERIFIED}"
  else
    SD_GGML_COMMIT="$(read_lock_field "${LOCK_TARGET}" "sd-ggml" "commit")"
    SD_GGML_URL="$(read_lock_field "${LOCK_TARGET}" "sd-ggml" "url")"
    SD_GGML_EXPECTED_SHA="${SD_GGML_SHA256:-$(read_lock_field "${LOCK_TARGET}" "sd-ggml" "sha256")}"
    SD_GGML_UNVERIFIED="false"
  fi

  echo "==> Building standalone static macOS arm64 Metal sd-cli from leejet/stable-diffusion.cpp (${SD_RELEASE})..."
  if ! command -v cmake >/dev/null 2>&1; then
    echo "Error: cmake is required to build native macOS arm64 sd-cli. Install with 'brew install cmake'." >&2
    exit 1
  fi

  SD_TAR="${TMP_DIR}/sd-cpp.tar.gz"
  SD_GGML_TAR="${TMP_DIR}/sd-ggml.tar.gz"
  SD_EXTRACT="${TMP_DIR}/sd-src"
  SD_GGML_EXTRACT="${TMP_DIR}/sd-ggml-src"
  SD_BUILD="${TMP_DIR}/sd-build"
  mkdir -p "${SD_EXTRACT}" "${SD_GGML_EXTRACT}"
  download_archive "${LOCK_TARGET}/sd" "${SD_URL}" "${SD_TAR}" "${SD_EXPECTED_SHA}" "${SD_UNVERIFIED}"
  download_archive "${LOCK_TARGET}/sd-ggml" "${SD_GGML_URL}" "${SD_GGML_TAR}" "${SD_GGML_EXPECTED_SHA}" "${SD_GGML_UNVERIFIED}"
  tar -xzf "${SD_TAR}" -C "${SD_EXTRACT}"
  tar -xzf "${SD_GGML_TAR}" -C "${SD_GGML_EXTRACT}"

  SD_SRC_DIR="${SD_EXTRACT}/stable-diffusion.cpp-${SD_COMMIT}"
  if [[ ! -f "${SD_SRC_DIR}/CMakeLists.txt" ]]; then
    SD_CMAKE="$(find "${SD_EXTRACT}" -mindepth 1 -maxdepth 2 -type f -name 'CMakeLists.txt' | head -n 1 || true)"
    if [[ -n "${SD_CMAKE}" ]]; then
      SD_SRC_DIR="$(dirname "${SD_CMAKE}")"
    fi
  fi
  if [[ -z "${SD_SRC_DIR}" || ! -f "${SD_SRC_DIR}/CMakeLists.txt" ]]; then
    echo "Error: CMakeLists.txt not found inside extracted stable-diffusion.cpp archive" >&2
    exit 1
  fi

  SD_GGML_SRC_DIR="${SD_GGML_EXTRACT}/ggml-${SD_GGML_COMMIT}"
  if [[ ! -f "${SD_GGML_SRC_DIR}/CMakeLists.txt" ]]; then
    SD_GGML_CMAKE="$(find "${SD_GGML_EXTRACT}" -mindepth 1 -maxdepth 2 -type f -name 'CMakeLists.txt' | head -n 1 || true)"
    if [[ -n "${SD_GGML_CMAKE}" ]]; then
      SD_GGML_SRC_DIR="$(dirname "${SD_GGML_CMAKE}")"
    fi
  fi
  if [[ -z "${SD_GGML_SRC_DIR}" || ! -f "${SD_GGML_SRC_DIR}/CMakeLists.txt" ]]; then
    echo "Error: CMakeLists.txt not found inside extracted leejet/ggml archive" >&2
    exit 1
  fi

  rm -rf "${SD_SRC_DIR}/ggml"
  mv "${SD_GGML_SRC_DIR}" "${SD_SRC_DIR}/ggml"

  NCPU="$(sysctl -n hw.ncpu 2>/dev/null || echo 4)"
  export MACOSX_DEPLOYMENT_TARGET="13.3"
  cmake -S "${SD_SRC_DIR}" -B "${SD_BUILD}" \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_OSX_ARCHITECTURES=arm64 \
    -DCMAKE_OSX_DEPLOYMENT_TARGET=13.3 \
    -DBUILD_SHARED_LIBS=OFF \
    -DSD_BUILD_SHARED_LIBS=OFF \
    -DSD_BUILD_SHARED_GGML_LIB=OFF \
    -DSD_METAL=ON \
    -DGGML_METAL=ON \
    -DGGML_METAL_EMBED_LIBRARY=ON \
    -DGGML_METAL_MACOSX_VERSION_MIN=13.3 \
    -DGGML_NATIVE=OFF \
    -DGGML_OPENMP=OFF \
    -DGGML_CCACHE=OFF \
    -DSD_WEBP=OFF \
    -DSD_WEBM=OFF \
    -DSD_SERVER_BUILD_FRONTEND=OFF
  cmake --build "${SD_BUILD}" --config Release --target sd-cli sd-server --parallel "${NCPU}"

  SD_BIN_SRC="${SD_BUILD}/bin/sd-cli"
  if [[ ! -f "${SD_BIN_SRC}" ]]; then
    SD_BIN_SRC="$(find "${SD_BUILD}" -type f -name 'sd-cli' | head -n 1 || true)"
  fi
  if [[ -z "${SD_BIN_SRC}" || ! -f "${SD_BIN_SRC}" ]]; then
    echo "Error: built sd-cli binary not found in ${SD_BUILD}" >&2
    exit 1
  fi

  SD_SERVER_SRC="${SD_BUILD}/bin/sd-server"
  if [[ ! -f "${SD_SERVER_SRC}" ]]; then
    SD_SERVER_SRC="$(find "${SD_BUILD}" -type f -name 'sd-server' | head -n 1 || true)"
  fi
  if [[ -z "${SD_SERVER_SRC}" || ! -f "${SD_SERVER_SRC}" ]]; then
    echo "Error: built sd-server binary not found in ${SD_BUILD}" >&2
    exit 1
  fi

  SD_DEST_DIR="${DEST_DIR}/sd"
  mkdir -p "${SD_DEST_DIR}"
  echo "==> Installing standalone static sd-server & sd-cli (arm64 Metal) into isolated bin/sd/..."
  cp -f "${SD_BIN_SRC}" "${SD_DEST_DIR}/sd-cli"
  cp -f "${SD_SERVER_SRC}" "${SD_DEST_DIR}/sd-server"
  chmod +x "${SD_DEST_DIR}/sd-cli" "${SD_DEST_DIR}/sd-server"
  rm -rf "${SD_BUILD}" "${SD_EXTRACT}" "${SD_GGML_EXTRACT}" "${SD_TAR}" "${SD_GGML_TAR}"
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
if [[ "${SKIP_WHISPER_ENGINE}" != "true" ]]; then
  [[ -x "${DEST_DIR}/whisper/whisper-cli" ]] || MISSING+=("whisper/whisper-cli")
  [[ -x "${DEST_DIR}/whisper/whisper-server" ]] || MISSING+=("whisper/whisper-server")
fi
if [[ "${ARCH}" == "arm64" && "${SKIP_IMAGE_ENGINE}" != "true" ]]; then
  [[ -x "${DEST_DIR}/sd/sd-cli" ]] || MISSING+=("sd/sd-cli")
  [[ -x "${DEST_DIR}/sd/sd-server" ]] || MISSING+=("sd/sd-server")
fi

if [[ ${#MISSING[@]} -gt 0 ]]; then
  echo "Error: sidecar verification failed. Missing in ${DEST_DIR}: ${MISSING[*]}" >&2
  exit 1
fi

STRAY_SYMLINKS="$(find "${DEST_DIR}" -type l -name '*.dylib' || true)"
if [[ -n "${STRAY_SYMLINKS}" ]]; then
  echo "Error: unexpected .dylib symlinks in ${DEST_DIR} (must be dereferenced regular files):" >&2
  echo "${STRAY_SYMLINKS}" >&2
  exit 1
fi

EXPECTED_MACHO="arm64"
[[ "${ARCH}" == "x64" ]] && EXPECTED_MACHO="x86_64"
if command -v lipo >/dev/null 2>&1; then
  VERIFY_BINS=("${DEST_DIR}/llama-server" "${DEST_DIR}/piper")
  if [[ "${SKIP_WHISPER_ENGINE}" != "true" ]]; then
    VERIFY_BINS+=("${DEST_DIR}/whisper/whisper-cli" "${DEST_DIR}/whisper/whisper-server")
  fi
  if [[ "${ARCH}" == "arm64" && "${SKIP_IMAGE_ENGINE}" != "true" ]]; then
    VERIFY_BINS+=("${DEST_DIR}/sd/sd-cli" "${DEST_DIR}/sd/sd-server")
  fi
  for bin_tool in "${VERIFY_BINS[@]}"; do
    if is_macho_file "${bin_tool}"; then
      FOUND_ARCHS="$(lipo -archs "${bin_tool}" | tr '\n' ' ' | sed 's/^[[:space:]]*//;s/[[:space:]]*$//')"
      if [[ "${FOUND_ARCHS}" != "${EXPECTED_MACHO}" ]]; then
        echo "Error: $(basename "${bin_tool}") must contain only '${EXPECTED_MACHO}' slice (found: '${FOUND_ARCHS}')" >&2
        exit 1
      fi
    fi
  done
fi

if [[ "$(uname -s)" == "Darwin" && "$(uname -m)" == "${EXPECTED_MACHO}" ]]; then
  # Run all entrypoints WITHOUT DYLD_LIBRARY_PATH to prove @rpath works natively (even under Hardened Runtime)
  env -u DYLD_LIBRARY_PATH -u DYLD_FALLBACK_LIBRARY_PATH "${DEST_DIR}/llama-server" --version >/dev/null
  env -u DYLD_LIBRARY_PATH -u DYLD_FALLBACK_LIBRARY_PATH "${DEST_DIR}/piper" --help >/dev/null 2>&1
  verify_macho_deps_allowlist "${DEST_DIR}/llama-server" "true"
  verify_macho_deps_allowlist "${DEST_DIR}/piper" "true"

  while IFS= read -r -d '' dylib_file; do
    verify_macho_deps_allowlist "${dylib_file}" "true"
  done < <(find "${DEST_DIR}" -type f -name '*.dylib' -print0)

  if [[ "${SKIP_WHISPER_ENGINE}" != "true" ]]; then
    env -u DYLD_LIBRARY_PATH -u DYLD_FALLBACK_LIBRARY_PATH "${DEST_DIR}/whisper/whisper-cli" --help >/dev/null 2>&1
    verify_macho_deps_allowlist "${DEST_DIR}/whisper/whisper-cli" "false"
    env -u DYLD_LIBRARY_PATH -u DYLD_FALLBACK_LIBRARY_PATH "${DEST_DIR}/whisper/whisper-server" --help >/dev/null 2>&1
    verify_macho_deps_allowlist "${DEST_DIR}/whisper/whisper-server" "false"
  fi
  if [[ "${ARCH}" == "arm64" && "${SKIP_IMAGE_ENGINE}" != "true" ]]; then
    env -u DYLD_LIBRARY_PATH -u DYLD_FALLBACK_LIBRARY_PATH "${DEST_DIR}/sd/sd-cli" --help >/dev/null 2>&1
    verify_macho_deps_allowlist "${DEST_DIR}/sd/sd-cli" "false"
    env -u DYLD_LIBRARY_PATH -u DYLD_FALLBACK_LIBRARY_PATH "${DEST_DIR}/sd/sd-server" --help >/dev/null 2>&1
    verify_macho_deps_allowlist "${DEST_DIR}/sd/sd-server" "false"
  fi
fi

echo "==> macOS (${ARCH}) sidecars verified and ready in ${DEST_DIR}"
ls -lh "${DEST_DIR}"
