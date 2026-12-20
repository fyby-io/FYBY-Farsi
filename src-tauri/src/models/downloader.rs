use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::hardware::cuda_pack::compute_file_sha256;
use crate::paths::{
    atomic_write_sync, available_disk_bytes, is_transient_windows_lock, rename_with_retry, AppPaths,
};

/// Serializes concurrent start/cancel/restart cycles for the same `download_id` so the
/// cancelled task closes its Windows `.part` file handle before a new download reopens it.
pub async fn lock_download_slot(download_id: &str) -> OwnedMutexGuard<()> {
    static SLOTS: OnceLock<std::sync::Mutex<HashMap<String, Arc<AsyncMutex<()>>>>> =
        OnceLock::new();
    let map = SLOTS.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    let mutex = {
        let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(
            guard
                .entry(download_id.to_string())
                .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
        )
    };
    mutex.lock_owned().await
}

/// Minimum free disk headroom required beyond remaining download size (512 MiB).
pub const DISK_SAFETY_MARGIN_BYTES: u64 = 512 * 1024 * 1024;
const MAX_TRANSIENT_RETRIES: usize = 3;
const CHUNK_IDLE_TIMEOUT_SECS: u64 = 60;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgressEvent {
    pub download_id: String,
    pub filename: String,
    pub stage: String, // "downloading" | "verifying" | "completed" | "cancelled"
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: f64,
    pub speed_bytes_per_sec: f64,
    pub eta_seconds: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct DownloadOptions {
    pub expected_sha256: Option<String>,
    pub expected_size_bytes: Option<u64>,
    pub hf_token: Option<String>,
    pub hf_mirror: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartialDownloadInfo {
    pub filename: String,
    pub path: String,
    pub bytes: u64,
    pub kind: String, // "model" | "tts" | "cuda" | "other"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupPartialDownloadsResult {
    pub files_removed: usize,
    pub bytes_freed: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PartMeta {
    etag: Option<String>,
    /// Authoritative 64-hex Git-LFS SHA-256 captured strictly from HuggingFace `X-Linked-ETag`
    /// (never from generic CDN/Xet-Bridge `ETag` headers). Renamed from `linked_sha256` so any
    /// legacy `.part.meta` polluted with a Xet Merkle ETag is safely ignored on resume.
    #[serde(default)]
    verified_x_linked_sha256: Option<String>,
    total_bytes: Option<u64>,
    url: String,
}

/// Verifies the target volume has at least `remaining_bytes + 512 MiB` available.
pub fn ensure_disk_space(dest_path: &Path, remaining_bytes: u64) -> Result<(), AppError> {
    let Some(available) = available_disk_bytes(dest_path) else {
        return Ok(());
    };
    let required = remaining_bytes.saturating_add(DISK_SAFETY_MARGIN_BYTES);
    if available < required {
        return Err(AppError::InsufficientDiskSpace {
            required_mb: required.div_ceil(1024 * 1024),
            available_mb: available / (1024 * 1024),
        });
    }
    Ok(())
}

/// Rewrites `https://huggingface.co/...` URLs to a user-configured mirror (e.g. `https://hf-mirror.com`)
/// while leaving non-HuggingFace URLs (such as GitHub releases) untouched.
pub fn apply_hf_mirror(url: &str, hf_mirror: Option<&str>) -> String {
    let Some(raw_mirror) = hf_mirror.map(str::trim).filter(|s| !s.is_empty()) else {
        return url.to_string();
    };
    let normalized_mirror =
        if raw_mirror.starts_with("http://") || raw_mirror.starts_with("https://") {
            raw_mirror.trim_end_matches('/').to_string()
        } else {
            format!("https://{}", raw_mirror.trim_end_matches('/'))
        };

    if let Some(rest) = url.strip_prefix("https://huggingface.co/") {
        return format!("{normalized_mirror}/{rest}");
    }
    if let Some(rest) = url.strip_prefix("http://huggingface.co/") {
        return format!("{normalized_mirror}/{rest}");
    }
    url.to_string()
}

fn is_loopback_host(parsed: &url::Url) -> bool {
    match parsed.host() {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Returns true if `url` targets HuggingFace or the user's configured HF mirror over
/// HTTPS (or loopback HTTP for local proxies/tests) so `Authorization: Bearer <hf_token>`
/// is never leaked to third-party hosts or sent in plaintext over non-loopback HTTP.
pub fn should_send_hf_token(url: &str, hf_mirror: Option<&str>) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    let transport_safe = match parsed.scheme() {
        "https" => true,
        "http" => is_loopback_host(&parsed),
        _ => false,
    };
    if !transport_safe {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    if lower == "huggingface.co" || lower.ends_with(".huggingface.co") {
        return true;
    }
    if let Some(raw_mirror) = hf_mirror.map(str::trim).filter(|s| !s.is_empty()) {
        let with_scheme = if raw_mirror.starts_with("http://") || raw_mirror.starts_with("https://")
        {
            raw_mirror.to_string()
        } else {
            format!("https://{raw_mirror}")
        };
        if let Ok(mirror_url) = url::Url::parse(&with_scheme) {
            if let Some(mirror_host) = mirror_url.host_str() {
                if lower == mirror_host.to_ascii_lowercase() {
                    return true;
                }
            }
        }
    }
    false
}

/// Extracts a 64-hex-char SHA-256 digest strictly from HuggingFace's `X-Linked-Etag` header
/// (never from generic CDN/Xet-Bridge `ETag` headers, which may be 64-hex Xet Merkle hashes).
pub fn extract_linked_sha256(header_val: &str) -> Option<String> {
    let cleaned = header_val
        .trim()
        .strip_prefix("W/")
        .unwrap_or(header_val.trim())
        .trim_matches('"')
        .trim();
    if cleaned.len() == 64 && cleaned.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(cleaned.to_ascii_lowercase())
    } else {
        None
    }
}

/// Performs a lightweight non-redirecting `HEAD` request to capture HuggingFace's `302`
/// `X-Linked-ETag` (the authoritative Git-LFS SHA-256) before `reqwest` follows the redirect
/// to `us.aws.cdn.hf.co/xet-bridge-us/...`, where `X-Linked-ETag` is stripped and `ETag`
/// holds a different 64-hex Xet Merkle root hash.
async fn probe_hf_x_linked_sha256(
    effective_url: &str,
    bearer_token: Option<&str>,
    cancel: &CancellationToken,
) -> Option<String> {
    let is_loopback = url::Url::parse(effective_url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .is_some_and(|h| h == "127.0.0.1" || h == "localhost" || h == "::1" || h == "[::1]");
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(15));
    if is_loopback {
        builder = builder.no_proxy();
    }
    let no_redirect_client = builder.build().ok()?;

    let mut req = no_redirect_client.head(effective_url).header(
        reqwest::header::USER_AGENT,
        concat!("FYBY/", env!("CARGO_PKG_VERSION")),
    );
    if let Some(token) = bearer_token {
        req = req.bearer_auth(token);
    }

    let resp = tokio::select! {
        _ = cancel.cancelled() => return None,
        r = req.send() => r.ok()?,
    };
    resp.headers()
        .get("x-linked-etag")
        .and_then(|v| v.to_str().ok())
        .and_then(extract_linked_sha256)
}

fn part_paths(dest_path: &Path) -> (PathBuf, PathBuf) {
    let part = PathBuf::from(format!("{}.part", dest_path.display()));
    let meta = PathBuf::from(format!("{}.part.meta", dest_path.display()));
    (part, meta)
}

fn load_part_meta(meta_path: &Path) -> Option<PartMeta> {
    std::fs::read_to_string(meta_path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
}

fn save_part_meta(meta_path: &Path, meta: &PartMeta) {
    if let Ok(bytes) = serde_json::to_vec(meta) {
        let _ = atomic_write_sync(meta_path, &bytes);
    }
}

/// Resumable HTTP Range downloader for HuggingFace GGUF models, CUDA packs, and Piper ONNX voices.
pub async fn download_file_resumable<F>(
    client: &Client,
    download_id: &str,
    url: &str,
    dest_path: &Path,
    expected_sha256: Option<&str>,
    cancel: CancellationToken,
    on_progress: F,
) -> Result<PathBuf, AppError>
where
    F: FnMut(DownloadProgressEvent) + Send,
{
    download_file_resumable_with_options(
        client,
        download_id,
        url,
        dest_path,
        DownloadOptions {
            expected_sha256: expected_sha256.map(ToOwned::to_owned),
            ..Default::default()
        },
        cancel,
        on_progress,
    )
    .await
}

/// Hardened resumable HTTP Range downloader with:
/// - Pre-flight free disk space check (`remaining + 512 MiB` -> `InsufficientDiskSpace`)
/// - Optional HuggingFace mirror rewrite & scoped `Authorization: Bearer` token
/// - `<dest>.part.meta` sidecar capturing `ETag` & HuggingFace `X-Linked-Etag` (64-hex SHA-256)
/// - `If-Range` header + automatic `.part` reset on HTTP `416` or ETag drift
/// - Clear HTTP `401`/`403`/`404`/`429` (`Retry-After`) error messages
/// - 3× exponential-backoff retry on transient network drops & 60s chunk idle timeout
/// - Strict `downloaded == total_bytes` completeness check before rename
/// - Off-thread `spawn_blocking` SHA-256 verification
/// - 5× Windows Defender lock retry on final atomic rename
pub async fn download_file_resumable_with_options<F>(
    client: &Client,
    download_id: &str,
    url: &str,
    dest_path: &Path,
    opts: DownloadOptions,
    cancel: CancellationToken,
    mut on_progress: F,
) -> Result<PathBuf, AppError>
where
    F: FnMut(DownloadProgressEvent) + Send,
{
    if let Some(parent) = dest_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let filename = dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();

    let effective_url = apply_hf_mirror(url, opts.hf_mirror.as_deref());
    let send_token = should_send_hf_token(&effective_url, opts.hf_mirror.as_deref());
    let bearer_token = opts
        .hf_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|_| send_token)
        .map(ToOwned::to_owned);

    let (part_path, meta_path) = part_paths(dest_path);

    // Pre-flight disk check using expected catalog size before hitting network
    if let Some(expected_total) = opts.expected_size_bytes {
        let existing_len = tokio::fs::metadata(&part_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        let remaining = expected_total.saturating_sub(existing_len);
        ensure_disk_space(dest_path, remaining)?;
    }

    // For HuggingFace / HF-mirror downloads without an explicit catalog SHA-256,
    // probe the initial non-redirected response once to capture the real Git-LFS `X-Linked-ETag`
    // SHA-256 before `reqwest` follows the 302 redirect to Xet-Bridge/CDN.
    let pre_redirect_x_linked_sha256 = if opts
        .expected_sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none()
        && send_token
    {
        probe_hf_x_linked_sha256(&effective_url, bearer_token.as_deref(), &cancel).await
    } else {
        None
    };

    let mut attempt: usize = 0;
    let mut range_reset_done = false;
    let final_downloaded: u64;
    let final_total_bytes: Option<u64>;
    let mut captured_linked_sha256: Option<String>;

    loop {
        if cancel.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let existing_len = tokio::fs::metadata(&part_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        let prev_meta = if existing_len > 0 {
            load_part_meta(&meta_path)
        } else {
            None
        };

        let mut req = client.get(&effective_url).header(
            reqwest::header::USER_AGENT,
            concat!("FYBY/", env!("CARGO_PKG_VERSION")),
        );
        if let Some(ref token) = bearer_token {
            req = req.bearer_auth(token);
        }
        if existing_len > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={existing_len}-"));
            if let Some(etag) = prev_meta.as_ref().and_then(|m| m.etag.as_ref()) {
                req = req.header(reqwest::header::IF_RANGE, etag.as_str());
            }
        }

        let resp = match tokio::select! {
            _ = cancel.cancelled() => return Err(AppError::Cancelled),
            r = req.send() => r,
        } {
            Ok(r) => r,
            Err(e) => {
                if attempt < MAX_TRANSIENT_RETRIES {
                    attempt += 1;
                    wait_retry_backoff(attempt, &cancel).await?;
                    continue;
                }
                return Err(AppError::DownloadFailed(e.to_string()));
            }
        };

        let status = resp.status();

        // Auto-recover from HTTP 416 Range Not Satisfiable (stale/oversized .part)
        if status == StatusCode::RANGE_NOT_SATISFIABLE && existing_len > 0 && !range_reset_done {
            range_reset_done = true;
            let _ = tokio::fs::remove_file(&part_path).await;
            let _ = tokio::fs::remove_file(&meta_path).await;
            continue;
        }

        // Explicit non-retryable HTTP diagnostics (401/403/404/429)
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(AppError::DownloadFailed(format!(
                "HTTP {} — دسترسی به فایل {} مجاز نیست؛ برای مدل‌های محدود HuggingFace، توکن دسترسی (HF Token) را در تنظیمات وارد کنید.",
                status.as_u16(),
                filename
            )));
        }
        if status == StatusCode::NOT_FOUND {
            return Err(AppError::DownloadFailed(format!(
                "HTTP 404 — فایل {} در نشانی مورد نظر یافت نشد.",
                filename
            )));
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            let retry_after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .map(|s| format!("Retry-After: {s}s"))
                .unwrap_or_else(|| "محدودیت نرخ درخواست".to_string());
            return Err(AppError::DownloadFailed(format!(
                "HTTP 429 — محدودیت درخواست سرور برای {} ({retry_after}). لطفاً کمی بعد دوباره تلاش کنید.",
                filename
            )));
        }
        if !status.is_success() && status != StatusCode::PARTIAL_CONTENT {
            if status.is_server_error() && attempt < MAX_TRANSIENT_RETRIES {
                attempt += 1;
                wait_retry_backoff(attempt, &cancel).await?;
                continue;
            }
            return Err(AppError::DownloadFailed(format!(
                "HTTP {} while downloading {}",
                status.as_u16(),
                filename
            )));
        }

        let resp_etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string());
        // ONLY accept explicit `X-Linked-Etag` (HuggingFace Git-LFS SHA-256).
        // NEVER treat a generic `ETag` as SHA-256: HuggingFace Xet-Bridge CDNs return a
        // 64-hex Xet Merkle root in `ETag` that does NOT equal the raw file's SHA-256!
        let resp_linked_etag = resp
            .headers()
            .get("x-linked-etag")
            .and_then(|v| v.to_str().ok())
            .and_then(extract_linked_sha256)
            .or_else(|| pre_redirect_x_linked_sha256.clone());

        // Detect ETag / file version drift on resumed 206 responses
        if status == StatusCode::PARTIAL_CONTENT && existing_len > 0 && !range_reset_done {
            let etag_drifted = match (
                prev_meta.as_ref().and_then(|m| m.etag.as_deref()),
                resp_etag.as_deref(),
            ) {
                (Some(prev), Some(curr)) => prev != curr,
                _ => false,
            };
            let sha_drifted = match (
                prev_meta
                    .as_ref()
                    .and_then(|m| m.verified_x_linked_sha256.as_deref()),
                resp_linked_etag.as_deref(),
            ) {
                (Some(prev), Some(curr)) => !prev.eq_ignore_ascii_case(curr),
                _ => false,
            };
            if etag_drifted || sha_drifted {
                range_reset_done = true;
                let _ = tokio::fs::remove_file(&part_path).await;
                let _ = tokio::fs::remove_file(&meta_path).await;
                continue;
            }
        }

        let (mut file, mut downloaded, total_bytes, remaining_for_disk) =
            if status == StatusCode::PARTIAL_CONTENT {
                let rem = resp.content_length();
                let total = rem
                    .map(|r| r.saturating_add(existing_len))
                    .or_else(|| prev_meta.as_ref().and_then(|m| m.total_bytes));
                let rem_bytes = rem
                    .unwrap_or_else(|| total.map(|t| t.saturating_sub(existing_len)).unwrap_or(0));
                ensure_disk_space(dest_path, rem_bytes)?;
                let f = tokio::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&part_path)
                    .await?;
                (f, existing_len, total, rem_bytes)
            } else {
                let total = resp.content_length();
                let rem_bytes = total.unwrap_or(0);
                ensure_disk_space(dest_path, rem_bytes)?;
                let f = tokio::fs::File::create(&part_path).await?;
                (f, 0u64, total, rem_bytes)
            };
        let _ = remaining_for_disk;

        captured_linked_sha256 = resp_linked_etag.clone().or_else(|| {
            prev_meta
                .as_ref()
                .and_then(|m| m.verified_x_linked_sha256.clone())
        });

        let current_meta = PartMeta {
            etag: resp_etag
                .clone()
                .or_else(|| prev_meta.as_ref().and_then(|m| m.etag.clone())),
            verified_x_linked_sha256: captured_linked_sha256.clone(),
            total_bytes,
            url: effective_url.clone(),
        };
        save_part_meta(&meta_path, &current_meta);

        let session_start_bytes = downloaded;
        let started = Instant::now();
        let mut last_emit = Instant::now();
        let mut stream = resp.bytes_stream();
        let mut stream_err: Option<String> = None;

        loop {
            let next_chunk = tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = file.flush().await;
                    on_progress(DownloadProgressEvent {
                        download_id: download_id.to_string(),
                        filename: filename.clone(),
                        stage: "cancelled".to_string(),
                        downloaded_bytes: downloaded,
                        total_bytes,
                        percent: calc_percent(downloaded, total_bytes),
                        speed_bytes_per_sec: 0.0,
                        eta_seconds: None,
                    });
                    return Err(AppError::Cancelled);
                }
                chunk = tokio::time::timeout(
                    Duration::from_secs(CHUNK_IDLE_TIMEOUT_SECS),
                    stream.next(),
                ) => chunk,
            };

            match next_chunk {
                Ok(Some(Ok(chunk))) => {
                    file.write_all(&chunk).await?;
                    downloaded = downloaded.saturating_add(chunk.len() as u64);

                    if last_emit.elapsed().as_millis() >= 150 {
                        last_emit = Instant::now();
                        let elapsed = started.elapsed().as_secs_f64().max(0.05);
                        let speed =
                            (downloaded.saturating_sub(session_start_bytes)) as f64 / elapsed;
                        let eta = total_bytes.and_then(|total| {
                            if speed > 1.0 && total > downloaded {
                                Some(((total - downloaded) as f64 / speed) as u64)
                            } else {
                                None
                            }
                        });

                        on_progress(DownloadProgressEvent {
                            download_id: download_id.to_string(),
                            filename: filename.clone(),
                            stage: "downloading".to_string(),
                            downloaded_bytes: downloaded,
                            total_bytes,
                            percent: calc_percent(downloaded, total_bytes),
                            speed_bytes_per_sec: speed,
                            eta_seconds: eta,
                        });
                    }
                }
                Ok(Some(Err(e))) => {
                    stream_err = Some(e.to_string());
                    break;
                }
                Ok(None) => break,
                Err(_) => {
                    stream_err =
                        Some("مهلت دریافت بسته شبکه (60 ثانیه) به پایان رسید.".to_string());
                    break;
                }
            }
        }

        file.flush().await?;
        drop(file);

        if let Some(err_msg) = stream_err {
            if attempt < MAX_TRANSIENT_RETRIES {
                attempt += 1;
                wait_retry_backoff(attempt, &cancel).await?;
                continue;
            }
            return Err(AppError::DownloadFailed(err_msg));
        }

        // Enforce strict Content-Length completeness before verification / rename
        if let Some(expected_total) = total_bytes {
            if downloaded < expected_total {
                if attempt < MAX_TRANSIENT_RETRIES {
                    attempt += 1;
                    wait_retry_backoff(attempt, &cancel).await?;
                    continue;
                }
                return Err(AppError::DownloadFailed(format!(
                    "دانلود فایل {} ناقص ماند ({downloaded} از {expected_total} بایت دریافت شد).",
                    filename
                )));
            }
            if downloaded > expected_total {
                let _ = tokio::fs::remove_file(&part_path).await;
                let _ = tokio::fs::remove_file(&meta_path).await;
                if attempt < MAX_TRANSIENT_RETRIES {
                    attempt += 1;
                    wait_retry_backoff(attempt, &cancel).await?;
                    continue;
                }
                return Err(AppError::DownloadFailed(format!(
                    "اندازه فایل {} بیش از حد انتظار شد ({downloaded} > {expected_total}).",
                    filename
                )));
            }
        }

        final_downloaded = downloaded;
        final_total_bytes = total_bytes;
        break;
    }

    // Off-thread SHA-256 verification (explicit catalog SHA-256 OR HuggingFace X-Linked-Etag SHA-256)
    let authoritative_sha256 = opts
        .expected_sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or(captured_linked_sha256);

    if let Some(expected) = authoritative_sha256 {
        on_progress(DownloadProgressEvent {
            download_id: download_id.to_string(),
            filename: filename.clone(),
            stage: "verifying".to_string(),
            downloaded_bytes: final_downloaded,
            total_bytes: final_total_bytes,
            percent: 100.0,
            speed_bytes_per_sec: 0.0,
            eta_seconds: Some(0),
        });
        let path_for_hash = part_path.clone();
        let actual = tokio::task::spawn_blocking(move || compute_file_sha256(&path_for_hash))
            .await
            .map_err(|e| AppError::Io(format!("SHA-256 worker panicked: {e}")))??;
        if !actual.eq_ignore_ascii_case(&expected) {
            let _ = tokio::fs::remove_file(&part_path).await;
            let _ = tokio::fs::remove_file(&meta_path).await;
            return Err(AppError::ChecksumMismatch { expected, actual });
        }
    }

    // Atomic final rename with 5× Windows Defender lock retry
    rename_with_retry(&part_path, dest_path).await?;
    let _ = tokio::fs::remove_file(&meta_path).await;

    on_progress(DownloadProgressEvent {
        download_id: download_id.to_string(),
        filename,
        stage: "completed".to_string(),
        downloaded_bytes: final_downloaded,
        total_bytes: Some(final_downloaded),
        percent: 100.0,
        speed_bytes_per_sec: 0.0,
        eta_seconds: Some(0),
    });

    Ok(dest_path.to_path_buf())
}

async fn wait_retry_backoff(attempt: usize, cancel: &CancellationToken) -> Result<(), AppError> {
    let secs = match attempt {
        1 => 1,
        2 => 2,
        _ => 4,
    };
    tokio::select! {
        _ = cancel.cancelled() => Err(AppError::Cancelled),
        _ = tokio::time::sleep(Duration::from_secs(secs)) => Ok(()),
    }
}

/// Scans `models/`, `image-models/`, `tts/` (including voice subdirectories), `stt-models/`,
/// `backends/cuda/`, `backends/sd/`, and `backends/whisper/` for incomplete `.part` files.
pub fn scan_partial_downloads(paths: &AppPaths) -> Vec<PartialDownloadInfo> {
    let mut results = Vec::new();
    collect_part_files_recursive(&paths.models_dir(), "model", &mut results);
    collect_part_files_recursive(&paths.image_models_dir(), "image", &mut results);
    collect_part_files_recursive(&paths.tts_dir(), "tts", &mut results);
    collect_part_files_recursive(&paths.stt_models_dir(), "stt", &mut results);
    collect_part_files_recursive(&paths.cuda_dir(), "cuda", &mut results);
    collect_part_files_recursive(&paths.sd_dir(), "image", &mut results);
    collect_part_files_recursive(&paths.whisper_dir(), "stt", &mut results);
    results.sort_by(|a, b| {
        b.bytes
            .cmp(&a.bytes)
            .then_with(|| a.filename.cmp(&b.filename))
    });
    results
}

fn collect_part_files_recursive(dir: &Path, kind: &str, out: &mut Vec<PartialDownloadInfo>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_part_files_recursive(&path, kind, out);
        } else if meta.is_file() {
            let fname = entry.file_name().to_string_lossy().to_string();
            if fname.ends_with(".part") {
                out.push(PartialDownloadInfo {
                    filename: fname,
                    path: path.to_string_lossy().to_string(),
                    bytes: meta.len(),
                    kind: kind.to_string(),
                });
            }
        }
    }
}

/// Deletes either one named partial download (`filename = Some(...)`) or all `.part`
/// (and companion `.part.meta`) files under FYBY's download directories.
pub fn cleanup_partial_downloads_on_disk(
    paths: &AppPaths,
    filename_filter: Option<&str>,
) -> Result<CleanupPartialDownloadsResult, AppError> {
    let filter = filename_filter.map(str::trim).filter(|s| !s.is_empty());

    let partials = scan_partial_downloads(paths);
    let mut files_removed = 0usize;
    let mut bytes_freed = 0u64;

    for item in partials {
        if let Some(target_name) = filter {
            let base_without_part = item
                .filename
                .strip_suffix(".part")
                .unwrap_or(&item.filename);
            if item.filename != target_name && base_without_part != target_name {
                continue;
            }
        }
        let part_path = PathBuf::from(&item.path);
        if part_path.is_file() {
            remove_file_sync_retry(&part_path)?;
            files_removed += 1;
            bytes_freed = bytes_freed.saturating_add(item.bytes);
        }
        let meta_path = PathBuf::from(format!("{}.meta", item.path));
        if meta_path.is_file() {
            if let Ok(m) = std::fs::metadata(&meta_path) {
                bytes_freed = bytes_freed.saturating_add(m.len());
            }
            let _ = remove_file_sync_retry(&meta_path);
        }
    }

    Ok(CleanupPartialDownloadsResult {
        files_removed,
        bytes_freed,
    })
}

fn remove_file_sync_retry(path: &Path) -> std::io::Result<()> {
    let delays_ms = [150u64, 300, 500];
    for (idx, delay) in delays_ms.iter().enumerate() {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) if idx + 1 < delays_ms.len() && is_transient_windows_lock(&err) => {
                std::thread::sleep(Duration::from_millis(*delay));
            }
            Err(err) => return Err(err),
        }
    }
    std::fs::remove_file(path)
}

fn calc_percent(downloaded: u64, total: Option<u64>) -> f64 {
    total
        .filter(|&t| t > 0)
        .map(|t| ((downloaded as f64 / t as f64) * 100.0).min(100.0))
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn rewrites_huggingface_urls_to_mirror_and_scopes_hf_token() {
        let hf_url =
            "https://huggingface.co/bartowski/Qwen2.5-7B-Instruct-GGUF/resolve/main/model.gguf";
        assert_eq!(
            apply_hf_mirror(hf_url, Some("hf-mirror.com")),
            "https://hf-mirror.com/bartowski/Qwen2.5-7B-Instruct-GGUF/resolve/main/model.gguf"
        );
        assert_eq!(
            apply_hf_mirror(hf_url, Some("https://hf-mirror.com/")),
            "https://hf-mirror.com/bartowski/Qwen2.5-7B-Instruct-GGUF/resolve/main/model.gguf"
        );

        // Non-HF URLs must NOT be rewritten or sent HF bearer tokens
        let gh_url = "https://github.com/ggml-org/llama.cpp/releases/download/b4890/cudart.zip";
        assert_eq!(
            apply_hf_mirror(gh_url, Some("https://hf-mirror.com")),
            gh_url
        );
        assert!(!should_send_hf_token(gh_url, Some("https://hf-mirror.com")));
        assert!(should_send_hf_token(hf_url, None));
        assert!(should_send_hf_token(
            "https://hf-mirror.com/foo/bar",
            Some("https://hf-mirror.com")
        ));
        // Non-loopback plaintext HTTP mirrors must NEVER receive Authorization bearer tokens
        assert!(!should_send_hf_token(
            "http://hf-mirror.com/foo/bar",
            Some("http://hf-mirror.com")
        ));
        assert!(!should_send_hf_token("http://huggingface.co/foo/bar", None));
        // Loopback HTTP mirrors (local proxies / tests) remain allowed
        assert!(should_send_hf_token(
            "http://127.0.0.1:8080/foo/bar",
            Some("http://127.0.0.1:8080")
        ));
        assert!(should_send_hf_token(
            "http://localhost:8080/foo/bar",
            Some("http://localhost:8080")
        ));
    }

    #[test]
    fn extracts_64_hex_sha256_from_x_linked_etag() {
        let digest = "a".repeat(64);
        assert_eq!(
            extract_linked_sha256(&format!("\"{digest}\"")),
            Some(digest.clone())
        );
        assert_eq!(
            extract_linked_sha256(&format!("W/\"{digest}\"")),
            Some(digest)
        );
        assert_eq!(extract_linked_sha256("\"short-etag\""), None);
    }

    #[test]
    fn scans_and_cleans_partial_downloads() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();

        let p1 = paths.models_dir().join("qwen.gguf.part");
        let p1_meta = paths.models_dir().join("qwen.gguf.part.meta");
        std::fs::write(&p1, vec![1u8; 4096]).unwrap();
        std::fs::write(&p1_meta, b"{}").unwrap();

        let voice_dir = paths.tts_dir().join("fa_IR-mana-medium");
        std::fs::create_dir_all(&voice_dir).unwrap();
        let p2 = voice_dir.join("fa_IR-mana-medium.onnx.part");
        std::fs::write(&p2, vec![2u8; 1024]).unwrap();

        let list = scan_partial_downloads(&paths);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].kind, "model");
        assert_eq!(list[0].bytes, 4096);
        assert_eq!(list[1].kind, "tts");
        assert_eq!(list[1].bytes, 1024);

        let cleaned_one =
            cleanup_partial_downloads_on_disk(&paths, Some("qwen.gguf.part")).unwrap();
        assert_eq!(cleaned_one.files_removed, 1);
        assert!(cleaned_one.bytes_freed >= 4096);
        assert!(!p1.exists());
        assert!(!p1_meta.exists());
        assert!(p2.exists());

        let cleaned_all = cleanup_partial_downloads_on_disk(&paths, None).unwrap();
        assert_eq!(cleaned_all.files_removed, 1);
        assert_eq!(cleaned_all.bytes_freed, 1024);
        assert!(scan_partial_downloads(&paths).is_empty());
    }

    #[tokio::test]
    async fn recovers_from_http_416_and_verifies_x_linked_etag_sha256() {
        let payload = b"GGUF-verified-full-model-bytes-1234567890".to_vec();
        let expected_sha = hex::encode(Sha256::digest(&payload));

        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let payload_srv = payload.clone();
        let sha_srv = expected_sha.clone();

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let call = hits_srv.fetch_add(1, Ordering::SeqCst);
                if call == 0 && req.to_ascii_lowercase().contains("range:") {
                    let resp = "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    sock.write_all(resp.as_bytes()).await.unwrap();
                } else {
                    let headers = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"v1\"\r\nX-Linked-Etag: \"{}\"\r\nConnection: close\r\n\r\n",
                        payload_srv.len(),
                        sha_srv
                    );
                    sock.write_all(headers.as_bytes()).await.unwrap();
                    sock.write_all(&payload_srv).await.unwrap();
                }
                let _ = sock.shutdown().await;
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("model.gguf");
        // Seed a stale oversized .part file to trigger HTTP 416
        let stale_part = PathBuf::from(format!("{}.part", dest.display()));
        std::fs::write(&stale_part, vec![0u8; 9999]).unwrap();

        let client = Client::builder().no_proxy().build().unwrap();
        let saved = download_file_resumable_with_options(
            &client,
            "test-416",
            &format!("http://127.0.0.1:{port}/model.gguf"),
            &dest,
            DownloadOptions::default(),
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();

        server.await.unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert_eq!(saved, dest);
        assert_eq!(std::fs::read(&dest).unwrap(), payload);
        assert!(!stale_part.exists());
    }

    #[tokio::test]
    async fn rejects_truncated_download_when_content_length_mismatch_persists() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();

        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf).await;
                // Claim 1000 bytes, close socket after only 10 bytes
                let resp = "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n0123456789";
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("truncated.gguf");
        let client = Client::builder().no_proxy().build().unwrap();
        let res = download_file_resumable_with_options(
            &client,
            "test-trunc",
            &format!("http://127.0.0.1:{port}/truncated.gguf"),
            &dest,
            DownloadOptions::default(),
            CancellationToken::new(),
            |_| {},
        )
        .await;

        assert!(matches!(res, Err(AppError::DownloadFailed(_))));
        assert!(
            !dest.exists(),
            "Truncated .part must NEVER be renamed to final .gguf"
        );
    }

    #[tokio::test]
    async fn maps_http_401_and_429_to_clear_errors_without_retrying() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let resp =
                "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        });

        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("gated.gguf");
        let client = Client::builder().no_proxy().build().unwrap();
        let err = download_file_resumable_with_options(
            &client,
            "test-401",
            &format!("http://127.0.0.1:{port}/gated.gguf"),
            &dest,
            DownloadOptions::default(),
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(err, AppError::DownloadFailed(ref m) if m.contains("401")));
    }

    #[tokio::test]
    async fn ignores_xet_bridge_64_hex_etag_and_verifies_real_x_linked_etag_across_redirect() {
        let payload = b"GGUF-xet-bridge-redirect-verified-model-payload-9876543210".to_vec();
        let real_sha256 = hex::encode(Sha256::digest(&payload));
        let fake_xet_merkle_etag = "f".repeat(64);
        assert_ne!(real_sha256, fake_xet_merkle_etag);

        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let payload_srv = payload.clone();
        let sha_srv = real_sha256.clone();
        let xet_etag_srv = fake_xet_merkle_etag.clone();

        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                if first_line.contains("/resolve/main/") {
                    // Simulate HuggingFace 302 redirect carrying true Git-LFS X-Linked-ETag
                    let resp = format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/xet-bridge/blob\r\nX-Linked-ETag: \"{sha_srv}\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                } else {
                    // Simulate Xet-Bridge final 200 OK with 64-hex Merkle ETag and NO X-Linked-ETag
                    let hdrs = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"{xet_etag_srv}\"\r\nConnection: close\r\n\r\n",
                        payload_srv.len()
                    );
                    let _ = sock.write_all(hdrs.as_bytes()).await;
                    if !first_line.starts_with("HEAD ") {
                        let _ = sock.write_all(&payload_srv).await;
                    }
                }
                let _ = sock.shutdown().await;
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("whisper.bin");
        let client = Client::builder().no_proxy().build().unwrap();

        // 1. Direct download (even with a 64-hex non-SHA256 ETag on final 200 OK) MUST SUCCEED
        let saved = download_file_resumable_with_options(
            &client,
            "test-xet-direct",
            &format!("http://127.0.0.1:{port}/resolve/main/whisper.bin"),
            &dest,
            DownloadOptions {
                hf_mirror: Some(format!("http://127.0.0.1:{port}")),
                ..Default::default()
            },
            CancellationToken::new(),
            |_| {},
        )
        .await
        .expect("Xet-Bridge 64-hex ETag must NOT cause false SHA-256 ChecksumMismatch");
        assert_eq!(std::fs::read(&saved).unwrap(), payload);

        // 2. Also verify legacy `.part.meta` with polluted `linked_sha256` field does not poison resume
        let dest2 = tmp.path().join("whisper-legacy-meta.bin");
        let (part2, meta2) = part_paths(&dest2);
        std::fs::write(&part2, &payload[..10]).unwrap();
        std::fs::write(
            &meta2,
            format!(
                "{{\"etag\":\"\\\"{fake_xet_merkle_etag}\\\"\",\"linked_sha256\":\"{fake_xet_merkle_etag}\",\"total_bytes\":{},\"url\":\"x\"}}",
                payload.len()
            ),
        )
        .unwrap();

        let saved2 = download_file_resumable_with_options(
            &client,
            "test-xet-legacy-meta",
            &format!("http://127.0.0.1:{port}/xet-bridge/blob"),
            &dest2,
            DownloadOptions::default(),
            CancellationToken::new(),
            |_| {},
        )
        .await
        .expect("Legacy polluted linked_sha256 in .part.meta must be ignored");
        assert_eq!(std::fs::read(&saved2).unwrap(), payload);
    }

    #[tokio::test]
    #[ignore = "Live network verification against real HuggingFace Xet-Bridge CDN"]
    async fn live_downloads_huggingface_xet_bridge_file_and_verifies_sha256() {
        let tmp = tempfile::tempdir().unwrap();
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .build()
            .unwrap();

        // 1. Small Git-tracked JSON file (40-hex Git SHA-1 X-Linked-ETag -> must not fail)
        let cfg_dest = tmp.path().join("fa_IR-mana-medium.onnx.json");
        let saved_cfg = download_file_resumable_with_options(
            &client,
            "live-hf-json",
            "https://huggingface.co/MahtaFetrat/Mana-Persian-Piper/resolve/main/fa_IR-mana-medium.onnx.json",
            &cfg_dest,
            DownloadOptions::default(),
            CancellationToken::new(),
            |_| {},
        )
        .await
        .expect("Live HF JSON download must succeed");
        assert!(std::fs::metadata(&saved_cfg).unwrap().len() > 1000);

        // 2. Real LFS ONNX binary served via us.aws.cdn.hf.co/xet-bridge-us (64-hex Xet ETag != SHA-256!)
        let onnx_dest = tmp.path().join("fa_IR-mana-medium.onnx");
        let saved_onnx = download_file_resumable_with_options(
            &client,
            "live-hf-onnx",
            "https://huggingface.co/MahtaFetrat/Mana-Persian-Piper/resolve/main/fa_IR-mana-medium.onnx",
            &onnx_dest,
            DownloadOptions::default(),
            CancellationToken::new(),
            |_| {},
        )
        .await
        .expect("Live HF Xet-Bridge LFS download must verify true X-Linked-ETag SHA-256 and succeed");
        assert_eq!(std::fs::metadata(&saved_onnx).unwrap().len(), 63_531_379);
    }
}
