pub mod job_object;
pub mod slot_limiter;

pub use slot_limiter::{SlotLimiter, SlotPermit};

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use rand::RngCore;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use sysinfo::System;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::error::{describe_windows_exit_code, AppError};
use crate::hardware::cuda_pack::inspect_cuda_pack;
use crate::hardware::{
    compute_smart_oom_fallback, probe_hardware_async, GpuAdapterInfo, GpuVendor,
};
use crate::paths::{to_short_path_if_non_ascii, AppPaths};

use self::job_object::{configure_hidden_command, JobGuard};

const MAX_LOG_LINES: usize = 200;
const BASE_STARTUP_TIMEOUT_SECS: u64 = 90;
const MAX_STARTUP_LOADING_SECS: u64 = 300;
const LOG_DRAIN_TIMEOUT_MS: u64 = 500;
const MAX_PORT_BIND_RETRIES: usize = 2;
const MAX_AUTO_OOM_RETRIES: u8 = 3;
const CAPABILITY_PROBE_TIMEOUT_SECS: u64 = 10;
const CAPABILITY_PROBE_MAX_ATTEMPTS: usize = 2;
const READINESS_METADATA_TIMEOUT_SECS: u64 = 2;
const DEVICE_PROBE_TIMEOUT_SECS: u64 = 5;
/// Minimum safe per-slot context budget in tokens when dividing a unified KV buffer
/// across multiple concurrent `llama-server` slots (`-np > 1 --kv-unified`).
pub const MIN_PER_SLOT_CTX_TOKENS: u32 = 1024;

const LEGACY_FALLBACK_CAPABILITIES: BinaryCapabilities = BinaryCapabilities {
    flash_attn_style: FlashAttnStyle::BareFlag,
    supports_cache_ram: false,
    supports_fit: false,
    supports_cache_reuse: false,
    supports_kv_unified: false,
    supports_list_devices: false,
    supports_device: false,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlashAttnStyle {
    /// Modern llama.cpp CLI: `--flash-attn on` (requires explicit `[on|off|auto]` value).
    ValueArg,
    /// Legacy llama.cpp CLI (e.g., b4890): bare boolean `--flash-attn`.
    BareFlag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BinaryCapabilities {
    pub flash_attn_style: FlashAttnStyle,
    pub supports_cache_ram: bool,
    pub supports_fit: bool,
    pub supports_cache_reuse: bool,
    pub supports_kv_unified: bool,
    pub supports_list_devices: bool,
    pub supports_device: bool,
}

/// A compute device reported by `llama-server --list-devices`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbedLlamaDevice {
    /// Backend-native device identifier passed to `--device` (e.g. `"Vulkan1"`, `"CUDA0"`).
    pub id: String,
    /// Normalized lowercase backend name (`"vulkan"`, `"cuda"`, `"metal"`, etc.).
    pub backend: String,
    /// Zero-based device ordinal parsed from the identifier suffix (0 when omitted, e.g. `Metal`).
    pub ordinal: usize,
    /// Human-readable adapter name reported by `llama-server`.
    pub name: String,
    /// Total VRAM in MiB when reported by `llama-server`.
    pub vram_total_mb: Option<u64>,
    /// Free VRAM in MiB when reported by `llama-server`.
    pub vram_free_mb: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarLaunchConfig {
    pub model_profile_id: String,
    pub model_name: String,
    pub model_path: String,
    pub ctx_size: u32,
    pub n_gpu_layers: u32,
    pub threads: u32,
    pub flash_attn: bool,
    pub kv_cache_type: String,
    pub lora_path: Option<String>,
    pub lora_scale: Option<f32>,
    pub mmproj_path: Option<String>,
    pub chat_template: Option<String>,
    pub backend: String, // "cuda" | "vulkan" | "metal" | "cpu"
    pub enable_embeddings: bool,
    pub binary_override: Option<String>,
    #[serde(default)]
    pub no_mmap: bool,
    #[serde(default)]
    pub gpu_device_index: Option<usize>,
    /// Backend-native device identifier resolved from `llama-server --list-devices`
    /// (e.g. `"Vulkan1"`, `"CUDA0"`), passed via `--device <id>` when supported.
    #[serde(default)]
    pub resolved_device_id: Option<String>,
    /// Backend-filtered GPU ordinal used as fallback for `CUDA_VISIBLE_DEVICES` /
    /// `GGML_VK_VISIBLE_DEVICES` when `--list-devices` / `--device` is unavailable or unmatched.
    #[serde(default)]
    pub backend_device_index: Option<usize>,
    #[serde(default)]
    pub cache_ram_mb: Option<u32>,
    /// When true and supported by `llama-server`, omits `-ngl` and passes `--fit on`
    /// so `llama.cpp` automatically computes the exact safe GPU layer split (accounting
    /// for weights, KV cache, hybrid SSM/DeltaNet `rs cache`, and Vulkan/CUDA scratchpad).
    #[serde(default)]
    pub auto_fit: bool,
    /// Optional `--fit-target` VRAM headroom in MiB (default 1024; bumped to 1536 for mmproj/OOM retry).
    #[serde(default)]
    pub fit_target_mb: Option<u32>,
    /// When true alongside `auto_fit`, also lets `--fit` adjust context size via `--fit-ctx`.
    #[serde(default)]
    pub fit_auto_ctx: bool,
    /// Inspected GGUF `*.block_count` so OOM fallbacks step down accurately by real layer count.
    #[serde(default)]
    pub model_block_count: Option<u32>,
    /// Prompt-processing thread count (`-tb`).
    #[serde(default)]
    pub threads_batch: Option<u32>,
    /// Logical prompt batch size (`-b`), clamped to `ctx_size`.
    #[serde(default)]
    pub batch_size: Option<u32>,
    /// Physical micro-batch size (`-ub`), clamped to `batch_size`.
    #[serde(default)]
    pub ubatch_size: Option<u32>,
    /// Concurrent server slot count (`-np`).
    #[serde(default)]
    pub parallel_slots: Option<u32>,
    /// Prefix cache reuse minimum token threshold (`--cache-reuse`) when supported by binary.
    #[serde(default)]
    pub cache_reuse_tokens: Option<u32>,
}

impl SidecarLaunchConfig {
    /// Returns the effective `-np` slot count clamped to safe backend/context limits.
    /// Shared by `build_sidecar_command` and `LocalApiServer`'s `SlotLimiter` so proxy
    /// backpressure always matches the active `llama-server` slot capacity.
    pub fn effective_parallel_slots(&self) -> u32 {
        if self.backend == "cpu" || self.ctx_size.max(512) < 2_048 {
            return 1;
        }
        self.parallel_slots.unwrap_or(1).clamp(1, 4)
    }

    /// Returns the effective `-np` slot count further gated on `llama-server` capabilities.
    /// When `parallel_slots > 1`, `--kv-unified` is mandatory so `llama-server` does not
    /// silently divide `n_ctx` across slots (`n_ctx_seq = n_ctx / n_seq_max`); binaries that
    /// lack `--kv-unified` are forced down to a single slot (`-np 1`).
    pub fn effective_parallel_slots_for_capabilities(
        &self,
        capabilities: BinaryCapabilities,
    ) -> u32 {
        let base = self.effective_parallel_slots();
        if base > 1 && !capabilities.supports_kv_unified {
            1
        } else {
            base
        }
    }

    /// Returns the safe per-slot context budget in tokens when multi-slot concurrency
    /// is active.
    ///
    /// When `effective_parallel_slots() == 1`, returns 100% of `ctx_size` so single-slot
    /// GPU and CPU configurations keep their full prompt budget. When multiple slots share
    /// a single `--kv-unified` KV buffer (`effective_parallel_slots() > 1`), divides
    /// `ctx_size` by the slot count with a `MIN_PER_SLOT_CTX_TOKENS` floor (capped at
    /// `ctx_size` so small contexts never inflate).
    pub fn effective_per_slot_ctx_size(&self) -> u32 {
        let slots = self.effective_parallel_slots();
        if slots <= 1 {
            return self.ctx_size;
        }
        (self.ctx_size / slots)
            .max(MIN_PER_SLOT_CTX_TOKENS)
            .min(self.ctx_size)
    }

    /// Returns the safe context budget for an inference request based on whether
    /// multi-slot concurrency is enabled or currently active (e.g., Local API Server
    /// running or another inference request already in flight).
    ///
    /// With `--kv-unified`, `llama-server` dynamically lets a single active slot use
    /// 100% of the unified KV pool. Solo desktop chat therefore keeps the full
    /// `ctx_size`, while concurrent multi-client / API+chat requests get the safe
    /// per-slot split from `effective_per_slot_ctx_size()`.
    pub fn effective_ctx_size_for_request(&self, concurrent_active: bool) -> u32 {
        if !concurrent_active {
            return self.ctx_size;
        }
        self.effective_per_slot_ctx_size()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarStatus {
    pub running: bool,
    pub ready: bool,
    pub pid: Option<u32>,
    pub port: Option<u16>,
    pub backend: Option<String>,
    pub active_backend_verified: Option<String>,
    pub binary_found: bool,
    pub binary_path: Option<String>,
    pub model_profile_id: Option<String>,
    pub model_name: Option<String>,
    pub n_gpu_layers: Option<u32>,
    pub ctx_size: Option<u32>,
    pub kv_cache_type: Option<String>,
    pub lora_active: bool,
    pub mmproj_active: bool,
    pub last_error: Option<String>,
    pub oom_detected: bool,
    pub suggested_oom_ngl: Option<u32>,
    pub suggested_oom_ctx: Option<u32>,
    #[serde(default)]
    pub auto_adjusted_note_fa: Option<String>,
    #[serde(default)]
    pub auto_adjusted_note_en: Option<String>,
    pub recent_logs: Vec<String>,
}

struct RunningSidecar {
    child: Child,
    _job: JobGuard,
    port: u16,
    api_key: String,
    binary_path: PathBuf,
    config: SidecarLaunchConfig,
    ready: bool,
    log_handles: Vec<JoinHandle<()>>,
}

#[derive(Default)]
struct LogState {
    lines: VecDeque<String>,
    oom_detected: bool,
    last_error: Option<String>,
    verified_backend: Option<String>,
    last_config: Option<SidecarLaunchConfig>,
    auto_adjusted_note_fa: Option<String>,
    auto_adjusted_note_en: Option<String>,
}

#[derive(Debug)]
enum StartAttemptError {
    AddressInUse(String),
    VramOom(String),
    Fatal(AppError),
}

/// Computes the `--fit-target` headroom in MiB for OOM recovery step 1,
/// never shrinking an already-elevated headroom (e.g. from `mmproj` VRAM reservation).
fn next_oom_step1_fit_target_mb(current: Option<u32>) -> u32 {
    current.unwrap_or(1024).max(1536)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoAdjustmentKind {
    AutoFit,
    HybridOffload { n_gpu_layers: u32 },
    CpuSwitch,
    CpuSafeFallback,
}

impl AutoAdjustmentKind {
    fn format_note(self, effective_ctx: u32) -> (String, String) {
        match self {
            Self::AutoFit => (
                format!(
                    "برای جلوگیری از سرریز VRAM، مدل به صورت خودکار با تنظیم هوشمند حافظه گرافیکی (Auto-Fit، حافظه KV فشرده q8_0 و زمینه {effective_ctx}) بارگذاری شد."
                ),
                format!(
                    "VRAM was tight, so FYBY automatically re-fitted GPU layers (Auto-Fit, q8_0 KV cache, {effective_ctx} ctx) to load the model safely."
                ),
            ),
            Self::HybridOffload { n_gpu_layers } => (
                format!(
                    "برای جلوگیری از سرریز VRAM، مدل به صورت خودکار با بارگذاری ترکیبی ({n_gpu_layers} لایه روی GPU، حافظه KV فشرده q8_0 و زمینه {effective_ctx}) اجرا شد."
                ),
                format!(
                    "VRAM was tight, so FYBY automatically fell back to hybrid offload ({n_gpu_layers} GPU layers, q8_0 KV cache, {effective_ctx} ctx)."
                ),
            ),
            Self::CpuSwitch => (
                format!(
                    "به دلیل محدودیت VRAM کارت گرافیک، مدل به صورت خودکار روی پردازنده (CPU، زمینه {effective_ctx}) بارگذاری شد."
                ),
                format!(
                    "GPU VRAM was insufficient for this model, so FYBY automatically switched to CPU mode ({effective_ctx} ctx)."
                ),
            ),
            Self::CpuSafeFallback => (
                format!(
                    "به دلیل ناکافی بودن VRAM، مدل به صورت خودکار در حالت ایمن پردازنده (CPU، زمینه {effective_ctx}) بارگذاری شد."
                ),
                format!(
                    "GPU VRAM could not fit this model, so FYBY automatically loaded it in safe CPU mode ({effective_ctx} ctx)."
                ),
            ),
        }
    }
}

struct InFlightStartGuard<'a> {
    slot: &'a std::sync::Mutex<Option<Arc<CancellationToken>>>,
    token: Arc<CancellationToken>,
}

impl Drop for InFlightStartGuard<'_> {
    fn drop(&mut self) {
        let mut guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref current) = *guard {
            if Arc::ptr_eq(current, &self.token) {
                *guard = None;
            }
        }
    }
}

/// Async hook invoked by `SidecarManager::start` before launching `llama-server`
/// (e.g., to evict a warm `sd-server` daemon and reclaim GPU VRAM).
pub type BeforeStartHook = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// Manages the lifecycle of `llama-server.exe` strictly as an isolated loopback
/// child process (`127.0.0.1`, OS-assigned ephemeral port, per-launch random
/// bearer `--api-key`, Windows Job Object kill-on-close, dedicated `no_proxy` HTTP client,
/// and serialized start/stop lifecycle lock).
pub struct SidecarManager {
    paths: AppPaths,
    local_http: Client,
    lifecycle_lock: Mutex<()>,
    restore_lock: Mutex<()>,
    in_flight_start: std::sync::Mutex<Option<Arc<CancellationToken>>>,
    before_start_hook: std::sync::Mutex<Option<BeforeStartHook>>,
    paused_for_vram: Mutex<Option<SidecarLaunchConfig>>,
    running: Mutex<Option<RunningSidecar>>,
    logs: Arc<Mutex<LogState>>,
    capabilities_cache: Mutex<HashMap<PathBuf, BinaryCapabilities>>,
    slot_limiter: Arc<SlotLimiter>,
    devices_cache: Mutex<HashMap<(PathBuf, String), Vec<ProbedLlamaDevice>>>,
    #[cfg(test)]
    test_endpoint_override: Mutex<Option<(String, String, SidecarLaunchConfig)>>,
}

impl SidecarManager {
    pub fn new(paths: AppPaths, local_http: Client) -> Self {
        Self {
            paths,
            local_http,
            lifecycle_lock: Mutex::new(()),
            restore_lock: Mutex::new(()),
            in_flight_start: std::sync::Mutex::new(None),
            before_start_hook: std::sync::Mutex::new(None),
            paused_for_vram: Mutex::new(None),
            running: Mutex::new(None),
            logs: Arc::new(Mutex::new(LogState::default())),
            capabilities_cache: Mutex::new(HashMap::new()),
            slot_limiter: Arc::new(SlotLimiter::new(1)),
            devices_cache: Mutex::new(HashMap::new()),
            #[cfg(test)]
            test_endpoint_override: Mutex::new(None),
        }
    }

    /// Returns the shared slot concurrency limiter used by both `LlamaCppProvider`
    /// and `LocalApiServer` so total concurrent inference requests never exceed
    /// `effective_parallel_slots()`.
    pub fn slot_limiter(&self) -> &Arc<SlotLimiter> {
        &self.slot_limiter
    }

    /// Registers an async callback executed before `SidecarManager::start` spawns `llama-server`,
    /// allowing `ImageSidecarManager` to stop any warm `sd-server` and release GPU VRAM first.
    pub fn set_before_start_hook(&self, hook: BeforeStartHook) {
        let mut slot = self
            .before_start_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *slot = Some(hook);
    }

    /// Returns the saved `SidecarLaunchConfig` if `llama-server` is currently paused for
    /// image-generation VRAM handoff.
    pub async fn paused_launch_config(&self) -> Option<SidecarLaunchConfig> {
        self.paused_for_vram.lock().await.clone()
    }

    /// Captures the active `SidecarLaunchConfig` (if `llama-server` is running), stops
    /// `llama-server` to free GPU VRAM for image generation, and remembers the config
    /// so it can be restored after `sd-server` idle eviction or when chat inference resumes.
    pub async fn pause_for_vram_handoff(&self) -> Result<Option<SidecarLaunchConfig>, AppError> {
        if let Some(prev) = self
            .in_flight_start
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            prev.cancel();
        }
        let _lifecycle = self.lifecycle_lock.lock().await;
        let captured = {
            let mut guard = self.running.lock().await;
            if let Some(ref mut proc_state) = *guard {
                if proc_state.child.try_wait().ok().flatten().is_none() {
                    Some(proc_state.config.clone())
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some(cfg) = captured {
            self.stop_locked().await?;
            *self.paused_for_vram.lock().await = Some(cfg.clone());
            crate::hardware::invalidate_hardware_cache();
            return Ok(Some(cfg));
        }
        Ok(None)
    }

    /// Restores a previously paused `llama-server` instance (from `pause_for_vram_handoff`)
    /// if `llama-server` is not currently running. Returns `Ok(true)` if restored.
    pub async fn restore_paused_if_needed(&self) -> Result<bool, AppError> {
        let _restore_guard = self.restore_lock.lock().await;
        {
            let mut guard = self.running.lock().await;
            if let Some(ref mut proc_state) = *guard {
                if proc_state.child.try_wait().ok().flatten().is_none() {
                    *self.paused_for_vram.lock().await = None;
                    return Ok(false);
                }
            }
        }
        let saved = self.paused_for_vram.lock().await.take();
        if let Some(cfg) = saved {
            self.start(cfg).await?;
            return Ok(true);
        }
        Ok(false)
    }

    #[cfg(test)]
    pub async fn set_test_endpoint(&self, endpoint: Option<(String, String, SidecarLaunchConfig)>) {
        if let Some((_, _, ref cfg)) = endpoint {
            self.slot_limiter
                .set_capacity(cfg.effective_parallel_slots() as usize);
        }
        let mut guard = self.test_endpoint_override.lock().await;
        *guard = endpoint;
    }

    /// Allocates an OS-assigned free loopback port on `127.0.0.1`.
    pub fn allocate_ephemeral_port() -> Result<u16, AppError> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        Ok(listener.local_addr()?.port())
    }

    /// Generates a fresh 256-bit cryptographically random per-launch bearer API key.
    pub fn generate_session_api_key() -> String {
        let mut bytes = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        hex::encode(bytes)
    }

    fn candidate_binary_names() -> &'static [&'static str] {
        if cfg!(windows) {
            &[
                "llama-server.exe",
                "llama-server-x86_64-pc-windows-msvc.exe",
            ]
        } else {
            &[
                "llama-server",
                "llama-server-aarch64-apple-darwin",
                "llama-server-x86_64-apple-darwin",
                "llama-server-x86_64-unknown-linux-gnu",
            ]
        }
    }

    /// Resolves `llama-server` for the default non-CUDA backend (`"metal"` on macOS, `"vulkan"` elsewhere).
    pub fn resolve_binary(&self, override_path: Option<&str>) -> Result<PathBuf, AppError> {
        let default_backend = if cfg!(target_os = "macos") {
            "metal"
        } else {
            "vulkan"
        };
        self.resolve_binary_for_backend(default_backend, override_path)
    }

    /// Backend-aware binary lookup:
    /// - `"cuda"` searches `cuda_dir()` first (then falls back to `bin_dir()` / `PATH`).
    /// - `"metal"`, `"vulkan"`, and `"cpu"` search `bin_dir()` / resources / `PATH` and NEVER `cuda_dir()`.
    pub fn resolve_binary_for_backend(
        &self,
        backend: &str,
        override_path: Option<&str>,
    ) -> Result<PathBuf, AppError> {
        let candidates = Self::candidate_binary_names();
        let explicit = override_path
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(Path::new);

        self.paths
            .find_binary_for_backend(candidates, backend, explicit)
            .ok_or_else(|| AppError::SidecarNotFound(candidates[0].to_string()))
    }

    async fn probe_binary_capabilities(&self, bin_path: &Path) -> BinaryCapabilities {
        self.probe_binary_capabilities_with_timeout(
            bin_path,
            Duration::from_secs(CAPABILITY_PROBE_TIMEOUT_SECS),
        )
        .await
    }

    async fn probe_binary_capabilities_with_timeout(
        &self,
        bin_path: &Path,
        timeout: Duration,
    ) -> BinaryCapabilities {
        {
            let cache = self.capabilities_cache.lock().await;
            if let Some(&caps) = cache.get(bin_path) {
                return caps;
            }
        }

        for attempt in 1..=CAPABILITY_PROBE_MAX_ATTEMPTS {
            let mut cmd = Command::new(bin_path);
            configure_hidden_command(&mut cmd);
            cmd.kill_on_drop(true);
            #[cfg(target_os = "macos")]
            if let Some(parent) = bin_path.parent() {
                prepend_macos_dyld_library_path(&mut cmd, parent);
            }
            cmd.arg("--help")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            match tokio::time::timeout(timeout, cmd.output()).await {
                Ok(Ok(output)) => {
                    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
                    if !output.stderr.is_empty() {
                        text.push('\n');
                        text.push_str(&String::from_utf8_lossy(&output.stderr));
                    }
                    if output.status.success() && !text.trim().is_empty() {
                        let caps = parse_binary_capabilities_from_help(&text);
                        let mut cache = self.capabilities_cache.lock().await;
                        cache.insert(bin_path.to_path_buf(), caps);
                        return caps;
                    }
                    tracing::warn!(
                        "Capability probe for {} exited cleanly={} with empty={} output; using uncached legacy fallback",
                        bin_path.display(),
                        output.status.success(),
                        text.trim().is_empty()
                    );
                    return LEGACY_FALLBACK_CAPABILITIES;
                }
                Ok(Err(err)) => {
                    tracing::warn!(
                        "Capability probe spawn failed for {} (attempt {attempt}/{CAPABILITY_PROBE_MAX_ATTEMPTS}): {err}",
                        bin_path.display()
                    );
                }
                Err(_) => {
                    tracing::warn!(
                        "Capability probe timed out after {}ms for {} (attempt {attempt}/{CAPABILITY_PROBE_MAX_ATTEMPTS})",
                        timeout.as_millis(),
                        bin_path.display()
                    );
                }
            }
        }

        LEGACY_FALLBACK_CAPABILITIES
    }

    async fn probe_llama_devices(
        &self,
        bin_path: &Path,
        backend: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<ProbedLlamaDevice>, AppError> {
        self.probe_llama_devices_with_timeout(
            bin_path,
            backend,
            Duration::from_secs(DEVICE_PROBE_TIMEOUT_SECS),
            cancel,
        )
        .await
    }

    async fn probe_llama_devices_with_timeout(
        &self,
        bin_path: &Path,
        backend: &str,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<Vec<ProbedLlamaDevice>, AppError> {
        if cancel.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let backend_key = backend.trim().to_ascii_lowercase();
        let cache_key = (bin_path.to_path_buf(), backend_key.clone());
        {
            let cache = self.devices_cache.lock().await;
            if let Some(devices) = cache.get(&cache_key) {
                return Ok(devices.clone());
            }
        }

        let mut cmd = Command::new(bin_path);
        configure_hidden_command(&mut cmd);
        cmd.kill_on_drop(true);
        #[cfg(target_os = "macos")]
        if let Some(parent) = bin_path.parent() {
            prepend_macos_dyld_library_path(&mut cmd, parent);
        }
        if backend_key == "cuda" {
            apply_cuda_runtime_env(&mut cmd, &self.paths, bin_path);
        }
        cmd.arg("--list-devices")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let probe_res = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(AppError::Cancelled),
            res = tokio::time::timeout(timeout, cmd.output()) => res,
        };

        match probe_res {
            Ok(Ok(output)) => {
                let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
                if !output.stderr.is_empty() {
                    text.push('\n');
                    text.push_str(&String::from_utf8_lossy(&output.stderr));
                }
                let devices = parse_list_devices_output(&text);
                if output.status.success() && !devices.is_empty() {
                    let mut cache = self.devices_cache.lock().await;
                    cache.insert(cache_key, devices.clone());
                    return Ok(devices);
                }
                tracing::warn!(
                    "Device probe for {} (backend={}) exited cleanly={} with {} devices; skipping cache",
                    bin_path.display(),
                    backend_key,
                    output.status.success(),
                    devices.len()
                );
                Ok(Vec::new())
            }
            Ok(Err(err)) => {
                tracing::warn!(
                    "Device probe spawn failed for {} (backend={}): {err}; skipping cache",
                    bin_path.display(),
                    backend_key
                );
                Ok(Vec::new())
            }
            Err(_) => {
                tracing::warn!(
                    "Device probe timed out after {}ms for {} (backend={}); skipping cache",
                    timeout.as_millis(),
                    bin_path.display(),
                    backend_key
                );
                Ok(Vec::new())
            }
        }
    }

    /// Starts `llama-server.exe` with the requested model & LoRA/mmproj profile.
    /// Serialized via `lifecycle_lock` + in-flight startup `CancellationToken` so overlapping
    /// calls cancel any earlier slow startup cleanly and never spawn duplicate processes or
    /// kill a healthy newer instance. Automatically recovers from startup VRAM OOM via a
    /// progressive ladder (tight `--fit on` → layer-aware partial offload → safe CPU fallback).
    pub async fn start(&self, config: SidecarLaunchConfig) -> Result<SidecarStatus, AppError> {
        self.start_with_adjustment_note(config, None).await
    }

    /// Starts `llama-server` like [`Self::start`], preserving an optional pre-launch
    /// bilingual adjustment notice (e.g. `mmproj` partial-offload VRAM clamp) in
    /// `SidecarStatus` unless superseded by an automatic startup OOM recovery notice.
    pub async fn start_with_adjustment_note(
        &self,
        config: SidecarLaunchConfig,
        initial_note: Option<(String, String)>,
    ) -> Result<SidecarStatus, AppError> {
        // Preempt any earlier in-flight start immediately so it exits wait_until_ready() and yields lifecycle_lock
        let my_cancel = Arc::new(CancellationToken::new());
        {
            let mut slot = self
                .in_flight_start
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(prev) = slot.replace(Arc::clone(&my_cancel)) {
                prev.cancel();
            }
        }
        let _in_flight_guard = InFlightStartGuard {
            slot: &self.in_flight_start,
            token: Arc::clone(&my_cancel),
        };

        let _lifecycle = self.lifecycle_lock.lock().await;

        if my_cancel.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        // Clear any pending VRAM-handoff auto-restore since we are explicitly starting a model.
        *self.paused_for_vram.lock().await = None;

        self.stop_locked().await?;

        // Evict any warm image-generation daemon (sd-server) before allocating VRAM for llama-server.
        let pre_start_hook = {
            self.before_start_hook
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        };
        if let Some(hook) = pre_start_hook {
            hook().await;
        }

        if my_cancel.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let model_path = PathBuf::from(&config.model_path);
        if !model_path.is_file() {
            return Err(AppError::ModelNotFound(config.model_path.clone()));
        }

        if let Some(ref lora) = config.lora_path {
            if !lora.trim().is_empty() && !Path::new(lora).is_file() {
                return Err(AppError::InvalidInput(format!(
                    "فایل LoRA یافت نشد: {lora}"
                )));
            }
        }

        if let Some(ref mmproj) = config.mmproj_path {
            if !mmproj.trim().is_empty() && !Path::new(mmproj).is_file() {
                return Err(AppError::InvalidInput(format!(
                    "فایل بینایی (mmproj) یافت نشد: {mmproj}"
                )));
            }
        }

        let cache_ram_mb = config
            .cache_ram_mb
            .map(|mb| mb.clamp(512, 2048))
            .unwrap_or_else(detect_conservative_cache_ram_mb);

        let mut active_cfg = config;
        let mut port_retries: usize = 0;
        let mut oom_recoveries: u8 = 0;
        let mut adjustment_kind: Option<AutoAdjustmentKind> = None;

        loop {
            if my_cancel.is_cancelled() {
                return Err(AppError::Cancelled);
            }

            let bin_path = self.resolve_binary_for_backend(
                &active_cfg.backend,
                active_cfg.binary_override.as_deref(),
            )?;
            let capabilities = self.probe_binary_capabilities(&bin_path).await;
            // Normalize `parallel_slots` against binary capabilities so `RunningSidecar.config`
            // (consumed by `LocalApiServer`'s `SlotLimiter`) matches the exact `-np` passed below.
            active_cfg.parallel_slots =
                Some(active_cfg.effective_parallel_slots_for_capabilities(capabilities));

            if active_cfg.backend == "cpu" {
                active_cfg.resolved_device_id = None;
                active_cfg.backend_device_index = None;
            } else if let Some(gpu_idx) = active_cfg.gpu_device_index {
                let hw = probe_hardware_async(&self.paths).await?;
                let filtered_idx =
                    compute_backend_filtered_device_index(&hw.gpus, gpu_idx, &active_cfg.backend);
                active_cfg.backend_device_index = filtered_idx;
                if capabilities.supports_list_devices
                    && capabilities.supports_device
                    && active_cfg.resolved_device_id.is_none()
                {
                    let probed = self
                        .probe_llama_devices(&bin_path, &active_cfg.backend, &my_cancel)
                        .await?;
                    active_cfg.resolved_device_id =
                        resolve_llama_device_id(&hw.gpus, gpu_idx, &active_cfg.backend, &probed);
                }
                if active_cfg.resolved_device_id.is_none()
                    && filtered_idx.is_none()
                    && !hw.gpus.is_empty()
                {
                    tracing::warn!(
                        "Selected GPU index {} is incompatible with backend '{}'; skipping env GPU pinning",
                        gpu_idx,
                        active_cfg.backend
                    );
                    active_cfg.gpu_device_index = None;
                }
            }

            let port = Self::allocate_ephemeral_port()?;
            let api_key = Self::generate_session_api_key();

            {
                let mut logs = self.logs.lock().await;
                logs.lines.clear();
                logs.oom_detected = false;
                logs.last_error = None;
                logs.verified_backend = None;
                logs.auto_adjusted_note_fa = None;
                logs.auto_adjusted_note_en = None;
                logs.last_config = Some(active_cfg.clone());
            }

            let mut cmd = build_sidecar_command(
                &bin_path,
                &self.paths,
                &active_cfg,
                port,
                &api_key,
                capabilities,
                cache_ram_mb,
            );
            cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

            let job = JobGuard::new()?;
            let mut child = cmd.spawn().map_err(|e| format_spawn_error(&bin_path, e))?;

            // Immediately bind child to Win32 Job Object (JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
            job.assign_child(&child)?;

            let mut log_handles = Vec::new();
            if let Some(stderr) = child.stderr.take() {
                log_handles.push(spawn_log_reader(stderr, Arc::clone(&self.logs)));
            }
            if let Some(stdout) = child.stdout.take() {
                log_handles.push(spawn_log_reader(stdout, Arc::clone(&self.logs)));
            }

            {
                let mut guard = self.running.lock().await;
                *guard = Some(RunningSidecar {
                    child,
                    _job: job,
                    port,
                    api_key: api_key.clone(),
                    binary_path: bin_path.clone(),
                    config: active_cfg.clone(),
                    ready: false,
                    log_handles,
                });
            }

            match self
                .wait_until_ready_locked(port, &api_key, &my_cancel)
                .await
            {
                Ok(reported_ctx) => {
                    let prev_ctx = active_cfg.ctx_size;
                    if let Some(fitted_ctx) = reported_ctx {
                        active_cfg.ctx_size = fitted_ctx;
                        if fitted_ctx != prev_ctx {
                            tracing::info!(
                                "Synced effective llama-server context length: configured={prev_ctx}, active={fitted_ctx}"
                            );
                        }
                    }

                    {
                        let mut logs = self.logs.lock().await;
                        if let Some(fitted_ctx) = reported_ctx {
                            if fitted_ctx != prev_ctx {
                                if logs.lines.len() >= MAX_LOG_LINES {
                                    logs.lines.pop_front();
                                }
                                logs.lines.push_back(format!(
                                    "[fyby] synced fitted context length: n_ctx={fitted_ctx} (configured={prev_ctx})"
                                ));
                            }
                        }
                        logs.last_config = Some(active_cfg.clone());
                        if let Some(kind) = adjustment_kind {
                            let (fa, en) = kind.format_note(active_cfg.ctx_size);
                            logs.auto_adjusted_note_fa = Some(fa);
                            logs.auto_adjusted_note_en = Some(en);
                        } else if let Some((fa, en)) = initial_note {
                            logs.auto_adjusted_note_fa = Some(fa);
                            logs.auto_adjusted_note_en = Some(en);
                        }
                    }

                    self.slot_limiter
                        .set_capacity(active_cfg.effective_parallel_slots() as usize);
                    let mut guard = self.running.lock().await;
                    if let Some(ref mut proc_state) = *guard {
                        proc_state.config.ctx_size = active_cfg.ctx_size;
                        proc_state.ready = true;
                    }
                    drop(guard);
                    return Ok(self
                        .status_with_override(active_cfg.binary_override.as_deref())
                        .await);
                }
                Err(StartAttemptError::AddressInUse(detail))
                    if port_retries < MAX_PORT_BIND_RETRIES =>
                {
                    port_retries += 1;
                    tracing::warn!(
                        "Port {port} collision on llama-server startup attempt {port_retries}, retrying with fresh ephemeral port: {detail}"
                    );
                    let _ = self.stop_locked().await;
                    continue;
                }
                Err(StartAttemptError::AddressInUse(detail)) => {
                    let _ = self.stop_locked().await;
                    return Err(AppError::SidecarStartFailed(format!(
                        "پورت محلی پس از چند تلاش آزاد نبود (address already in use): {detail}"
                    )));
                }
                Err(StartAttemptError::VramOom(detail)) => {
                    let _ = self.stop_locked().await;
                    if oom_recoveries < MAX_AUTO_OOM_RETRIES && active_cfg.backend != "cpu" {
                        oom_recoveries += 1;
                        // Step down batch/ubatch and parallel slots on any OOM recovery retry
                        active_cfg.parallel_slots = Some(1);
                        active_cfg.batch_size = Some(
                            active_cfg
                                .batch_size
                                .unwrap_or(512)
                                .min(512)
                                .min(active_cfg.ctx_size.max(512)),
                        );
                        active_cfg.ubatch_size = Some(
                            active_cfg
                                .ubatch_size
                                .unwrap_or(256)
                                .min(256)
                                .min(active_cfg.ctx_size.max(512)),
                        );
                        let can_tighten_fit = capabilities.supports_fit
                            && (!active_cfg.auto_fit
                                || !active_cfg.fit_auto_ctx
                                || active_cfg.fit_target_mb.unwrap_or(1024) < 1536
                                || active_cfg.kv_cache_type == "f16");
                        if oom_recoveries == 1 && can_tighten_fit {
                            let safe_ctx = active_cfg.ctx_size.clamp(512, 4096);
                            let tightened_fit_target =
                                next_oom_step1_fit_target_mb(active_cfg.fit_target_mb);
                            active_cfg.auto_fit = true;
                            active_cfg.fit_auto_ctx = true;
                            active_cfg.fit_target_mb = Some(tightened_fit_target);
                            active_cfg.ctx_size = safe_ctx;
                            active_cfg.kv_cache_type = "q8_0".to_string();
                            active_cfg.flash_attn = true;
                            tracing::warn!(
                                "Startup VRAM OOM detected; retrying automatically with --fit on --fit-target {tightened_fit_target} --fit-ctx {safe_ctx} and q8_0 KV cache"
                            );
                            adjustment_kind = Some(AutoAdjustmentKind::AutoFit);
                            continue;
                        } else if oom_recoveries <= 2
                            && (active_cfg.auto_fit || active_cfg.n_gpu_layers > 0)
                        {
                            let base_ngl = if active_cfg.auto_fit || active_cfg.n_gpu_layers >= 999
                            {
                                active_cfg.model_block_count.unwrap_or(48)
                            } else {
                                active_cfg.n_gpu_layers
                            };
                            let (next_ngl, next_ctx, next_kv) = compute_smart_oom_fallback(
                                base_ngl,
                                active_cfg.ctx_size,
                                active_cfg.model_block_count,
                            );
                            active_cfg.auto_fit = false;
                            active_cfg.fit_auto_ctx = false;
                            active_cfg.n_gpu_layers = next_ngl;
                            active_cfg.ctx_size = next_ctx.clamp(512, 4096);
                            if next_ngl == 0 {
                                active_cfg.backend = "cpu".to_string();
                                active_cfg.flash_attn = false;
                                active_cfg.kv_cache_type = "f16".to_string();
                                adjustment_kind = Some(AutoAdjustmentKind::CpuSwitch);
                            } else {
                                active_cfg.flash_attn = true;
                                active_cfg.kv_cache_type = next_kv;
                                adjustment_kind = Some(AutoAdjustmentKind::HybridOffload {
                                    n_gpu_layers: next_ngl,
                                });
                            }
                            tracing::warn!(
                                "Startup VRAM OOM recovery step {oom_recoveries}: retrying with backend={}, ngl={}, ctx={}",
                                active_cfg.backend,
                                active_cfg.n_gpu_layers,
                                active_cfg.ctx_size
                            );
                            continue;
                        } else {
                            active_cfg.backend = "cpu".to_string();
                            active_cfg.auto_fit = false;
                            active_cfg.fit_auto_ctx = false;
                            active_cfg.n_gpu_layers = 0;
                            active_cfg.flash_attn = false;
                            active_cfg.kv_cache_type = "f16".to_string();
                            active_cfg.ctx_size = active_cfg.ctx_size.clamp(512, 4096);
                            tracing::warn!(
                                "Startup VRAM OOM final recovery step: falling back to safe CPU mode (ctx={})",
                                active_cfg.ctx_size
                            );
                            adjustment_kind = Some(AutoAdjustmentKind::CpuSafeFallback);
                            continue;
                        }
                    }

                    let (ngl, ctx, _) = compute_smart_oom_fallback(
                        active_cfg.n_gpu_layers,
                        active_cfg.ctx_size,
                        active_cfg.model_block_count,
                    );
                    return Err(AppError::VramOom {
                        detail,
                        suggested_ngl: Some(ngl),
                        suggested_ctx: Some(ctx),
                    });
                }
                Err(StartAttemptError::Fatal(err)) => {
                    let _ = self.stop_locked().await;
                    return Err(err);
                }
            }
        }
    }

    async fn wait_until_ready_locked(
        &self,
        port: u16,
        api_key: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<u32>, StartAttemptError> {
        let health_url = format!("http://127.0.0.1:{port}/health");
        let started = tokio::time::Instant::now();
        let mut deadline = started + Duration::from_secs(BASE_STARTUP_TIMEOUT_SECS);
        let hard_deadline = started + Duration::from_secs(MAX_STARTUP_LOADING_SECS);
        let mut saw_loading_503 = false;

        while tokio::time::Instant::now() < deadline {
            if cancel.is_cancelled() {
                let _ = self.stop_locked().await;
                return Err(StartAttemptError::Fatal(AppError::Cancelled));
            }

            // Check if process crashed prematurely
            let exited_info = {
                let mut guard = self.running.lock().await;
                if let Some(ref mut proc_state) = *guard {
                    if let Ok(Some(exit_status)) = proc_state.child.try_wait() {
                        let handles = std::mem::take(&mut proc_state.log_handles);
                        *guard = None;
                        Some((exit_status, handles))
                    } else {
                        None
                    }
                } else {
                    return Err(StartAttemptError::Fatal(AppError::SidecarNotRunning));
                }
            };

            if let Some((exit_status, log_handles)) = exited_info {
                // Allow stdout/stderr reader tasks up to 500ms to flush remaining crash lines
                drain_log_handles(log_handles).await;

                let logs = self.logs.lock().await;
                let is_oom = logs.oom_detected;
                let tail = logs
                    .lines
                    .iter()
                    .rev()
                    .take(8)
                    .cloned()
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join(" | ");
                drop(logs);

                if is_oom {
                    return Err(StartAttemptError::VramOom(tail));
                }

                if is_address_in_use_log(&tail) {
                    return Err(StartAttemptError::AddressInUse(tail));
                }

                return Err(StartAttemptError::Fatal(format_early_exit_error(
                    exit_status.code(),
                    &exit_status.to_string(),
                    &tail,
                )));
            }

            let health_resp = tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = self.stop_locked().await;
                    return Err(StartAttemptError::Fatal(AppError::Cancelled));
                }
                res = self
                    .local_http
                    .get(&health_url)
                    .bearer_auth(api_key)
                    .timeout(Duration::from_secs(2))
                    .send() => res,
            };

            if let Ok(resp) = health_resp {
                let status = resp.status();
                if status.is_success() {
                    return self.query_effective_n_ctx(port, api_key, cancel).await;
                }
                if status == StatusCode::SERVICE_UNAVAILABLE {
                    // 503 means model weights are actively loading into RAM/VRAM; extend grace up to 300s
                    saw_loading_503 = true;
                    let extended = tokio::time::Instant::now()
                        + Duration::from_secs(BASE_STARTUP_TIMEOUT_SECS);
                    deadline = extended.min(hard_deadline);
                }
            }

            tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = self.stop_locked().await;
                    return Err(StartAttemptError::Fatal(AppError::Cancelled));
                }
                _ = tokio::time::sleep(Duration::from_millis(300)) => {}
            }
        }

        let _ = self.stop_locked().await;
        let timeout_msg = if saw_loading_503 {
            format!(
                "مهلت بارگذاری وزن‌های مدل در حافظه به پایان رسید ({MAX_STARTUP_LOADING_SECS} ثانیه)."
            )
        } else {
            format!("مهلت آماده‌سازی موتور محلی به پایان رسید ({BASE_STARTUP_TIMEOUT_SECS} ثانیه).")
        };
        Err(StartAttemptError::Fatal(AppError::SidecarStartFailed(
            timeout_msg,
        )))
    }

    async fn fetch_readiness_json(
        &self,
        url: &str,
        api_key: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<serde_json::Value>, StartAttemptError> {
        let fut = async {
            let resp = self
                .local_http
                .get(url)
                .bearer_auth(api_key)
                .timeout(Duration::from_secs(READINESS_METADATA_TIMEOUT_SECS))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            resp.json::<serde_json::Value>().await.ok()
        };

        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = self.stop_locked().await;
                Err(StartAttemptError::Fatal(AppError::Cancelled))
            }
            res = fut => Ok(res),
        }
    }

    async fn query_effective_n_ctx(
        &self,
        port: u16,
        api_key: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<u32>, StartAttemptError> {
        let props_url = format!("http://127.0.0.1:{port}/props");
        if let Some(props_json) = self
            .fetch_readiness_json(&props_url, api_key, cancel)
            .await?
        {
            if let Some(n_ctx) = parse_n_ctx_from_props(&props_json) {
                return Ok(Some(n_ctx));
            }
        }

        let slots_url = format!("http://127.0.0.1:{port}/slots");
        if let Some(slots_json) = self
            .fetch_readiness_json(&slots_url, api_key, cancel)
            .await?
        {
            if let Some(n_ctx) = parse_n_ctx_from_slots(&slots_json) {
                return Ok(Some(n_ctx));
            }
        }

        tracing::warn!(
            "Failed to read effective n_ctx from llama-server /props or /slots on port {port}; keeping configured ctx_size"
        );
        Ok(None)
    }

    async fn stop_locked(&self) -> Result<(), AppError> {
        let mut guard = self.running.lock().await;
        if let Some(mut proc_state) = guard.take() {
            let _ = proc_state.child.kill().await;
            let _ = proc_state.child.wait().await;
            let handles = std::mem::take(&mut proc_state.log_handles);
            drop(guard);
            drain_log_handles(handles).await;
            crate::hardware::invalidate_hardware_cache();
        }
        Ok(())
    }

    pub async fn stop(&self) -> Result<(), AppError> {
        if let Some(prev) = self
            .in_flight_start
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            prev.cancel();
        }
        let _lifecycle = self.lifecycle_lock.lock().await;
        *self.paused_for_vram.lock().await = None;
        let res = self.stop_locked().await;
        crate::hardware::invalidate_hardware_cache();
        res
    }

    /// Returns `(base_url, api_key, config)` for the active loopback sidecar.
    /// If `llama-server` was paused for image-generation VRAM handoff, automatically
    /// stops any warm `sd-server` and restores `llama-server` with its saved config.
    pub async fn active_endpoint(&self) -> Result<(String, String, SidecarLaunchConfig), AppError> {
        #[cfg(test)]
        if let Some(ep) = self.test_endpoint_override.lock().await.clone() {
            return Ok(ep);
        }

        let needs_restore = {
            let guard = self.running.lock().await;
            guard.is_none() && self.paused_for_vram.lock().await.is_some()
        };
        if needs_restore {
            self.restore_paused_if_needed().await?;
        }

        let exited_info = {
            let mut guard = self.running.lock().await;
            let Some(ref mut proc_state) = *guard else {
                return Err(AppError::SidecarNotRunning);
            };

            if let Ok(Some(exit_status)) = proc_state.child.try_wait() {
                let cfg = proc_state.config.clone();
                let handles = std::mem::take(&mut proc_state.log_handles);
                *guard = None;
                Some((exit_status, cfg, handles))
            } else {
                return Ok((
                    format!("http://127.0.0.1:{}", proc_state.port),
                    proc_state.api_key.clone(),
                    proc_state.config.clone(),
                ));
            }
        };

        if let Some((exit_status, cfg, handles)) = exited_info {
            drain_log_handles(handles).await;
            let logs = self.logs.lock().await;
            if logs.oom_detected {
                let (ngl, ctx, _) = compute_smart_oom_fallback(
                    cfg.n_gpu_layers,
                    cfg.ctx_size,
                    cfg.model_block_count,
                );
                return Err(AppError::VramOom {
                    detail: logs.last_error.clone().unwrap_or_default(),
                    suggested_ngl: Some(ngl),
                    suggested_ctx: Some(ctx),
                });
            }
            let tail = logs.last_error.clone().unwrap_or_default();
            return Err(format_early_exit_error(
                exit_status.code(),
                &exit_status.to_string(),
                &tail,
            ));
        }

        Err(AppError::SidecarNotRunning)
    }

    pub async fn check_oom_state(&self) -> Option<(u32, u32, String)> {
        let logs = self.logs.lock().await;
        if !logs.oom_detected {
            return None;
        }
        let detail = logs.last_error.clone().unwrap_or_default();
        let last_cfg = logs.last_config.clone();
        drop(logs);

        let guard = self.running.lock().await;
        let (ngl, ctx, blocks) = guard
            .as_ref()
            .map(|r| {
                (
                    r.config.n_gpu_layers,
                    r.config.ctx_size,
                    r.config.model_block_count,
                )
            })
            .or_else(|| last_cfg.map(|c| (c.n_gpu_layers, c.ctx_size, c.model_block_count)))
            .unwrap_or((999, 4096, None));
        let (next_ngl, next_ctx, _) = compute_smart_oom_fallback(ngl, ctx, blocks);
        Some((next_ngl, next_ctx, detail))
    }

    pub async fn status(&self) -> SidecarStatus {
        self.status_with_override(None).await
    }

    pub async fn status_with_override(&self, binary_override: Option<&str>) -> SidecarStatus {
        let exited_handles = {
            let mut guard = self.running.lock().await;
            if let Some(ref mut proc_state) = *guard {
                if proc_state.child.try_wait().ok().flatten().is_some() {
                    let handles = std::mem::take(&mut proc_state.log_handles);
                    *guard = None;
                    Some(handles)
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let Some(handles) = exited_handles {
            drain_log_handles(handles).await;
        }

        let guard = self.running.lock().await;
        let logs = self.logs.lock().await;
        let recent_logs: Vec<String> = logs.lines.iter().cloned().collect();
        let oom_detected = logs.oom_detected;
        let last_error = logs.last_error.clone();
        let verified_backend = logs.verified_backend.clone();
        let last_config = logs.last_config.clone();
        let auto_adjusted_note_fa = logs.auto_adjusted_note_fa.clone();
        let auto_adjusted_note_en = logs.auto_adjusted_note_en.clone();
        drop(logs);

        if let Some(ref proc_state) = *guard {
            let (sug_ngl, sug_ctx) = if oom_detected {
                let (n, c, _) = compute_smart_oom_fallback(
                    proc_state.config.n_gpu_layers,
                    proc_state.config.ctx_size,
                    proc_state.config.model_block_count,
                );
                (Some(n), Some(c))
            } else {
                (None, None)
            };

            let active_backend_verified = verified_backend.or_else(|| {
                if proc_state.ready
                    && (proc_state.config.backend == "cpu"
                        || (!proc_state.config.auto_fit && proc_state.config.n_gpu_layers == 0))
                {
                    Some("cpu".to_string())
                } else {
                    None
                }
            });

            SidecarStatus {
                running: true,
                ready: proc_state.ready,
                pid: proc_state.child.id(),
                port: Some(proc_state.port),
                backend: Some(proc_state.config.backend.clone()),
                active_backend_verified,
                binary_found: true,
                binary_path: Some(proc_state.binary_path.to_string_lossy().to_string()),
                model_profile_id: Some(proc_state.config.model_profile_id.clone()),
                model_name: Some(proc_state.config.model_name.clone()),
                n_gpu_layers: Some(proc_state.config.n_gpu_layers),
                ctx_size: Some(proc_state.config.ctx_size),
                kv_cache_type: Some(proc_state.config.kv_cache_type.clone()),
                lora_active: proc_state
                    .config
                    .lora_path
                    .as_deref()
                    .is_some_and(|p| !p.trim().is_empty()),
                mmproj_active: proc_state
                    .config
                    .mmproj_path
                    .as_deref()
                    .is_some_and(|p| !p.trim().is_empty()),
                last_error,
                oom_detected,
                suggested_oom_ngl: sug_ngl,
                suggested_oom_ctx: sug_ctx,
                auto_adjusted_note_fa,
                auto_adjusted_note_en,
                recent_logs,
            }
        } else {
            let probe_backend = if cfg!(target_os = "macos") {
                "metal"
            } else if inspect_cuda_pack(&self.paths).installed {
                "cuda"
            } else {
                "vulkan"
            };
            let resolved_bin = self
                .resolve_binary_for_backend(probe_backend, binary_override)
                .ok();
            let (sug_ngl, sug_ctx) = if oom_detected {
                if let Some(ref cfg) = last_config {
                    let (n, c, _) = compute_smart_oom_fallback(
                        cfg.n_gpu_layers,
                        cfg.ctx_size,
                        cfg.model_block_count,
                    );
                    (Some(n), Some(c))
                } else {
                    let (n, c, _) = compute_smart_oom_fallback(999, 4096, None);
                    (Some(n), Some(c))
                }
            } else {
                (None, None)
            };

            SidecarStatus {
                running: false,
                ready: false,
                pid: None,
                port: None,
                backend: None,
                active_backend_verified: None,
                binary_found: resolved_bin.is_some(),
                binary_path: resolved_bin.map(|p| p.to_string_lossy().to_string()),
                model_profile_id: None,
                model_name: None,
                n_gpu_layers: None,
                ctx_size: None,
                kv_cache_type: None,
                lora_active: false,
                mmproj_active: false,
                last_error,
                oom_detected,
                suggested_oom_ngl: sug_ngl,
                suggested_oom_ctx: sug_ctx,
                auto_adjusted_note_fa: None,
                auto_adjusted_note_en: None,
                recent_logs,
            }
        }
    }
}

/// Scales `--cache-ram` conservatively based on total host RAM (512–2048 MB) so
/// `llama-server` never balloons host pagefile on 8–16 GB Windows laptops.
pub fn compute_conservative_cache_ram_mb(ram_total_mb: u64) -> u32 {
    if ram_total_mb <= 8_192 {
        512
    } else if ram_total_mb <= 16_384 {
        1024
    } else {
        2048
    }
}

fn detect_conservative_cache_ram_mb() -> u32 {
    let mut sys = System::new();
    sys.refresh_memory();
    let ram_total_mb = sys.total_memory() / (1024 * 1024);
    compute_conservative_cache_ram_mb(ram_total_mb)
}

fn extract_positive_u32(val: Option<&serde_json::Value>) -> Option<u32> {
    val.and_then(|v| v.as_u64())
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n > 0)
}

/// Extracts the effective `n_ctx` reported by `llama-server` `GET /props`.
pub fn parse_n_ctx_from_props(body: &serde_json::Value) -> Option<u32> {
    extract_positive_u32(
        body.get("default_generation_settings")
            .and_then(|settings| settings.get("n_ctx")),
    )
    .or_else(|| extract_positive_u32(body.get("n_ctx")))
}

/// Extracts the effective `n_ctx` reported by `llama-server` `GET /slots`.
pub fn parse_n_ctx_from_slots(body: &serde_json::Value) -> Option<u32> {
    if let Some(slots) = body.as_array() {
        return slots
            .iter()
            .find_map(|slot| extract_positive_u32(slot.get("n_ctx")));
    }
    if let Some(slots) = body.get("slots").and_then(|v| v.as_array()) {
        return slots
            .iter()
            .find_map(|slot| extract_positive_u32(slot.get("n_ctx")));
    }
    extract_positive_u32(body.get("n_ctx"))
}

fn help_supports_flag(help_text: &str, flag: &str) -> bool {
    let mut rest = help_text;
    while let Some(pos) = rest.find(flag) {
        let before_ok = pos == 0
            || !rest[..pos]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        let after = &rest[pos + flag.len()..];
        let after_ok = after
            .chars()
            .next()
            .map(|c| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
            .unwrap_or(true);
        if before_ok && after_ok {
            return true;
        }
        rest = &rest[pos + flag.len()..];
    }
    false
}

/// Parses `<llama-server> --help` output to detect whether `--flash-attn` takes a value
/// (`--flash-attn on`) vs legacy bare flag (`--flash-attn`), whether `--cache-ram`, `--fit`,
/// `--cache-reuse`, `--kv-unified`, `--list-devices`, and `--device` are supported.
pub fn parse_binary_capabilities_from_help(help_text: &str) -> BinaryCapabilities {
    let mut flash_attn_style = FlashAttnStyle::BareFlag;
    for line in help_text.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("--flash-attn") {
            if lower.contains("on|off")
                || lower.contains("on,off")
                || lower.contains("[on|off|auto]")
                || lower.contains("auto")
            {
                flash_attn_style = FlashAttnStyle::ValueArg;
            }
            break;
        }
    }
    let supports_cache_ram = help_text.contains("--cache-ram");
    let supports_fit = help_text.contains("--fit ")
        || help_text.contains("--fit\t")
        || help_text.contains("--fit-target");
    let supports_cache_reuse = help_text.contains("--cache-reuse");
    let supports_kv_unified = help_text.contains("--kv-unified");
    let supports_list_devices = help_supports_flag(help_text, "--list-devices");
    let supports_device = help_supports_flag(help_text, "--device");
    BinaryCapabilities {
        flash_attn_style,
        supports_cache_ram,
        supports_fit,
        supports_cache_reuse,
        supports_kv_unified,
        supports_list_devices,
        supports_device,
    }
}

fn parse_device_id_prefix(raw_id: &str) -> Option<(&'static str, usize)> {
    let trimmed = raw_id.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let prefixes: &[(&str, &'static str)] = &[
        ("vulkan", "vulkan"),
        ("cuda", "cuda"),
        ("metal", "metal"),
        ("mtl", "metal"),
        ("rocm", "rocm"),
        ("hip", "rocm"),
        ("sycl", "sycl"),
        ("opencl", "opencl"),
    ];
    for &(prefix, backend) in prefixes {
        if let Some(suffix) = lower.strip_prefix(prefix) {
            if suffix.is_empty() {
                return Some((backend, 0));
            }
            if suffix.chars().all(|c| c.is_ascii_digit()) {
                let ordinal = suffix.parse::<usize>().ok()?;
                return Some((backend, ordinal));
            }
        }
    }
    None
}

fn parse_memory_token_mb(segment: &str) -> Option<u64> {
    let tokens: Vec<&str> = segment.split_whitespace().collect();
    for pair in tokens.windows(2) {
        let num_str = pair[0].trim_matches(|c: char| !c.is_ascii_digit() && c != '.');
        let unit = pair[1]
            .trim_matches(|c: char| !c.is_ascii_alphabetic())
            .to_ascii_lowercase();
        let Ok(value) = num_str.parse::<f64>() else {
            continue;
        };
        match unit.as_str() {
            "mib" | "mb" => return Some(value.round() as u64),
            "gib" | "gb" => return Some((value * 1024.0).round() as u64),
            _ => {}
        }
    }
    None
}

fn parse_device_name_and_vram(raw_desc: &str) -> (String, Option<u64>, Option<u64>) {
    let trimmed = raw_desc.trim();
    if let Some(without_close) = trimmed.strip_suffix(')') {
        if let Some(open_idx) = without_close.rfind('(') {
            let inside = &without_close[open_idx + 1..];
            let parts: Vec<&str> = inside.split(',').collect();
            if let Some(total_mb) = parts.first().and_then(|s| parse_memory_token_mb(s)) {
                let free_mb = parts.get(1).and_then(|s| parse_memory_token_mb(s));
                let name = without_close[..open_idx].trim().to_string();
                return (name, Some(total_mb), free_mb);
            }
        }
    }
    (trimmed.to_string(), None, None)
}

/// Parses `llama-server --list-devices` stdout/stderr into structured backend-native devices.
pub fn parse_list_devices_output(output: &str) -> Vec<ProbedLlamaDevice> {
    let lines: Vec<&str> = output.lines().collect();
    let start_idx = lines
        .iter()
        .position(|line| line.trim().eq_ignore_ascii_case("available devices:"))
        .map(|idx| idx + 1)
        .unwrap_or(0);

    let mut devices = Vec::new();
    for line in &lines[start_idx..] {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((raw_id, raw_desc)) = trimmed.split_once(':') else {
            continue;
        };
        let Some((backend, ordinal)) = parse_device_id_prefix(raw_id) else {
            continue;
        };
        let (name, vram_total_mb, vram_free_mb) = parse_device_name_and_vram(raw_desc);
        if name.is_empty() {
            continue;
        }
        devices.push(ProbedLlamaDevice {
            id: raw_id.trim().to_string(),
            backend: backend.to_string(),
            ordinal,
            name,
            vram_total_mb,
            vram_free_mb,
        });
    }
    devices
}

fn normalize_gpu_name(name: &str) -> String {
    let cleaned = name
        .to_ascii_lowercase()
        .replace("(r)", " ")
        .replace("(tm)", " ")
        .replace("(c)", " ")
        .replace(['®', '™', '©'], " ");
    let mut normalized = String::with_capacity(cleaned.len());
    let mut prev_space = true;
    for ch in cleaned.chars() {
        if ch.is_ascii_alphanumeric() {
            normalized.push(ch);
            prev_space = false;
        } else if !prev_space {
            normalized.push(' ');
            prev_space = true;
        }
    }
    normalized.trim().to_string()
}

fn infer_vendor_from_name(name: &str) -> GpuVendor {
    let lower = name.to_ascii_lowercase();
    if lower.contains("nvidia")
        || lower.contains("geforce")
        || lower.contains("rtx")
        || lower.contains("gtx")
        || lower.contains("quadro")
        || lower.contains("tesla")
        || lower.contains("titan")
    {
        GpuVendor::Nvidia
    } else if lower.contains("amd") || lower.contains("radeon") || lower.contains("rx ") {
        GpuVendor::Amd
    } else if lower.contains("intel")
        || lower.contains("uhd")
        || lower.contains("iris")
        || lower.contains("arc")
    {
        GpuVendor::Intel
    } else if lower.contains("apple") {
        GpuVendor::Apple
    } else {
        GpuVendor::Unknown
    }
}

fn vram_within_tolerance(a_mb: u64, b_mb: u64) -> bool {
    if a_mb == 0 || b_mb == 0 {
        return true;
    }
    let tolerance = (a_mb.max(b_mb) / 5).max(512);
    a_mb.abs_diff(b_mb) <= tolerance
}

fn is_filler_gpu_token(token: &str) -> bool {
    matches!(
        token,
        "graphics" | "gpu" | "series" | "controller" | "adapter" | "video" | "display" | "family"
    )
}

fn score_gpu_name_match(norm_target: &str, norm_candidate: &str) -> Option<u32> {
    if norm_target.is_empty() || norm_candidate.is_empty() {
        return None;
    }
    if norm_target == norm_candidate {
        return Some(100);
    }
    if norm_target.contains(norm_candidate) || norm_candidate.contains(norm_target) {
        return Some(85);
    }

    let target_tokens: Vec<&str> = norm_target
        .split_whitespace()
        .filter(|t| !is_filler_gpu_token(t))
        .collect();
    let cand_tokens: Vec<&str> = norm_candidate
        .split_whitespace()
        .filter(|t| !is_filler_gpu_token(t))
        .collect();
    if target_tokens.is_empty() || cand_tokens.is_empty() {
        return None;
    }

    // Model-number tokens (e.g. "4070", "3060", "770", "7900") must agree when both sides have them.
    let target_nums: Vec<&str> = target_tokens
        .iter()
        .copied()
        .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
        .collect();
    let cand_nums: Vec<&str> = cand_tokens
        .iter()
        .copied()
        .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
        .collect();
    if !target_nums.is_empty()
        && !cand_nums.is_empty()
        && !target_nums.iter().any(|n| cand_nums.contains(n))
    {
        return None;
    }

    let shared = target_tokens
        .iter()
        .filter(|t| cand_tokens.contains(t))
        .count();
    if shared == 0 {
        return None;
    }
    let union = target_tokens.len() + cand_tokens.len() - shared;
    let jaccard = (shared * 100) / union.max(1);
    if jaccard >= 40 {
        Some(40 + (jaccard as u32 * 40) / 100)
    } else {
        None
    }
}

fn adapters_equivalent_for_ordinal(a: &GpuAdapterInfo, b: &GpuAdapterInfo) -> bool {
    if a.vendor != GpuVendor::Unknown && b.vendor != GpuVendor::Unknown && a.vendor != b.vendor {
        return false;
    }
    normalize_gpu_name(&a.name) == normalize_gpu_name(&b.name)
        && vram_within_tolerance(a.vram_total_mb, b.vram_total_mb)
}

/// Resolves the backend-native `--device` identifier (e.g. `"Vulkan1"`, `"CUDA0"`) matching
/// `gpus[gpu_device_index]` against `probed_devices` using normalized name, vendor, VRAM
/// tolerance, and deterministic ordinal tie-breaking for identical cards.
pub fn resolve_llama_device_id(
    gpus: &[GpuAdapterInfo],
    gpu_device_index: usize,
    backend: &str,
    probed_devices: &[ProbedLlamaDevice],
) -> Option<String> {
    let backend_lower = backend.trim().to_ascii_lowercase();
    if backend_lower == "cpu" {
        return None;
    }
    let target = gpus.get(gpu_device_index)?;
    let target_vendor = if target.vendor != GpuVendor::Unknown {
        target.vendor
    } else {
        infer_vendor_from_name(&target.name)
    };
    if backend_lower == "cuda"
        && target_vendor != GpuVendor::Nvidia
        && target_vendor != GpuVendor::Unknown
        && !target.cuda_capable
    {
        return None;
    }

    let norm_target = normalize_gpu_name(&target.name);
    let mut scored: Vec<(u32, usize, &ProbedLlamaDevice)> = Vec::new();

    for (pos, dev) in probed_devices.iter().enumerate() {
        if !dev.backend.eq_ignore_ascii_case(&backend_lower) {
            continue;
        }
        let dev_vendor = infer_vendor_from_name(&dev.name);
        if target_vendor != GpuVendor::Unknown
            && dev_vendor != GpuVendor::Unknown
            && target_vendor != dev_vendor
        {
            continue;
        }

        let norm_dev = normalize_gpu_name(&dev.name);
        let Some(name_score) = score_gpu_name_match(&norm_target, &norm_dev) else {
            continue;
        };

        let vram_bonus: u32 = match (target.vram_total_mb, dev.vram_total_mb) {
            (t, Some(d)) if t > 0 && d > 0 => {
                let diff = t.abs_diff(d);
                let tight = (t.max(d) / 10).max(256);
                let loose = (t.max(d) / 5).max(512);
                if diff <= tight {
                    30
                } else if diff <= loose {
                    15
                } else {
                    0
                }
            }
            _ => 10,
        };

        let vendor_bonus: u32 =
            if target_vendor != GpuVendor::Unknown && target_vendor == dev_vendor {
                20
            } else {
                0
            };

        scored.push((name_score + vram_bonus + vendor_bonus, pos, dev));
    }

    let best_score = scored.iter().map(|(s, _, _)| *s).max()?;
    let mut tied: Vec<(usize, &ProbedLlamaDevice)> = scored
        .into_iter()
        .filter(|(s, _, _)| *s == best_score)
        .map(|(_, pos, dev)| (pos, dev))
        .collect();
    tied.sort_by_key(|(pos, dev)| (dev.ordinal, *pos));

    let target_ordinal = gpus[..gpu_device_index]
        .iter()
        .filter(|prev| adapters_equivalent_for_ordinal(prev, target))
        .count();

    tied.get(target_ordinal)
        .or_else(|| tied.last())
        .map(|(_, dev)| dev.id.clone())
}

/// Computes the backend-filtered GPU index for fallback environment-variable pinning
/// (`CUDA_VISIBLE_DEVICES` / `GGML_VK_VISIBLE_DEVICES`) when `--list-devices` is unavailable
/// or no probed device matched.
pub fn compute_backend_filtered_device_index(
    gpus: &[GpuAdapterInfo],
    gpu_device_index: usize,
    backend: &str,
) -> Option<usize> {
    let backend_lower = backend.trim().to_ascii_lowercase();
    if backend_lower == "cpu" {
        return None;
    }
    let target = gpus.get(gpu_device_index)?;
    match backend_lower.as_str() {
        "cuda" => {
            let is_cuda = |g: &GpuAdapterInfo| g.vendor == GpuVendor::Nvidia || g.cuda_capable;
            if !is_cuda(target) {
                return None;
            }
            Some(
                gpus[..gpu_device_index]
                    .iter()
                    .filter(|g| is_cuda(g))
                    .count(),
            )
        }
        "vulkan" => {
            let is_vk = |g: &GpuAdapterInfo| g.vendor != GpuVendor::Apple;
            if !is_vk(target) {
                return None;
            }
            Some(gpus[..gpu_device_index].iter().filter(|g| is_vk(g)).count())
        }
        "metal" => {
            let is_metal = |g: &GpuAdapterInfo| g.vendor == GpuVendor::Apple || g.source == "metal";
            if !is_metal(target) {
                return None;
            }
            Some(
                gpus[..gpu_device_index]
                    .iter()
                    .filter(|g| is_metal(g))
                    .count(),
            )
        }
        _ => Some(gpu_device_index),
    }
}

fn apply_cuda_runtime_env(cmd: &mut Command, paths: &AppPaths, bin_path: &Path) {
    cmd.env("CUDA_DEVICE_ORDER", "PCI_BUS_ID");
    let cuda_dir = paths.cuda_dir();
    if cuda_dir.exists() {
        let mut paths_vec = vec![cuda_dir];
        if let Some(parent) = bin_path.parent() {
            paths_vec.push(parent.to_path_buf());
        }
        if let Some(existing_path) = std::env::var_os("PATH") {
            paths_vec.extend(std::env::split_paths(&existing_path));
        }
        if let Ok(joined) = std::env::join_paths(paths_vec) {
            cmd.env("PATH", joined);
        }
    }
}

#[cfg(target_os = "macos")]
fn prepend_macos_dyld_library_path(cmd: &mut Command, dir: &Path) {
    if dir.as_os_str().is_empty() {
        return;
    }
    let mut dirs = vec![dir.to_path_buf()];
    if let Some(existing) = std::env::var_os("DYLD_LIBRARY_PATH") {
        dirs.extend(std::env::split_paths(&existing));
    }
    if let Ok(joined) = std::env::join_paths(dirs) {
        cmd.env("DYLD_LIBRARY_PATH", joined);
    }
}

/// Builds the full `llama-server` CLI `Command` (extracted for deterministic unit testing).
pub fn build_sidecar_command(
    bin_path: &Path,
    paths: &AppPaths,
    config: &SidecarLaunchConfig,
    port: u16,
    api_key: &str,
    capabilities: BinaryCapabilities,
    cache_ram_mb: u32,
) -> Command {
    let mut cmd = Command::new(bin_path);
    configure_hidden_command(&mut cmd);

    #[cfg(target_os = "macos")]
    if let Some(parent) = bin_path.parent() {
        prepend_macos_dyld_library_path(&mut cmd, parent);
    }

    let model_arg = to_short_path_if_non_ascii(Path::new(&config.model_path));
    let use_auto_fit = config.backend != "cpu" && config.auto_fit && capabilities.supports_fit;
    let effective_ctx = config.ctx_size.max(512);
    let threads = config.threads.max(1);
    let threads_batch = config.threads_batch.unwrap_or(threads).clamp(1, 64);
    let default_batch = if config.backend == "cpu" { 512 } else { 1024 };
    let batch_size = config
        .batch_size
        .unwrap_or(default_batch)
        .clamp(64, effective_ctx);
    let max_ubatch = if config.backend == "cpu" {
        batch_size.min(256)
    } else {
        batch_size
    };
    let default_ubatch = if config.backend == "cpu" { 256 } else { 512 };
    let ubatch_size = config
        .ubatch_size
        .unwrap_or(default_ubatch)
        .clamp(32, max_ubatch);
    let parallel_slots = config.effective_parallel_slots_for_capabilities(capabilities);

    cmd.arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        .arg("--api-key")
        .arg(api_key)
        .arg("-m")
        .arg(&model_arg)
        .arg("-t")
        .arg(threads.to_string())
        .arg("-tb")
        .arg(threads_batch.to_string())
        .arg("-b")
        .arg(batch_size.to_string())
        .arg("-ub")
        .arg(ubatch_size.to_string())
        .arg("-np")
        .arg(parallel_slots.to_string());

    if parallel_slots > 1 && capabilities.supports_kv_unified {
        cmd.arg("--kv-unified");
    }

    if use_auto_fit {
        let target_mb = config.fit_target_mb.unwrap_or(1024).clamp(256, 4096);
        cmd.arg("--fit")
            .arg("on")
            .arg("--fit-target")
            .arg(target_mb.to_string());
        if config.fit_auto_ctx {
            let min_ctx = config.ctx_size.clamp(512, 4096);
            cmd.arg("--fit-ctx").arg(min_ctx.to_string());
        } else {
            cmd.arg("-c").arg(effective_ctx.to_string());
        }
    } else {
        cmd.arg("-c")
            .arg(effective_ctx.to_string())
            .arg("-ngl")
            .arg(if config.backend == "cpu" {
                "0".to_string()
            } else {
                config.n_gpu_layers.to_string()
            });
    }

    if capabilities.supports_cache_ram {
        cmd.arg("--cache-ram")
            .arg(cache_ram_mb.clamp(512, 2048).to_string());
    }

    if capabilities.supports_cache_reuse {
        let cache_reuse = config.cache_reuse_tokens.unwrap_or(256);
        if cache_reuse > 0 {
            cmd.arg("--cache-reuse")
                .arg(cache_reuse.min(effective_ctx).to_string());
        }
    }

    if config.no_mmap {
        cmd.arg("--no-mmap");
    }

    let flash_attn_enabled =
        config.flash_attn && config.backend != "cpu" && (use_auto_fit || config.n_gpu_layers > 0);
    if flash_attn_enabled {
        match capabilities.flash_attn_style {
            FlashAttnStyle::ValueArg => {
                cmd.arg("--flash-attn").arg("on");
            }
            FlashAttnStyle::BareFlag => {
                cmd.arg("--flash-attn");
            }
        }
    }

    // Guard KV cache quantization: llama.cpp requires Flash Attention for quantized V cache (`-ctv`),
    // and CPU mode stays safest & fastest on native f16 KV cache.
    if !config.kv_cache_type.is_empty() && config.kv_cache_type != "f16" {
        if flash_attn_enabled {
            cmd.arg("--cache-type-k")
                .arg(&config.kv_cache_type)
                .arg("--cache-type-v")
                .arg(&config.kv_cache_type);
        } else if config.backend != "cpu" && (use_auto_fit || config.n_gpu_layers > 0) {
            cmd.arg("--cache-type-k").arg(&config.kv_cache_type);
        }
    }

    if let Some(ref lora) = config.lora_path {
        let trimmed = lora.trim();
        if !trimmed.is_empty() {
            let lora_arg = to_short_path_if_non_ascii(Path::new(trimmed));
            if let Some(scale) = config.lora_scale {
                if (scale - 1.0).abs() > 0.001 {
                    cmd.arg("--lora-scaled")
                        .arg(&lora_arg)
                        .arg(format!("{scale:.2}"));
                } else {
                    cmd.arg("--lora").arg(&lora_arg);
                }
            } else {
                cmd.arg("--lora").arg(&lora_arg);
            }
        }
    }

    if let Some(ref mmproj) = config.mmproj_path {
        let trimmed = mmproj.trim();
        if !trimmed.is_empty() {
            let mmproj_arg = to_short_path_if_non_ascii(Path::new(trimmed));
            cmd.arg("--mmproj").arg(&mmproj_arg);
        }
    }

    if let Some(ref tpl) = config.chat_template {
        let trimmed = tpl.trim();
        if !trimmed.is_empty() {
            cmd.arg("--jinja").arg("--chat-template").arg(trimmed);
        }
    }

    if config.enable_embeddings {
        cmd.arg("--embeddings");
    }

    // Backend isolation & multi-GPU device pinning
    let resolved_device = if config.backend != "cpu" && capabilities.supports_device {
        config
            .resolved_device_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    if config.backend == "cuda" {
        apply_cuda_runtime_env(&mut cmd, paths, bin_path);
        if let Some(device_id) = resolved_device {
            cmd.arg("--device").arg(device_id);
        } else if let Some(idx) = config.backend_device_index.or(config.gpu_device_index) {
            cmd.env("CUDA_VISIBLE_DEVICES", idx.to_string());
        }
    } else if config.backend == "vulkan" {
        if let Some(device_id) = resolved_device {
            cmd.arg("--device").arg(device_id);
        } else if let Some(idx) = config.backend_device_index.or(config.gpu_device_index) {
            cmd.env("GGML_VK_VISIBLE_DEVICES", idx.to_string());
        }
    } else if config.backend == "metal" {
        // Apple Metal uses unified GPU memory on macOS; DYLD_LIBRARY_PATH is configured above.
        if let Some(device_id) = resolved_device {
            cmd.arg("--device").arg(device_id);
        }
    } else if config.backend == "cpu" {
        cmd.env("GGML_VK_VISIBLE_DEVICES", "");
        cmd.env("CUDA_VISIBLE_DEVICES", "");
        cmd.env("GGML_METAL_DISABLE", "1");
    }

    cmd
}

async fn drain_log_handles(handles: Vec<JoinHandle<()>>) {
    if handles.is_empty() {
        return;
    }
    let _ = tokio::time::timeout(
        Duration::from_millis(LOG_DRAIN_TIMEOUT_MS),
        futures_util::future::join_all(handles),
    )
    .await;
}

fn spawn_log_reader<R>(reader: R, logs: Arc<Mutex<LogState>>) -> JoinHandle<()>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let is_oom = detect_oom_line(&line);
            let detected_backend = detect_backend_from_log_line(&line);
            let mut state = logs.lock().await;
            if state.lines.len() >= MAX_LOG_LINES {
                state.lines.pop_front();
            }
            if let Some(backend) = detected_backend {
                state.verified_backend = Some(backend.to_string());
            }
            if is_oom {
                state.oom_detected = true;
                state.last_error = Some(line.clone());
            } else if line.to_ascii_lowercase().contains("error") {
                state.last_error = Some(line.clone());
            }
            state.lines.push_back(line);
        }
    })
}

fn format_spawn_error(bin_path: &Path, err: std::io::Error) -> AppError {
    match err.raw_os_error() {
        Some(5) => AppError::SidecarStartFailed(format!(
            "Failed to spawn {} (os error 5 / Access Denied — Windows Defender or permissions): {err}",
            bin_path.display()
        )),
        Some(225) | Some(226) => AppError::SidecarStartFailed(format!(
            "Failed to spawn {} (os error 225 / Windows Defender blocked executable): {err}",
            bin_path.display()
        )),
        _ => AppError::SidecarStartFailed(format!(
            "Failed to spawn {}: {err}",
            bin_path.display()
        )),
    }
}

pub fn format_early_exit_error(
    exit_code: Option<i32>,
    status_display: &str,
    tail: &str,
) -> AppError {
    let hex_tag = exit_code.map(|c| {
        let raw = c as u32;
        if raw >= 0x8000_0000 {
            format!("0x{raw:08X}")
        } else {
            format!("{c}")
        }
    });

    if let Some((diag_fa, _suggestion)) = describe_windows_exit_code(exit_code) {
        let code_str = hex_tag.unwrap_or_else(|| status_display.to_string());
        let detail = if tail.is_empty() {
            format!("llama-server exited ({code_str}): {diag_fa}")
        } else {
            format!("llama-server exited ({code_str}): {diag_fa} | {tail}")
        };
        return AppError::SidecarStartFailed(detail);
    }

    let code_str = hex_tag.unwrap_or_else(|| status_display.to_string());
    if tail.is_empty() {
        AppError::SidecarStartFailed(format!("llama-server exited ({code_str})"))
    } else {
        AppError::SidecarStartFailed(format!("llama-server exited ({code_str}): {tail}"))
    }
}

fn log_contains_device_prefix_colon(lower: &str, prefix: &str) -> bool {
    let mut offset = 0;
    while let Some(rel) = lower[offset..].find(prefix) {
        let start = offset + rel;
        let before_ok = start == 0
            || !lower[..start]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let after = &lower[start + prefix.len()..];
        if before_ok {
            let digits_len = after.bytes().take_while(|b| b.is_ascii_digit()).count();
            if after.as_bytes().get(digits_len) == Some(&b':') {
                return true;
            }
        }
        offset = start + prefix.len();
    }
    false
}

/// Detects active inference backend from `llama-server` startup logs so the UI never
/// displays a false `"cuda"` badge if a Vulkan or CPU build actually ran.
pub fn detect_backend_from_log_line(line: &str) -> Option<&'static str> {
    let lower = line.to_ascii_lowercase();
    if (lower.contains("ggml_cuda_init: found") && !lower.contains("found 0"))
        || log_contains_device_prefix_colon(&lower, "cuda")
        || (lower.contains("ggml_cuda") && lower.contains("device "))
    {
        return Some("cuda");
    }
    if (lower.contains("ggml_vulkan: found") && !lower.contains("found 0"))
        || log_contains_device_prefix_colon(&lower, "vulkan")
    {
        return Some("vulkan");
    }
    if (lower.contains("ggml_metal")
        && !lower.contains("found 0")
        && !lower.contains("ggml_metal_disable"))
        || log_contains_device_prefix_colon(&lower, "metal")
        || log_contains_device_prefix_colon(&lower, "mtl")
        || lower.contains("using device metal")
    {
        return Some("metal");
    }
    None
}

/// Detects local port-bind collision logs so `SidecarManager::start` can retry with a fresh port.
pub fn is_address_in_use_log(logs: &str) -> bool {
    let lower = logs.to_ascii_lowercase();
    lower.contains("address already in use")
        || lower.contains("eaddrinuse")
        || lower.contains("failed to bind")
        || lower.contains("couldn't bind")
        || lower.contains("10048")
}

/// Detects CUDA, Vulkan, Metal, and GGML out-of-VRAM / context allocation error signatures in sidecar logs.
pub fn detect_oom_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("out of memory")
        || lower.contains("erroroutofdevicememory")
        || lower.contains("outofdevicememory")
        || lower.contains("out of device memory")
        || lower.contains("cudamalloc failed")
        || lower.contains("cuda_error_out_of_memory")
        || lower.contains("cudaerrormemoryallocation")
        || lower.contains("vk_error_out_of_device_memory")
        || lower.contains("vk::device::allocatememory")
        || lower.contains("kiogpucommandbuffercallbackerroroutofmemory")
        || lower.contains("mtlcommandbufferstatuserror")
        || lower.contains("failed to allocate")
        || lower.contains("not enough vram")
        || lower.contains("unable to allocate")
        || lower.contains("insufficient memory")
        || lower.contains("std::bad_alloc")
        || (lower.contains("rs cache") && lower.contains("failed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_launch_config(backend: &str) -> SidecarLaunchConfig {
        SidecarLaunchConfig {
            model_profile_id: "p1".into(),
            model_name: "Qwen2.5-7B".into(),
            model_path: "model.gguf".into(),
            ctx_size: 8192,
            n_gpu_layers: 999,
            threads: 6,
            flash_attn: true,
            kv_cache_type: "q8_0".into(),
            lora_path: None,
            lora_scale: None,
            mmproj_path: None,
            chat_template: None,
            backend: backend.into(),
            enable_embeddings: false,
            binary_override: None,
            no_mmap: false,
            gpu_device_index: None,
            resolved_device_id: None,
            backend_device_index: None,
            cache_ram_mb: None,
            auto_fit: false,
            fit_target_mb: None,
            fit_auto_ctx: false,
            model_block_count: None,
            threads_batch: None,
            batch_size: None,
            ubatch_size: None,
            parallel_slots: None,
            cache_reuse_tokens: None,
        }
    }

    #[test]
    fn allocates_loopback_ephemeral_port_and_random_api_key() {
        let port = SidecarManager::allocate_ephemeral_port().unwrap();
        assert!(port > 0);
        let key1 = SidecarManager::generate_session_api_key();
        let key2 = SidecarManager::generate_session_api_key();
        assert_eq!(key1.len(), 64);
        assert_ne!(key1, key2);
    }

    #[test]
    fn detects_cuda_and_vulkan_oom_messages() {
        assert!(detect_oom_line(
            "ggml_cuda_op_mul_mat: CUDA error: out of memory"
        ));
        assert!(detect_oom_line(
            "ggml_vulkan: VK_ERROR_OUT_OF_DEVICE_MEMORY"
        ));
        assert!(detect_oom_line(
            "ggml_vulkan: vk::Device::allocateMemory: ErrorOutOfDeviceMemory"
        ));
        assert!(detect_oom_line(
            "llama_init_from_model: failed to initialize the context: failed to allocate buffer for rs cache"
        ));
        assert!(detect_oom_line(
            "llama_kv_cache_init: failed to allocate buffer"
        ));
        assert!(detect_oom_line(
            "ggml_metal_graph_compute: command buffer failed: kIOGPUCommandBufferCallbackErrorOutOfMemory"
        ));
        assert!(detect_oom_line(
            "ggml_metal: MTLCommandBufferStatusError (code 5)"
        ));
        assert!(!detect_oom_line("srv  update_slots: all slots are idle"));
    }

    #[test]
    fn parses_flash_attn_and_cache_ram_capabilities_from_help() {
        let modern_help = r#"
  -fa, --flash-attn [on|off|auto]   set Flash Attention use ('on', 'off', or 'auto')
  --cache-ram N                     set the maximum cache size in MiB
  --cache-reuse N                   min chunk size to attempt reusing from the cache via KV shifting
  -kvu, --kv-unified                use single unified KV buffer for the KV cache of all sequences
  -fit, --fit [on|off]              whether to adjust unset arguments to fit in device memory
  -fitt, --fit-target MiB           target margin per device for --fit
  --list-devices                    list available devices and exit
  -dev, --device <dev1,dev2,..>     comma-separated list of devices to use for offloading
"#;
        let modern = parse_binary_capabilities_from_help(modern_help);
        assert_eq!(modern.flash_attn_style, FlashAttnStyle::ValueArg);
        assert!(modern.supports_cache_ram);
        assert!(modern.supports_fit);
        assert!(modern.supports_cache_reuse);
        assert!(modern.supports_kv_unified);
        assert!(modern.supports_list_devices);
        assert!(modern.supports_device);

        let legacy_help = r#"
  -fa, --flash-attn                 enable Flash Attention (default: disabled)
  -c, --ctx-size N                  size of the prompt context
"#;
        let legacy = parse_binary_capabilities_from_help(legacy_help);
        assert_eq!(legacy.flash_attn_style, FlashAttnStyle::BareFlag);
        assert!(!legacy.supports_cache_ram);
        assert!(!legacy.supports_fit);
        assert!(!legacy.supports_cache_reuse);
        assert!(!legacy.supports_kv_unified);
        assert!(!legacy.supports_list_devices);
        assert!(!legacy.supports_device);

        // `--list-devices` alone must NOT falsely trigger `supports_device`
        let list_only = parse_binary_capabilities_from_help("  --list-devices   list devices\n");
        assert!(list_only.supports_list_devices);
        assert!(!list_only.supports_device);
    }

    #[test]
    fn detects_verified_backend_and_port_collision_from_logs() {
        assert_eq!(
            detect_backend_from_log_line("ggml_cuda_init: found 1 CUDA devices:"),
            Some("cuda")
        );
        assert_eq!(
            detect_backend_from_log_line("ggml_cuda_init: found 0 CUDA devices:"),
            None
        );
        assert_eq!(
            detect_backend_from_log_line("ggml_vulkan: Found 1 Vulkan devices:"),
            Some("vulkan")
        );
        assert_eq!(
            detect_backend_from_log_line("Vulkan0: NVIDIA GeForce RTX 4070"),
            Some("vulkan")
        );
        assert_eq!(
            detect_backend_from_log_line("ggml_metal_init: found device: Apple M3 Pro"),
            Some("metal")
        );
        assert_eq!(
            detect_backend_from_log_line("using device Metal (Apple M2 Max) - 16384 MiB free"),
            Some("metal")
        );
        assert_eq!(
            detect_backend_from_log_line("Metal: Apple M1"),
            Some("metal")
        );
        assert_eq!(
            detect_backend_from_log_line("ggml_metal_init: found 0 devices"),
            None
        );
        assert!(is_address_in_use_log("couldn't bind to 127.0.0.1:54321"));
        assert!(is_address_in_use_log("Error: Address already in use"));
        assert!(!is_address_in_use_log(
            "server is listening on 127.0.0.1:54321"
        ));
    }

    #[test]
    fn scales_cache_ram_conservatively_to_host_ram() {
        assert_eq!(compute_conservative_cache_ram_mb(8_192), 512);
        assert_eq!(compute_conservative_cache_ram_mb(16_384), 1024);
        assert_eq!(compute_conservative_cache_ram_mb(32_768), 2048);
    }

    #[test]
    fn builds_sidecar_command_with_flash_attn_style_no_mmap_cache_ram_and_gpu_pin() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let mut cfg = sample_launch_config("vulkan");
        cfg.no_mmap = true;
        cfg.gpu_device_index = Some(1);

        let cmd = build_sidecar_command(
            Path::new("llama-server.exe"),
            &paths,
            &cfg,
            12345,
            "secret-key",
            BinaryCapabilities {
                flash_attn_style: FlashAttnStyle::ValueArg,
                supports_cache_ram: true,
                supports_fit: true,
                supports_cache_reuse: true,
                supports_kv_unified: true,
                supports_list_devices: true,
                supports_device: true,
            },
            1024,
        );
        let std_cmd = cmd.as_std();
        let args: Vec<String> = std_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(args.windows(2).any(|w| w == ["--flash-attn", "on"]));
        assert!(args.windows(2).any(|w| w == ["--cache-ram", "1024"]));
        assert!(args.windows(2).any(|w| w == ["--cache-reuse", "256"]));
        assert!(args.iter().any(|a| a == "--no-mmap"));

        let envs: HashMap<String, String> = std_cmd
            .get_envs()
            .filter_map(|(k, v)| {
                v.map(|val| {
                    (
                        k.to_string_lossy().to_string(),
                        val.to_string_lossy().to_string(),
                    )
                })
            })
            .collect();
        assert_eq!(
            envs.get("GGML_VK_VISIBLE_DEVICES").map(String::as_str),
            Some("1")
        );

        // Auto-fit VRAM mode must OMIT `-ngl` and emit `--fit on --fit-target 1536`
        let mut fit_cfg = sample_launch_config("vulkan");
        fit_cfg.auto_fit = true;
        fit_cfg.fit_target_mb = Some(1536);
        let fit_cmd = build_sidecar_command(
            Path::new("llama-server.exe"),
            &paths,
            &fit_cfg,
            12349,
            "secret-key",
            BinaryCapabilities {
                flash_attn_style: FlashAttnStyle::ValueArg,
                supports_cache_ram: true,
                supports_fit: true,
                supports_cache_reuse: true,
                supports_kv_unified: true,
                supports_list_devices: true,
                supports_device: true,
            },
            1024,
        );
        let fit_args: Vec<String> = fit_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(fit_args.windows(2).any(|w| w == ["--fit", "on"]));
        assert!(fit_args.windows(2).any(|w| w == ["--fit-target", "1536"]));
        assert!(!fit_args.iter().any(|a| a == "-ngl"));

        // FlashAttention OFF must never pass `--cache-type-v q8_0` (would crash llama-server)
        let mut no_fa_cfg = sample_launch_config("vulkan");
        no_fa_cfg.flash_attn = false;
        no_fa_cfg.kv_cache_type = "q8_0".into();
        let no_fa_cmd = build_sidecar_command(
            Path::new("llama-server.exe"),
            &paths,
            &no_fa_cfg,
            12350,
            "secret-key",
            BinaryCapabilities {
                flash_attn_style: FlashAttnStyle::ValueArg,
                supports_cache_ram: true,
                supports_fit: true,
                supports_cache_reuse: true,
                supports_kv_unified: true,
                supports_list_devices: true,
                supports_device: true,
            },
            1024,
        );
        let no_fa_args: Vec<String> = no_fa_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(no_fa_args
            .windows(2)
            .any(|w| w == ["--cache-type-k", "q8_0"]));
        assert!(!no_fa_args.iter().any(|a| a == "--cache-type-v"));

        // CUDA pinning test (legacy binary without --device falls back to CUDA_VISIBLE_DEVICES + PCI_BUS_ID)
        let mut cuda_cfg = sample_launch_config("cuda");
        cuda_cfg.gpu_device_index = Some(0);
        let cuda_cmd = build_sidecar_command(
            Path::new("llama-server.exe"),
            &paths,
            &cuda_cfg,
            12346,
            "secret-key",
            BinaryCapabilities {
                flash_attn_style: FlashAttnStyle::BareFlag,
                supports_cache_ram: false,
                supports_fit: false,
                supports_cache_reuse: false,
                supports_kv_unified: false,
                supports_list_devices: false,
                supports_device: false,
            },
            512,
        );
        let cuda_envs: HashMap<String, String> = cuda_cmd
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| {
                v.map(|val| {
                    (
                        k.to_string_lossy().to_string(),
                        val.to_string_lossy().to_string(),
                    )
                })
            })
            .collect();
        assert_eq!(
            cuda_envs.get("CUDA_DEVICE_ORDER").map(String::as_str),
            Some("PCI_BUS_ID")
        );
        assert_eq!(
            cuda_envs.get("CUDA_VISIBLE_DEVICES").map(String::as_str),
            Some("0")
        );

        // CPU override must disable CUDA, Vulkan, Apple Metal, and quantized KV cache
        let cpu_cfg = sample_launch_config("cpu");
        let cpu_cmd = build_sidecar_command(
            Path::new("llama-server"),
            &paths,
            &cpu_cfg,
            12347,
            "secret-key",
            BinaryCapabilities {
                flash_attn_style: FlashAttnStyle::ValueArg,
                supports_cache_ram: true,
                supports_fit: true,
                supports_cache_reuse: true,
                supports_kv_unified: true,
                supports_list_devices: true,
                supports_device: true,
            },
            1024,
        );
        let cpu_args: Vec<String> = cpu_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(!cpu_args.iter().any(|a| a == "--cache-type-v"));
        assert!(!cpu_args.iter().any(|a| a == "--cache-type-k"));
        let cpu_envs: HashMap<String, String> = cpu_cmd
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| {
                v.map(|val| {
                    (
                        k.to_string_lossy().to_string(),
                        val.to_string_lossy().to_string(),
                    )
                })
            })
            .collect();
        assert_eq!(
            cpu_envs.get("GGML_METAL_DISABLE").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            cpu_envs.get("CUDA_VISIBLE_DEVICES").map(String::as_str),
            Some("")
        );
        assert_eq!(
            cpu_envs.get("GGML_VK_VISIBLE_DEVICES").map(String::as_str),
            Some("")
        );

        // Metal launch preserves GPU offload and FlashAttention
        let metal_cfg = sample_launch_config("metal");
        let metal_cmd = build_sidecar_command(
            Path::new("llama-server"),
            &paths,
            &metal_cfg,
            12348,
            "secret-key",
            BinaryCapabilities {
                flash_attn_style: FlashAttnStyle::ValueArg,
                supports_cache_ram: true,
                supports_fit: true,
                supports_cache_reuse: true,
                supports_kv_unified: true,
                supports_list_devices: true,
                supports_device: true,
            },
            1024,
        );
        let metal_args: Vec<String> = metal_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(metal_args.windows(2).any(|w| w == ["-ngl", "999"]));
        assert!(metal_args.windows(2).any(|w| w == ["--flash-attn", "on"]));
    }

    #[test]
    fn decodes_windows_ntstatus_exit_codes_to_localized_payloads() {
        let dll_err = format_early_exit_error(Some(0xC0000135_u32 as i32), "exit code", "");
        let payload = dll_err.to_payload();
        assert!(payload.message.contains("0xC0000135"));
        assert!(payload.message_fa.contains("DLL"));
        assert!(payload.suggestion_fa.unwrap().contains("Visual C++"));

        let avx_err = format_early_exit_error(Some(0xC000001D_u32 as i32), "exit code", "");
        let avx_payload = avx_err.to_payload();
        assert!(avx_payload.message.contains("0xC000001D"));
        assert!(avx_payload.message_fa.contains("دستورالعمل"));

        let sac_err = format_early_exit_error(Some(0xC0E90002_u32 as i32), "exit code", "");
        let sac_payload = sac_err.to_payload();
        assert!(sac_payload.message.contains("0xC0E90002"));
        assert!(sac_payload.message_fa.contains("Defender"));
    }

    #[tokio::test]
    async fn status_uses_last_config_for_real_oom_step_down() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let manager = SidecarManager::new(paths, Client::new());

        {
            let mut logs = manager.logs.lock().await;
            logs.oom_detected = true;
            logs.last_error = Some("CUDA error: out of memory".into());
            let mut cfg = sample_launch_config("cuda");
            cfg.n_gpu_layers = 24;
            cfg.ctx_size = 4096;
            logs.last_config = Some(cfg);
        }

        let st = manager.status().await;
        assert!(st.oom_detected);
        // Must compute real step-down from (24, 4096) -> (12, 2048), NOT hardcoded (16, 4096)
        assert_eq!(st.suggested_oom_ngl, Some(12));
        assert_eq!(st.suggested_oom_ctx, Some(2048));
    }

    #[test]
    fn builds_sidecar_command_with_tuning_kv_unified_and_slot_clamping() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();

        let modern_caps = BinaryCapabilities {
            flash_attn_style: FlashAttnStyle::ValueArg,
            supports_cache_ram: true,
            supports_fit: true,
            supports_cache_reuse: true,
            supports_kv_unified: true,
            supports_list_devices: true,
            supports_device: true,
        };
        let legacy_caps = BinaryCapabilities {
            flash_attn_style: FlashAttnStyle::BareFlag,
            supports_cache_ram: false,
            supports_fit: false,
            supports_cache_reuse: false,
            supports_kv_unified: false,
            supports_list_devices: false,
            supports_device: false,
        };

        // 1. Modern GPU launch with -np 2 emits -tb, -b, -ub, -np 2, --kv-unified, and --cache-reuse
        let mut gpu_cfg = sample_launch_config("cuda");
        gpu_cfg.ctx_size = 8192;
        gpu_cfg.threads = 7;
        gpu_cfg.threads_batch = Some(8);
        gpu_cfg.batch_size = Some(2048);
        gpu_cfg.ubatch_size = Some(512);
        gpu_cfg.parallel_slots = Some(2);
        gpu_cfg.cache_reuse_tokens = Some(256);

        let gpu_cmd = build_sidecar_command(
            Path::new("llama-server"),
            &paths,
            &gpu_cfg,
            12400,
            "k",
            modern_caps,
            1024,
        );
        let gpu_args: Vec<String> = gpu_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(gpu_args.windows(2).any(|w| w == ["-t", "7"]));
        assert!(gpu_args.windows(2).any(|w| w == ["-tb", "8"]));
        assert!(gpu_args.windows(2).any(|w| w == ["-b", "2048"]));
        assert!(gpu_args.windows(2).any(|w| w == ["-ub", "512"]));
        assert!(gpu_args.windows(2).any(|w| w == ["-np", "2"]));
        assert!(gpu_args.iter().any(|a| a == "--kv-unified"));
        assert!(gpu_args.windows(2).any(|w| w == ["--cache-reuse", "256"]));

        // Apple Silicon 4P+4E launch emits P-core capped -t 4 and -tb 4
        let mut apple_cfg = sample_launch_config("metal");
        apple_cfg.threads = 4;
        apple_cfg.threads_batch = Some(4);
        let apple_cmd = build_sidecar_command(
            Path::new("llama-server"),
            &paths,
            &apple_cfg,
            12403,
            "k",
            modern_caps,
            1024,
        );
        let apple_args: Vec<String> = apple_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(apple_args.windows(2).any(|w| w == ["-t", "4"]));
        assert!(apple_args.windows(2).any(|w| w == ["-tb", "4"]));

        // 2. Binary lacking --kv-unified MUST force -np 1 (never divide n_ctx across slots)
        let no_kvu_cmd = build_sidecar_command(
            Path::new("llama-server"),
            &paths,
            &gpu_cfg,
            12401,
            "k",
            legacy_caps,
            512,
        );
        let no_kvu_args: Vec<String> = no_kvu_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(no_kvu_args.windows(2).any(|w| w == ["-np", "1"]));
        assert!(!no_kvu_args.iter().any(|a| a == "--kv-unified"));
        assert!(!no_kvu_args.iter().any(|a| a == "--cache-reuse"));

        // 3. Large parallel_slots on modern GPU clamps to 4 with --kv-unified; small ctx (< 2048) forces -np 1
        let mut high_slots_cfg = sample_launch_config("vulkan");
        high_slots_cfg.ctx_size = 8192;
        high_slots_cfg.parallel_slots = Some(8);
        assert_eq!(high_slots_cfg.effective_parallel_slots(), 4);
        let high_slots_args: Vec<String> = build_sidecar_command(
            Path::new("llama-server"),
            &paths,
            &high_slots_cfg,
            12402,
            "k",
            modern_caps,
            512,
        )
        .as_std()
        .get_args()
        .map(|a| a.to_string_lossy().to_string())
        .collect();
        assert!(high_slots_args.windows(2).any(|w| w == ["-np", "4"]));
        assert!(high_slots_args.iter().any(|a| a == "--kv-unified"));

        let mut small_ctx_cfg = sample_launch_config("vulkan");
        small_ctx_cfg.ctx_size = 512;
        small_ctx_cfg.batch_size = Some(4096);
        small_ctx_cfg.ubatch_size = Some(2048);
        small_ctx_cfg.parallel_slots = Some(4);
        assert_eq!(small_ctx_cfg.effective_parallel_slots(), 1);
        let small_ctx_args: Vec<String> = build_sidecar_command(
            Path::new("llama-server"),
            &paths,
            &small_ctx_cfg,
            12403,
            "k",
            modern_caps,
            512,
        )
        .as_std()
        .get_args()
        .map(|a| a.to_string_lossy().to_string())
        .collect();
        assert!(small_ctx_args.windows(2).any(|w| w == ["-b", "512"]));
        assert!(small_ctx_args.windows(2).any(|w| w == ["-ub", "512"]));
        assert!(small_ctx_args.windows(2).any(|w| w == ["-np", "1"]));
        assert!(!small_ctx_args.iter().any(|a| a == "--kv-unified"));

        // 4. CPU launch clamps -ub <= 256 and -np == 1 without --kv-unified
        let mut cpu_cfg = sample_launch_config("cpu");
        cpu_cfg.ctx_size = 4096;
        cpu_cfg.batch_size = Some(1024);
        cpu_cfg.ubatch_size = Some(512);
        cpu_cfg.parallel_slots = Some(2);
        assert_eq!(cpu_cfg.effective_parallel_slots(), 1);
        let cpu_args: Vec<String> = build_sidecar_command(
            Path::new("llama-server"),
            &paths,
            &cpu_cfg,
            12404,
            "k",
            modern_caps,
            512,
        )
        .as_std()
        .get_args()
        .map(|a| a.to_string_lossy().to_string())
        .collect();
        assert!(cpu_args.windows(2).any(|w| w == ["-b", "1024"]));
        assert!(cpu_args.windows(2).any(|w| w == ["-ub", "256"]));
        assert!(cpu_args.windows(2).any(|w| w == ["-np", "1"]));
        assert!(!cpu_args.iter().any(|a| a == "--kv-unified"));

        // 5. Legacy JSON without new tuning fields deserializes with None defaults
        let legacy_json = serde_json::json!({
            "modelProfileId": "p1",
            "modelName": "Test",
            "modelPath": "model.gguf",
            "ctxSize": 4096,
            "nGpuLayers": 32,
            "threads": 6,
            "flashAttn": true,
            "kvCacheType": "q8_0",
            "loraPath": null,
            "loraScale": null,
            "mmprojPath": null,
            "chatTemplate": null,
            "backend": "cuda",
            "enableEmbeddings": false,
            "binaryOverride": null
        });
        let deserialized: SidecarLaunchConfig = serde_json::from_value(legacy_json).unwrap();
        assert_eq!(deserialized.threads_batch, None);
        assert_eq!(deserialized.batch_size, None);
        assert_eq!(deserialized.ubatch_size, None);
        assert_eq!(deserialized.parallel_slots, None);
        assert_eq!(deserialized.cache_reuse_tokens, None);
        assert_eq!(deserialized.resolved_device_id, None);
        assert_eq!(deserialized.backend_device_index, None);
    }

    fn make_gpu(name: &str, vendor: GpuVendor, vram_mb: u64, cuda_capable: bool) -> GpuAdapterInfo {
        GpuAdapterInfo {
            name: name.into(),
            vendor,
            vram_total_mb: vram_mb,
            vram_free_mb: Some(vram_mb.saturating_sub(512)),
            driver_version: None,
            cuda_capable,
            compute_capability: None,
            pci_vendor_id: None,
            source: if cuda_capable { "nvml" } else { "dxgi" }.into(),
        }
    }

    #[test]
    fn parses_vulkan_and_cuda_list_devices_and_resolves_hybrid_order_mismatch() {
        let vulkan_output = r#"
ggml_vulkan: Found 2 Vulkan devices:
ggml_vulkan: 0 = Intel(R) UHD Graphics 770 (Intel) | uma: 1 | fp16: 1
ggml_vulkan: 1 = NVIDIA GeForce RTX 4070 Laptop GPU (NVIDIA) | uma: 0 | fp16: 1
Available devices:
  Vulkan0: Intel(R) UHD Graphics 770 (16230 MiB, 16230 MiB free)
  Vulkan1: NVIDIA GeForce RTX 4070 Laptop GPU (8188 MiB, 7900 MiB free)
"#;
        let vk_devices = parse_list_devices_output(vulkan_output);
        assert_eq!(vk_devices.len(), 2);
        assert_eq!(vk_devices[0].id, "Vulkan0");
        assert_eq!(vk_devices[0].backend, "vulkan");
        assert_eq!(vk_devices[0].ordinal, 0);
        assert_eq!(vk_devices[0].name, "Intel(R) UHD Graphics 770");
        assert_eq!(vk_devices[0].vram_total_mb, Some(16230));
        assert_eq!(vk_devices[0].vram_free_mb, Some(16230));
        assert_eq!(vk_devices[1].id, "Vulkan1");
        assert_eq!(vk_devices[1].name, "NVIDIA GeForce RTX 4070 Laptop GPU");
        assert_eq!(vk_devices[1].vram_total_mb, Some(8188));
        assert_eq!(vk_devices[1].vram_free_mb, Some(7900));

        // HardwareProfile.gpus places NVML NVIDIA at index 0 and DXGI Intel at index 1,
        // which is inverted relative to Vulkan0 (Intel) and Vulkan1 (NVIDIA).
        let gpus = vec![
            make_gpu(
                "NVIDIA GeForce RTX 4070 Laptop GPU",
                GpuVendor::Nvidia,
                8192,
                true,
            ),
            make_gpu("Intel(R) UHD Graphics 770", GpuVendor::Intel, 16384, false),
        ];
        assert_eq!(
            resolve_llama_device_id(&gpus, 0, "vulkan", &vk_devices).as_deref(),
            Some("Vulkan1")
        );
        assert_eq!(
            resolve_llama_device_id(&gpus, 1, "vulkan", &vk_devices).as_deref(),
            Some("Vulkan0")
        );
        // CPU backend must never resolve a GPU device ID
        assert_eq!(resolve_llama_device_id(&gpus, 0, "cpu", &vk_devices), None);

        let cuda_output = r#"
Available devices:
  CUDA0: NVIDIA GeForce RTX 3060 (12288 MiB, 11900 MiB free)
  CUDA1: NVIDIA GeForce RTX 4090 (24564 MiB, 23800 MiB free)
"#;
        let cuda_devices = parse_list_devices_output(cuda_output);
        assert_eq!(cuda_devices.len(), 2);
        assert_eq!(cuda_devices[0].id, "CUDA0");
        assert_eq!(cuda_devices[1].id, "CUDA1");

        let cuda_gpus = vec![
            make_gpu("NVIDIA GeForce RTX 4090", GpuVendor::Nvidia, 24576, true),
            make_gpu("NVIDIA GeForce RTX 3060", GpuVendor::Nvidia, 12288, true),
        ];
        assert_eq!(
            resolve_llama_device_id(&cuda_gpus, 0, "cuda", &cuda_devices).as_deref(),
            Some("CUDA1")
        );
        assert_eq!(
            resolve_llama_device_id(&cuda_gpus, 1, "cuda", &cuda_devices).as_deref(),
            Some("CUDA0")
        );
    }

    #[test]
    fn resolves_identical_dual_gpu_cards_deterministically_by_ordinal() {
        let cuda_devices = parse_list_devices_output(
            r#"
Available devices:
  CUDA0: NVIDIA GeForce RTX 4090 (24564 MiB, 23800 MiB free)
  CUDA1: NVIDIA GeForce RTX 4090 (24564 MiB, 23800 MiB free)
"#,
        );
        let dual_cuda_gpus = vec![
            make_gpu("NVIDIA GeForce RTX 4090", GpuVendor::Nvidia, 24576, true),
            make_gpu("NVIDIA GeForce RTX 4090", GpuVendor::Nvidia, 24576, true),
        ];
        assert_eq!(
            resolve_llama_device_id(&dual_cuda_gpus, 0, "cuda", &cuda_devices).as_deref(),
            Some("CUDA0")
        );
        assert_eq!(
            resolve_llama_device_id(&dual_cuda_gpus, 1, "cuda", &cuda_devices).as_deref(),
            Some("CUDA1")
        );

        // Hybrid workstation with Intel iGPU + two identical RTX 4090s on Vulkan
        let vk_devices = parse_list_devices_output(
            r#"
Available devices:
  Vulkan0: Intel(R) UHD Graphics 770 (16230 MiB, 16230 MiB free)
  Vulkan1: NVIDIA GeForce RTX 4090 (24564 MiB, 23800 MiB free)
  Vulkan2: NVIDIA GeForce RTX 4090 (24564 MiB, 23800 MiB free)
"#,
        );
        let hybrid_gpus = vec![
            make_gpu("NVIDIA GeForce RTX 4090", GpuVendor::Nvidia, 24576, true),
            make_gpu("NVIDIA GeForce RTX 4090", GpuVendor::Nvidia, 24576, true),
            make_gpu("Intel(R) UHD Graphics 770", GpuVendor::Intel, 16384, false),
        ];
        assert_eq!(
            resolve_llama_device_id(&hybrid_gpus, 0, "vulkan", &vk_devices).as_deref(),
            Some("Vulkan1")
        );
        assert_eq!(
            resolve_llama_device_id(&hybrid_gpus, 1, "vulkan", &vk_devices).as_deref(),
            Some("Vulkan2")
        );
        assert_eq!(
            resolve_llama_device_id(&hybrid_gpus, 2, "vulkan", &vk_devices).as_deref(),
            Some("Vulkan0")
        );
    }

    #[test]
    fn build_sidecar_command_emits_device_flag_sets_cuda_pci_order_and_falls_back_on_legacy() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();

        let modern_caps = BinaryCapabilities {
            flash_attn_style: FlashAttnStyle::ValueArg,
            supports_cache_ram: true,
            supports_fit: true,
            supports_cache_reuse: true,
            supports_kv_unified: true,
            supports_list_devices: true,
            supports_device: true,
        };
        let legacy_caps = BinaryCapabilities {
            flash_attn_style: FlashAttnStyle::BareFlag,
            supports_cache_ram: false,
            supports_fit: false,
            supports_cache_reuse: false,
            supports_kv_unified: false,
            supports_list_devices: false,
            supports_device: false,
        };

        // 1. Modern Vulkan with resolved device ID emits `--device Vulkan1` and omits GGML_VK_VISIBLE_DEVICES
        let mut vk_cfg = sample_launch_config("vulkan");
        vk_cfg.gpu_device_index = Some(0);
        vk_cfg.resolved_device_id = Some("Vulkan1".into());
        let vk_cmd = build_sidecar_command(
            Path::new("llama-server"),
            &paths,
            &vk_cfg,
            12500,
            "k",
            modern_caps,
            1024,
        );
        let vk_args: Vec<String> = vk_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        let vk_envs: HashMap<String, String> = vk_cmd
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| {
                v.map(|val| {
                    (
                        k.to_string_lossy().to_string(),
                        val.to_string_lossy().to_string(),
                    )
                })
            })
            .collect();
        assert!(vk_args.windows(2).any(|w| w == ["--device", "Vulkan1"]));
        assert!(!vk_envs.contains_key("GGML_VK_VISIBLE_DEVICES"));

        // 2. Modern CUDA with resolved device ID emits `--device CUDA1`, sets CUDA_DEVICE_ORDER=PCI_BUS_ID, and omits CUDA_VISIBLE_DEVICES
        let mut cuda_cfg = sample_launch_config("cuda");
        cuda_cfg.gpu_device_index = Some(0);
        cuda_cfg.resolved_device_id = Some("CUDA1".into());
        let cuda_cmd = build_sidecar_command(
            Path::new("llama-server"),
            &paths,
            &cuda_cfg,
            12501,
            "k",
            modern_caps,
            1024,
        );
        let cuda_args: Vec<String> = cuda_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        let cuda_envs: HashMap<String, String> = cuda_cmd
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| {
                v.map(|val| {
                    (
                        k.to_string_lossy().to_string(),
                        val.to_string_lossy().to_string(),
                    )
                })
            })
            .collect();
        assert!(cuda_args.windows(2).any(|w| w == ["--device", "CUDA1"]));
        assert_eq!(
            cuda_envs.get("CUDA_DEVICE_ORDER").map(String::as_str),
            Some("PCI_BUS_ID")
        );
        assert!(!cuda_envs.contains_key("CUDA_VISIBLE_DEVICES"));

        // 3. Legacy binary without --device falls back to backend-filtered env var
        let gpus = vec![
            make_gpu("Intel(R) UHD Graphics 770", GpuVendor::Intel, 16384, false),
            make_gpu("NVIDIA GeForce RTX 4070", GpuVendor::Nvidia, 8192, true),
        ];
        assert_eq!(
            compute_backend_filtered_device_index(&gpus, 1, "cuda"),
            Some(0)
        );
        assert_eq!(
            compute_backend_filtered_device_index(&gpus, 0, "cuda"),
            None
        );

        let mut legacy_cuda_cfg = sample_launch_config("cuda");
        legacy_cuda_cfg.gpu_device_index = Some(1);
        legacy_cuda_cfg.backend_device_index =
            compute_backend_filtered_device_index(&gpus, 1, "cuda");
        legacy_cuda_cfg.resolved_device_id = Some("CUDA0".into());
        let legacy_cmd = build_sidecar_command(
            Path::new("llama-server"),
            &paths,
            &legacy_cuda_cfg,
            12502,
            "k",
            legacy_caps,
            512,
        );
        let legacy_args: Vec<String> = legacy_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        let legacy_envs: HashMap<String, String> = legacy_cmd
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| {
                v.map(|val| {
                    (
                        k.to_string_lossy().to_string(),
                        val.to_string_lossy().to_string(),
                    )
                })
            })
            .collect();
        assert!(!legacy_args.iter().any(|a| a == "--device"));
        assert_eq!(
            legacy_envs.get("CUDA_DEVICE_ORDER").map(String::as_str),
            Some("PCI_BUS_ID")
        );
        assert_eq!(
            legacy_envs.get("CUDA_VISIBLE_DEVICES").map(String::as_str),
            Some("0")
        );

        // 4. CPU backend must NEVER emit `--device` even if resolved_device_id is populated
        let mut cpu_cfg = sample_launch_config("cpu");
        cpu_cfg.gpu_device_index = Some(1);
        cpu_cfg.resolved_device_id = Some("Vulkan1".into());
        let cpu_cmd = build_sidecar_command(
            Path::new("llama-server"),
            &paths,
            &cpu_cfg,
            12503,
            "k",
            modern_caps,
            512,
        );
        let cpu_args: Vec<String> = cpu_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        let cpu_envs: HashMap<String, String> = cpu_cmd
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| {
                v.map(|val| {
                    (
                        k.to_string_lossy().to_string(),
                        val.to_string_lossy().to_string(),
                    )
                })
            })
            .collect();
        assert!(!cpu_args.iter().any(|a| a == "--device"));
        assert!(!cpu_envs.contains_key("CUDA_DEVICE_ORDER"));
        assert_eq!(
            cpu_envs.get("GGML_VK_VISIBLE_DEVICES").map(String::as_str),
            Some("")
        );
        assert_eq!(
            cpu_envs.get("CUDA_VISIBLE_DEVICES").map(String::as_str),
            Some("")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn probe_llama_devices_executes_and_caches_per_binary_and_backend() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let manager = SidecarManager::new(paths, Client::new());

        let counter_file = tmp.path().join("calls.log");
        let script_path = tmp.path().join("fake-llama-server.sh");
        let script = format!(
            "#!/bin/sh\necho \"$CUDA_DEVICE_ORDER\" >> \"{}\"\necho \"Available devices:\"\necho \"  CUDA0: NVIDIA GeForce RTX 4090 (24564 MiB, 23800 MiB free)\"\n",
            counter_file.display()
        );
        std::fs::write(&script_path, script).unwrap();
        let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script_path, perms).unwrap();

        let cancel = CancellationToken::new();
        let first = manager
            .probe_llama_devices(&script_path, "cuda", &cancel)
            .await
            .unwrap();
        let second = manager
            .probe_llama_devices(&script_path, "cuda", &cancel)
            .await
            .unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].id, "CUDA0");
        assert_eq!(second, first);

        // Second call for same (binary, backend) must hit cache; first call must pass CUDA_DEVICE_ORDER=PCI_BUS_ID
        let calls = std::fs::read_to_string(&counter_file).unwrap();
        let lines: Vec<&str> = calls.lines().collect();
        assert_eq!(lines, vec!["PCI_BUS_ID"]);
    }

    #[test]
    fn parses_effective_n_ctx_from_props_and_slots_payloads() {
        let props = serde_json::json!({
            "default_generation_settings": {
                "n_ctx": 12288,
                "n_predict": -1
            },
            "total_slots": 2
        });
        assert_eq!(parse_n_ctx_from_props(&props), Some(12288));

        let top_level_props = serde_json::json!({ "n_ctx": 6144 });
        assert_eq!(parse_n_ctx_from_props(&top_level_props), Some(6144));

        let missing_props = serde_json::json!({
            "default_generation_settings": { "n_ctx": 0 }
        });
        assert_eq!(parse_n_ctx_from_props(&missing_props), None);

        let slots = serde_json::json!([
            { "id": 0, "n_ctx": 3072, "is_processing": false },
            { "id": 1, "n_ctx": 3072, "is_processing": false }
        ]);
        assert_eq!(parse_n_ctx_from_slots(&slots), Some(3072));

        let wrapped_slots = serde_json::json!({
            "slots": [{ "id": 0, "n_ctx": 2048 }]
        });
        assert_eq!(parse_n_ctx_from_slots(&wrapped_slots), Some(2048));

        let empty_slots = serde_json::json!([]);
        assert_eq!(parse_n_ctx_from_slots(&empty_slots), None);
    }

    #[test]
    fn formats_auto_adjustment_notes_with_fitted_context_length() {
        let (fa, en) = AutoAdjustmentKind::AutoFit.format_note(12288);
        assert!(fa.contains("12288"));
        assert!(en.contains("12288 ctx"));

        let (fa_hybrid, en_hybrid) =
            AutoAdjustmentKind::HybridOffload { n_gpu_layers: 20 }.format_note(3072);
        assert!(fa_hybrid.contains("20"));
        assert!(fa_hybrid.contains("3072"));
        assert!(en_hybrid.contains("20 GPU layers"));
        assert!(en_hybrid.contains("3072 ctx"));
    }

    async fn spawn_mock_readiness_server(
        expected_token: String,
        props_response: Option<(u16, String)>,
        slots_response: Option<(u16, String)>,
        props_delay: Duration,
    ) -> (u16, JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let Ok(n) = stream.read(&mut buf).await else {
                    break;
                };
                if n == 0 {
                    continue;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let auth_header = format!("authorization: bearer {expected_token}");
                let has_auth = req
                    .lines()
                    .any(|line| line.to_ascii_lowercase().trim() == auth_header);

                let first_line = req.lines().next().unwrap_or_default();
                let (status, body) = if !has_auth {
                    (401, r#"{"error":"unauthorized"}"#.to_string())
                } else if first_line.starts_with("GET /props ") {
                    if !props_delay.is_zero() {
                        tokio::time::sleep(props_delay).await;
                    }
                    props_response
                        .clone()
                        .unwrap_or((404, r#"{"error":"not found"}"#.to_string()))
                } else if first_line.starts_with("GET /slots ") {
                    slots_response
                        .clone()
                        .unwrap_or((404, r#"{"error":"not found"}"#.to_string()))
                } else {
                    (404, r#"{"error":"unknown"}"#.to_string())
                };

                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        (port, handle)
    }

    #[tokio::test]
    async fn query_effective_n_ctx_prefers_props_falls_back_to_slots_and_handles_failures() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let manager = SidecarManager::new(paths, Client::builder().no_proxy().build().unwrap());
        let token = "test-session-token";
        let cancel = CancellationToken::new();

        // 1. /props returns fitted n_ctx
        let (port1, h1) = spawn_mock_readiness_server(
            token.to_string(),
            Some((
                200,
                r#"{"default_generation_settings":{"n_ctx":12288}}"#.to_string(),
            )),
            Some((200, r#"[{"id":0,"n_ctx":4096}]"#.to_string())),
            Duration::ZERO,
        )
        .await;
        let ctx1 = manager
            .query_effective_n_ctx(port1, token, &cancel)
            .await
            .unwrap();
        assert_eq!(ctx1, Some(12288));
        h1.abort();

        // 2. /props omits n_ctx -> falls back to /slots
        let (port2, h2) = spawn_mock_readiness_server(
            token.to_string(),
            Some((200, r#"{"default_generation_settings":{}}"#.to_string())),
            Some((200, r#"[{"id":0,"n_ctx":3072}]"#.to_string())),
            Duration::ZERO,
        )
        .await;
        let ctx2 = manager
            .query_effective_n_ctx(port2, token, &cancel)
            .await
            .unwrap();
        assert_eq!(ctx2, Some(3072));
        h2.abort();

        // 3. Both /props and /slots fail -> returns Ok(None) without failing startup
        let (port3, h3) = spawn_mock_readiness_server(
            token.to_string(),
            Some((500, "internal error".to_string())),
            Some((500, "internal error".to_string())),
            Duration::ZERO,
        )
        .await;
        let ctx3 = manager
            .query_effective_n_ctx(port3, token, &cancel)
            .await
            .unwrap();
        assert_eq!(ctx3, None);
        h3.abort();

        // 4. Cancellation token aborts slow /props query promptly
        let (port4, h4) = spawn_mock_readiness_server(
            token.to_string(),
            Some((
                200,
                r#"{"default_generation_settings":{"n_ctx":8192}}"#.to_string(),
            )),
            None,
            Duration::from_secs(5),
        )
        .await;
        let cancel_slow = CancellationToken::new();
        let cancel_trigger = cancel_slow.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            cancel_trigger.cancel();
        });
        let res4 = manager
            .query_effective_n_ctx(port4, token, &cancel_slow)
            .await;
        assert!(matches!(
            res4,
            Err(StartAttemptError::Fatal(AppError::Cancelled))
        ));
        h4.abort();
    }

    #[tokio::test]
    async fn capability_probe_does_not_cache_spawn_failures() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let manager = SidecarManager::new(paths, Client::new());

        let missing_bin = tmp.path().join("nonexistent-llama-server");
        let caps = manager
            .probe_binary_capabilities_with_timeout(&missing_bin, Duration::from_millis(200))
            .await;
        assert_eq!(caps, LEGACY_FALLBACK_CAPABILITIES);
        assert!(
            !manager
                .capabilities_cache
                .lock()
                .await
                .contains_key(&missing_bin),
            "spawn failure fallback must never be cached"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn capability_probe_retries_once_and_skips_cache_on_timeout_or_error() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let manager = SidecarManager::new(paths, Client::new());

        // Script sleeps on calls 1 & 2 (so first probe times out on both attempts),
        // then prints modern --help output on call 3.
        let counter_path = tmp.path().join("counter");
        let script_path = tmp.path().join("fake-llama-server.sh");
        let script = format!(
            "#!/bin/sh\ncount=$(cat '{}' 2>/dev/null || echo 0)\ncount=$((count + 1))\necho $count > '{}'\nif [ \"$count\" -le 2 ]; then\n  sleep 2\nfi\necho '  --flash-attn [on|off|auto]'\necho '  --cache-ram N'\necho '  --cache-reuse N'\necho '  --kv-unified'\necho '  --fit [on|off]'\n",
            counter_path.display(),
            counter_path.display()
        );
        std::fs::write(&script_path, script).unwrap();
        let mut perms = std::fs::metadata(&script_path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script_path, perms).unwrap();

        // First call times out on both attempts -> returns legacy fallback and does NOT cache
        let timed_out = manager
            .probe_binary_capabilities_with_timeout(&script_path, Duration::from_millis(120))
            .await;
        assert_eq!(timed_out, LEGACY_FALLBACK_CAPABILITIES);
        assert!(
            !manager
                .capabilities_cache
                .lock()
                .await
                .contains_key(&script_path),
            "timed-out capability probe must not be cached"
        );

        // Second call succeeds on call 3 -> returns modern capabilities and caches them
        let recovered = manager
            .probe_binary_capabilities_with_timeout(&script_path, Duration::from_secs(2))
            .await;
        assert_eq!(recovered.flash_attn_style, FlashAttnStyle::ValueArg);
        assert!(recovered.supports_cache_ram);
        assert!(recovered.supports_fit);
        assert!(recovered.supports_cache_reuse);
        assert!(recovered.supports_kv_unified);
        assert_eq!(
            manager.capabilities_cache.lock().await.get(&script_path),
            Some(&recovered)
        );

        // Non-zero exit must also not be cached
        let failing_script = tmp.path().join("failing-llama-server.sh");
        std::fs::write(&failing_script, "#!/bin/sh\necho '--fit on'\nexit 1\n").unwrap();
        let mut fail_perms = std::fs::metadata(&failing_script).unwrap().permissions();
        fail_perms.set_mode(0o755);
        std::fs::set_permissions(&failing_script, fail_perms).unwrap();

        let failed_caps = manager
            .probe_binary_capabilities_with_timeout(&failing_script, Duration::from_secs(2))
            .await;
        assert_eq!(failed_caps, LEGACY_FALLBACK_CAPABILITIES);
        assert!(
            !manager
                .capabilities_cache
                .lock()
                .await
                .contains_key(&failing_script),
            "non-zero exit capability probe must not be cached"
        );

        // Clean exit with empty output must not be cached
        let empty_script = tmp.path().join("empty-llama-server.sh");
        std::fs::write(&empty_script, "#!/bin/sh\nexit 0\n").unwrap();
        let mut empty_perms = std::fs::metadata(&empty_script).unwrap().permissions();
        empty_perms.set_mode(0o755);
        std::fs::set_permissions(&empty_script, empty_perms).unwrap();

        let empty_caps = manager
            .probe_binary_capabilities_with_timeout(&empty_script, Duration::from_secs(2))
            .await;
        assert_eq!(empty_caps, LEGACY_FALLBACK_CAPABILITIES);
        assert!(
            !manager
                .capabilities_cache
                .lock()
                .await
                .contains_key(&empty_script),
            "empty output capability probe must not be cached"
        );

        // Single retry recovery: attempt 1 times out, attempt 2 succeeds and caches
        let retry_counter = tmp.path().join("retry-counter");
        let retry_script = tmp.path().join("retry-llama-server.sh");
        let retry_body = format!(
            "#!/bin/sh\ncount=$(cat '{}' 2>/dev/null || echo 0)\ncount=$((count + 1))\necho $count > '{}'\nif [ \"$count\" -eq 1 ]; then\n  sleep 2\nfi\necho '  --flash-attn [on|off|auto]'\necho '  --fit [on|off]'\n",
            retry_counter.display(),
            retry_counter.display()
        );
        std::fs::write(&retry_script, retry_body).unwrap();
        let mut retry_perms = std::fs::metadata(&retry_script).unwrap().permissions();
        retry_perms.set_mode(0o755);
        std::fs::set_permissions(&retry_script, retry_perms).unwrap();

        let retried = manager
            .probe_binary_capabilities_with_timeout(&retry_script, Duration::from_millis(200))
            .await;
        assert_eq!(retried.flash_attn_style, FlashAttnStyle::ValueArg);
        assert!(retried.supports_fit);
        assert_eq!(
            manager.capabilities_cache.lock().await.get(&retry_script),
            Some(&retried)
        );
    }

    #[test]
    fn oom_step1_fit_target_never_shrinks_mmproj_headroom() {
        assert_eq!(next_oom_step1_fit_target_mb(None), 1536);
        assert_eq!(next_oom_step1_fit_target_mb(Some(1024)), 1536);
        assert_eq!(next_oom_step1_fit_target_mb(Some(1536)), 1536);
        assert_eq!(next_oom_step1_fit_target_mb(Some(2436)), 2436);
        assert_eq!(next_oom_step1_fit_target_mb(Some(4096)), 4096);
    }

    #[test]
    fn effective_per_slot_ctx_size_divides_unified_kv_and_preserves_single_slot() {
        // Single-slot GPU retains 100% of ctx_size
        let mut single_gpu = sample_launch_config("cuda");
        single_gpu.ctx_size = 8_192;
        single_gpu.parallel_slots = Some(1);
        assert_eq!(single_gpu.effective_per_slot_ctx_size(), 8_192);

        // CPU backend clamps parallel_slots to 1 and retains 100% of ctx_size
        let mut cpu_cfg = sample_launch_config("cpu");
        cpu_cfg.ctx_size = 8_192;
        cpu_cfg.parallel_slots = Some(2);
        assert_eq!(cpu_cfg.effective_per_slot_ctx_size(), 8_192);

        // Dual-slot GPU divides ctx_size by 2
        let mut dual_gpu = sample_launch_config("cuda");
        dual_gpu.ctx_size = 8_192;
        dual_gpu.parallel_slots = Some(2);
        assert_eq!(dual_gpu.effective_per_slot_ctx_size(), 4_096);

        // 4 slots on 2048 ctx enforces MIN_PER_SLOT_CTX_TOKENS floor (1024)
        let mut floor_gpu = sample_launch_config("cuda");
        floor_gpu.ctx_size = 2_048;
        floor_gpu.parallel_slots = Some(4);
        assert_eq!(
            floor_gpu.effective_per_slot_ctx_size(),
            MIN_PER_SLOT_CTX_TOKENS
        );

        // Small single-slot context (< 1024) never inflates above ctx_size
        let mut tiny_cfg = sample_launch_config("cuda");
        tiny_cfg.ctx_size = 512;
        tiny_cfg.parallel_slots = Some(2);
        assert_eq!(tiny_cfg.effective_per_slot_ctx_size(), 512);

        // Solo desktop requests keep 100% of ctx_size even with parallel_slots > 1 under --kv-unified,
        // while concurrent requests divide by parallel_slots.
        assert_eq!(dual_gpu.effective_ctx_size_for_request(false), 8_192);
        assert_eq!(dual_gpu.effective_ctx_size_for_request(true), 4_096);
        assert_eq!(single_gpu.effective_ctx_size_for_request(false), 8_192);
        assert_eq!(single_gpu.effective_ctx_size_for_request(true), 8_192);
        assert_eq!(cpu_cfg.effective_ctx_size_for_request(false), 8_192);
        assert_eq!(cpu_cfg.effective_ctx_size_for_request(true), 8_192);
    }

    #[test]
    fn parses_mtl0_apple_silicon_device_and_leading_text_memory_tokens() {
        let output = "Available devices:\n  MTL0: Apple M4 Pro (49152 MiB, 36000 MiB free)\n";
        let devices = parse_list_devices_output(output);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].id, "MTL0");
        assert_eq!(devices[0].backend, "metal");
        assert_eq!(devices[0].ordinal, 0);
        assert_eq!(devices[0].name, "Apple M4 Pro");
        assert_eq!(devices[0].vram_total_mb, Some(49_152));
        assert_eq!(devices[0].vram_free_mb, Some(36_000));

        // Leading non-numeric tokens before number/unit parse cleanly
        assert_eq!(parse_memory_token_mb("free 7900 MiB"), Some(7_900));
        assert_eq!(parse_memory_token_mb("approx 7.5 GiB free"), Some(7_680));
        assert_eq!(parse_memory_token_mb("no numbers here"), None);

        // Backend log line detection supports MTL0 and non-zero ordinals without false positives
        assert_eq!(
            detect_backend_from_log_line("MTL0: Apple M4 Pro (49152 MiB, 36000 MiB free)"),
            Some("metal")
        );
        assert_eq!(
            detect_backend_from_log_line("CUDA1: NVIDIA GeForce RTX 4070"),
            Some("cuda")
        );
        assert_eq!(
            detect_backend_from_log_line("Vulkan1: AMD Radeon RX 7900 XT"),
            Some("vulkan")
        );
        assert_eq!(
            detect_backend_from_log_line("html0: not a metal device"),
            None
        );
    }

    #[tokio::test]
    async fn device_probe_does_not_cache_failures_and_respects_cancellation() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let manager = SidecarManager::new(paths, Client::new());
        let cancel = CancellationToken::new();

        // Spawn failure (missing binary) returns empty list and MUST NOT be cached
        let missing_bin = tmp.path().join("nonexistent-llama-server");
        let devices = manager
            .probe_llama_devices_with_timeout(
                &missing_bin,
                "vulkan",
                Duration::from_millis(200),
                &cancel,
            )
            .await
            .unwrap();
        assert!(devices.is_empty());
        assert!(
            !manager
                .devices_cache
                .lock()
                .await
                .contains_key(&(missing_bin.clone(), "vulkan".to_string())),
            "failed device probe must never poison devices_cache"
        );

        // Pre-cancelled token exits immediately with AppError::Cancelled and does not cache
        let pre_cancelled = CancellationToken::new();
        pre_cancelled.cancel();
        let res = manager
            .probe_llama_devices_with_timeout(
                &missing_bin,
                "cuda",
                Duration::from_secs(5),
                &pre_cancelled,
            )
            .await;
        assert!(matches!(res, Err(AppError::Cancelled)));
        assert!(!manager
            .devices_cache
            .lock()
            .await
            .contains_key(&(missing_bin, "cuda".to_string())));
    }
}
