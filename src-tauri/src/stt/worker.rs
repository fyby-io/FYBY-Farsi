use std::collections::HashSet;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use reqwest::Client;
use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::error::AppError;
use crate::paths::{to_short_path_if_non_ascii, AppPaths};
use crate::sidecar::job_object::{configure_hidden_command, JobGuard};

use super::{
    clean_whisper_transcript, default_whisper_threads, is_flash_attn_unsupported_error,
    is_gpu_init_failure, is_whisper_server_binary, normalize_whisper_language,
    run_whisper_transcription, whisper_cli_binary_names, whisper_server_binary_names,
    SttTranscriptionResult,
};

pub const DEFAULT_STT_IDLE_TIMEOUT: Duration = Duration::from_secs(300);
pub const DEFAULT_STT_STARTUP_TIMEOUT: Duration = Duration::from_secs(45);
pub const DEFAULT_STT_REQUEST_TIMEOUT: Duration = Duration::from_secs(90);
const HEALTH_POLL_INTERVAL: Duration = Duration::from_millis(75);
const MAX_STDERR_TAIL_BYTES: usize = 8192;

/// Cache key identifying a warm `whisper-server` child process configuration.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SttWorkerKey {
    pub bin_path: PathBuf,
    pub model_id: String,
    pub model_path: PathBuf,
}

#[derive(Debug, Deserialize)]
struct WhisperServerJsonResponse {
    text: Option<String>,
    error: Option<String>,
}

/// Allocates an OS-assigned free loopback port on `127.0.0.1`.
pub fn allocate_loopback_port() -> Result<u16, AppError> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

/// Builds a `whisper-server` command bound strictly to `127.0.0.1` on `port`,
/// gated by a per-launch random `--request-path /<128bit-hex>` prefix (blocking cross-origin
/// browser `POST /load` probing/DoS), with isolated DLL/dylib resolution, Windows 8.3 short
/// paths for non-ASCII model paths, flash attention (`-fa`) when enabled, and optional CPU
/// fallback (`-ng`).
pub fn build_whisper_server_command(
    bin_path: &Path,
    model_path: &Path,
    port: u16,
    request_path: &str,
    threads: usize,
    flash_attn: bool,
    use_gpu: bool,
) -> Command {
    let mut cmd = Command::new(bin_path);
    if let Some(bin_dir) = bin_path.parent() {
        if !bin_dir.as_os_str().is_empty() {
            cmd.current_dir(bin_dir);
            #[cfg(target_os = "macos")]
            {
                let existing = std::env::var("DYLD_LIBRARY_PATH").unwrap_or_default();
                let joined = if existing.is_empty() {
                    bin_dir.to_string_lossy().to_string()
                } else {
                    format!("{}:{existing}", bin_dir.to_string_lossy())
                };
                cmd.env("DYLD_LIBRARY_PATH", joined);
            }
        }
    }

    let safe_model = to_short_path_if_non_ascii(model_path);
    cmd.arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        .arg("--request-path")
        .arg(request_path)
        .arg("-m")
        .arg(safe_model)
        .arg("-t")
        .arg(threads.clamp(1, 16).to_string());

    if flash_attn {
        cmd.arg("-fa");
    }
    if !use_gpu {
        cmd.arg("-ng");
    }

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    configure_hidden_command(&mut cmd);
    cmd
}

/// Builds an RFC 7578 `multipart/form-data` payload for `whisper-server`'s `POST /inference`.
pub fn build_multipart_wav_request(wav_bytes: &[u8], language: &str) -> (String, Vec<u8>) {
    let boundary = format!("----fyby-whisper-{}", Uuid::new_v4().simple());
    let lang = normalize_whisper_language(language);
    let mut body = Vec::with_capacity(wav_bytes.len() + 512);

    // File field: raw WAV bytes
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n",
    );
    body.extend_from_slice(b"Content-Type: audio/wav\r\n\r\n");
    body.extend_from_slice(wav_bytes);
    body.extend_from_slice(b"\r\n");

    let text_fields = [
        ("language", lang),
        ("response_format", "json"),
        ("temperature", "0.0"),
        ("no_timestamps", "true"),
    ];
    for (name, value) in text_fields {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(value.as_bytes());
        body.extend_from_slice(b"\r\n");
    }

    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (boundary, body)
}

/// Parses the response body from `whisper-server`'s `/inference` endpoint (JSON `{"text": "..."}`
/// or plain text fallback) and cleans/normalizes it with `clean_whisper_transcript`.
pub fn parse_whisper_server_response(raw_body: &str) -> Result<String, AppError> {
    let trimmed = raw_body.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.starts_with('{') {
        if let Ok(parsed) = serde_json::from_str::<WhisperServerJsonResponse>(trimmed) {
            if let Some(err) = parsed.error {
                return Err(AppError::Provider(format!(
                    "موتور whisper-server با خطا مواجه شد: {err}"
                )));
            }
            if let Some(text) = parsed.text {
                return Ok(clean_whisper_transcript(&text));
            }
        }
    }
    Ok(clean_whisper_transcript(trimmed))
}

struct WarmWhisperServer {
    key: SttWorkerKey,
    child: Child,
    port: u16,
    request_path: String,
    _job: Option<JobGuard>,
    stderr_tail: Arc<StdMutex<String>>,
    stderr_task: JoinHandle<()>,
    #[cfg(test)]
    used_gpu: bool,
    #[cfg(test)]
    used_flash_attn: bool,
}

impl WarmWhisperServer {
    fn spawn(
        key: SttWorkerKey,
        port: u16,
        threads: usize,
        flash_attn: bool,
        use_gpu: bool,
    ) -> Result<Self, AppError> {
        let request_path = format!("/{}", Uuid::new_v4().simple());
        let mut cmd = build_whisper_server_command(
            &key.bin_path,
            &key.model_path,
            port,
            &request_path,
            threads,
            flash_attn,
            use_gpu,
        );
        let mut child = cmd
            .spawn()
            .map_err(|e| AppError::Io(format!("اجرای موتور whisper-server ناموفق بود: {e}")))?;

        let job = JobGuard::new()
            .ok()
            .and_then(|guard| guard.assign_child(&child).ok().map(|()| guard));

        let mut stderr_pipe = child.stderr.take();
        let stderr_tail = Arc::new(StdMutex::new(String::new()));
        let stderr_tail_clone = Arc::clone(&stderr_tail);
        let stderr_task = tokio::spawn(async move {
            let Some(ref mut err) = stderr_pipe else {
                return;
            };
            let mut chunk = [0u8; 1024];
            loop {
                match err.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let text = String::from_utf8_lossy(&chunk[..n]);
                        if let Ok(mut buf) = stderr_tail_clone.lock() {
                            buf.push_str(&text);
                            if buf.len() > MAX_STDERR_TAIL_BYTES {
                                let drain_to = buf.len() - MAX_STDERR_TAIL_BYTES;
                                let mut split = drain_to;
                                while split < buf.len() && !buf.is_char_boundary(split) {
                                    split += 1;
                                }
                                buf.drain(..split);
                            }
                        }
                    }
                }
            }
        });

        Ok(Self {
            key,
            child,
            port,
            request_path,
            _job: job,
            stderr_tail,
            stderr_task,
            #[cfg(test)]
            used_gpu: use_gpu,
            #[cfg(test)]
            used_flash_attn: flash_attn,
        })
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    #[cfg(test)]
    fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    fn stderr_snapshot(&self) -> String {
        self.stderr_tail
            .lock()
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    async fn wait_for_ready(
        &mut self,
        local_http: &Client,
        startup_timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<(), StartupError> {
        let deadline = tokio::time::Instant::now() + startup_timeout;
        let health_url = format!("http://127.0.0.1:{}{}/health", self.port, self.request_path);
        let root_url = format!("http://127.0.0.1:{}{}/", self.port, self.request_path);

        loop {
            if cancel.is_cancelled() {
                return Err(StartupError::Cancelled);
            }

            if let Ok(Some(status)) = self.child.try_wait() {
                let _ =
                    tokio::time::timeout(Duration::from_millis(200), &mut self.stderr_task).await;
                let stderr = self.stderr_snapshot();
                return Err(StartupError::ExitedEarly { status, stderr });
            }

            let probe = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(StartupError::Cancelled),
                res = local_http
                    .get(&health_url)
                    .timeout(Duration::from_secs(2))
                    .send() => res,
            };

            if let Ok(resp) = probe {
                if resp.status().is_success() {
                    return Ok(());
                }
                // Older whisper-server builds without /health return 404 on /health but 200 on /
                if resp.status().as_u16() == 404 {
                    let root_probe = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return Err(StartupError::Cancelled),
                        res = local_http
                            .get(&root_url)
                            .timeout(Duration::from_secs(2))
                            .send() => res,
                    };
                    if let Ok(root_resp) = root_probe {
                        if root_resp.status().is_success() {
                            return Ok(());
                        }
                    }
                }
            }

            if tokio::time::Instant::now() >= deadline {
                let stderr = self.stderr_snapshot();
                return Err(StartupError::Timeout(stderr));
            }
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(StartupError::Cancelled),
                _ = tokio::time::sleep(HEALTH_POLL_INTERVAL) => {}
            }
        }
    }

    async fn kill_and_wait(&mut self) {
        let _ = self.child.kill().await;
        let _ = tokio::time::timeout(Duration::from_secs(1), self.child.wait()).await;
        self.stderr_task.abort();
    }
}

enum StartupError {
    ExitedEarly {
        status: std::process::ExitStatus,
        stderr: String,
    },
    Timeout(String),
    Cancelled,
}

struct InFlightGuard<'a> {
    slot: &'a StdMutex<Option<(String, CancellationToken)>>,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.slot.lock() {
            *guard = None;
        }
    }
}

struct SttWorkerState {
    worker: Option<WarmWhisperServer>,
    generation: u64,
    idle_task: Option<JoinHandle<()>>,
    flash_attn_unsupported: HashSet<PathBuf>,
    gpu_unsupported: HashSet<PathBuf>,
    shutting_down: bool,
    #[cfg(test)]
    test_endpoint: Option<(u16, String)>,
}

impl SttWorkerState {
    fn new() -> Self {
        Self {
            worker: None,
            generation: 0,
            idle_task: None,
            flash_attn_unsupported: HashSet::new(),
            gpu_unsupported: HashSet::new(),
            shutting_down: false,
            #[cfg(test)]
            test_endpoint: None,
        }
    }

    fn cancel_idle_timer(&mut self) {
        if let Some(handle) = self.idle_task.take() {
            handle.abort();
        }
    }
}

impl Drop for SttWorkerState {
    fn drop(&mut self) {
        self.cancel_idle_timer();
    }
}

/// Manages one persistent warm `whisper-server` child process bound strictly to `127.0.0.1`
/// on an ephemeral port with a per-launch random `--request-path`. Serializes concurrent
/// transcription requests, cancels in-flight startup/HTTP work immediately on `stop()`,
/// `evict_model()`, or `evict_all()`, enables `-fa` and GPU acceleration with automatic CPU
/// (`-ng`) / non-`-fa` fallback, stops automatically after an idle timeout or on model
/// eviction/app exit, and falls back to sibling `whisper-cli` when `whisper-server` is
/// unavailable, fails to start, or an explicit `whisper-cli` override is configured.
pub struct SttWorkerManager {
    paths: AppPaths,
    local_http: Client,
    idle_timeout: Duration,
    startup_timeout: Duration,
    request_timeout: Duration,
    inner: Arc<AsyncMutex<SttWorkerState>>,
    in_flight: StdMutex<Option<(String, CancellationToken)>>,
    shutting_down_fast: AtomicBool,
}

impl SttWorkerManager {
    pub fn new(paths: AppPaths, local_http: Client) -> Self {
        Self::with_timeouts(
            paths,
            local_http,
            DEFAULT_STT_IDLE_TIMEOUT,
            DEFAULT_STT_STARTUP_TIMEOUT,
            DEFAULT_STT_REQUEST_TIMEOUT,
        )
    }

    pub fn with_timeouts(
        paths: AppPaths,
        local_http: Client,
        idle_timeout: Duration,
        startup_timeout: Duration,
        request_timeout: Duration,
    ) -> Self {
        Self {
            paths,
            local_http,
            idle_timeout,
            startup_timeout,
            request_timeout,
            inner: Arc::new(AsyncMutex::new(SttWorkerState::new())),
            in_flight: StdMutex::new(None),
            shutting_down_fast: AtomicBool::new(false),
        }
    }

    /// Resolves either a `whisper-server` binary (preferred) or a `whisper-cli` fallback.
    /// When `binary_override` is explicitly provided and points to a non-server binary (such as
    /// `whisper-cli`), returns `(path, false)` so transcription uses the CLI fallback path.
    pub fn resolve_binary(&self, binary_override: Option<&Path>) -> Option<(PathBuf, bool)> {
        if let Some(override_path) = binary_override {
            if override_path.is_file() {
                return Some((
                    override_path.to_path_buf(),
                    is_whisper_server_binary(override_path),
                ));
            }
        }

        if let Some(server_bin) = self
            .paths
            .find_whisper_binary(whisper_server_binary_names(), None)
        {
            return Some((server_bin, true));
        }

        self.paths
            .find_whisper_binary(whisper_cli_binary_names(), None)
            .map(|cli_bin| (cli_bin, false))
    }

    /// Resolves a sibling `whisper-cli` executable next to `server_bin` (or via standard
    /// discovery when no explicit override was set) to fall back cleanly if `whisper-server`
    /// fails to start.
    fn resolve_sibling_cli_fallback(
        &self,
        server_bin: &Path,
        binary_override: Option<&Path>,
    ) -> Option<PathBuf> {
        if let Some(parent) = server_bin.parent() {
            for name in whisper_cli_binary_names() {
                let candidate = parent.join(name);
                if candidate.is_file() && candidate != server_bin {
                    return Some(candidate);
                }
            }
        }
        if binary_override.is_none() {
            return self
                .paths
                .find_whisper_binary(whisper_cli_binary_names(), None);
        }
        None
    }

    /// Stops and reaps any running `whisper-server` holding `model_id` (cancelling any
    /// in-flight startup/HTTP request for that model first) so model files can be removed
    /// cleanly without file-handle locks on Windows.
    pub async fn evict_model(&self, model_id: &str) {
        if let Ok(guard) = self.in_flight.lock() {
            if let Some((active_model, tok)) = guard.as_ref() {
                if active_model == model_id {
                    tok.cancel();
                }
            }
        }

        let mut state = self.inner.lock().await;
        if state
            .worker
            .as_ref()
            .is_some_and(|w| w.key.model_id == model_id)
        {
            state.generation = state.generation.wrapping_add(1);
            state.cancel_idle_timer();
            if let Some(mut worker) = state.worker.take() {
                worker.kill_and_wait().await;
            }
        }
    }

    /// Non-terminal eviction: cancels any in-flight startup/HTTP request and stops/reaps the
    /// active `whisper-server` process without marking the manager as shutting down.
    /// Called before overwriting `backends/whisper/` on Windows so DLL/EXE handles are released.
    pub async fn evict_all(&self) {
        if let Ok(guard) = self.in_flight.lock() {
            if let Some((_, tok)) = guard.as_ref() {
                tok.cancel();
            }
        }

        let mut state = self.inner.lock().await;
        state.generation = state.generation.wrapping_add(1);
        state.cancel_idle_timer();
        if let Some(mut worker) = state.worker.take() {
            worker.kill_and_wait().await;
        }
    }

    /// Immediately marks the manager as shutting down, cancels any in-flight startup/HTTP
    /// transcription, and stops/reaps any active `whisper-server` process.
    /// Called during `RunEvent::Exit` within the 3-second shutdown budget.
    pub async fn stop(&self) {
        self.shutting_down_fast.store(true, Ordering::Release);
        if let Ok(guard) = self.in_flight.lock() {
            if let Some((_, tok)) = guard.as_ref() {
                tok.cancel();
            }
        }

        let mut state = self.inner.lock().await;
        state.shutting_down = true;
        state.generation = state.generation.wrapping_add(1);
        state.cancel_idle_timer();
        if let Some(mut worker) = state.worker.take() {
            worker.kill_and_wait().await;
        }
    }

    #[cfg(test)]
    pub async fn has_active_worker(&self) -> bool {
        let mut state = self.inner.lock().await;
        match state.worker.as_mut() {
            Some(worker) => worker.is_alive(),
            None => false,
        }
    }

    #[cfg(test)]
    pub async fn active_worker_pid(&self) -> Option<u32> {
        let mut state = self.inner.lock().await;
        state
            .worker
            .as_mut()
            .and_then(|w| if w.is_alive() { w.pid() } else { None })
    }

    #[cfg(test)]
    pub async fn active_worker_flags(&self) -> Option<(bool, bool)> {
        let state = self.inner.lock().await;
        state
            .worker
            .as_ref()
            .map(|w| (w.used_flash_attn, w.used_gpu))
    }

    #[cfg(test)]
    pub async fn is_gpu_marked_unsupported(&self, bin_path: &Path) -> bool {
        let state = self.inner.lock().await;
        state.gpu_unsupported.contains(bin_path)
    }

    #[cfg(test)]
    pub async fn set_test_endpoint(&self, port: u16, request_path: String) {
        let mut state = self.inner.lock().await;
        state.test_endpoint = Some((port, request_path));
    }

    fn schedule_idle_shutdown(&self, state: &mut SttWorkerState) {
        if state.shutting_down {
            return;
        }
        state.generation = state.generation.wrapping_add(1);
        state.cancel_idle_timer();
        let expected_gen = state.generation;
        let inner_weak = Arc::downgrade(&self.inner);
        let idle_timeout = self.idle_timeout;
        state.idle_task = Some(tokio::spawn(async move {
            tokio::time::sleep(idle_timeout).await;
            if let Some(inner) = inner_weak.upgrade() {
                let mut guard = inner.lock().await;
                if guard.generation == expected_gen {
                    guard.idle_task = None;
                    if let Some(mut worker) = guard.worker.take() {
                        tracing::debug!(
                            model_id = %worker.key.model_id,
                            "Shutting down idle warm whisper-server worker"
                        );
                        worker.kill_and_wait().await;
                    }
                }
            }
        }));
    }

    async fn ensure_worker_running(
        &self,
        state: &mut SttWorkerState,
        desired_key: SttWorkerKey,
        cancel: &CancellationToken,
    ) -> Result<(u16, String), AppError> {
        if cancel.is_cancelled() || state.shutting_down {
            return Err(AppError::Cancelled);
        }

        let keep_existing = match state.worker.as_mut() {
            Some(existing) => existing.key == desired_key && existing.is_alive(),
            None => false,
        };
        if keep_existing {
            let worker = state.worker.as_ref().expect("worker present");
            return Ok((worker.port, worker.request_path.clone()));
        }

        if let Some(mut old) = state.worker.take() {
            old.kill_and_wait().await;
        }

        let threads = default_whisper_threads();
        let mut flash_attn = !state.flash_attn_unsupported.contains(&desired_key.bin_path);
        let mut use_gpu = !state.gpu_unsupported.contains(&desired_key.bin_path);

        // Up to 4 attempts: initial -> no-fa -> cpu (-ng) -> port conflict retry
        for attempt in 0..4 {
            if cancel.is_cancelled() || state.shutting_down {
                return Err(AppError::Cancelled);
            }
            let port = allocate_loopback_port()?;
            let mut worker =
                WarmWhisperServer::spawn(desired_key.clone(), port, threads, flash_attn, use_gpu)?;

            match worker
                .wait_for_ready(&self.local_http, self.startup_timeout, cancel)
                .await
            {
                Ok(()) => {
                    let port = worker.port;
                    let request_path = worker.request_path.clone();
                    state.worker = Some(worker);
                    return Ok((port, request_path));
                }
                Err(StartupError::Cancelled) => {
                    worker.kill_and_wait().await;
                    return Err(AppError::Cancelled);
                }
                Err(StartupError::ExitedEarly { status, stderr }) => {
                    worker.kill_and_wait().await;

                    if flash_attn && is_flash_attn_unsupported_error(&stderr) {
                        tracing::warn!(
                            bin = %desired_key.bin_path.display(),
                            "whisper-server rejected -fa; retrying without flash attention"
                        );
                        state
                            .flash_attn_unsupported
                            .insert(desired_key.bin_path.clone());
                        flash_attn = false;
                        continue;
                    }

                    if use_gpu && is_gpu_init_failure(&stderr) {
                        tracing::warn!(
                            bin = %desired_key.bin_path.display(),
                            "whisper-server GPU startup failed; falling back to CPU (-ng)"
                        );
                        state.gpu_unsupported.insert(desired_key.bin_path.clone());
                        use_gpu = false;
                        continue;
                    }

                    let lower = stderr.to_ascii_lowercase();
                    if attempt < 3
                        && (lower.contains("address already in use")
                            || lower.contains("failed to bind"))
                    {
                        continue;
                    }

                    let snippet: String = stderr.trim().chars().take(240).collect();
                    return Err(AppError::Provider(format!(
                        "اجرای موتور whisper-server با کد {status} متوقف شد: {snippet}"
                    )));
                }
                Err(StartupError::Timeout(stderr)) => {
                    worker.kill_and_wait().await;
                    if use_gpu && is_gpu_init_failure(&stderr) {
                        state.gpu_unsupported.insert(desired_key.bin_path.clone());
                        use_gpu = false;
                        continue;
                    }
                    let snippet: String = stderr.trim().chars().take(200).collect();
                    return Err(AppError::Provider(format!(
                        "راه‌اندازی موتور whisper-server بیش از حد مجاز طول کشید: {snippet}"
                    )));
                }
            }
        }

        Err(AppError::Provider(
            "راه‌اندازی موتور whisper-server پس از چند تلاش ناموفق بود.".into(),
        ))
    }

    async fn send_inference_request(
        &self,
        port: u16,
        request_path: &str,
        wav_bytes: &[u8],
        language: &str,
    ) -> Result<String, reqwest::Error> {
        let (boundary, body) = build_multipart_wav_request(wav_bytes, language);
        let url = format!("http://127.0.0.1:{port}{request_path}/inference");
        let resp = self
            .local_http
            .post(url)
            .header(
                reqwest::header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .timeout(self.request_timeout)
            .body(body)
            .send()
            .await?;

        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            // Return error body wrapped as JSON error so caller surfaces it cleanly
            return Ok(serde_json::json!({
                "error": format!("HTTP {status}: {}", text.trim())
            })
            .to_string());
        }
        Ok(text)
    }

    /// Transcribes a decoded PCM16 WAV buffer using the persistent warm `whisper-server`
    /// worker when available, or falls back cleanly to sibling `whisper-cli` when
    /// `whisper-server` is missing, fails to start, or an explicit non-server
    /// `binary_override` is supplied.
    pub async fn transcribe(
        &self,
        model_id: &str,
        model_path: &Path,
        wav_bytes: &[u8],
        language: &str,
        binary_override: Option<&Path>,
    ) -> Result<SttTranscriptionResult, AppError> {
        if self.shutting_down_fast.load(Ordering::Acquire) {
            return Err(AppError::Cancelled);
        }

        let (bin_path, is_server) = self.resolve_binary(binary_override).ok_or_else(|| {
            AppError::InvalidInput(
                "موتور whisper.cpp نصب نیست. در بخش «گفتار فارسی ← شنیدار (STT)» موتور را با یک کلیک نصب کنید."
                    .into(),
            )
        })?;

        if !is_server {
            return run_whisper_transcription(&bin_path, model_path, model_id, wav_bytes, language)
                .await;
        }

        let started = Instant::now();
        let mut state = self.inner.lock().await;
        if state.shutting_down || self.shutting_down_fast.load(Ordering::Acquire) {
            return Err(AppError::Cancelled);
        }

        state.generation = state.generation.wrapping_add(1);
        state.cancel_idle_timer();

        let internal_cancel = CancellationToken::new();
        if let Ok(mut slot) = self.in_flight.lock() {
            *slot = Some((model_id.to_string(), internal_cancel.clone()));
        }
        let in_flight_guard = InFlightGuard {
            slot: &self.in_flight,
        };

        let desired_key = SttWorkerKey {
            bin_path,
            model_id: model_id.to_string(),
            model_path: model_path.to_path_buf(),
        };

        #[cfg(test)]
        let test_ep = state.test_endpoint.clone();
        #[cfg(not(test))]
        let test_ep: Option<(u16, String)> = None;

        let (mut port, mut request_path) = if let Some(ep) = test_ep {
            ep
        } else {
            match self
                .ensure_worker_running(&mut state, desired_key.clone(), &internal_cancel)
                .await
            {
                Ok(ep) => ep,
                Err(AppError::Cancelled) => return Err(AppError::Cancelled),
                Err(startup_err) => {
                    if let Some(cli_bin) =
                        self.resolve_sibling_cli_fallback(&desired_key.bin_path, binary_override)
                    {
                        tracing::warn!(
                            server_bin = %desired_key.bin_path.display(),
                            cli_bin = %cli_bin.display(),
                            error = %startup_err,
                            "whisper-server startup failed; falling back to sibling whisper-cli"
                        );
                        drop(in_flight_guard);
                        drop(state);
                        if self.shutting_down_fast.load(Ordering::Acquire) {
                            return Err(AppError::Cancelled);
                        }
                        return run_whisper_transcription(
                            &cli_bin, model_path, model_id, wav_bytes, language,
                        )
                        .await;
                    }
                    return Err(startup_err);
                }
            }
        };

        let first_attempt = tokio::select! {
            biased;
            _ = internal_cancel.cancelled() => return Err(AppError::Cancelled),
            res = self.send_inference_request(port, &request_path, wav_bytes, language) => res,
        };

        let raw_response = match first_attempt {
            Ok(body) => body,
            Err(first_err) => {
                if internal_cancel.is_cancelled() || state.shutting_down {
                    return Err(AppError::Cancelled);
                }
                // Worker may have crashed between health check and request; respawn once.
                tracing::warn!(
                    error = %first_err,
                    "whisper-server request failed; restarting worker once"
                );
                if let Some(mut dead) = state.worker.take() {
                    dead.kill_and_wait().await;
                }
                let (next_port, next_path) = self
                    .ensure_worker_running(&mut state, desired_key, &internal_cancel)
                    .await?;
                port = next_port;
                request_path = next_path;
                let retry_res = tokio::select! {
                    biased;
                    _ = internal_cancel.cancelled() => return Err(AppError::Cancelled),
                    res = self.send_inference_request(port, &request_path, wav_bytes, language) => res,
                };
                match retry_res {
                    Ok(body) => body,
                    Err(e) => {
                        if state.worker.is_some() {
                            self.schedule_idle_shutdown(&mut state);
                        }
                        return Err(AppError::Provider(format!(
                            "ارتباط با موتور whisper-server ناموفق بود: {e}"
                        )));
                    }
                }
            }
        };

        if state.worker.is_some() {
            self.schedule_idle_shutdown(&mut state);
        }

        let text = parse_whisper_server_response(&raw_response)?;

        Ok(SttTranscriptionResult {
            text,
            language: language.to_string(),
            model_id: model_id.to_string(),
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    fn make_valid_wav() -> Vec<u8> {
        let mut wav = vec![0u8; 64];
        wav[0..4].copy_from_slice(b"RIFF");
        wav[8..12].copy_from_slice(b"WAVE");
        wav
    }

    fn make_local_http() -> Client {
        Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .expect("local_http")
    }

    #[cfg(unix)]
    fn write_executable(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
        let mut perms = std::fs::metadata(path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(path, perms).unwrap();
    }

    #[cfg(unix)]
    fn mock_whisper_server_script(spawn_log: &Path, mode: &str) -> String {
        format!(
            r#"#!/usr/bin/env python3
import http.server, json, os, socketserver, sys, time

args = sys.argv[1:]
mode = {mode:?}
spawn_log = {spawn_log:?}

with open(spawn_log, "a", encoding="utf-8") as fh:
    fh.write(json.dumps({{"pid": os.getpid(), "args": args}}) + "\n")

if mode == "reject_fa" and "-fa" in args:
    sys.stderr.write("error: unknown argument: -fa\n")
    sys.stderr.flush()
    sys.exit(2)

if mode == "fail_gpu" and "-ng" not in args:
    sys.stderr.write("ggml_vulkan: failed to initialize Vulkan device\n")
    sys.stderr.flush()
    sys.exit(1)

if mode == "corrupt_model":
    sys.stderr.write("whisper_init_from_file_with_params_no_state: failed to open model\n")
    sys.stderr.flush()
    sys.exit(1)

host = "127.0.0.1"
port = 0
request_path = ""
model = ""
i = 0
while i < len(args):
    if args[i] == "--host" and i + 1 < len(args):
        host = args[i + 1]; i += 2
    elif args[i] == "--port" and i + 1 < len(args):
        port = int(args[i + 1]); i += 2
    elif args[i] == "--request-path" and i + 1 < len(args):
        request_path = args[i + 1]; i += 2
    elif args[i] == "-m" and i + 1 < len(args):
        model = os.path.basename(args[i + 1]); i += 2
    else:
        i += 1

class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, fmt, *a):
        pass
    def do_GET(self):
        if self.path == request_path + "/health":
            body = b'{{"status":"ok"}}'
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_response(404)
            self.end_headers()
    def do_POST(self):
        if self.path != request_path + "/inference":
            self.send_response(404)
            self.end_headers()
            return
        length = int(self.headers.get("Content-Length", "0"))
        _ = self.rfile.read(length)
        if mode == "slow_inference":
            time.sleep(10)
        payload = json.dumps({{"text": f"سلام دنيا {{model}} pid={{os.getpid()}}"}}).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

class FastHTTPServer(http.server.HTTPServer):
    def server_bind(self):
        socketserver.TCPServer.server_bind(self)
        host_addr, bound_port = self.server_address[:2]
        self.server_name = host_addr
        self.server_port = bound_port

server = FastHTTPServer((host, port), Handler)
server.serve_forever()
"#,
            mode = mode,
            spawn_log = spawn_log.to_string_lossy().to_string(),
        )
    }

    #[cfg(unix)]
    fn mock_whisper_cli_script(args_log: &Path) -> String {
        format!(
            r#"#!/usr/bin/env python3
import json, sys

args = sys.argv[1:]
with open({args_log:?}, "a", encoding="utf-8") as fh:
    fh.write(json.dumps(args) + "\n")

out_prefix = None
for i, a in enumerate(args):
    if a == "-of" and i + 1 < len(args):
        out_prefix = args[i + 1]

if out_prefix:
    with open(out_prefix + ".txt", "w", encoding="utf-8") as fh:
        fh.write("  [BLANK_AUDIO]\n  سلام از cli كتاب  \n")
else:
    print("سلام از cli كتاب")
"#,
            args_log = args_log.to_string_lossy().to_string(),
        )
    }

    #[test]
    fn builds_whisper_server_command_bound_to_loopback_with_fa_and_gpu_flags() {
        let cmd = build_whisper_server_command(
            Path::new("/tmp/whisper/whisper-server"),
            Path::new("/tmp/models/ggml-small-q5_1.bin"),
            18080,
            "/0123456789abcdef0123456789abcdef",
            4,
            true,
            true,
        );
        let args: Vec<String> = cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(args.windows(2).any(|w| w == ["--host", "127.0.0.1"]));
        assert!(args.windows(2).any(|w| w == ["--port", "18080"]));
        assert!(args
            .windows(2)
            .any(|w| w == ["--request-path", "/0123456789abcdef0123456789abcdef"]));
        assert!(args.contains(&"-fa".to_string()));
        assert!(!args.contains(&"-ng".to_string()));

        let cpu_cmd = build_whisper_server_command(
            Path::new("/tmp/whisper/whisper-server"),
            Path::new("/tmp/models/ggml-small-q5_1.bin"),
            18080,
            "/0123456789abcdef0123456789abcdef",
            4,
            false,
            false,
        );
        let cpu_args: Vec<String> = cpu_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(!cpu_args.contains(&"-fa".to_string()));
        assert!(cpu_args.contains(&"-ng".to_string()));
    }

    #[tokio::test]
    async fn stop_and_evict_cancel_in_flight_inference_promptly() {
        use tokio::io::AsyncReadExt;
        use tokio::sync::Notify;

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let server_name = whisper_server_binary_names()[0];
        let dummy_server = paths.whisper_dir().join(server_name);
        std::fs::create_dir_all(paths.whisper_dir()).unwrap();
        std::fs::write(&dummy_server, b"placeholder").unwrap();

        let model = paths.stt_models_dir().join("model-cancel.bin");
        std::fs::create_dir_all(paths.stt_models_dir()).unwrap();
        std::fs::write(&model, b"model").unwrap();

        // Local TCP mock that accepts the HTTP POST and stalls indefinitely without replying,
        // exercising the exact in-flight cancellation path on every platform (Windows/macOS/Linux).
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let request_received = Arc::new(Notify::new());
        let request_received_srv = Arc::clone(&request_received);
        let req_path = "/deadbeef0123456789abcdef01234567".to_string();
        let expected_line = format!("POST {req_path}/inference ");
        let seen_prefix = Arc::new(StdMutex::new(false));
        let seen_prefix_srv = Arc::clone(&seen_prefix);

        let server_task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let notify = Arc::clone(&request_received_srv);
                let seen = Arc::clone(&seen_prefix_srv);
                let expected = expected_line.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 256];
                    if let Ok(n) = socket.read(&mut buf).await {
                        let head = String::from_utf8_lossy(&buf[..n]);
                        if head.starts_with(&expected) {
                            *seen.lock().unwrap() = true;
                        }
                    }
                    notify.notify_one();
                    tokio::time::sleep(Duration::from_secs(30)).await;
                });
            }
        });

        let manager = Arc::new(SttWorkerManager::with_timeouts(
            paths,
            make_local_http(),
            Duration::from_secs(30),
            Duration::from_secs(10),
            Duration::from_secs(60),
        ));
        manager.set_test_endpoint(port, req_path).await;

        let wav = make_valid_wav();

        // 1. evict_all() cancels in-flight request quickly AND stays non-terminal
        let mgr_evict = Arc::clone(&manager);
        let model_evict = model.clone();
        let wav_evict = wav.clone();
        let inflight_evict = tokio::spawn(async move {
            mgr_evict
                .transcribe("model-cancel", &model_evict, &wav_evict, "fa", None)
                .await
        });
        tokio::time::timeout(Duration::from_secs(2), request_received.notified())
            .await
            .expect("mock server should receive first request");
        assert!(
            *seen_prefix.lock().unwrap(),
            "inference request must include --request-path prefix"
        );

        let evict_start = Instant::now();
        manager.evict_all().await;
        let evict_elapsed = evict_start.elapsed();
        assert!(
            evict_elapsed < Duration::from_secs(1),
            "evict_all() must cancel in-flight request quickly (took {evict_elapsed:?})"
        );
        assert!(matches!(
            inflight_evict.await.unwrap(),
            Err(AppError::Cancelled)
        ));

        // 2. stop() cancels a subsequent in-flight request promptly (< 1s, well inside 3s Exit budget)
        let mgr_stop = Arc::clone(&manager);
        let model_stop = model.clone();
        let wav_stop = wav.clone();
        let inflight_stop = tokio::spawn(async move {
            mgr_stop
                .transcribe("model-cancel", &model_stop, &wav_stop, "fa", None)
                .await
        });
        tokio::time::timeout(Duration::from_secs(2), request_received.notified())
            .await
            .expect("mock server should receive second request after non-terminal evict_all");

        let stop_start = Instant::now();
        manager.stop().await;
        let stop_elapsed = stop_start.elapsed();
        assert!(
            stop_elapsed < Duration::from_secs(1),
            "stop() must cancel in-flight request within shutdown budget (took {stop_elapsed:?})"
        );
        assert!(matches!(
            inflight_stop.await.unwrap(),
            Err(AppError::Cancelled)
        ));

        // After terminal stop(), new transcribe calls fail immediately as Cancelled
        assert!(matches!(
            manager
                .transcribe("model-cancel", &model, &wav, "fa", None)
                .await,
            Err(AppError::Cancelled)
        ));

        server_task.abort();
    }

    #[test]
    fn builds_multipart_wav_request_and_parses_json_response() {
        let wav = make_valid_wav();
        let (boundary, body) = build_multipart_wav_request(&wav, "fa");
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains(&format!("--{boundary}")));
        assert!(text.contains("name=\"file\"; filename=\"audio.wav\""));
        assert!(text.contains("name=\"language\"\r\n\r\nfa\r\n"));
        assert!(text.contains("name=\"response_format\"\r\n\r\njson\r\n"));

        let parsed =
            parse_whisper_server_response(r#"{"text":"  [BLANK_AUDIO] سلام دنيا كتاب‌هاي خوب  "}"#)
                .unwrap();
        assert_eq!(parsed, "سلام دنیا کتاب‌های خوب");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn reuses_warm_server_switches_models_and_evicts_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let spawn_log = tmp.path().join("spawns.jsonl");
        let server_bin = paths.whisper_dir().join("whisper-server");
        write_executable(&server_bin, &mock_whisper_server_script(&spawn_log, "ok"));

        let model_a = paths.stt_models_dir().join("model-a.bin");
        let model_b = paths.stt_models_dir().join("model-b.bin");
        std::fs::write(&model_a, b"model-a").unwrap();
        std::fs::write(&model_b, b"model-b").unwrap();

        let manager = SttWorkerManager::with_timeouts(
            paths,
            make_local_http(),
            Duration::from_secs(30),
            Duration::from_secs(10),
            Duration::from_secs(10),
        );
        let wav = make_valid_wav();

        // First call starts whisper-server
        let r1 = manager
            .transcribe("model-a", &model_a, &wav, "fa", None)
            .await
            .unwrap();
        let pid1 = manager.active_worker_pid().await.expect("active pid");
        assert!(r1.text.contains("سلام دنیا model-a.bin"));

        // Second call with the same model reuses the exact same PID (no respawn)
        let r2 = manager
            .transcribe("model-a", &model_a, &wav, "fa", None)
            .await
            .unwrap();
        let pid2 = manager.active_worker_pid().await.expect("active pid");
        assert_eq!(pid1, pid2);
        assert!(r2.text.contains(&format!("pid={pid1}")));

        // Switching models stops the old worker and starts a new one
        let r3 = manager
            .transcribe("model-b", &model_b, &wav, "fa", None)
            .await
            .unwrap();
        let pid3 = manager.active_worker_pid().await.expect("active pid");
        assert_ne!(pid1, pid3);
        assert!(r3.text.contains("model-b.bin"));

        // Evicting active model stops the worker cleanly
        manager.evict_model("model-b").await;
        assert!(!manager.has_active_worker().await);

        let lines: Vec<String> = std::fs::read_to_string(&spawn_log)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(
            lines.len(),
            2,
            "expected exactly 2 spawns (model-a + model-b)"
        );

        manager.stop().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stops_idle_worker_and_restarts_transparently_on_next_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let spawn_log = tmp.path().join("spawns.jsonl");
        let server_bin = paths.whisper_dir().join("whisper-server");
        write_executable(&server_bin, &mock_whisper_server_script(&spawn_log, "ok"));

        let model = paths.stt_models_dir().join("model-idle.bin");
        std::fs::write(&model, b"model").unwrap();

        let manager = SttWorkerManager::with_timeouts(
            paths,
            make_local_http(),
            Duration::from_millis(150),
            Duration::from_secs(10),
            Duration::from_secs(10),
        );
        let wav = make_valid_wav();

        let _ = manager
            .transcribe("model-idle", &model, &wav, "fa", None)
            .await
            .unwrap();
        let pid1 = manager.active_worker_pid().await.expect("active pid");

        // Wait for idle timeout to reap the worker
        tokio::time::sleep(Duration::from_millis(350)).await;
        assert!(!manager.has_active_worker().await);

        // Next utterance transparently restarts the worker
        let _ = manager
            .transcribe("model-idle", &model, &wav, "fa", None)
            .await
            .unwrap();
        let pid2 = manager.active_worker_pid().await.expect("restarted pid");
        assert_ne!(pid1, pid2);

        manager.stop().await;
        assert!(!manager.has_active_worker().await);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn serializes_concurrent_requests_without_spawning_duplicate_workers() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let spawn_log = tmp.path().join("spawns.jsonl");
        let server_bin = paths.whisper_dir().join("whisper-server");
        write_executable(&server_bin, &mock_whisper_server_script(&spawn_log, "ok"));

        let model = paths.stt_models_dir().join("model-conc.bin");
        std::fs::write(&model, b"model").unwrap();

        let manager = Arc::new(SttWorkerManager::with_timeouts(
            paths,
            make_local_http(),
            Duration::from_secs(30),
            Duration::from_secs(10),
            Duration::from_secs(10),
        ));
        let wav = make_valid_wav();

        let m1 = Arc::clone(&manager);
        let m2 = Arc::clone(&manager);
        let p1 = model.clone();
        let p2 = model.clone();
        let w1 = wav.clone();
        let w2 = wav.clone();

        let (r1, r2) = tokio::join!(
            m1.transcribe("model-conc", &p1, &w1, "fa", None),
            m2.transcribe("model-conc", &p2, &w2, "fa", None),
        );
        assert!(r1.is_ok());
        assert!(r2.is_ok());

        let lines: Vec<String> = std::fs::read_to_string(&spawn_log)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(lines.len(), 1, "concurrent calls must spawn only 1 worker");

        manager.stop().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn falls_back_to_cli_on_explicit_override_with_flash_attn() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let cli_log = tmp.path().join("cli-args.jsonl");
        let custom_cli = tmp.path().join("whisper-cli");
        write_executable(&custom_cli, &mock_whisper_cli_script(&cli_log));

        let model = paths.stt_models_dir().join("model-cli.bin");
        std::fs::write(&model, b"model").unwrap();

        let manager = SttWorkerManager::new(paths, make_local_http());
        let wav = make_valid_wav();

        let result = manager
            .transcribe("model-cli", &model, &wav, "fa", Some(&custom_cli))
            .await
            .unwrap();
        assert_eq!(result.text, "سلام از cli کتاب");
        assert!(!manager.has_active_worker().await);

        let logged = std::fs::read_to_string(&cli_log).unwrap();
        let args: Vec<String> = serde_json::from_str(logged.lines().next().unwrap()).unwrap();
        assert!(args.contains(&"-fa".to_string()));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn auto_falls_back_when_flash_attn_or_gpu_is_unsupported() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let model = paths.stt_models_dir().join("model-fb.bin");
        std::fs::write(&model, b"model").unwrap();
        let wav = make_valid_wav();

        // 1. Binary rejects -fa -> retries without -fa
        let fa_log = tmp.path().join("fa.jsonl");
        let fa_bin = tmp.path().join("whisper-server-nofa");
        write_executable(&fa_bin, &mock_whisper_server_script(&fa_log, "reject_fa"));
        let mgr_fa = SttWorkerManager::new(paths.clone(), make_local_http());
        let res_fa = mgr_fa
            .transcribe("model-fb", &model, &wav, "fa", Some(&fa_bin))
            .await
            .unwrap();
        assert!(res_fa.text.contains("سلام دنیا"));
        assert_eq!(mgr_fa.active_worker_flags().await, Some((false, true)));
        mgr_fa.stop().await;

        // 2. Binary fails GPU init -> retries with -ng (CPU)
        let gpu_log = tmp.path().join("gpu.jsonl");
        let gpu_bin = tmp.path().join("whisper-server-nogpu");
        write_executable(&gpu_bin, &mock_whisper_server_script(&gpu_log, "fail_gpu"));
        let mgr_gpu = SttWorkerManager::new(paths.clone(), make_local_http());
        let res_gpu = mgr_gpu
            .transcribe("model-fb", &model, &wav, "fa", Some(&gpu_bin))
            .await
            .unwrap();
        assert!(res_gpu.text.contains("سلام دنیا"));
        assert_eq!(mgr_gpu.active_worker_flags().await, Some((true, false)));
        assert!(mgr_gpu.is_gpu_marked_unsupported(&gpu_bin).await);
        mgr_gpu.stop().await;

        // 3. Corrupt/missing model error must NOT poison gpu_unsupported
        let corrupt_log = tmp.path().join("corrupt.jsonl");
        let corrupt_bin = tmp.path().join("whisper-server-corrupt");
        write_executable(
            &corrupt_bin,
            &mock_whisper_server_script(&corrupt_log, "corrupt_model"),
        );
        let mgr_corrupt = SttWorkerManager::new(paths.clone(), make_local_http());
        let res_corrupt = mgr_corrupt
            .transcribe("model-fb", &model, &wav, "fa", Some(&corrupt_bin))
            .await;
        assert!(res_corrupt.is_err());
        assert!(
            !mgr_corrupt.is_gpu_marked_unsupported(&corrupt_bin).await,
            "corrupt/missing model must not poison gpu_unsupported"
        );
        mgr_corrupt.stop().await;

        // 4. When whisper-server fails to start and sibling whisper-cli exists, fall back cleanly
        let fb_dir = tmp.path().join("fallback-bin");
        let broken_server = fb_dir.join("whisper-server");
        let sibling_cli = fb_dir.join("whisper-cli");
        let broken_log = tmp.path().join("broken-server.jsonl");
        let sibling_cli_log = tmp.path().join("sibling-cli.jsonl");
        write_executable(
            &broken_server,
            &mock_whisper_server_script(&broken_log, "corrupt_model"),
        );
        write_executable(&sibling_cli, &mock_whisper_cli_script(&sibling_cli_log));
        let mgr_fallback = SttWorkerManager::new(paths, make_local_http());
        let res_fallback = mgr_fallback
            .transcribe("model-fb", &model, &wav, "fa", Some(&broken_server))
            .await
            .unwrap();
        assert_eq!(res_fallback.text, "سلام از cli کتاب");
        mgr_fallback.stop().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stop_kills_in_flight_subprocess_and_evict_all_allows_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let spawn_log = tmp.path().join("slow-spawns.jsonl");
        let server_bin = paths.whisper_dir().join("whisper-server");
        write_executable(
            &server_bin,
            &mock_whisper_server_script(&spawn_log, "slow_inference"),
        );

        let model = paths.stt_models_dir().join("model-slow.bin");
        std::fs::write(&model, b"model").unwrap();
        let wav = make_valid_wav();

        let manager = Arc::new(SttWorkerManager::with_timeouts(
            paths,
            make_local_http(),
            Duration::from_secs(30),
            Duration::from_secs(10),
            Duration::from_secs(30),
        ));

        let mgr = Arc::clone(&manager);
        let m = model.clone();
        let w = wav.clone();
        let task =
            tokio::spawn(async move { mgr.transcribe("model-slow", &m, &w, "fa", None).await });

        // Wait until worker spawns
        let wait_deadline = Instant::now() + Duration::from_secs(5);
        while !spawn_log.is_file() && Instant::now() < wait_deadline {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;

        let stop_start = Instant::now();
        manager.stop().await;
        assert!(stop_start.elapsed() < Duration::from_secs(2));
        assert!(matches!(task.await.unwrap(), Err(AppError::Cancelled)));
        assert!(!manager.has_active_worker().await);
    }
}
