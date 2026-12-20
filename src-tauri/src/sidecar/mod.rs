pub mod job_object;

use std::collections::{HashMap, VecDeque};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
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
use crate::hardware::compute_smart_oom_fallback;
use crate::hardware::cuda_pack::inspect_cuda_pack;
use crate::paths::{to_short_path_if_non_ascii, AppPaths};

use self::job_object::{configure_hidden_command, JobGuard};

const MAX_LOG_LINES: usize = 200;
const BASE_STARTUP_TIMEOUT_SECS: u64 = 90;
const MAX_STARTUP_LOADING_SECS: u64 = 300;
const LOG_DRAIN_TIMEOUT_MS: u64 = 500;
const MAX_PORT_BIND_RETRIES: usize = 2;
const MAX_AUTO_OOM_RETRIES: u8 = 3;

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

enum StartAttemptError {
    AddressInUse(String),
    VramOom(String),
    Fatal(AppError),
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

/// Manages the lifecycle of `llama-server.exe` strictly as an isolated loopback
/// child process (`127.0.0.1`, OS-assigned ephemeral port, per-launch random
/// bearer `--api-key`, Windows Job Object kill-on-close, dedicated `no_proxy` HTTP client,
/// and serialized start/stop lifecycle lock).
pub struct SidecarManager {
    paths: AppPaths,
    local_http: Client,
    lifecycle_lock: Mutex<()>,
    in_flight_start: std::sync::Mutex<Option<Arc<CancellationToken>>>,
    running: Mutex<Option<RunningSidecar>>,
    logs: Arc<Mutex<LogState>>,
    capabilities_cache: Mutex<HashMap<PathBuf, BinaryCapabilities>>,
    #[cfg(test)]
    test_endpoint_override: Mutex<Option<(String, String, SidecarLaunchConfig)>>,
}

impl SidecarManager {
    pub fn new(paths: AppPaths, local_http: Client) -> Self {
        Self {
            paths,
            local_http,
            lifecycle_lock: Mutex::new(()),
            in_flight_start: std::sync::Mutex::new(None),
            running: Mutex::new(None),
            logs: Arc::new(Mutex::new(LogState::default())),
            capabilities_cache: Mutex::new(HashMap::new()),
            #[cfg(test)]
            test_endpoint_override: Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub async fn set_test_endpoint(&self, endpoint: Option<(String, String, SidecarLaunchConfig)>) {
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
        {
            let cache = self.capabilities_cache.lock().await;
            if let Some(&caps) = cache.get(bin_path) {
                return caps;
            }
        }

        let mut cmd = Command::new(bin_path);
        configure_hidden_command(&mut cmd);
        #[cfg(target_os = "macos")]
        if let Some(parent) = bin_path.parent() {
            prepend_macos_dyld_library_path(&mut cmd, parent);
        }
        cmd.arg("--help")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let caps = match tokio::time::timeout(Duration::from_secs(5), cmd.output()).await {
            Ok(Ok(output)) => {
                let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
                if !output.stderr.is_empty() {
                    text.push('\n');
                    text.push_str(&String::from_utf8_lossy(&output.stderr));
                }
                parse_binary_capabilities_from_help(&text)
            }
            _ => BinaryCapabilities {
                flash_attn_style: FlashAttnStyle::BareFlag,
                supports_cache_ram: false,
                supports_fit: false,
                supports_cache_reuse: false,
                supports_kv_unified: false,
            },
        };

        let mut cache = self.capabilities_cache.lock().await;
        cache.insert(bin_path.to_path_buf(), caps);
        caps
    }

    /// Starts `llama-server.exe` with the requested model & LoRA/mmproj profile.
    /// Serialized via `lifecycle_lock` + in-flight startup `CancellationToken` so overlapping
    /// calls cancel any earlier slow startup cleanly and never spawn duplicate processes or
    /// kill a healthy newer instance. Automatically recovers from startup VRAM OOM via a
    /// progressive ladder (tight `--fit on` → layer-aware partial offload → safe CPU fallback).
    pub async fn start(&self, config: SidecarLaunchConfig) -> Result<SidecarStatus, AppError> {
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

        self.stop_locked().await?;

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
        let mut adjustment_note: Option<(String, String)> = None;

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
                Ok(()) => {
                    if let Some((ref fa, ref en)) = adjustment_note {
                        let mut logs = self.logs.lock().await;
                        logs.auto_adjusted_note_fa = Some(fa.clone());
                        logs.auto_adjusted_note_en = Some(en.clone());
                    }
                    let mut guard = self.running.lock().await;
                    if let Some(ref mut proc_state) = *guard {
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
                            active_cfg.auto_fit = true;
                            active_cfg.fit_auto_ctx = true;
                            active_cfg.fit_target_mb = Some(1536);
                            active_cfg.ctx_size = safe_ctx;
                            active_cfg.kv_cache_type = "q8_0".to_string();
                            active_cfg.flash_attn = true;
                            tracing::warn!(
                                "Startup VRAM OOM detected; retrying automatically with --fit on --fit-target 1536 --fit-ctx {safe_ctx} and q8_0 KV cache"
                            );
                            adjustment_note = Some((
                                format!(
                                    "برای جلوگیری از سرریز VRAM، مدل به صورت خودکار با تنظیم هوشمند حافظه گرافیکی (Auto-Fit، حافظه KV فشرده q8_0 و زمینه {safe_ctx}) بارگذاری شد."
                                ),
                                format!(
                                    "VRAM was tight, so FYBY automatically re-fitted GPU layers (Auto-Fit, q8_0 KV cache, {safe_ctx} ctx) to load the model safely."
                                ),
                            ));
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
                                adjustment_note = Some((
                                    format!(
                                        "به دلیل محدودیت VRAM کارت گرافیک، مدل به صورت خودکار روی پردازنده (CPU، زمینه {}) بارگذاری شد.",
                                        active_cfg.ctx_size
                                    ),
                                    format!(
                                        "GPU VRAM was insufficient for this model, so FYBY automatically switched to CPU mode ({} ctx).",
                                        active_cfg.ctx_size
                                    ),
                                ));
                            } else {
                                active_cfg.flash_attn = true;
                                active_cfg.kv_cache_type = next_kv;
                                adjustment_note = Some((
                                    format!(
                                        "برای جلوگیری از سرریز VRAM، مدل به صورت خودکار با بارگذاری ترکیبی ({} لایه روی GPU، حافظه KV فشرده q8_0 و زمینه {}) اجرا شد.",
                                        next_ngl, active_cfg.ctx_size
                                    ),
                                    format!(
                                        "VRAM was tight, so FYBY automatically fell back to hybrid offload ({} GPU layers, q8_0 KV cache, {} ctx).",
                                        next_ngl, active_cfg.ctx_size
                                    ),
                                ));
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
                            adjustment_note = Some((
                                format!(
                                    "به دلیل ناکافی بودن VRAM، مدل به صورت خودکار در حالت ایمن پردازنده (CPU، زمینه {}) بارگذاری شد.",
                                    active_cfg.ctx_size
                                ),
                                format!(
                                    "GPU VRAM could not fit this model, so FYBY automatically loaded it in safe CPU mode ({} ctx).",
                                    active_cfg.ctx_size
                                ),
                            ));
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
    ) -> Result<(), StartAttemptError> {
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
                    return Ok(());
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
        let res = self.stop_locked().await;
        crate::hardware::invalidate_hardware_cache();
        res
    }

    /// Returns `(base_url, api_key, config)` for the active loopback sidecar.
    pub async fn active_endpoint(&self) -> Result<(String, String, SidecarLaunchConfig), AppError> {
        #[cfg(test)]
        if let Some(ep) = self.test_endpoint_override.lock().await.clone() {
            return Ok(ep);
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

/// Parses `<llama-server> --help` output to detect whether `--flash-attn` takes a value
/// (`--flash-attn on`) vs legacy bare flag (`--flash-attn`), whether `--cache-ram` is supported,
/// and whether `--fit` automatic VRAM fitting is available.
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
    BinaryCapabilities {
        flash_attn_style,
        supports_cache_ram,
        supports_fit,
        supports_cache_reuse,
        supports_kv_unified,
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
    if config.backend == "cuda" {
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
        if let Some(idx) = config.gpu_device_index {
            cmd.env("CUDA_VISIBLE_DEVICES", idx.to_string());
        }
    } else if config.backend == "vulkan" {
        if let Some(idx) = config.gpu_device_index {
            cmd.env("GGML_VK_VISIBLE_DEVICES", idx.to_string());
        }
    } else if config.backend == "metal" {
        // Apple Metal uses unified GPU memory on macOS; DYLD_LIBRARY_PATH is configured above.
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

/// Detects active inference backend from `llama-server` startup logs so the UI never
/// displays a false `"cuda"` badge if a Vulkan or CPU build actually ran.
pub fn detect_backend_from_log_line(line: &str) -> Option<&'static str> {
    let lower = line.to_ascii_lowercase();
    if (lower.contains("ggml_cuda_init: found") && !lower.contains("found 0"))
        || lower.contains("cuda0:")
        || (lower.contains("ggml_cuda") && lower.contains("device 0"))
    {
        return Some("cuda");
    }
    if (lower.contains("ggml_vulkan: found") && !lower.contains("found 0"))
        || lower.contains("vulkan0:")
    {
        return Some("vulkan");
    }
    if (lower.contains("ggml_metal")
        && !lower.contains("found 0")
        && !lower.contains("ggml_metal_disable"))
        || lower.contains("metal:")
        || lower.contains("metal0:")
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
"#;
        let modern = parse_binary_capabilities_from_help(modern_help);
        assert_eq!(modern.flash_attn_style, FlashAttnStyle::ValueArg);
        assert!(modern.supports_cache_ram);
        assert!(modern.supports_fit);
        assert!(modern.supports_cache_reuse);
        assert!(modern.supports_kv_unified);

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

        // CUDA pinning test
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
        };
        let legacy_caps = BinaryCapabilities {
            flash_attn_style: FlashAttnStyle::BareFlag,
            supports_cache_ram: false,
            supports_fit: false,
            supports_cache_reuse: false,
            supports_kv_unified: false,
        };

        // 1. Modern GPU launch with -np 2 emits -tb, -b, -ub, -np 2, --kv-unified, and --cache-reuse
        let mut gpu_cfg = sample_launch_config("cuda");
        gpu_cfg.ctx_size = 8192;
        gpu_cfg.threads = 7;
        gpu_cfg.threads_batch = Some(14);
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
        assert!(gpu_args.windows(2).any(|w| w == ["-tb", "14"]));
        assert!(gpu_args.windows(2).any(|w| w == ["-b", "2048"]));
        assert!(gpu_args.windows(2).any(|w| w == ["-ub", "512"]));
        assert!(gpu_args.windows(2).any(|w| w == ["-np", "2"]));
        assert!(gpu_args.iter().any(|a| a == "--kv-unified"));
        assert!(gpu_args.windows(2).any(|w| w == ["--cache-reuse", "256"]));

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
    }
}
