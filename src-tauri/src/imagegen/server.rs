use std::collections::VecDeque;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Weak};
use std::time::{Duration, Instant};

use base64::Engine;
use rand::Rng;
use reqwest::Client;
use serde_json::{json, Value};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::db::atomic_write_bytes;
use crate::error::{describe_windows_exit_code, AppError};
use crate::hardware::HardwareProfile;
use crate::paths::{remove_file_with_retry, to_short_path_if_non_ascii, AppPaths};
use crate::sidecar::job_object::{configure_hidden_command, JobGuard};
use crate::sidecar::SidecarManager;

use super::{
    parse_sd_progress_line, recommend_image_gen_plan, resolve_model_files, sd_server_binary_names,
    snap_dimension, stream_pipe_chunks, GenerateImageRequest, GenerationExecutionOutput,
    ImageGenProgressEvent, ResolvedModelFiles,
};

const MAX_LOG_LINES: usize = 200;
const DEFAULT_IDLE_EVICTION_SECS: u64 = 180;
const DEFAULT_STARTUP_TIMEOUT_SECS: u64 = 120;
const LOG_DRAIN_TIMEOUT_MS: u64 = 500;
const MAX_PORT_BIND_RETRIES: usize = 2;

/// Immutable launch configuration identifying a warm `sd-server` instance.
/// `ImageSidecarManager` keeps the running daemon alive across consecutive requests
/// and only restarts it when any field in this configuration changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageServerLaunchConfig {
    pub binary_path: PathBuf,
    pub diffusion_path: PathBuf,
    pub vae_path: Option<PathBuf>,
    pub llm_path: Option<PathBuf>,
    pub is_standalone_checkpoint: bool,
    pub backend: String,
    pub diffusion_fa: bool,
    pub offload_to_cpu: bool,
    pub clip_on_cpu: bool,
    pub vae_tiling: bool,
    pub threads: u32,
}

/// Error type returned by `ImageSidecarManager::generate` so callers can distinguish
/// startup/availability failures (which fall back transparently to `run_sd_cli_generation`)
/// from fatal/cancellation errors.
#[derive(Debug)]
pub enum ImageServerError {
    /// `sd-server` binary is unavailable or failed to start / become healthy;
    /// caller should fall back to `run_sd_cli_generation`.
    StartupFailed(String),
    /// Fatal error (e.g., `AppError::Cancelled`, missing model files, or request failure).
    Fatal(AppError),
}

struct RunningImageServer {
    child: Child,
    _job: JobGuard,
    port: u16,
    api_key: String,
    config: ImageServerLaunchConfig,
    log_handles: Vec<JoinHandle<()>>,
}

#[derive(Default)]
struct ServerLogState {
    lines: VecDeque<String>,
}

/// Builds the CLI arguments for launching `sd-server` bound strictly to `127.0.0.1`
/// with a per-launch random `--api-key`.
pub fn build_sd_server_args(
    config: &ImageServerLaunchConfig,
    port: u16,
    api_key: &str,
) -> Vec<String> {
    let mut args = Vec::with_capacity(26);
    args.push("--listen-ip".to_string());
    args.push("127.0.0.1".to_string());
    args.push("--listen-port".to_string());
    args.push(port.to_string());
    if !api_key.is_empty() {
        args.push("--api-key".to_string());
        args.push(api_key.to_string());
    }

    let diff = to_short_path_if_non_ascii(&config.diffusion_path);
    if config.is_standalone_checkpoint {
        args.push("-m".to_string());
        args.push(diff.to_string_lossy().to_string());
    } else {
        args.push("--diffusion-model".to_string());
        args.push(diff.to_string_lossy().to_string());
        if let Some(ref vae) = config.vae_path {
            args.push("--vae".to_string());
            args.push(
                to_short_path_if_non_ascii(vae)
                    .to_string_lossy()
                    .to_string(),
            );
        }
        if let Some(ref llm) = config.llm_path {
            args.push("--llm".to_string());
            args.push(
                to_short_path_if_non_ascii(llm)
                    .to_string_lossy()
                    .to_string(),
            );
        }
    }

    if config.diffusion_fa {
        args.push("--diffusion-fa".to_string());
    }
    if config.offload_to_cpu {
        args.push("--offload-to-cpu".to_string());
    }
    if config.clip_on_cpu {
        args.push("--clip-on-cpu".to_string());
    }
    if config.vae_tiling {
        args.push("--vae-tiling".to_string());
    }

    args.push("-t".to_string());
    args.push(config.threads.clamp(1, 32).to_string());
    args.push("-v".to_string());

    args
}

fn strip_sd_extra_args_tags(input: &str) -> String {
    let mut out = input.to_string();
    while out.contains("<sd_cpp_extra_args>") || out.contains("</sd_cpp_extra_args>") {
        out = out
            .replace("<sd_cpp_extra_args>", "")
            .replace("</sd_cpp_extra_args>", "");
    }
    out
}

/// Builds the JSON payload for `sd-server@0915ceb`'s `POST /v1/images/generations`.
///
/// Upstream `examples/server/routes_openai.cpp` ONLY reads `prompt`, `n`, `size`,
/// `output_format`, and `output_compression` from the top-level JSON object and ignores
/// top-level `steps`/`cfg_scale`/`seed`/`negative_prompt`. All sampler/guidance/seed/negative
/// overrides MUST be passed via an inline `<sd_cpp_extra_args>{...}</sd_cpp_extra_args>`
/// block matching `SDGenerationParams::from_json_str` (`examples/common/common.cpp`).
pub fn build_sd_server_generation_payload(
    prompt: &str,
    negative_prompt: &str,
    width: u32,
    height: u32,
    steps: u32,
    cfg_scale: f32,
    seed: i64,
) -> Value {
    let sanitized_prompt = strip_sd_extra_args_tags(prompt);
    let sanitized_negative_prompt = strip_sd_extra_args_tags(negative_prompt);
    let extra_args = json!({
        "negative_prompt": sanitized_negative_prompt.trim(),
        "seed": seed,
        "sample_params": {
            "sample_steps": steps,
            "guidance": {
                "txt_cfg": cfg_scale,
            },
        },
    });
    let extra_json = serde_json::to_string(&extra_args).expect("serialize sd_cpp_extra_args");
    let prompt_with_args =
        format!("{sanitized_prompt} <sd_cpp_extra_args>{extra_json}</sd_cpp_extra_args>");

    json!({
        "prompt": prompt_with_args,
        "size": format!("{width}x{height}"),
        "n": 1,
        "output_format": "png",
    })
}

/// Manages a persistent loopback `sd-server` child process (`127.0.0.1`, ephemeral port,
/// Windows `JobGuard` kill-on-close, `configure_hidden_command`, isolated `backends/sd/`
/// library path, serialized requests, and configurable idle VRAM eviction with optional
/// `llama-server` restoration).
pub struct ImageSidecarManager {
    paths: AppPaths,
    local_http: Client,
    lifecycle_lock: Mutex<()>,
    generation_lock: Mutex<()>,
    running: Mutex<Option<RunningImageServer>>,
    logs: Arc<Mutex<ServerLogState>>,
    active_progress_tx: Arc<StdMutex<Option<mpsc::UnboundedSender<String>>>>,
    idle_timeout: Arc<StdMutex<Duration>>,
    startup_timeout: Arc<StdMutex<Duration>>,
    idle_generation: Arc<AtomicU64>,
    idle_task: Mutex<Option<JoinHandle<()>>>,
    llm_sidecar: StdMutex<Option<Weak<SidecarManager>>>,
}

impl ImageSidecarManager {
    pub fn new(paths: AppPaths, local_http: Client) -> Self {
        Self {
            paths,
            local_http,
            lifecycle_lock: Mutex::new(()),
            generation_lock: Mutex::new(()),
            running: Mutex::new(None),
            logs: Arc::new(Mutex::new(ServerLogState::default())),
            active_progress_tx: Arc::new(StdMutex::new(None)),
            idle_timeout: Arc::new(StdMutex::new(Duration::from_secs(
                DEFAULT_IDLE_EVICTION_SECS,
            ))),
            startup_timeout: Arc::new(StdMutex::new(Duration::from_secs(
                DEFAULT_STARTUP_TIMEOUT_SECS,
            ))),
            idle_generation: Arc::new(AtomicU64::new(0)),
            idle_task: Mutex::new(None),
            llm_sidecar: StdMutex::new(None),
        }
    }

    /// Links the LLM `SidecarManager` via a `Weak` reference so idle eviction can restore
    /// a paused `llama-server` without creating an `Arc` reference cycle.
    pub fn attach_llm_sidecar(&self, sidecar: Weak<SidecarManager>) {
        let mut slot = self.llm_sidecar.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(sidecar);
    }

    /// Configures the idle eviction timeout after which a warm `sd-server` is stopped to free VRAM.
    pub fn set_idle_timeout(&self, timeout: Duration) {
        let mut guard = self.idle_timeout.lock().unwrap_or_else(|e| e.into_inner());
        *guard = timeout;
    }

    pub fn idle_timeout(&self) -> Duration {
        *self.idle_timeout.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(test)]
    pub fn set_startup_timeout(&self, timeout: Duration) {
        let mut guard = self
            .startup_timeout
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *guard = timeout;
    }

    /// Allocates an OS-assigned free loopback port on `127.0.0.1`.
    pub fn allocate_ephemeral_port() -> Result<u16, AppError> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        Ok(listener.local_addr()?.port())
    }

    /// Resolves the `sd-server` binary inside `backends/sd/` or bundled resources.
    pub fn resolve_server_binary(&self) -> Option<PathBuf> {
        self.paths.find_image_binary(sd_server_binary_names(), None)
    }

    /// Returns the PID of the currently running warm `sd-server` process, if alive.
    pub async fn active_pid(&self) -> Option<u32> {
        let mut guard = self.running.lock().await;
        if let Some(ref mut proc_state) = *guard {
            if proc_state.child.try_wait().ok().flatten().is_some() {
                let handles = std::mem::take(&mut proc_state.log_handles);
                *guard = None;
                drop(guard);
                drain_log_handles(handles).await;
                return None;
            }
            return proc_state.child.id();
        }
        None
    }

    /// Returns `true` if a warm `sd-server` process is currently running.
    pub async fn is_running(&self) -> bool {
        self.active_pid().await.is_some()
    }

    /// Stops any running `sd-server` process and cancels any pending idle timer.
    pub async fn stop(&self) -> Result<(), AppError> {
        self.cancel_idle_timer().await;
        let _lifecycle = self.lifecycle_lock.lock().await;
        self.stop_locked().await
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

    async fn cancel_idle_timer(&self) {
        self.idle_generation.fetch_add(1, Ordering::SeqCst);
        let mut guard = self.idle_task.lock().await;
        if let Some(handle) = guard.take() {
            handle.abort();
        }
    }

    /// Schedules an idle eviction task that stops `sd-server` (freeing VRAM) and restores
    /// any paused `llama-server` after `idle_timeout` of inactivity.
    pub async fn schedule_idle_eviction(self: &Arc<Self>) {
        let timeout = self.idle_timeout();
        let gen = self.idle_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let manager = Arc::clone(self);

        let mut guard = self.idle_task.lock().await;
        if let Some(prev) = guard.take() {
            prev.abort();
        }
        *guard = Some(tokio::spawn(async move {
            tokio::time::sleep(timeout).await;
            if manager.idle_generation.load(Ordering::SeqCst) != gen {
                return;
            }
            // Stop warm sd-server if still idle (avoid colliding with a new generation)
            let _gen_guard = manager.generation_lock.lock().await;
            if manager.idle_generation.load(Ordering::SeqCst) != gen {
                return;
            }
            {
                let _lifecycle = manager.lifecycle_lock.lock().await;
                let _ = manager.stop_locked().await;
            }
            // Detach our own JoinHandle before calling `restore_paused_if_needed()` so that
            // `SidecarManager::start`'s `before_start_hook` (which calls `img.stop()` ->
            // `cancel_idle_timer()`) does not abort this task mid-restore.
            {
                let mut task_guard = manager.idle_task.lock().await;
                if manager.idle_generation.load(Ordering::SeqCst) != gen {
                    return;
                }
                let _ = task_guard.take();
            }
            drop(_gen_guard);

            // Restore paused llama-server outside all ImageSidecarManager locks to avoid cycles
            let weak_llm = {
                manager
                    .llm_sidecar
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
            };
            if let Some(llm) = weak_llm.and_then(|w| w.upgrade()) {
                if let Err(err) = llm.restore_paused_if_needed().await {
                    tracing::warn!("Failed to restore paused llama-server after sd-server idle eviction: {err}");
                }
            }
        }));
    }

    /// Ensures `sd-server` is running and healthy with `config`, reusing an existing warm
    /// daemon when alive and matching `config`. Returns `(port, api_key, reused_warm)`.
    async fn ensure_running(
        &self,
        config: ImageServerLaunchConfig,
        cancel: &CancellationToken,
    ) -> Result<(u16, String, bool), ImageServerError> {
        let _lifecycle = self.lifecycle_lock.lock().await;

        if cancel.is_cancelled() {
            return Err(ImageServerError::Fatal(AppError::Cancelled));
        }

        // Reuse existing warm process if alive and config matches
        let existing_conn = {
            let mut guard = self.running.lock().await;
            if let Some(ref mut proc_state) = *guard {
                match proc_state.child.try_wait() {
                    Ok(None) if proc_state.config == config => {
                        Some((proc_state.port, proc_state.api_key.clone()))
                    }
                    Ok(Some(_)) => {
                        let handles = std::mem::take(&mut proc_state.log_handles);
                        *guard = None;
                        drop(guard);
                        drain_log_handles(handles).await;
                        None
                    }
                    _ => None,
                }
            } else {
                None
            }
        };

        if let Some((port, api_key)) = existing_conn {
            if self.check_health(port, &api_key).await {
                return Ok((port, api_key, true));
            }
            tracing::warn!(
                "Warm sd-server on 127.0.0.1:{port} failed health probe; restarting daemon"
            );
        }

        // Stop any stale or differently-configured sd-server before spawning
        let _ = self.stop_locked().await;

        let mut port_retries: usize = 0;
        loop {
            if cancel.is_cancelled() {
                return Err(ImageServerError::Fatal(AppError::Cancelled));
            }

            let port = Self::allocate_ephemeral_port()
                .map_err(|e| ImageServerError::StartupFailed(e.to_string()))?;
            let api_key = SidecarManager::generate_session_api_key();

            {
                let mut logs = self.logs.lock().await;
                logs.lines.clear();
            }

            let args = build_sd_server_args(&config, port, &api_key);
            let mut cmd = Command::new(&config.binary_path);
            cmd.args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);

            if let Some(bin_dir) = config.binary_path.parent() {
                cmd.current_dir(bin_dir);
                #[cfg(target_os = "windows")]
                {
                    let cuda_dir = self.paths.cuda_dir();
                    if cuda_dir.is_dir() {
                        let mut paths_vec = vec![bin_dir.to_path_buf(), cuda_dir];
                        if let Some(existing_path) = std::env::var_os("PATH") {
                            paths_vec.extend(std::env::split_paths(&existing_path));
                        }
                        if let Ok(joined) = std::env::join_paths(paths_vec) {
                            cmd.env("PATH", joined);
                        }
                    }
                }
                #[cfg(target_os = "macos")]
                {
                    let existing = std::env::var("DYLD_LIBRARY_PATH").unwrap_or_default();
                    let combined = if existing.is_empty() {
                        bin_dir.to_string_lossy().to_string()
                    } else {
                        format!("{}:{existing}", bin_dir.display())
                    };
                    cmd.env("DYLD_LIBRARY_PATH", combined);
                }
                #[cfg(all(unix, not(target_os = "macos")))]
                {
                    let existing = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
                    let combined = if existing.is_empty() {
                        bin_dir.to_string_lossy().to_string()
                    } else {
                        format!("{}:{existing}", bin_dir.display())
                    };
                    cmd.env("LD_LIBRARY_PATH", combined);
                }
            }

            configure_hidden_command(&mut cmd);

            let job =
                JobGuard::new().map_err(|e| ImageServerError::StartupFailed(e.to_string()))?;
            let mut child = cmd
                .spawn()
                .map_err(|e| ImageServerError::StartupFailed(format!("spawn sd-server: {e}")))?;
            if let Err(e) = job.assign_child(&child) {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(ImageServerError::StartupFailed(e.to_string()));
            }

            let mut log_handles = Vec::new();
            if let Some(stdout) = child.stdout.take() {
                log_handles.push(spawn_sd_log_reader(
                    stdout,
                    Arc::clone(&self.logs),
                    Arc::clone(&self.active_progress_tx),
                ));
            }
            if let Some(stderr) = child.stderr.take() {
                log_handles.push(spawn_sd_log_reader(
                    stderr,
                    Arc::clone(&self.logs),
                    Arc::clone(&self.active_progress_tx),
                ));
            }

            {
                let mut guard = self.running.lock().await;
                *guard = Some(RunningImageServer {
                    child,
                    _job: job,
                    port,
                    api_key: api_key.clone(),
                    config: config.clone(),
                    log_handles,
                });
            }

            match self.wait_until_ready_locked(port, &api_key, cancel).await {
                Ok(()) => return Ok((port, api_key, false)),
                Err(WaitReadyError::AddressInUse(detail))
                    if port_retries < MAX_PORT_BIND_RETRIES =>
                {
                    port_retries += 1;
                    tracing::warn!(
                        "Port {port} collision on sd-server startup attempt {port_retries}, retrying: {detail}"
                    );
                    let _ = self.stop_locked().await;
                    continue;
                }
                Err(WaitReadyError::Cancelled) => {
                    let _ = self.stop_locked().await;
                    return Err(ImageServerError::Fatal(AppError::Cancelled));
                }
                Err(WaitReadyError::AddressInUse(detail)) | Err(WaitReadyError::Failed(detail)) => {
                    let _ = self.stop_locked().await;
                    return Err(ImageServerError::StartupFailed(detail));
                }
            }
        }
    }

    async fn check_health(&self, port: u16, api_key: &str) -> bool {
        let models_url = format!("http://127.0.0.1:{port}/v1/models");
        let mut req = self
            .local_http
            .get(&models_url)
            .timeout(Duration::from_secs(2));
        if !api_key.is_empty() {
            req = req.bearer_auth(api_key);
        }
        match req.send().await {
            Ok(resp) if resp.status().is_success() => return true,
            Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND => {}
            _ => return false,
        }

        let root_url = format!("http://127.0.0.1:{port}/");
        self.local_http
            .get(&root_url)
            .timeout(Duration::from_secs(2))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success())
    }

    async fn wait_until_ready_locked(
        &self,
        port: u16,
        api_key: &str,
        cancel: &CancellationToken,
    ) -> Result<(), WaitReadyError> {
        let timeout = *self
            .startup_timeout
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let deadline = tokio::time::Instant::now() + timeout;

        while tokio::time::Instant::now() < deadline {
            if cancel.is_cancelled() {
                return Err(WaitReadyError::Cancelled);
            }

            let exited_info = {
                let mut guard = self.running.lock().await;
                if let Some(ref mut proc_state) = *guard {
                    if let Ok(Some(status)) = proc_state.child.try_wait() {
                        let handles = std::mem::take(&mut proc_state.log_handles);
                        *guard = None;
                        Some((status, handles))
                    } else {
                        None
                    }
                } else {
                    return Err(WaitReadyError::Failed(
                        "sd-server process disappeared during startup".to_string(),
                    ));
                }
            };

            if let Some((status, handles)) = exited_info {
                drain_log_handles(handles).await;
                let tail = self.recent_log_tail(6).await;
                if is_address_in_use_log(&tail) {
                    return Err(WaitReadyError::AddressInUse(tail));
                }
                if let Some((diag, _)) = describe_windows_exit_code(status.code()) {
                    return Err(WaitReadyError::Failed(diag.to_string()));
                }
                return Err(WaitReadyError::Failed(if tail.is_empty() {
                    format!("sd-server exited prematurely with status {status}")
                } else {
                    tail
                }));
            }

            let healthy = tokio::select! {
                _ = cancel.cancelled() => return Err(WaitReadyError::Cancelled),
                ok = self.check_health(port, api_key) => ok,
            };
            if healthy {
                return Ok(());
            }

            tokio::select! {
                _ = cancel.cancelled() => return Err(WaitReadyError::Cancelled),
                _ = tokio::time::sleep(Duration::from_millis(150)) => {}
            }
        }

        Err(WaitReadyError::Failed(format!(
            "sd-server timed out waiting to become ready after {}s",
            timeout.as_secs()
        )))
    }

    async fn recent_log_tail(&self, count: usize) -> String {
        let logs = self.logs.lock().await;
        logs.lines
            .iter()
            .rev()
            .take(count)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ")
    }

    /// Generates an image using the persistent loopback `sd-server` daemon.
    /// Reuses the warm daemon if alive with matching model/backend/memory flags,
    /// streams live progress from `sd-server` output, and reschedules idle VRAM eviction.
    #[allow(clippy::too_many_arguments)]
    pub async fn generate<F>(
        self: &Arc<Self>,
        hw: &HardwareProfile,
        job_id: &str,
        req: &GenerateImageRequest,
        effective_prompt: &str,
        unloaded_llm_for_vram: bool,
        cancel: CancellationToken,
        on_progress: F,
    ) -> Result<GenerationExecutionOutput, ImageServerError>
    where
        F: FnMut(ImageGenProgressEvent) + Send,
    {
        let binary_path = self.resolve_server_binary().ok_or_else(|| {
            ImageServerError::StartupFailed("sd-server binary not found".to_string())
        })?;

        let files: ResolvedModelFiles =
            resolve_model_files(&self.paths, hw, req).map_err(ImageServerError::Fatal)?;
        let plan = recommend_image_gen_plan(hw);

        let width = snap_dimension(req.width);
        let height = snap_dimension(req.height);
        let steps = req.steps.clamp(1, 50);
        let cfg_scale = req.cfg_scale.clamp(1.0, 15.0);
        let resolved_seed = if req.seed < 0 {
            rand::thread_rng().gen_range(1..=2_147_483_647i64)
        } else {
            req.seed
        };

        let diffusion_fa = req.diffusion_fa.unwrap_or(plan.diffusion_fa);
        let offload_to_cpu = req.offload_to_cpu.unwrap_or(plan.offload_to_cpu);
        let clip_on_cpu = req.clip_on_cpu.unwrap_or(plan.clip_on_cpu);
        let vae_tiling = req
            .vae_tiling
            .unwrap_or(plan.vae_tiling || (width * height > 1024 * 1024));

        let launch_cfg = ImageServerLaunchConfig {
            binary_path,
            diffusion_path: files.diffusion_path,
            vae_path: files.vae_path,
            llm_path: files.llm_path,
            is_standalone_checkpoint: files.is_standalone_checkpoint,
            backend: plan.backend.clone(),
            diffusion_fa,
            offload_to_cpu,
            clip_on_cpu,
            vae_tiling,
            threads: plan.threads,
        };

        // Cancel idle eviction and serialize GPU access
        self.cancel_idle_timer().await;
        let _gen_guard = self.generation_lock.lock().await;

        let res = self
            .generate_locked(
                launch_cfg,
                job_id,
                req,
                effective_prompt,
                width,
                height,
                steps,
                cfg_scale,
                resolved_seed,
                unloaded_llm_for_vram,
                cancel,
                on_progress,
            )
            .await;

        drop(_gen_guard);
        if res.is_ok() || self.is_running().await {
            self.schedule_idle_eviction().await;
        }

        res
    }

    #[allow(clippy::too_many_arguments)]
    async fn generate_locked<F>(
        self: &Arc<Self>,
        launch_cfg: ImageServerLaunchConfig,
        job_id: &str,
        req: &GenerateImageRequest,
        effective_prompt: &str,
        width: u32,
        height: u32,
        steps: u32,
        cfg_scale: f32,
        resolved_seed: i64,
        unloaded_llm_for_vram: bool,
        cancel: CancellationToken,
        mut on_progress: F,
    ) -> Result<GenerationExecutionOutput, ImageServerError>
    where
        F: FnMut(ImageGenProgressEvent) + Send,
    {
        if cancel.is_cancelled() {
            return Err(ImageServerError::Fatal(AppError::Cancelled));
        }

        tokio::fs::create_dir_all(self.paths.images_dir())
            .await
            .map_err(|e| ImageServerError::Fatal(e.into()))?;
        let output_path = self.paths.images_dir().join(format!("fyby-{job_id}.png"));

        let started = Instant::now();

        on_progress(ImageGenProgressEvent {
            job_id: job_id.to_string(),
            stage: "loading".to_string(),
            current_step: 0,
            total_steps: steps,
            percent: 5.0,
            message_fa: "در حال آماده‌سازی سرویس پایدار sd-server و بررسی مدل در حافظه…".to_string(),
            message_en: "Preparing warm sd-server process…".to_string(),
            unloaded_llm_for_vram,
        });

        let (port, api_key, reused_warm) = match self.ensure_running(launch_cfg, &cancel).await {
            Ok(v) => v,
            Err(ImageServerError::Fatal(AppError::Cancelled)) => {
                on_progress(ImageGenProgressEvent {
                    job_id: job_id.to_string(),
                    stage: "cancelled".to_string(),
                    current_step: 0,
                    total_steps: steps,
                    percent: 0.0,
                    message_fa: "تولید تصویر متوقف شد.".to_string(),
                    message_en: "Image generation cancelled.".to_string(),
                    unloaded_llm_for_vram,
                });
                return Err(ImageServerError::Fatal(AppError::Cancelled));
            }
            Err(err) => return Err(err),
        };

        let mut last_percent = if reused_warm { 15.0 } else { 10.0 };
        if reused_warm {
            on_progress(ImageGenProgressEvent {
                job_id: job_id.to_string(),
                stage: "encoding".to_string(),
                current_step: 0,
                total_steps: steps,
                percent: last_percent,
                message_fa: "استفاده مجدد از وزن‌های آماده در حافظه (sd-server) و کدگذاری پرامپت…"
                    .to_string(),
                message_en: "Reusing warm weights in sd-server and encoding prompt…".to_string(),
                unloaded_llm_for_vram,
            });
        }

        let payload = build_sd_server_generation_payload(
            effective_prompt,
            req.negative_prompt.as_deref().unwrap_or(""),
            width,
            height,
            steps,
            cfg_scale,
            resolved_seed,
        );

        let (prog_tx, mut prog_rx) = mpsc::unbounded_channel::<String>();
        let _progress_guard = ProgressTapGuard::install(&self.active_progress_tx, prog_tx);

        let url = format!("http://127.0.0.1:{port}/v1/images/generations");
        let mut req_builder = self.local_http.post(&url).json(&payload);
        if !api_key.is_empty() {
            req_builder = req_builder.bearer_auth(&api_key);
        }
        let http_fut = req_builder.send();
        tokio::pin!(http_fut);

        let response = loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    drop(_progress_guard);
                    let _ = self.stop().await;
                    let _ = remove_file_with_retry(&output_path).await;
                    on_progress(ImageGenProgressEvent {
                        job_id: job_id.to_string(),
                        stage: "cancelled".to_string(),
                        current_step: 0,
                        total_steps: steps,
                        percent: 0.0,
                        message_fa: "تولید تصویر متوقف شد.".to_string(),
                        message_en: "Image generation cancelled.".to_string(),
                        unloaded_llm_for_vram,
                    });
                    return Err(ImageServerError::Fatal(AppError::Cancelled));
                }
                maybe_line = prog_rx.recv() => {
                    if let Some(line) = maybe_line {
                        if let Some(parsed) = parse_sd_progress_line(&line, steps) {
                            let monotonic_pct = parsed.percent.max(last_percent);
                            last_percent = monotonic_pct;
                            on_progress(ImageGenProgressEvent {
                                job_id: job_id.to_string(),
                                stage: parsed.stage,
                                current_step: parsed.current_step,
                                total_steps: parsed.total_steps,
                                percent: monotonic_pct,
                                message_fa: parsed.message_fa,
                                message_en: parsed.message_en,
                                unloaded_llm_for_vram,
                            });
                        }
                    }
                }
                res = &mut http_fut => {
                    break res;
                }
            }
        };

        drop(_progress_guard);

        let resp = match response {
            Ok(r) => r,
            Err(err) => {
                let tail = self.recent_log_tail(6).await;
                let _ = self.stop().await;
                let detail = if tail.is_empty() {
                    format!("sd-server request failed: {err}")
                } else {
                    format!("sd-server request failed: {err} ({tail})")
                };
                return Err(ImageServerError::Fatal(AppError::ImageGenFailed(detail)));
            }
        };

        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            return Err(ImageServerError::Fatal(AppError::ImageGenFailed(format!(
                "sd-server returned HTTP {status}: {}",
                err_body.trim()
            ))));
        }

        let body: Value = resp.json().await.map_err(|e| {
            ImageServerError::Fatal(AppError::ImageGenFailed(format!(
                "Invalid JSON response from sd-server: {e}"
            )))
        })?;

        let png_bytes = decode_sd_server_image_bytes(&body).map_err(ImageServerError::Fatal)?;

        on_progress(ImageGenProgressEvent {
            job_id: job_id.to_string(),
            stage: "saving".to_string(),
            current_step: steps,
            total_steps: steps,
            percent: 97.0f64.max(last_percent),
            message_fa: "در حال ذخیره تصویر PNG در نگارخانه محلی…".to_string(),
            message_en: "Saving PNG to local gallery…".to_string(),
            unloaded_llm_for_vram,
        });

        let out_for_write = output_path.clone();
        let file_size_bytes = png_bytes.len() as u64;
        tokio::task::spawn_blocking(move || atomic_write_bytes(&out_for_write, &png_bytes))
            .await
            .map_err(|e| {
                ImageServerError::Fatal(AppError::Io(format!("Failed to save PNG image: {e}")))
            })?
            .map_err(ImageServerError::Fatal)?;

        on_progress(ImageGenProgressEvent {
            job_id: job_id.to_string(),
            stage: "completed".to_string(),
            current_step: steps,
            total_steps: steps,
            percent: 100.0,
            message_fa: "تصویر با موفقیت ساخته شد.".to_string(),
            message_en: "Image generated successfully.".to_string(),
            unloaded_llm_for_vram,
        });

        Ok(GenerationExecutionOutput {
            resolved_seed,
            width,
            height,
            steps,
            cfg_scale,
            generation_ms: started.elapsed().as_millis() as u64,
            output_path,
            file_size_bytes,
        })
    }
}

enum WaitReadyError {
    AddressInUse(String),
    Cancelled,
    Failed(String),
}

struct ProgressTapGuard<'a> {
    slot: &'a StdMutex<Option<mpsc::UnboundedSender<String>>>,
}

impl<'a> ProgressTapGuard<'a> {
    fn install(
        slot: &'a StdMutex<Option<mpsc::UnboundedSender<String>>>,
        tx: mpsc::UnboundedSender<String>,
    ) -> Self {
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(tx);
        Self { slot }
    }
}

impl Drop for ProgressTapGuard<'_> {
    fn drop(&mut self) {
        let mut guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }
}

fn spawn_sd_log_reader<R>(
    mut reader: R,
    logs: Arc<Mutex<ServerLogState>>,
    progress_tx: Arc<StdMutex<Option<mpsc::UnboundedSender<String>>>>,
) -> JoinHandle<()>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let (tx, mut rx) = mpsc::channel::<String>(128);
        let pump = tokio::spawn(async move {
            stream_pipe_chunks(&mut reader, tx).await;
        });

        while let Some(line) = rx.recv().await {
            {
                let mut state = logs.lock().await;
                if state.lines.len() >= MAX_LOG_LINES {
                    state.lines.pop_front();
                }
                state.lines.push_back(line.clone());
            }
            if let Ok(guard) = progress_tx.lock() {
                if let Some(ref sender) = *guard {
                    let _ = sender.send(line);
                }
            }
        }

        let _ = pump.await;
    })
}

async fn drain_log_handles(handles: Vec<JoinHandle<()>>) {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(LOG_DRAIN_TIMEOUT_MS);
    for handle in handles {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            handle.abort();
        } else if tokio::time::timeout(remaining, handle).await.is_err() {
            // Timed out waiting for pipe EOF
        }
    }
}

fn is_address_in_use_log(log_tail: &str) -> bool {
    let lower = log_tail.to_ascii_lowercase();
    lower.contains("address already in use")
        || lower.contains("eaddrinuse")
        || lower.contains("failed to bind")
        || lower.contains("bind failed")
}

/// Decodes `data[0].b64_json` from an OpenAI-compatible `/v1/images/generations` response.
pub fn decode_sd_server_image_bytes(body: &Value) -> Result<Vec<u8>, AppError> {
    let b64 = body
        .get("data")
        .and_then(|d| d.as_array())
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("b64_json"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::ImageGenFailed("پاسخ sd-server فاقد داده تصویر base64 معتبر بود.".to_string())
        })?;

    let raw_b64 = b64
        .strip_prefix("data:image/png;base64,")
        .or_else(|| b64.split_once(";base64,").map(|(_, rest)| rest))
        .unwrap_or(b64);

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(raw_b64)
        .map_err(|e| AppError::ImageGenFailed(format!("خطا در رمزگشایی تصویر sd-server: {e}")))?;

    if bytes.is_empty() {
        return Err(AppError::ImageGenFailed(
            "فایل خروجی PNG از sd-server خالی است.".to_string(),
        ));
    }

    Ok(bytes)
}

/// Helper to check whether a path is a non-empty binary override.
pub fn normalize_binary_override(override_opt: Option<&str>) -> Option<PathBuf> {
    override_opt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

/// Helper for tests and diagnostics: checks whether a given path exists as a file.
pub fn is_valid_override_path(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::hardware::{GpuAdapterInfo, GpuVendor, ModelLaunchRecommendation};
    #[cfg(unix)]
    use crate::imagegen::run_sd_cli_generation;
    #[cfg(unix)]
    use crate::sidecar::SidecarLaunchConfig;

    #[cfg(unix)]
    fn make_mock_hw() -> HardwareProfile {
        HardwareProfile {
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            cpu_name: "Test CPU".to_string(),
            cpu_cores_physical: 8,
            cpu_cores_performance: None,
            cpu_cores_logical: 16,
            ram_total_mb: 16384,
            ram_available_mb: 8192,
            gpus: vec![GpuAdapterInfo {
                name: "RTX 4060".to_string(),
                vendor: GpuVendor::Nvidia,
                vram_total_mb: 8192,
                vram_free_mb: Some(7200),
                driver_version: Some("566.14".to_string()),
                cuda_capable: true,
                compute_capability: None,
                pci_vendor_id: Some(0x10DE),
                source: "nvml".to_string(),
            }],
            primary_gpu: Some(GpuAdapterInfo {
                name: "RTX 4060".to_string(),
                vendor: GpuVendor::Nvidia,
                vram_total_mb: 8192,
                vram_free_mb: Some(7200),
                driver_version: Some("566.14".to_string()),
                cuda_capable: true,
                compute_capability: None,
                pci_vendor_id: Some(0x10DE),
                source: "nvml".to_string(),
            }),
            recommended_backend: "vulkan".to_string(),
            nvidia_detected: true,
            cuda_pack_installed: false,
            cuda_pack_dir: String::new(),
            default_recommendation: ModelLaunchRecommendation {
                recommended_quant: "Q4_K_M".to_string(),
                n_gpu_layers: 999,
                ctx_size: 4096,
                flash_attn: true,
                kv_cache_type: "q8_0".to_string(),
                threads: 7,
                estimated_vram_mb: 4800,
                fit_status: "full_gpu".to_string(),
                summary_fa: String::new(),
            },
        }
    }

    #[cfg(unix)]
    fn make_custom_request(model_file: &Path) -> GenerateImageRequest {
        GenerateImageRequest {
            prompt: "Persian garden at sunset".to_string(),
            enhanced_prompt: None,
            negative_prompt: Some("blurry".to_string()),
            style_preset: None,
            model_id: "custom".to_string(),
            width: 512,
            height: 512,
            steps: 4,
            cfg_scale: 1.0,
            seed: 42,
            offload_to_cpu: Some(true),
            clip_on_cpu: Some(true),
            vae_tiling: Some(true),
            diffusion_fa: Some(true),
            auto_unload_llm: Some(false),
            binary_override: None,
            custom_diffusion_path: Some(model_file.to_string_lossy().to_string()),
            custom_vae_path: None,
            custom_llm_path: None,
        }
    }

    #[test]
    fn builds_loopback_sd_server_args_and_generation_payload() {
        let cfg = ImageServerLaunchConfig {
            binary_path: PathBuf::from("sd-server"),
            diffusion_path: PathBuf::from("z_image_turbo-Q4_0.gguf"),
            vae_path: Some(PathBuf::from("ae.safetensors")),
            llm_path: Some(PathBuf::from("Qwen3-4B.gguf")),
            is_standalone_checkpoint: false,
            backend: "cuda".to_string(),
            diffusion_fa: true,
            offload_to_cpu: true,
            clip_on_cpu: false,
            vae_tiling: true,
            threads: 6,
        };
        let args = build_sd_server_args(&cfg, 18421, "test-secret-api-key");
        assert_eq!(args[0], "--listen-ip");
        assert_eq!(args[1], "127.0.0.1");
        assert_eq!(args[2], "--listen-port");
        assert_eq!(args[3], "18421");
        assert_eq!(args[4], "--api-key");
        assert_eq!(args[5], "test-secret-api-key");
        assert!(args.contains(&"--diffusion-model".to_string()));
        assert!(args.contains(&"--vae".to_string()));
        assert!(args.contains(&"--llm".to_string()));
        assert!(args.contains(&"--diffusion-fa".to_string()));
        assert!(args.contains(&"--offload-to-cpu".to_string()));
        assert!(!args.contains(&"--clip-on-cpu".to_string()));
        assert!(args.contains(&"--vae-tiling".to_string()));

        let payload =
            build_sd_server_generation_payload("a lotus", "blurry", 1024, 768, 8, 1.0, 1234);
        assert_eq!(payload["size"], "1024x768");
        assert_eq!(payload["n"], 1);
        assert_eq!(payload["output_format"], "png");
        // Verify legacy top-level keys ignored by sd-server@0915ceb /v1/images/generations are absent
        assert!(payload.get("steps").is_none());
        assert!(payload.get("sample_steps").is_none());
        assert!(payload.get("cfg_scale").is_none());
        assert!(payload.get("seed").is_none());
        assert!(payload.get("negative_prompt").is_none());

        // Verify exact <sd_cpp_extra_args> JSON schema parsed by SDGenerationParams::from_json_str
        let prompt_str = payload["prompt"].as_str().expect("prompt string");
        assert!(prompt_str.starts_with("a lotus <sd_cpp_extra_args>"));
        let start =
            prompt_str.find("<sd_cpp_extra_args>").expect("open tag") + "<sd_cpp_extra_args>".len();
        let end = prompt_str.find("</sd_cpp_extra_args>").expect("close tag");
        let extra: Value =
            serde_json::from_str(&prompt_str[start..end]).expect("valid extra args JSON");
        assert_eq!(extra["negative_prompt"], "blurry");
        assert_eq!(extra["seed"], 1234);
        assert_eq!(extra["sample_params"]["sample_steps"], 8);
        assert_eq!(extra["sample_params"]["guidance"]["txt_cfg"], 1.0);
    }

    #[test]
    fn strips_sd_cpp_extra_args_tags_from_both_prompt_and_negative_prompt() {
        let payload = build_sd_server_generation_payload(
            "cat <sd_cpp_extra_args>{\"seed\":999}</sd_cpp_extra_args> in garden",
            "  blurry </sd_cpp_extra_args> bad <sd_cpp_extra_args>x</sd_cpp_ex</sd_cpp_extra_args>tra_args>  ",
            512,
            512,
            4,
            1.5,
            42,
        );
        let prompt_str = payload["prompt"].as_str().expect("prompt string");
        assert_eq!(
            prompt_str.matches("<sd_cpp_extra_args>").count(),
            1,
            "must contain exactly one opening <sd_cpp_extra_args> tag"
        );
        assert_eq!(
            prompt_str.matches("</sd_cpp_extra_args>").count(),
            1,
            "must contain exactly one closing </sd_cpp_extra_args> tag"
        );

        let start =
            prompt_str.find("<sd_cpp_extra_args>").expect("open tag") + "<sd_cpp_extra_args>".len();
        let end = prompt_str.find("</sd_cpp_extra_args>").expect("close tag");
        let extra: Value = serde_json::from_str(&prompt_str[start..end])
            .expect("non-greedy extraction must yield valid JSON");
        let neg = extra["negative_prompt"]
            .as_str()
            .expect("negative_prompt string");
        assert!(!neg.contains("<sd_cpp_extra_args>"));
        assert!(!neg.contains("</sd_cpp_extra_args>"));
        assert_eq!(neg, "blurry  bad x");
        assert_eq!(extra["seed"], 42);
    }

    #[test]
    fn decodes_plain_and_data_url_prefixed_b64_png_responses() {
        let sample = b"\x89PNG\r\n\x1a\nfake-png-bytes";
        let b64 = base64::engine::general_purpose::STANDARD.encode(sample);

        let plain = json!({ "data": [{ "b64_json": b64 }] });
        assert_eq!(decode_sd_server_image_bytes(&plain).unwrap(), sample);

        let prefixed = json!({
            "data": [{ "b64_json": format!("data:image/png;base64,{b64}") }]
        });
        assert_eq!(decode_sd_server_image_bytes(&prefixed).unwrap(), sample);

        let empty = json!({ "data": [] });
        assert!(decode_sd_server_image_bytes(&empty).is_err());
    }

    #[cfg(unix)]
    fn write_executable_script(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    const MOCK_SD_SERVER_PY: &str = r#"#!/usr/bin/env python3
import base64
import json
import re
import socketserver
import sys
import time
from http.server import BaseHTTPRequestHandler, HTTPServer

port = 0
expected_api_key = ""
args = sys.argv[1:]
for i, a in enumerate(args):
    if a == "--listen-port" and i + 1 < len(args):
        port = int(args[i + 1])
    elif a == "--api-key" and i + 1 < len(args):
        expected_api_key = args[i + 1]

if not expected_api_key:
    sys.stderr.write("missing required --api-key\n")
    sys.exit(2)

PNG_B64 = base64.b64encode(b"\x89PNG\r\n\x1a\nmock-sd-server-png").decode("ascii")
EXTRA_RE = re.compile(r"<sd_cpp_extra_args>(.*?)</sd_cpp_extra_args>")

class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass
    def _check_auth(self):
        auth = self.headers.get("Authorization", "")
        if auth != f"Bearer {expected_api_key}":
            self.send_response(401)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"error":"unauthorized"}')
            return False
        return True
    def do_GET(self):
        if self.path == "/v1/models":
            if not self._check_auth():
                return
            body = json.dumps({"data": [{"id": "mock-sd"}]}).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        elif self.path == "/":
            body = b"Stable Diffusion Server is running"
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_response(404)
            self.end_headers()
    def do_POST(self):
        if self.path != "/v1/images/generations":
            self.send_response(404)
            self.end_headers()
            return
        if not self._check_auth():
            return
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length)
        req = json.loads(raw.decode("utf-8"))
        # Strictly reject legacy top-level keys ignored by real sd-server@0915ceb
        for forbidden in ("steps", "sample_steps", "cfg_scale", "seed", "negative_prompt"):
            if forbidden in req:
                self.send_response(400)
                self.end_headers()
                self.wfile.write(f"unexpected top-level key: {forbidden}".encode("utf-8"))
                return
        prompt = req.get("prompt", "")
        m = EXTRA_RE.search(prompt)
        if not m:
            self.send_response(400)
            self.end_headers()
            self.wfile.write(b"missing <sd_cpp_extra_args>")
            return
        extra = json.loads(m.group(1))
        sp = extra.get("sample_params", {})
        guidance = sp.get("guidance", {})
        if not (
            isinstance(extra.get("seed"), int)
            and isinstance(extra.get("negative_prompt"), str)
            and isinstance(sp.get("sample_steps"), int)
            and isinstance(guidance.get("txt_cfg"), (int, float))
        ):
            self.send_response(400)
            self.end_headers()
            self.wfile.write(b"invalid sd_cpp_extra_args schema")
            return
        clean_prompt = EXTRA_RE.sub("", prompt).strip()
        if clean_prompt == "SLOW_CANCEL_TEST":
            time.sleep(10)
        print("  |=========>         | 2/4 - 0.1s/it", flush=True)
        print("[INFO] sampling completed, decoding latent...", flush=True)
        body = json.dumps({"created": 1, "data": [{"b64_json": PNG_B64}]}).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

class FastHTTPServer(HTTPServer):
    def server_bind(self):
        socketserver.TCPServer.server_bind(self)
        host, bound_port = self.server_address[:2]
        self.server_name = host
        self.server_port = bound_port

FastHTTPServer(("127.0.0.1", port), Handler).serve_forever()
"#;

    #[cfg(unix)]
    const MOCK_LLAMA_SERVER_PY: &str = r#"#!/usr/bin/env python3
import json
import socketserver
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

args = sys.argv[1:]
if "--help" in args:
    print("--flash-attn [on|off|auto] --cache-ram --fit --cache-reuse --kv-unified")
    sys.exit(0)

port = 0
for i, a in enumerate(args):
    if a == "--port" and i + 1 < len(args):
        port = int(args[i + 1])

class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass
    def do_GET(self):
        if self.path == "/health":
            body = json.dumps({"status": "ok"}).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_response(404)
            self.end_headers()

class FastHTTPServer(HTTPServer):
    def server_bind(self):
        socketserver.TCPServer.server_bind(self)
        host, bound_port = self.server_address[:2]
        self.server_name = host
        self.server_port = bound_port

FastHTTPServer(("127.0.0.1", port), Handler).serve_forever()
"#;

    #[cfg(unix)]
    #[tokio::test]
    async fn consecutive_generations_reuse_warm_sd_server_and_restart_on_config_change() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let model_file = paths.image_models_dir().join("mock-model.gguf");
        std::fs::write(&model_file, b"gguf").unwrap();

        let server_bin = paths.sd_dir().join("sd-server");
        write_executable_script(&server_bin, MOCK_SD_SERVER_PY);

        let local_http = Client::builder().no_proxy().build().unwrap();
        let mgr = Arc::new(ImageSidecarManager::new(paths.clone(), local_http));
        mgr.set_idle_timeout(Duration::from_secs(60));
        let hw = make_mock_hw();

        let req1 = make_custom_request(&model_file);
        let out1 = mgr
            .generate(
                &hw,
                "job-1",
                &req1,
                &req1.prompt,
                false,
                CancellationToken::new(),
                |_| {},
            )
            .await
            .expect("first generation should succeed");
        assert!(out1.output_path.is_file());
        assert_eq!(out1.resolved_seed, 42);
        let pid1 = mgr.active_pid().await.expect("warm sd-server pid");

        // Second generation with identical model/flags must reuse the exact same warm PID
        let out2 = mgr
            .generate(
                &hw,
                "job-2",
                &req1,
                "Another prompt with same model",
                false,
                CancellationToken::new(),
                |_| {},
            )
            .await
            .expect("second generation should succeed");
        assert!(out2.output_path.is_file());
        let pid2 = mgr.active_pid().await.expect("still warm sd-server pid");
        assert_eq!(
            pid1, pid2,
            "consecutive generations with same model/flags must reuse one warm sd-server process"
        );

        // Changing a memory flag must restart sd-server with a fresh PID
        let mut req3 = make_custom_request(&model_file);
        req3.vae_tiling = Some(false);
        let out3 = mgr
            .generate(
                &hw,
                "job-3",
                &req3,
                &req3.prompt,
                false,
                CancellationToken::new(),
                |_| {},
            )
            .await
            .expect("third generation should succeed");
        assert!(out3.output_path.is_file());
        let pid3 = mgr.active_pid().await.expect("restarted sd-server pid");
        assert_ne!(
            pid2, pid3,
            "changing memory flags must restart sd-server with a new process"
        );

        mgr.stop().await.unwrap();
        assert!(!mgr.is_running().await);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn idle_eviction_stops_sd_server_and_restores_paused_llama_server() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let img_model = paths.image_models_dir().join("mock-model.gguf");
        std::fs::write(&img_model, b"gguf").unwrap();
        let llm_model = paths.models_dir().join("mock-llm.gguf");
        std::fs::write(&llm_model, b"gguf").unwrap();

        write_executable_script(&paths.sd_dir().join("sd-server"), MOCK_SD_SERVER_PY);
        write_executable_script(&paths.bin_dir().join("llama-server"), MOCK_LLAMA_SERVER_PY);

        let local_http = Client::builder().no_proxy().build().unwrap();
        let llm_sidecar = Arc::new(SidecarManager::new(paths.clone(), local_http.clone()));
        let img_sidecar = Arc::new(ImageSidecarManager::new(paths.clone(), local_http));
        img_sidecar.attach_llm_sidecar(Arc::downgrade(&llm_sidecar));
        img_sidecar.set_idle_timeout(Duration::from_millis(200));

        let weak_img = Arc::downgrade(&img_sidecar);
        llm_sidecar.set_before_start_hook(Arc::new(move || {
            let weak_img = weak_img.clone();
            Box::pin(async move {
                if let Some(img) = weak_img.upgrade() {
                    let _ = img.stop().await;
                }
            })
        }));

        let llm_cfg = SidecarLaunchConfig {
            model_profile_id: "p1".to_string(),
            model_name: "Mock LLM".to_string(),
            model_path: llm_model.to_string_lossy().to_string(),
            ctx_size: 4096,
            n_gpu_layers: 0,
            threads: 4,
            flash_attn: false,
            kv_cache_type: "f16".to_string(),
            lora_path: None,
            lora_scale: None,
            mmproj_path: None,
            chat_template: None,
            backend: "cpu".to_string(),
            enable_embeddings: false,
            binary_override: None,
            no_mmap: false,
            gpu_device_index: None,
            resolved_device_id: None,
            backend_device_index: None,
            cache_ram_mb: Some(512),
            auto_fit: false,
            fit_target_mb: None,
            fit_auto_ctx: false,
            model_block_count: None,
            threads_batch: None,
            batch_size: None,
            ubatch_size: None,
            parallel_slots: Some(1),
            cache_reuse_tokens: None,
        };

        let status = llm_sidecar.start(llm_cfg).await.expect("start mock llama");
        assert!(status.running);

        // Pause llama-server for VRAM handoff
        let paused = llm_sidecar
            .pause_for_vram_handoff()
            .await
            .expect("pause")
            .expect("captured launch config");
        assert_eq!(paused.model_profile_id, "p1");
        assert!(!llm_sidecar.status().await.running);
        assert!(llm_sidecar.paused_launch_config().await.is_some());

        // Generate image with warm sd-server
        let hw = make_mock_hw();
        let req = make_custom_request(&img_model);
        let _ = img_sidecar
            .generate(
                &hw,
                "idle-job",
                &req,
                &req.prompt,
                true,
                CancellationToken::new(),
                |_| {},
            )
            .await
            .expect("image gen");
        assert!(img_sidecar.is_running().await);

        // Wait for idle eviction timer to stop sd-server and restore llama-server to ready state
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let llm_status = llm_sidecar.status().await;
            if !img_sidecar.is_running().await && llm_status.running && llm_status.ready {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for idle eviction to stop sd-server and restore llama-server"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(llm_sidecar.paused_launch_config().await.is_none());

        llm_sidecar.stop().await.unwrap();
        img_sidecar.stop().await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn chat_active_endpoint_stops_warm_sd_server_and_restores_llama_server() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let img_model = paths.image_models_dir().join("mock-model.gguf");
        std::fs::write(&img_model, b"gguf").unwrap();
        let llm_model = paths.models_dir().join("mock-llm.gguf");
        std::fs::write(&llm_model, b"gguf").unwrap();

        write_executable_script(&paths.sd_dir().join("sd-server"), MOCK_SD_SERVER_PY);
        write_executable_script(&paths.bin_dir().join("llama-server"), MOCK_LLAMA_SERVER_PY);

        let local_http = Client::builder().no_proxy().build().unwrap();
        let llm_sidecar = Arc::new(SidecarManager::new(paths.clone(), local_http.clone()));
        let img_sidecar = Arc::new(ImageSidecarManager::new(paths.clone(), local_http));
        img_sidecar.attach_llm_sidecar(Arc::downgrade(&llm_sidecar));
        img_sidecar.set_idle_timeout(Duration::from_secs(300));

        let weak_img = Arc::downgrade(&img_sidecar);
        llm_sidecar.set_before_start_hook(Arc::new(move || {
            let weak_img = weak_img.clone();
            Box::pin(async move {
                if let Some(img) = weak_img.upgrade() {
                    let _ = img.stop().await;
                }
            })
        }));

        let llm_cfg = SidecarLaunchConfig {
            model_profile_id: "p2".to_string(),
            model_name: "Mock LLM 2".to_string(),
            model_path: llm_model.to_string_lossy().to_string(),
            ctx_size: 4096,
            n_gpu_layers: 0,
            threads: 4,
            flash_attn: false,
            kv_cache_type: "f16".to_string(),
            lora_path: None,
            lora_scale: None,
            mmproj_path: None,
            chat_template: None,
            backend: "cpu".to_string(),
            enable_embeddings: false,
            binary_override: None,
            no_mmap: false,
            gpu_device_index: None,
            resolved_device_id: None,
            backend_device_index: None,
            cache_ram_mb: Some(512),
            auto_fit: false,
            fit_target_mb: None,
            fit_auto_ctx: false,
            model_block_count: None,
            threads_batch: None,
            batch_size: None,
            ubatch_size: None,
            parallel_slots: Some(1),
            cache_reuse_tokens: None,
        };

        llm_sidecar.start(llm_cfg).await.unwrap();
        llm_sidecar.pause_for_vram_handoff().await.unwrap();

        let hw = make_mock_hw();
        let req = make_custom_request(&img_model);
        img_sidecar
            .generate(
                &hw,
                "handoff-job",
                &req,
                &req.prompt,
                true,
                CancellationToken::new(),
                |_| {},
            )
            .await
            .unwrap();
        assert!(img_sidecar.is_running().await);

        // Chat inference requests active_endpoint() BEFORE idle timeout expires:
        // must stop warm sd-server via before_start_hook and restore llama-server.
        let (_url, _key, restored_cfg) = llm_sidecar
            .active_endpoint()
            .await
            .expect("active_endpoint should auto-restore paused llama-server");
        assert_eq!(restored_cfg.model_profile_id, "p2");
        assert!(
            !img_sidecar.is_running().await,
            "sd-server must be stopped before llama-server starts"
        );

        llm_sidecar.stop().await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancelling_generation_aborts_request_and_leaves_no_orphaned_sd_server() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let model_file = paths.image_models_dir().join("mock-model.gguf");
        std::fs::write(&model_file, b"gguf").unwrap();
        write_executable_script(&paths.sd_dir().join("sd-server"), MOCK_SD_SERVER_PY);

        let local_http = Client::builder().no_proxy().build().unwrap();
        let mgr = Arc::new(ImageSidecarManager::new(paths.clone(), local_http));
        let hw = make_mock_hw();
        let mut req = make_custom_request(&model_file);
        req.prompt = "SLOW_CANCEL_TEST".to_string();

        let cancel = CancellationToken::new();
        let cancel_trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            cancel_trigger.cancel();
        });

        let mut stages = Vec::new();
        let res = mgr
            .generate(&hw, "cancel-job", &req, &req.prompt, false, cancel, |ev| {
                stages.push(ev.stage);
            })
            .await;

        assert!(matches!(
            res,
            Err(ImageServerError::Fatal(AppError::Cancelled))
        ));
        assert!(stages.iter().any(|s| s == "cancelled"));
        assert!(
            !mgr.is_running().await,
            "cancelled generation must terminate sd-server without orphans"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn startup_failure_signals_fallback_and_sd_cli_only_succeeds() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let model_file = paths.image_models_dir().join("mock-model.gguf");
        std::fs::write(&model_file, b"gguf").unwrap();

        // Broken sd-server that exits immediately -> must return StartupFailed so caller falls back
        let bad_server = paths.sd_dir().join("sd-server");
        write_executable_script(&bad_server, "#!/bin/sh\necho 'broken server' >&2\nexit 1\n");

        let local_http = Client::builder().no_proxy().build().unwrap();
        let mgr = Arc::new(ImageSidecarManager::new(paths.clone(), local_http));
        mgr.set_startup_timeout(Duration::from_secs(2));
        let hw = make_mock_hw();
        let req = make_custom_request(&model_file);

        let err = mgr
            .generate(
                &hw,
                "bad-srv",
                &req,
                &req.prompt,
                false,
                CancellationToken::new(),
                |_| {},
            )
            .await
            .err()
            .expect("expected startup error");
        assert!(matches!(err, ImageServerError::StartupFailed(_)));

        // Remove sd-server and install only sd-cli -> run_sd_cli_generation fallback succeeds
        std::fs::remove_file(&bad_server).unwrap();
        assert!(mgr.resolve_server_binary().is_none());

        let cli_bin = paths.sd_dir().join("sd-cli");
        write_executable_script(
            &cli_bin,
            r#"#!/bin/sh
out=""
while [ $# -gt 0 ]; do
  if [ "$1" = "-o" ]; then
    shift
    out="$1"
  fi
  shift
done
printf '\211PNG\r\n\032\nmock-cli-png' > "$out"
exit 0
"#,
        );

        let cli_out = run_sd_cli_generation(
            &paths,
            &hw,
            "cli-fallback-job",
            &req,
            &req.prompt,
            false,
            CancellationToken::new(),
            |_| {},
        )
        .await
        .expect("sd-cli fallback should succeed");
        assert!(cli_out.output_path.is_file());
        assert_eq!(cli_out.resolved_seed, 42);
    }
}
