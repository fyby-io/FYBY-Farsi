use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::paths::{to_short_path_if_non_ascii, AppPaths};
use crate::sidecar::job_object::{configure_hidden_command, JobGuard};

use super::{
    pcm16_mono_to_wav, persian_voice_catalog, resolve_voice_files, SynthesizedAudio, TtsProvider,
    TtsRuntimeStatus,
};

const SYNTHESIS_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_STDERR_TAIL_BYTES: usize = 8192;

const PIPER_STREAMING_DATA_PLACEHOLDER: u32 = 0x7fff_f000;
const PIPER_STREAMING_RIFF_PLACEHOLDER: u32 = PIPER_STREAMING_DATA_PLACEHOLDER + 36;
/// Best-effort CPU thread hints for user-supplied OpenMP or ONNX Runtime >= 1.25 Piper binaries.
/// Shipped `rhasspy/piper` (ORT 1.14.1, Eigen threadpool) and macOS arm64 `piper1-gpl` (ORT 1.22.0)
/// ignore these env vars, while `piper1-gpl` caps intra-op threads internally at `min(perf_cores, 4)`.
const PIPER_INTRA_OP_THREADS: &str = "2";
const PIPER_INTER_OP_THREADS: &str = "1";
const WAV_FLUSH_POLL_TIMEOUT: Duration = Duration::from_millis(500);
const WAV_FLUSH_POLL_INITIAL_DELAY: Duration = Duration::from_millis(5);
const WAV_FLUSH_POLL_MAX_DELAY: Duration = Duration::from_millis(25);
const WAV_STREAMING_STABILITY_WINDOW: Duration = Duration::from_millis(25);
const WAV_REMOVE_MAX_ATTEMPTS: usize = 10;
const WAV_REMOVE_RETRY_DELAY: Duration = Duration::from_millis(15);

/// Clamps playback speed to `[0.75, 1.6]` (defaulting non-finite values to `1.0`) and
/// quantizes `length_scale = 1.0 / speed` to thousandths (matching Piper's `{length_scale:.3}` CLI argument).
pub fn quantize_length_scale(speed: f32) -> (u32, f32) {
    let finite_speed = if speed.is_finite() { speed } else { 1.0 };
    let clamped_speed = finite_speed.clamp(0.75, 1.6);
    let raw = 1.0 / clamped_speed;
    let millis = (raw * 1000.0).round() as u32;
    (millis, millis as f32 / 1000.0)
}

/// Cache key identifying a warm `piper --json-input` worker configuration.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PiperWorkerKey {
    pub bin_path: PathBuf,
    pub voice_id: String,
    pub length_scale_millis: u32,
}

#[derive(Serialize)]
struct PiperJsonInputLine<'a> {
    text: &'a str,
    output_file: String,
}

/// Serializes one sentence synthesis request as a single newline-terminated JSON line
/// for `piper --json-input`: `{"text":"...","output_file":"..."}\n`.
pub fn format_piper_json_request(text: &str, output_file: &Path) -> Result<String, AppError> {
    let out_arg = to_short_path_if_non_ascii(output_file);
    let payload = PiperJsonInputLine {
        text,
        output_file: out_arg.to_string_lossy().to_string(),
    };
    let mut line = serde_json::to_string(&payload)?;
    line.push('\n');
    Ok(line)
}

/// Detects CLI error output indicating that a user-supplied `piper` binary does not
/// support `--json-input` and should fall back to one-shot `build_piper_command`.
pub fn is_json_input_unsupported_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("json-input")
        || lower.contains("json_input")
        || lower.contains("unrecognized option")
        || lower.contains("unrecognized argument")
        || lower.contains("unknown option")
        || lower.contains("unknown argument")
        || lower.contains("invalid option")
        || lower.contains("unexpected argument")
        || lower.contains("not recognized")
        || lower.contains("usage:")
}

fn resolve_tts_binary(
    paths: &AppPaths,
    binary_override: Option<&Path>,
) -> Option<(PathBuf, &'static str)> {
    let piper_names: &[&str] = if cfg!(windows) {
        &["piper.exe", "piper-x86_64-pc-windows-msvc.exe"]
    } else {
        &[
            "piper",
            "piper-aarch64-apple-darwin",
            "piper-x86_64-apple-darwin",
        ]
    };

    if let Some(p) = paths.find_binary(piper_names, binary_override) {
        return Some((p, "piper-onnx"));
    }

    let sherpa_names: &[&str] = if cfg!(windows) {
        &["sherpa-onnx-offline-tts.exe"]
    } else {
        &["sherpa-onnx-offline-tts"]
    };

    if let Some(p) = paths.find_binary(sherpa_names, None) {
        return Some((p, "sherpa-onnx"));
    }

    None
}

fn parse_voice_sample_rate(raw: &str) -> Option<u32> {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| {
            v.get("audio")
                .and_then(|a| a.get("sample_rate"))
                .and_then(|sr| sr.as_u64())
        })
        .and_then(|sr| u32::try_from(sr).ok())
        .filter(|&sr| sr > 0)
}

async fn read_voice_sample_rate(config_path: &Path) -> u32 {
    tokio::fs::read_to_string(config_path)
        .await
        .ok()
        .and_then(|raw| parse_voice_sample_rate(&raw))
        .unwrap_or(22_050)
}

/// Zero-Python CPU-only Piper / Sherpa-ONNX Persian TTS provider.
/// Runs on CPU (RTF ~0.15) so 100% of GPU VRAM remains dedicated to the local LLM,
/// binds spawned child processes to the Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`),
/// sets working directory + `--espeak_data` for Windows phonemizer stability, and enforces a
/// 30-second per-sentence watchdog timeout.
pub struct PiperOnnxProvider {
    paths: AppPaths,
    binary_override: Option<PathBuf>,
    sample_rate_cache: AsyncMutex<HashMap<PathBuf, u32>>,
}

impl PiperOnnxProvider {
    pub fn new<P: Into<PathBuf>>(paths: AppPaths, binary_override: Option<P>) -> Self {
        Self {
            paths,
            binary_override: binary_override.map(Into::into),
            sample_rate_cache: AsyncMutex::new(HashMap::new()),
        }
    }

    pub fn resolve_binary(&self) -> Option<(PathBuf, &'static str)> {
        resolve_tts_binary(&self.paths, self.binary_override.as_deref())
    }

    pub fn runtime_status(&self) -> TtsRuntimeStatus {
        let bin = self.resolve_binary();
        let voices = persian_voice_catalog(&self.paths);
        TtsRuntimeStatus {
            binary_found: bin.is_some(),
            binary_path: bin.as_ref().map(|(p, _)| p.to_string_lossy().to_string()),
            engine_name: bin
                .as_ref()
                .map(|(_, e)| (*e).to_string())
                .unwrap_or_else(|| "piper-onnx".to_string()),
            tts_dir: self.paths.tts_dir().to_string_lossy().to_string(),
            voices,
        }
    }
}

fn build_tts_base_command(bin_path: &Path) -> Command {
    let mut cmd = Command::new(bin_path);
    configure_hidden_command(&mut cmd);
    if let Some(bin_dir) = bin_path.parent() {
        if !bin_dir.as_os_str().is_empty() {
            cmd.current_dir(bin_dir);
            #[cfg(target_os = "macos")]
            {
                let mut dyld_paths = vec![bin_dir.to_path_buf()];
                if let Some(existing) = std::env::var_os("DYLD_LIBRARY_PATH") {
                    dyld_paths.extend(std::env::split_paths(&existing));
                }
                if let Ok(joined) = std::env::join_paths(dyld_paths) {
                    cmd.env("DYLD_LIBRARY_PATH", joined);
                }
            }
        }
    }
    cmd
}

fn build_piper_base_command(
    bin_path: &Path,
    onnx_path: &Path,
    cfg_path: &Path,
    length_scale: f32,
) -> Command {
    let mut cmd = build_tts_base_command(bin_path);

    let onnx_arg = to_short_path_if_non_ascii(onnx_path);
    let cfg_arg = to_short_path_if_non_ascii(cfg_path);

    if let Some(bin_dir) = bin_path.parent() {
        if !bin_dir.as_os_str().is_empty() {
            let espeak_dir = bin_dir.join("espeak-ng-data");
            if espeak_dir.is_dir() {
                cmd.arg("--espeak_data")
                    .arg(to_short_path_if_non_ascii(&espeak_dir));
            }
        }
    }

    cmd.arg("--model")
        .arg(&onnx_arg)
        .arg("--config")
        .arg(&cfg_arg)
        .arg("--length_scale")
        .arg(format!("{length_scale:.3}"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // Force CPU execution so GPU VRAM stays untouched for the local LLM, and pass best-effort
    // OpenMP / ONNX Runtime >= 1.25 thread hints for user-supplied Piper builds (shipped
    // ORT 1.14.1 / 1.22.0 builds ignore these env vars, and macOS `piper1-gpl` already caps
    // intra-op threads internally at `min(perf_cores, 4)` with inter-op threads = 1).
    cmd.env("ORT_DISABLE_CUDA", "1")
        .env("OMP_NUM_THREADS", PIPER_INTRA_OP_THREADS)
        .env("ORT_INTRA_OP_NUM_THREADS", PIPER_INTRA_OP_THREADS)
        .env("ORT_INTER_OP_NUM_THREADS", PIPER_INTER_OP_THREADS);
    cmd
}

/// Builds the Piper CLI command with `.current_dir(bin_dir)`, `--espeak_data` (when
/// `<bin_dir>/espeak-ng-data` exists), `--output_file <output_wav_path>` (supported identically
/// by both legacy `rhasspy/piper` and native Apple Silicon `OHF-Voice/piper1-gpl`), Windows 8.3
/// short paths for non-ASCII folders, and `ORT_DISABLE_CUDA=1` so 100% of VRAM stays free for the LLM.
pub fn build_piper_command(
    bin_path: &Path,
    onnx_path: &Path,
    cfg_path: &Path,
    output_wav_path: &Path,
    length_scale: f32,
) -> Command {
    let mut cmd = build_piper_base_command(bin_path, onnx_path, cfg_path, length_scale);
    let out_arg = to_short_path_if_non_ascii(output_wav_path);
    cmd.arg("--output_file").arg(&out_arg);
    cmd
}

/// Builds the persistent Piper worker command using `--json-input` so the ONNX voice model
/// and `espeak-ng-data` stay warm in CPU memory across sentences.
pub fn build_piper_json_worker_command(
    bin_path: &Path,
    onnx_path: &Path,
    cfg_path: &Path,
    length_scale: f32,
) -> Command {
    let mut cmd = build_piper_base_command(bin_path, onnx_path, cfg_path, length_scale);
    cmd.arg("--json-input");
    cmd
}

/// Builds a unique temporary WAV file path whose parent directory is converted to an 8.3 short
/// path on Windows when needed so narrow-char C++ `fopen()` calls inside Piper/Sherpa succeed
/// reliably even under Persian/Unicode Windows usernames.
fn make_temp_wav_path() -> PathBuf {
    let base_dir = to_short_path_if_non_ascii(&std::env::temp_dir());
    base_dir.join(format!("fyby_tts_{}.wav", uuid::Uuid::new_v4()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WavCompleteness {
    Incomplete,
    CompleteExact,
    CompleteStreaming,
}

fn inspect_wav_completeness(raw_wav: &[u8]) -> WavCompleteness {
    if raw_wav.len() < 44 || &raw_wav[0..4] != b"RIFF" || &raw_wav[8..12] != b"WAVE" {
        return WavCompleteness::Incomplete;
    }

    let riff_chunk_size = u32::from_le_bytes([raw_wav[4], raw_wav[5], raw_wav[6], raw_wav[7]]);
    let is_streaming_riff = riff_chunk_size == PIPER_STREAMING_RIFF_PLACEHOLDER;
    if !is_streaming_riff {
        let expected_total = 8usize.saturating_add(riff_chunk_size as usize);
        if raw_wav.len() < expected_total {
            return WavCompleteness::Incomplete;
        }
    }

    let mut frame_bytes: Option<usize> = None;
    let mut offset = 12usize;
    while offset + 8 <= raw_wav.len() {
        let chunk_id = &raw_wav[offset..offset + 4];
        let chunk_size = u32::from_le_bytes([
            raw_wav[offset + 4],
            raw_wav[offset + 5],
            raw_wav[offset + 6],
            raw_wav[offset + 7],
        ]);
        offset += 8;

        if chunk_id == b"fmt " {
            if chunk_size >= 16 && offset + 16 <= raw_wav.len() {
                let num_channels =
                    u16::from_le_bytes([raw_wav[offset + 2], raw_wav[offset + 3]]) as usize;
                let block_align =
                    u16::from_le_bytes([raw_wav[offset + 12], raw_wav[offset + 13]]) as usize;
                let bits_per_sample =
                    u16::from_le_bytes([raw_wav[offset + 14], raw_wav[offset + 15]]) as usize;

                let computed_frame =
                    if num_channels > 0 && bits_per_sample >= 16 && bits_per_sample % 8 == 0 {
                        num_channels.saturating_mul(bits_per_sample / 8)
                    } else {
                        0
                    };
                if computed_frame >= 2 && (block_align == 0 || block_align == computed_frame) {
                    frame_bytes = Some(computed_frame);
                } else {
                    frame_bytes = None;
                }
            } else {
                frame_bytes = None;
            }
        } else if chunk_id == b"data" {
            if is_streaming_riff || chunk_size == PIPER_STREAMING_DATA_PLACEHOLDER {
                let Some(frame_size) = frame_bytes else {
                    return WavCompleteness::Incomplete;
                };
                let payload_len = raw_wav.len().saturating_sub(offset);
                return if payload_len >= frame_size && payload_len % frame_size == 0 {
                    WavCompleteness::CompleteStreaming
                } else {
                    WavCompleteness::Incomplete
                };
            }
            if chunk_size == 0 {
                return WavCompleteness::Incomplete;
            }
            let data_end = offset.saturating_add(chunk_size as usize);
            return if raw_wav.len() >= data_end {
                WavCompleteness::CompleteExact
            } else {
                WavCompleteness::Incomplete
            };
        }

        let advance = (chunk_size as usize).saturating_add((chunk_size as usize) & 1);
        if advance > raw_wav.len().saturating_sub(offset) {
            return WavCompleteness::Incomplete;
        }
        offset += advance;
    }

    WavCompleteness::Incomplete
}

/// Returns `true` when `raw_wav` contains a complete RIFF/WAVE header and `data` chunk payload.
/// For standard non-streaming WAVs (such as `rhasspy/piper 2023.11.14-2`), verifies both
/// `raw_wav.len() >= 8 + riff_chunk_size` and full `data` chunk length so a mid-flush
/// `~ofstream()` buffer is never mistaken for EOF. For streaming placeholder WAVs
/// (`0x7ffff000`, emitted by `OHF-Voice/piper1-gpl`), verifies a valid `fmt ` chunk plus
/// non-empty, sample-frame-aligned `data` payload (rejecting 1-byte or partial-frame writes).
#[cfg(test)]
fn is_wav_complete(raw_wav: &[u8]) -> bool {
    !matches!(
        inspect_wav_completeness(raw_wav),
        WavCompleteness::Incomplete
    )
}

/// Polls `tokio::fs::read(path)` with brief backoff up to `max_wait` until the WAV file is
/// completely flushed to disk. Tolerates `rhasspy/piper 2023.11.14-2` writing its stdout
/// completion line before `~ofstream()` finishes flushing and closing the file handle.
/// For streaming placeholder WAVs (`0x7ffff000`), requires valid sample-frame alignment and
/// file-size stability across an elapsed window `>= WAV_STREAMING_STABILITY_WINDOW` (25ms)
/// before accepting the file. Returns an explicit I/O error if `max_wait` expires before
/// the WAV file becomes complete.
async fn read_completed_wav_with_retry(
    path: &Path,
    max_wait: Duration,
) -> Result<Vec<u8>, std::io::Error> {
    let deadline = tokio::time::Instant::now() + max_wait;
    let mut delay = WAV_FLUSH_POLL_INITIAL_DELAY;
    let mut streaming_stable_since: Option<(usize, tokio::time::Instant)> = None;
    let mut last_incomplete_len: Option<usize> = None;
    let mut last_err: Option<std::io::Error> = None;

    loop {
        let read_started = tokio::time::Instant::now();
        match tokio::fs::read(path).await {
            Ok(bytes) => match inspect_wav_completeness(&bytes) {
                WavCompleteness::CompleteExact => {
                    return Ok(bytes);
                }
                WavCompleteness::CompleteStreaming => {
                    match streaming_stable_since {
                        Some((prev_len, first_seen)) if prev_len == bytes.len() => {
                            if read_started.saturating_duration_since(first_seen)
                                >= WAV_STREAMING_STABILITY_WINDOW
                            {
                                return Ok(bytes);
                            }
                        }
                        _ => {
                            streaming_stable_since =
                                Some((bytes.len(), tokio::time::Instant::now()));
                        }
                    }
                    last_incomplete_len = Some(bytes.len());
                }
                WavCompleteness::Incomplete => {
                    streaming_stable_since = None;
                    last_incomplete_len = Some(bytes.len());
                }
            },
            Err(e) => {
                streaming_stable_since = None;
                last_err = Some(e);
            }
        }

        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        let sleep_for = delay.min(deadline.saturating_duration_since(now));
        tokio::time::sleep(sleep_for).await;
        delay = (delay * 2).min(WAV_FLUSH_POLL_MAX_DELAY);
    }

    if let Some(last_len) = last_incomplete_len {
        Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!(
                "Timed out after {}ms waiting for complete WAV file (last size: {} bytes)",
                max_wait.as_millis(),
                last_len
            ),
        ))
    } else {
        Err(last_err.unwrap_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "WAV output file not ready")
        }))
    }
}

fn is_sharing_violation(err: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        // ERROR_SHARING_VIOLATION (32) or ERROR_LOCK_VIOLATION (33)
        matches!(err.raw_os_error(), Some(32) | Some(33))
            || err.kind() == std::io::ErrorKind::PermissionDenied
    }
    #[cfg(not(windows))]
    {
        let _ = err;
        false
    }
}

/// Deletes a temporary WAV file, retrying briefly on Windows sharing violations
/// (`ERROR_SHARING_VIOLATION` / os error 32) while `~ofstream()` releases the file handle.
async fn remove_temp_wav_with_retry(path: &Path) {
    remove_temp_wav_with_retry_budget(path, WAV_REMOVE_MAX_ATTEMPTS, WAV_REMOVE_RETRY_DELAY).await;
}

async fn remove_temp_wav_with_retry_budget(
    path: &Path,
    max_attempts: usize,
    retry_delay: Duration,
) {
    let attempts = max_attempts.max(1);
    for attempt in 0..attempts {
        match tokio::fs::remove_file(path).await {
            Ok(()) => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) if is_sharing_violation(&e) && attempt + 1 < attempts => {
                tokio::time::sleep(retry_delay).await;
            }
            Err(_) => return,
        }
    }
}

/// Returns `true` if a stdout line emitted by `piper --json-input` matches the expected
/// unique temp WAV filename (`fyby_tts_<uuid>.wav`). Stray diagnostic lines from ONNX Runtime
/// or espeak-ng are rejected so they cannot trigger premature reads or protocol desync.
fn is_matching_piper_completion_line(line: &str, expected_wav: &Path) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Some(file_name) = expected_wav.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if file_name.is_empty() {
        return false;
    }
    if cfg!(windows) {
        trimmed
            .to_ascii_lowercase()
            .contains(&file_name.to_ascii_lowercase())
    } else {
        trimmed.contains(file_name)
    }
}

/// Reads lines from Piper stdout until a line matching `expected_wav`'s filename arrives,
/// ignoring empty or stray diagnostic stdout lines. Returns `Ok(None)` on EOF.
async fn read_matching_completion_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    expected_wav: &Path,
) -> Result<Option<String>, std::io::Error> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).await?;
        if n == 0 {
            return Ok(None);
        }
        if is_matching_piper_completion_line(&line, expected_wav) {
            return Ok(Some(line));
        }
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            tracing::debug!(
                stray_stdout = %trimmed,
                expected = %expected_wav.display(),
                "Ignoring stray non-matching stdout line from warm Piper worker"
            );
        }
    }
}

/// Normalizes WAV bytes emitted by either legacy `rhasspy/piper` (16-bit integer PCM WAV) or
/// `OHF-Voice/piper1-gpl` (32-bit IEEE float WAV with streaming `0x7ffff000` placeholder chunk
/// sizes) into a canonical, browser-safe 16-bit mono PCM WAV with exact RIFF/data chunk sizes.
pub fn normalize_piper_wav(
    raw_wav: &[u8],
    fallback_sample_rate: u32,
) -> Result<SynthesizedAudio, AppError> {
    if raw_wav.len() < 12 || &raw_wav[0..4] != b"RIFF" || &raw_wav[8..12] != b"WAVE" {
        return Err(AppError::TtsSynthesisFailed(
            "خروجی صوتی Piper ساختار معتبر WAV نداشت.".to_string(),
        ));
    }

    let mut audio_format: Option<u16> = None;
    let mut num_channels: u16 = 1;
    let mut sample_rate: u32 = fallback_sample_rate.max(1);
    let mut bits_per_sample: u16 = 16;
    let mut data_slice: Option<&[u8]> = None;

    let mut offset = 12usize;
    while offset + 8 <= raw_wav.len() {
        let chunk_id = &raw_wav[offset..offset + 4];
        let chunk_size = u32::from_le_bytes([
            raw_wav[offset + 4],
            raw_wav[offset + 5],
            raw_wav[offset + 6],
            raw_wav[offset + 7],
        ]) as usize;
        offset += 8;

        let remaining = raw_wav.len().saturating_sub(offset);
        let available = chunk_size.min(remaining);

        if chunk_id == b"fmt " && available >= 16 {
            audio_format = Some(u16::from_le_bytes([raw_wav[offset], raw_wav[offset + 1]]));
            num_channels = u16::from_le_bytes([raw_wav[offset + 2], raw_wav[offset + 3]]).max(1);
            let parsed_sr = u32::from_le_bytes([
                raw_wav[offset + 4],
                raw_wav[offset + 5],
                raw_wav[offset + 6],
                raw_wav[offset + 7],
            ]);
            if parsed_sr > 0 {
                sample_rate = parsed_sr;
            }
            bits_per_sample = u16::from_le_bytes([raw_wav[offset + 14], raw_wav[offset + 15]]);
        } else if chunk_id == b"data" {
            // `piper1-gpl` writes streaming placeholder size `0x7ffff000`, so clamp to actual EOF.
            data_slice = Some(&raw_wav[offset..offset + available]);
            break;
        }

        // RIFF chunks are word-aligned (padded to even byte count).
        let advance = chunk_size.saturating_add(chunk_size & 1);
        if advance > remaining {
            break;
        }
        offset += advance;
    }

    let payload = data_slice.ok_or_else(|| {
        AppError::TtsSynthesisFailed("داده صوتی در فایل WAV خروجی Piper یافت نشد.".to_string())
    })?;

    if payload.is_empty() {
        return Err(AppError::TtsSynthesisFailed(
            "Piper خروجی صوتی خالی تولید کرد.".to_string(),
        ));
    }

    let ch = num_channels as usize;
    let pcm16_bytes: Vec<u8> = match (audio_format.unwrap_or(1), bits_per_sample) {
        (1, 16) if ch == 1 => {
            let even_len = payload.len() & !1;
            payload[..even_len].to_vec()
        }
        (1, 16) => {
            let frame_bytes = ch * 2;
            let num_frames = payload.len() / frame_bytes;
            let mut out = Vec::with_capacity(num_frames * 2);
            for frame in payload.chunks_exact(frame_bytes) {
                let mut sum = 0i32;
                for c in 0..ch {
                    let s = i16::from_le_bytes([frame[c * 2], frame[c * 2 + 1]]) as i32;
                    sum += s;
                }
                let mono = (sum / ch as i32).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
                out.extend_from_slice(&mono.to_le_bytes());
            }
            out
        }
        (3, 32) => {
            let frame_bytes = ch * 4;
            let num_frames = payload.len() / frame_bytes;
            let mut out = Vec::with_capacity(num_frames * 2);
            for frame in payload.chunks_exact(frame_bytes) {
                let mut sum = 0.0f32;
                for c in 0..ch {
                    let s = f32::from_le_bytes([
                        frame[c * 4],
                        frame[c * 4 + 1],
                        frame[c * 4 + 2],
                        frame[c * 4 + 3],
                    ]);
                    sum += if s.is_finite() { s } else { 0.0 };
                }
                let mono_f = (sum / ch as f32).clamp(-1.0, 1.0);
                let sample_i16 = (mono_f * 32767.0).round() as i16;
                out.extend_from_slice(&sample_i16.to_le_bytes());
            }
            out
        }
        (fmt, bps) => {
            return Err(AppError::TtsSynthesisFailed(format!(
                "فرمت WAV خروجی Piper پشتیبانی نمی‌شود (format={fmt}, bits={bps})."
            )));
        }
    };

    if pcm16_bytes.is_empty() {
        return Err(AppError::TtsSynthesisFailed(
            "Piper هیچ نمونه صوتی تولید نکرد.".to_string(),
        ));
    }

    let num_samples = pcm16_bytes.len() / 2;
    let duration_ms = ((num_samples as u64) * 1000) / (sample_rate.max(1) as u64);
    let wav_bytes = pcm16_mono_to_wav(&pcm16_bytes, sample_rate);

    Ok(SynthesizedAudio {
        wav_bytes,
        sample_rate,
        duration_ms,
    })
}

struct OneshotEngineLabels {
    launch: &'static str,
    timeout: &'static str,
    exit: &'static str,
}

const PIPER_ONESHOT_LABELS: OneshotEngineLabels = OneshotEngineLabels {
    launch: "piper",
    timeout: "Piper",
    exit: "Piper",
};

const SHERPA_ONESHOT_LABELS: OneshotEngineLabels = OneshotEngineLabels {
    launch: "sherpa-onnx",
    timeout: "Sherpa-ONNX",
    exit: "sherpa-onnx",
};

/// Runs a one-shot TTS CLI command with Job Object lifecycle protection, concurrent
/// stdout/stderr pipe draining, optional stdin delivery, external/internal cancellation,
/// timeout enforcement, exit-status verification, and temporary WAV cleanup on all error paths.
/// Returns the drained `stderr` bytes on success.
async fn run_oneshot_tts_command(
    mut cmd: Command,
    tmp_wav: &Path,
    stdin_text: Option<&str>,
    synthesis_timeout: Duration,
    cancel: CancellationToken,
    internal_cancel: Option<CancellationToken>,
    labels: OneshotEngineLabels,
) -> Result<Vec<u8>, AppError> {
    let job = JobGuard::new()?;
    let mut child = cmd.spawn().map_err(|e| {
        AppError::TtsSynthesisFailed(format!("Failed to launch {}: {e}", labels.launch))
    })?;
    if let Err(e) = job.assign_child(&child) {
        let _ = child.kill().await;
        let _ = child.wait().await;
        let _ = tokio::fs::remove_file(tmp_wav).await;
        return Err(e);
    }

    // Drain stdout/stderr concurrently BEFORE writing stdin so neither Piper
    // (rhasspy/piper or piper1-gpl) nor Sherpa-ONNX can ever deadlock on a full pipe.
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut out) = stdout_pipe {
            let _ = out.read_to_end(&mut buf).await;
        }
        buf
    });
    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut err) = stderr_pipe {
            let _ = err.read_to_end(&mut buf).await;
        }
        buf
    });

    if let Some(text) = stdin_text {
        if let Some(mut stdin) = child.stdin.take() {
            // Ignore BrokenPipe here so we still inspect the real exit status & stderr below
            let _ = stdin.write_all(text.as_bytes()).await;
            let _ = stdin.write_all(b"\n").await;
            let _ = stdin.shutdown().await;
        }
    }

    let internal_fut = async move {
        match internal_cancel {
            Some(tok) => tok.cancelled().await,
            None => std::future::pending::<()>().await,
        }
    };

    let status = tokio::select! {
        _ = cancel.cancelled() => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            let _ = tokio::fs::remove_file(tmp_wav).await;
            return Err(AppError::Cancelled);
        }
        _ = internal_fut => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            let _ = tokio::fs::remove_file(tmp_wav).await;
            return Err(AppError::Cancelled);
        }
        wait_res = tokio::time::timeout(synthesis_timeout, child.wait()) => {
            match wait_res {
                Ok(res) => match res {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = tokio::fs::remove_file(tmp_wav).await;
                        return Err(e.into());
                    }
                },
                Err(_) => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    let _ = tokio::fs::remove_file(tmp_wav).await;
                    return Err(AppError::TtsSynthesisFailed(format!(
                        "مهلت تبدیل جمله به گفتار توسط {} ({} ثانیه) به پایان رسید.",
                        labels.timeout,
                        synthesis_timeout.as_secs()
                    )));
                }
            }
        }
    };

    let _stdout_bytes = stdout_task.await.unwrap_or_default();
    let stderr_bytes = stderr_task.await.unwrap_or_default();

    if !status.success() {
        let _ = tokio::fs::remove_file(tmp_wav).await;
        let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
        return Err(AppError::TtsSynthesisFailed(format!(
            "{} exited with {}: {}",
            labels.exit, status, stderr
        )));
    }

    Ok(stderr_bytes)
}

/// Shared one-shot Piper synthesis path using `build_piper_command` (`--output_file`).
#[allow(clippy::too_many_arguments)]
async fn synthesize_piper_oneshot(
    bin_path: &Path,
    onnx_path: &Path,
    cfg_path: &Path,
    trimmed: &str,
    length_scale: f32,
    sample_rate: u32,
    synthesis_timeout: Duration,
    cancel: CancellationToken,
    internal_cancel: Option<CancellationToken>,
) -> Result<SynthesizedAudio, AppError> {
    let tmp_wav = make_temp_wav_path();
    let cmd = build_piper_command(bin_path, onnx_path, cfg_path, &tmp_wav, length_scale);

    let stderr_bytes = run_oneshot_tts_command(
        cmd,
        &tmp_wav,
        Some(trimmed),
        synthesis_timeout,
        cancel,
        internal_cancel,
        PIPER_ONESHOT_LABELS,
    )
    .await?;

    let raw_wav = match tokio::fs::read(&tmp_wav).await {
        Ok(bytes) => {
            let _ = tokio::fs::remove_file(&tmp_wav).await;
            bytes
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp_wav).await;
            let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
            return Err(AppError::TtsSynthesisFailed(format!(
                "Piper فایل صوتی خروجی تولید نکرد ({e}): {stderr}"
            )));
        }
    };

    if raw_wav.is_empty() {
        let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
        return Err(AppError::TtsSynthesisFailed(format!(
            "Piper خروجی صوتی تولید نکرد: {stderr}"
        )));
    }

    normalize_piper_wav(&raw_wav, sample_rate)
}

/// Shared one-shot Sherpa-ONNX offline TTS CLI synthesis path (CPU provider).
#[allow(clippy::too_many_arguments)]
async fn synthesize_sherpa_oneshot(
    bin_path: &Path,
    onnx_path: &Path,
    trimmed: &str,
    length_scale: f32,
    sample_rate: u32,
    synthesis_timeout: Duration,
    cancel: CancellationToken,
    internal_cancel: Option<CancellationToken>,
) -> Result<SynthesizedAudio, AppError> {
    let tmp_wav = make_temp_wav_path();
    let onnx_arg = to_short_path_if_non_ascii(onnx_path);
    let tmp_wav_arg = to_short_path_if_non_ascii(&tmp_wav);

    let mut cmd = build_tts_base_command(bin_path);
    cmd.arg(format!("--vits-model={}", onnx_arg.display()))
        .arg(format!("--vits-length-scale={length_scale:.3}"))
        .arg("--provider=cpu")
        .arg(format!("--output-filename={}", tmp_wav_arg.display()))
        .arg(trimmed)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    run_oneshot_tts_command(
        cmd,
        &tmp_wav,
        None,
        synthesis_timeout,
        cancel,
        internal_cancel,
        SHERPA_ONESHOT_LABELS,
    )
    .await?;

    let wav_bytes = match tokio::fs::read(&tmp_wav).await {
        Ok(bytes) => {
            let _ = tokio::fs::remove_file(&tmp_wav).await;
            bytes
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp_wav).await;
            return Err(e.into());
        }
    };
    let pcm_len = wav_bytes.len().saturating_sub(44);
    let duration_ms = (((pcm_len / 2) as u64) * 1000) / (sample_rate.max(1) as u64);

    Ok(SynthesizedAudio {
        wav_bytes,
        sample_rate,
        duration_ms,
    })
}

struct WarmPiperWorker {
    key: PiperWorkerKey,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    _job: JobGuard,
    stderr_tail: Arc<StdMutex<String>>,
    stderr_task: JoinHandle<()>,
    sentences_completed: u64,
}

impl WarmPiperWorker {
    fn spawn(
        key: PiperWorkerKey,
        onnx_path: &Path,
        cfg_path: &Path,
        length_scale: f32,
    ) -> Result<Self, AppError> {
        let job = JobGuard::new()?;
        let mut cmd =
            build_piper_json_worker_command(&key.bin_path, onnx_path, cfg_path, length_scale);
        let mut child = cmd
            .spawn()
            .map_err(|e| AppError::TtsSynthesisFailed(format!("Failed to launch piper: {e}")))?;
        job.assign_child(&child)?;

        let stdin = child.stdin.take().ok_or_else(|| {
            AppError::TtsSynthesisFailed("Failed to attach stdin pipe to piper worker".to_string())
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            AppError::TtsSynthesisFailed("Failed to attach stdout pipe to piper worker".to_string())
        })?;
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
            stdin,
            stdout: BufReader::new(stdout),
            _job: job,
            stderr_tail,
            stderr_task,
            sentences_completed: 0,
        })
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn stderr_snapshot(&self) -> String {
        self.stderr_tail
            .lock()
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    async fn wait_and_drain_stderr(&mut self) -> (Option<std::process::ExitStatus>, String) {
        let status = match tokio::time::timeout(Duration::from_secs(1), self.child.wait()).await {
            Ok(Ok(s)) => Some(s),
            Ok(Err(_)) => None,
            Err(_) => {
                let _ = self.child.kill().await;
                self.child.wait().await.ok()
            }
        };
        let _ = tokio::time::timeout(Duration::from_millis(200), &mut self.stderr_task).await;
        self.stderr_task.abort();
        (status, self.stderr_snapshot())
    }

    async fn kill_and_wait(&mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
        self.stderr_task.abort();
    }
}

struct WorkerPoolState {
    worker: Option<WarmPiperWorker>,
    generation: u64,
    idle_task: Option<JoinHandle<()>>,
    json_input_unsupported: HashSet<PathBuf>,
    sample_rate_cache: HashMap<PathBuf, u32>,
    shutting_down: bool,
}

impl WorkerPoolState {
    fn new() -> Self {
        Self {
            worker: None,
            generation: 0,
            idle_task: None,
            json_input_unsupported: HashSet::new(),
            sample_rate_cache: HashMap::new(),
            shutting_down: false,
        }
    }

    fn cancel_idle_timer(&mut self) {
        if let Some(handle) = self.idle_task.take() {
            handle.abort();
        }
    }
}

impl Drop for WorkerPoolState {
    fn drop(&mut self) {
        self.cancel_idle_timer();
    }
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

/// Shared manager for a single persistent warm `piper --json-input` worker process.
/// Keeps the ONNX voice model and `espeak-ng-data` warm in CPU memory across sentences,
/// replaces the worker when binary/voice/speed changes, shuts it down automatically after
/// an idle timeout, and falls back to one-shot `build_piper_command` when `--json-input`
/// is unsupported or when `sherpa-onnx` is resolved.
pub struct TtsWorkerManager {
    paths: AppPaths,
    idle_timeout: Duration,
    synthesis_timeout: Duration,
    inner: Arc<AsyncMutex<WorkerPoolState>>,
    in_flight: StdMutex<Option<(String, CancellationToken)>>,
    shutting_down_fast: AtomicBool,
}

impl TtsWorkerManager {
    pub fn new(paths: AppPaths) -> Self {
        Self::with_timeouts(paths, DEFAULT_IDLE_TIMEOUT, SYNTHESIS_TIMEOUT)
    }

    pub fn with_timeouts(
        paths: AppPaths,
        idle_timeout: Duration,
        synthesis_timeout: Duration,
    ) -> Self {
        Self {
            paths,
            idle_timeout,
            synthesis_timeout,
            inner: Arc::new(AsyncMutex::new(WorkerPoolState::new())),
            in_flight: StdMutex::new(None),
            shutting_down_fast: AtomicBool::new(false),
        }
    }

    pub fn resolve_binary(
        &self,
        binary_override: Option<&Path>,
    ) -> Option<(PathBuf, &'static str)> {
        resolve_tts_binary(&self.paths, binary_override)
    }

    pub fn runtime_status(&self, binary_override: Option<&Path>) -> TtsRuntimeStatus {
        let bin = self.resolve_binary(binary_override);
        let voices = persian_voice_catalog(&self.paths);
        TtsRuntimeStatus {
            binary_found: bin.is_some(),
            binary_path: bin.as_ref().map(|(p, _)| p.to_string_lossy().to_string()),
            engine_name: bin
                .as_ref()
                .map(|(_, e)| (*e).to_string())
                .unwrap_or_else(|| "piper-onnx".to_string()),
            tts_dir: self.paths.tts_dir().to_string_lossy().to_string(),
            voices,
        }
    }

    /// Stops and reaps any warm worker holding `voice_id` (cancelling an in-flight
    /// synthesis for that voice first) so Windows releases all ONNX file handles before
    /// voice pack deletion.
    pub async fn evict_voice(&self, voice_id: &str) {
        if let Ok(guard) = self.in_flight.lock() {
            if let Some((active_voice, tok)) = guard.as_ref() {
                if active_voice == voice_id {
                    tok.cancel();
                }
            }
        }

        let mut state = self.inner.lock().await;
        let voice_dir = self.paths.tts_dir().join(voice_id);
        state
            .sample_rate_cache
            .retain(|cfg_path, _| !cfg_path.starts_with(&voice_dir));
        if state
            .worker
            .as_ref()
            .is_some_and(|w| w.key.voice_id == voice_id)
        {
            state.generation = state.generation.wrapping_add(1);
            state.cancel_idle_timer();
            if let Some(mut worker) = state.worker.take() {
                worker.kill_and_wait().await;
            }
        }
    }

    /// Immediately marks the worker pool as shutting down, cancels any in-flight synthesis,
    /// clears the idle timer, and kills/reaps any active warm worker process. Called during
    /// `RunEvent::Exit` so background tasks (e.g. Auto-Speak) cannot respawn Piper during exit.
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
    pub async fn active_worker_key(&self) -> Option<PiperWorkerKey> {
        let state = self.inner.lock().await;
        state.worker.as_ref().map(|w| w.key.clone())
    }

    fn schedule_idle_shutdown(&self, state: &mut WorkerPoolState) {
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
                            voice_id = %worker.key.voice_id,
                            "Shutting down idle warm Piper TTS worker"
                        );
                        worker.kill_and_wait().await;
                    }
                }
            }
        }));
    }

    pub async fn synthesize_sentence(
        &self,
        sentence: &str,
        voice_id: &str,
        speed: f32,
        binary_override: Option<&Path>,
        cancel: CancellationToken,
    ) -> Result<SynthesizedAudio, AppError> {
        let trimmed = sentence.trim();
        if trimmed.is_empty() {
            return Ok(SynthesizedAudio {
                wav_bytes: pcm16_mono_to_wav(&[], 22_050),
                sample_rate: 22_050,
                duration_ms: 0,
            });
        }

        if cancel.is_cancelled() || self.shutting_down_fast.load(Ordering::Acquire) {
            return Err(AppError::Cancelled);
        }

        let (bin_path, engine) = self.resolve_binary(binary_override).ok_or_else(|| {
            let bin_name = if cfg!(windows) { "piper.exe" } else { "piper" };
            AppError::TtsBinaryNotFound(bin_name.to_string())
        })?;

        let (onnx_path, cfg_path) = resolve_voice_files(&self.paths, voice_id)
            .ok_or_else(|| AppError::TtsVoiceNotInstalled(voice_id.to_string()))?;

        let (length_scale_millis, length_scale) = quantize_length_scale(speed);

        let mut state = tokio::select! {
            _ = cancel.cancelled() => return Err(AppError::Cancelled),
            guard = self.inner.lock() => guard,
        };

        if cancel.is_cancelled() || state.shutting_down {
            return Err(AppError::Cancelled);
        }

        let sample_rate = if let Some(&cached) = state.sample_rate_cache.get(&cfg_path) {
            cached
        } else {
            let loaded = read_voice_sample_rate(&cfg_path).await;
            state.sample_rate_cache.insert(cfg_path.clone(), loaded);
            loaded
        };

        state.generation = state.generation.wrapping_add(1);
        state.cancel_idle_timer();

        let internal_cancel = CancellationToken::new();
        {
            if let Ok(mut slot) = self.in_flight.lock() {
                *slot = Some((voice_id.to_string(), internal_cancel.clone()));
            }
        }
        let _in_flight_guard = InFlightGuard {
            slot: &self.in_flight,
        };

        // Fallback engine: sherpa-onnx always uses one-shot execution; stop any warm Piper worker.
        if engine != "piper-onnx" {
            if let Some(mut old) = state.worker.take() {
                old.kill_and_wait().await;
            }
            return synthesize_sherpa_oneshot(
                &bin_path,
                &onnx_path,
                trimmed,
                length_scale,
                sample_rate,
                self.synthesis_timeout,
                cancel,
                Some(internal_cancel),
            )
            .await;
        }

        // Known `--json-input`-incompatible Piper binary: use one-shot `build_piper_command`.
        if state.json_input_unsupported.contains(&bin_path) {
            if let Some(mut old) = state.worker.take() {
                old.kill_and_wait().await;
            }
            return synthesize_piper_oneshot(
                &bin_path,
                &onnx_path,
                &cfg_path,
                trimmed,
                length_scale,
                sample_rate,
                self.synthesis_timeout,
                cancel,
                Some(internal_cancel),
            )
            .await;
        }

        let desired_key = PiperWorkerKey {
            bin_path: bin_path.clone(),
            voice_id: voice_id.to_string(),
            length_scale_millis,
        };

        // Replace warm worker if key changed or previous worker exited unexpectedly.
        let keep_existing = match state.worker.as_mut() {
            Some(existing) => existing.key == desired_key && existing.is_alive(),
            None => false,
        };
        if !keep_existing {
            if let Some(mut old) = state.worker.take() {
                old.kill_and_wait().await;
            }
            let worker = WarmPiperWorker::spawn(desired_key, &onnx_path, &cfg_path, length_scale)?;
            state.worker = Some(worker);
        }

        let tmp_wav = make_temp_wav_path();
        let request_line = format_piper_json_request(trimmed, &tmp_wav)?;

        let worker = state.worker.as_mut().expect("warm worker must be present");

        // Write JSON line + flush stdin. Do not immediately abort on BrokenPipe so we can
        // inspect exit status & stderr and detect `--json-input` incompatibility.
        let write_ok = async {
            worker.stdin.write_all(request_line.as_bytes()).await?;
            worker.stdin.flush().await?;
            Ok::<(), std::io::Error>(())
        }
        .await
        .is_ok();

        let completion_result = if write_ok {
            let read_future = read_matching_completion_line(&mut worker.stdout, &tmp_wav);

            tokio::select! {
                _ = cancel.cancelled() => Err(WorkerTurnFailure::Cancelled),
                _ = internal_cancel.cancelled() => Err(WorkerTurnFailure::Cancelled),
                res = tokio::time::timeout(self.synthesis_timeout, read_future) => {
                    match res {
                        Ok(Ok(Some(line))) => Ok(line),
                        Ok(Ok(None)) => Err(WorkerTurnFailure::UnexpectedExit),
                        Ok(Err(io_err)) => Err(WorkerTurnFailure::IoError(io_err)),
                        Err(_) => Err(WorkerTurnFailure::Timeout),
                    }
                }
            }
        } else {
            Err(WorkerTurnFailure::UnexpectedExit)
        };

        match completion_result {
            Ok(_completion_line) => {
                let wav_read_result = tokio::select! {
                    _ = cancel.cancelled() => Err(None),
                    _ = internal_cancel.cancelled() => Err(None),
                    res = read_completed_wav_with_retry(&tmp_wav, WAV_FLUSH_POLL_TIMEOUT) => {
                        res.map_err(Some)
                    }
                };

                let raw_wav = match wav_read_result {
                    Ok(bytes) => {
                        remove_temp_wav_with_retry(&tmp_wav).await;
                        bytes
                    }
                    Err(None) => {
                        if let Some(mut bad) = state.worker.take() {
                            bad.kill_and_wait().await;
                        }
                        remove_temp_wav_with_retry(&tmp_wav).await;
                        return Err(AppError::Cancelled);
                    }
                    Err(Some(e)) => {
                        let stderr = worker.stderr_snapshot();
                        if let Some(mut bad) = state.worker.take() {
                            bad.kill_and_wait().await;
                        }
                        remove_temp_wav_with_retry(&tmp_wav).await;
                        return Err(AppError::TtsSynthesisFailed(format!(
                            "Piper فایل صوتی خروجی تولید نکرد ({e}): {stderr}"
                        )));
                    }
                };

                if raw_wav.is_empty() {
                    let stderr = worker.stderr_snapshot();
                    if let Some(mut bad) = state.worker.take() {
                        bad.kill_and_wait().await;
                    }
                    return Err(AppError::TtsSynthesisFailed(format!(
                        "Piper خروجی صوتی تولید نکرد: {stderr}"
                    )));
                }

                worker.sentences_completed = worker.sentences_completed.saturating_add(1);
                self.schedule_idle_shutdown(&mut state);
                normalize_piper_wav(&raw_wav, sample_rate)
            }
            Err(WorkerTurnFailure::Cancelled) => {
                if let Some(mut bad) = state.worker.take() {
                    bad.kill_and_wait().await;
                }
                remove_temp_wav_with_retry(&tmp_wav).await;
                Err(AppError::Cancelled)
            }
            Err(WorkerTurnFailure::Timeout) => {
                if let Some(mut bad) = state.worker.take() {
                    bad.kill_and_wait().await;
                }
                remove_temp_wav_with_retry(&tmp_wav).await;
                Err(AppError::TtsSynthesisFailed(format!(
                    "مهلت تبدیل جمله به گفتار توسط Piper ({} ثانیه) به پایان رسید.",
                    self.synthesis_timeout.as_secs()
                )))
            }
            Err(WorkerTurnFailure::UnexpectedExit) => {
                let mut dead = state.worker.take().expect("worker existed");
                let first_sentence = dead.sentences_completed == 0;
                let (status, stderr) = dead.wait_and_drain_stderr().await;
                remove_temp_wav_with_retry(&tmp_wav).await;

                if first_sentence && is_json_input_unsupported_error(&stderr) {
                    tracing::warn!(
                        bin = %bin_path.display(),
                        "Piper binary rejected --json-input; falling back to one-shot mode"
                    );
                    state.json_input_unsupported.insert(bin_path.clone());
                    return synthesize_piper_oneshot(
                        &bin_path,
                        &onnx_path,
                        &cfg_path,
                        trimmed,
                        length_scale,
                        sample_rate,
                        self.synthesis_timeout,
                        cancel,
                        Some(internal_cancel),
                    )
                    .await;
                }

                let status_desc = status
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "unexpected exit".to_string());
                Err(AppError::TtsSynthesisFailed(format!(
                    "Piper exited with {}: {}",
                    status_desc, stderr
                )))
            }
            Err(WorkerTurnFailure::IoError(io_err)) => {
                let mut dead = state.worker.take().expect("worker existed");
                let (status, stderr) = dead.wait_and_drain_stderr().await;
                remove_temp_wav_with_retry(&tmp_wav).await;
                let status_desc = status
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("I/O error ({io_err})"));
                Err(AppError::TtsSynthesisFailed(format!(
                    "Piper exited with {}: {}",
                    status_desc, stderr
                )))
            }
        }
    }
}

enum WorkerTurnFailure {
    Cancelled,
    Timeout,
    UnexpectedExit,
    IoError(std::io::Error),
}

#[async_trait]
impl TtsProvider for PiperOnnxProvider {
    fn id(&self) -> &str {
        "piper-onnx"
    }

    async fn synthesize_sentence(
        &self,
        sentence: &str,
        voice_id: &str,
        speed: f32,
        cancel: CancellationToken,
    ) -> Result<SynthesizedAudio, AppError> {
        let trimmed = sentence.trim();
        if trimmed.is_empty() {
            return Ok(SynthesizedAudio {
                wav_bytes: pcm16_mono_to_wav(&[], 22_050),
                sample_rate: 22_050,
                duration_ms: 0,
            });
        }

        let (bin_path, engine) = self.resolve_binary().ok_or_else(|| {
            let bin_name = if cfg!(windows) { "piper.exe" } else { "piper" };
            AppError::TtsBinaryNotFound(bin_name.to_string())
        })?;

        let (onnx_path, cfg_path) = resolve_voice_files(&self.paths, voice_id)
            .ok_or_else(|| AppError::TtsVoiceNotInstalled(voice_id.to_string()))?;

        let cached_sample_rate = self.sample_rate_cache.lock().await.get(&cfg_path).copied();
        let sample_rate = match cached_sample_rate {
            Some(cached) => cached,
            None => {
                let loaded = read_voice_sample_rate(&cfg_path).await;
                self.sample_rate_cache
                    .lock()
                    .await
                    .insert(cfg_path.clone(), loaded);
                loaded
            }
        };
        // Piper uses length_scale = 1.0 / speed (higher length_scale = slower speech)
        let (_, length_scale) = quantize_length_scale(speed);

        if engine == "piper-onnx" {
            synthesize_piper_oneshot(
                &bin_path,
                &onnx_path,
                &cfg_path,
                trimmed,
                length_scale,
                sample_rate,
                SYNTHESIS_TIMEOUT,
                cancel,
                None,
            )
            .await
        } else {
            synthesize_sherpa_oneshot(
                &bin_path,
                &onnx_path,
                trimmed,
                length_scale,
                sample_rate,
                SYNTHESIS_TIMEOUT,
                cancel,
                None,
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piper_command_sets_current_dir_and_passes_espeak_data_when_present() {
        let tmp = tempfile::tempdir().unwrap();
        let bin_dir = tmp.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let piper_bin = bin_dir.join("piper.exe");
        std::fs::write(&piper_bin, b"fake").unwrap();

        let onnx = tmp.path().join("voice.onnx");
        let cfg = tmp.path().join("voice.onnx.json");
        let out_wav = tmp.path().join("out.wav");
        std::fs::write(&onnx, b"onnx").unwrap();
        std::fs::write(&cfg, b"{}").unwrap();

        // Without espeak-ng-data directory: current_dir is set, --espeak_data omitted, --output_file passed
        let cmd1 = build_piper_command(&piper_bin, &onnx, &cfg, &out_wav, 1.0);
        let std1 = cmd1.as_std();
        assert_eq!(std1.get_current_dir(), Some(bin_dir.as_path()));
        let args1: Vec<String> = std1
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(!args1.iter().any(|a| a == "--espeak_data"));
        assert!(args1.iter().any(|a| a == "--output_file"));
        assert!(!args1.iter().any(|a| a == "--output-raw"));

        // With espeak-ng-data directory present: --espeak_data is passed automatically
        let espeak_dir = bin_dir.join("espeak-ng-data");
        std::fs::create_dir_all(&espeak_dir).unwrap();
        let cmd2 = build_piper_command(&piper_bin, &onnx, &cfg, &out_wav, 0.85);
        let std2 = cmd2.as_std();
        assert_eq!(std2.get_current_dir(), Some(bin_dir.as_path()));
        let args2: Vec<String> = std2
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(args2.iter().any(|a| a == "--espeak_data"));
        assert!(args2.iter().any(|a| a == "--output_file"));
    }

    #[test]
    fn normalize_piper_wav_handles_pcm16_and_piper1_gpl_float32_streaming_header() {
        // 1) Legacy rhasspy/piper 16-bit mono PCM WAV (11025 samples = 500 ms at 22050 Hz)
        let pcm16_in: Vec<u8> = (0..11_025i16).flat_map(|s| s.to_le_bytes()).collect();
        let legacy_wav = pcm16_mono_to_wav(&pcm16_in, 22_050);
        let norm1 = normalize_piper_wav(&legacy_wav, 16_000).unwrap();
        assert_eq!(norm1.sample_rate, 22_050);
        assert_eq!(norm1.duration_ms, 500);
        assert_eq!(&norm1.wav_bytes[0..4], b"RIFF");
        assert_eq!(&norm1.wav_bytes[8..12], b"WAVE");
        assert_eq!(
            u16::from_le_bytes([norm1.wav_bytes[20], norm1.wav_bytes[21]]),
            1
        );
        assert_eq!(norm1.wav_bytes.len(), 44 + pcm16_in.len());

        // 2) OHF-Voice/piper1-gpl 32-bit IEEE float WAV with streaming 0x7ffff000 placeholder sizes
        let sample_rate: u32 = 22_050;
        let unspec: u32 = 0x7ffff000;
        let samples_f32: Vec<f32> = vec![0.0, 0.5, -0.5, 1.0, -1.0, 2.0]; // 6 samples
        let mut float_wav = Vec::new();
        float_wav.extend_from_slice(b"RIFF");
        float_wav.extend_from_slice(&(unspec + 36).to_le_bytes());
        float_wav.extend_from_slice(b"WAVE");
        float_wav.extend_from_slice(b"fmt ");
        float_wav.extend_from_slice(&16u32.to_le_bytes());
        float_wav.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
        float_wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        float_wav.extend_from_slice(&sample_rate.to_le_bytes());
        float_wav.extend_from_slice(&(sample_rate * 4).to_le_bytes());
        float_wav.extend_from_slice(&4u16.to_le_bytes());
        float_wav.extend_from_slice(&32u16.to_le_bytes());
        float_wav.extend_from_slice(b"data");
        float_wav.extend_from_slice(&unspec.to_le_bytes());
        for s in &samples_f32 {
            float_wav.extend_from_slice(&s.to_le_bytes());
        }

        let norm2 = normalize_piper_wav(&float_wav, 16_000).unwrap();
        assert_eq!(norm2.sample_rate, 22_050);
        // Normalized into canonical 16-bit PCM WAV with exact chunk sizes (44 + 6*2 = 56 bytes)
        assert_eq!(norm2.wav_bytes.len(), 44 + samples_f32.len() * 2);
        assert_eq!(
            u16::from_le_bytes([norm2.wav_bytes[20], norm2.wav_bytes[21]]),
            1
        );
        assert_eq!(
            u32::from_le_bytes([
                norm2.wav_bytes[4],
                norm2.wav_bytes[5],
                norm2.wav_bytes[6],
                norm2.wav_bytes[7]
            ]),
            36 + 12
        );
        assert_eq!(
            u32::from_le_bytes([
                norm2.wav_bytes[40],
                norm2.wav_bytes[41],
                norm2.wav_bytes[42],
                norm2.wav_bytes[43]
            ]),
            12
        );
        let decoded: Vec<i16> = norm2.wav_bytes[44..]
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(decoded[0], 0);
        assert!((decoded[1] - 16384).abs() <= 1);
        assert!((decoded[2] + 16384).abs() <= 1);
        assert_eq!(decoded[3], 32767);
        assert_eq!(decoded[4], -32767);
        assert_eq!(decoded[5], 32767); // clamped safely
    }

    #[test]
    fn piper_json_worker_command_sets_json_input_and_preserves_env_and_espeak() {
        let tmp = tempfile::tempdir().unwrap();
        let bin_dir = tmp.path().join("bin");
        let espeak_dir = bin_dir.join("espeak-ng-data");
        std::fs::create_dir_all(&espeak_dir).unwrap();
        let piper_bin = bin_dir.join("piper");
        std::fs::write(&piper_bin, b"fake").unwrap();

        let onnx = tmp.path().join("voice.onnx");
        let cfg = tmp.path().join("voice.onnx.json");
        std::fs::write(&onnx, b"onnx").unwrap();
        std::fs::write(&cfg, b"{}").unwrap();

        let cmd = build_piper_json_worker_command(&piper_bin, &onnx, &cfg, 0.85);
        let std_cmd = cmd.as_std();
        assert_eq!(std_cmd.get_current_dir(), Some(bin_dir.as_path()));
        let args: Vec<String> = std_cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(args.iter().any(|a| a == "--json-input"));
        assert!(args.iter().any(|a| a == "--espeak_data"));
        assert!(!args.iter().any(|a| a == "--output_file"));
        assert!(std_cmd
            .get_envs()
            .any(|(k, v)| { k == "ORT_DISABLE_CUDA" && v == Some(std::ffi::OsStr::new("1")) }));
    }

    #[test]
    fn piper_base_command_caps_cpu_threads_while_disabling_cuda() {
        let tmp = tempfile::tempdir().unwrap();
        let bin_dir = tmp.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let piper_bin = bin_dir.join("piper");
        std::fs::write(&piper_bin, b"fake").unwrap();

        let onnx = tmp.path().join("voice.onnx");
        let cfg = tmp.path().join("voice.onnx.json");
        let out_wav = tmp.path().join("out.wav");
        std::fs::write(&onnx, b"onnx").unwrap();
        std::fs::write(&cfg, b"{}").unwrap();

        for cmd in [
            build_piper_command(&piper_bin, &onnx, &cfg, &out_wav, 1.0),
            build_piper_json_worker_command(&piper_bin, &onnx, &cfg, 1.0),
        ] {
            let envs: HashMap<String, Option<String>> = cmd
                .as_std()
                .get_envs()
                .map(|(k, v)| {
                    (
                        k.to_string_lossy().to_string(),
                        v.map(|val| val.to_string_lossy().to_string()),
                    )
                })
                .collect();

            assert_eq!(
                envs.get("ORT_DISABLE_CUDA").and_then(|v| v.as_deref()),
                Some("1")
            );
            assert_eq!(
                envs.get("OMP_NUM_THREADS").and_then(|v| v.as_deref()),
                Some(PIPER_INTRA_OP_THREADS)
            );
            assert_eq!(
                envs.get("ORT_INTRA_OP_NUM_THREADS")
                    .and_then(|v| v.as_deref()),
                Some(PIPER_INTRA_OP_THREADS)
            );
            assert_eq!(
                envs.get("ORT_INTER_OP_NUM_THREADS")
                    .and_then(|v| v.as_deref()),
                Some(PIPER_INTER_OP_THREADS)
            );
        }
    }

    #[test]
    fn format_piper_json_request_escapes_special_chars_and_preserves_persian() {
        let out_path = PathBuf::from("/tmp/fyby_tts_test.wav");
        let text = "سلام \"فای بای\"\nخط دوم \\ تست";
        let framed = format_piper_json_request(text, &out_path).unwrap();
        assert!(framed.ends_with('\n'));
        // Strictly one line (trailing newline only)
        assert_eq!(framed.matches('\n').count(), 1);
        let parsed: serde_json::Value = serde_json::from_str(framed.trim_end()).unwrap();
        assert_eq!(parsed["text"].as_str(), Some(text));
        assert_eq!(
            parsed["output_file"].as_str(),
            Some(out_path.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn quantize_length_scale_clamps_and_quantizes_consistently() {
        assert_eq!(quantize_length_scale(1.0).0, 1000);
        assert_eq!(quantize_length_scale(1.0001).0, 1000);
        assert_eq!(quantize_length_scale(1.25).0, 800);
        assert_eq!(quantize_length_scale(0.1).0, quantize_length_scale(0.75).0);
        assert_eq!(quantize_length_scale(5.0).0, quantize_length_scale(1.6).0);
        // Non-finite inputs must fall back safely to 1.0 instead of clamping to NaN -> 0.
        assert_eq!(quantize_length_scale(f32::NAN), (1000, 1.0));
        assert_eq!(quantize_length_scale(f32::INFINITY), (1000, 1.0));
        assert_eq!(quantize_length_scale(f32::NEG_INFINITY), (1000, 1.0));
    }

    #[test]
    fn is_wav_complete_validates_standard_and_streaming_headers() {
        assert!(!is_wav_complete(&[]));
        assert!(!is_wav_complete(b"RIFF\x24\x00\x00\x00WAVE"));

        // Standard non-streaming PCM16 WAV (rhasspy/piper)
        let pcm16: Vec<u8> = (0..4096i16).flat_map(|s| s.to_le_bytes()).collect();
        let complete = pcm16_mono_to_wav(&pcm16, 22_050);
        assert!(is_wav_complete(&complete));
        // Truncated before ~ofstream() flushes trailing bytes
        assert!(!is_wav_complete(&complete[..4096]));
        // Empty data chunk (0 bytes)
        let empty_data = pcm16_mono_to_wav(&[], 22_050);
        assert!(!is_wav_complete(&empty_data));

        // Streaming placeholder WAV (OHF-Voice/piper1-gpl)
        let mut streaming = Vec::new();
        streaming.extend_from_slice(b"RIFF");
        streaming.extend_from_slice(&PIPER_STREAMING_RIFF_PLACEHOLDER.to_le_bytes());
        streaming.extend_from_slice(b"WAVE");
        streaming.extend_from_slice(b"fmt ");
        streaming.extend_from_slice(&16u32.to_le_bytes());
        streaming.extend_from_slice(&3u16.to_le_bytes());
        streaming.extend_from_slice(&1u16.to_le_bytes());
        streaming.extend_from_slice(&22_050u32.to_le_bytes());
        streaming.extend_from_slice(&(22_050u32 * 4).to_le_bytes());
        streaming.extend_from_slice(&4u16.to_le_bytes());
        streaming.extend_from_slice(&32u16.to_le_bytes());
        streaming.extend_from_slice(b"data");
        streaming.extend_from_slice(&PIPER_STREAMING_DATA_PLACEHOLDER.to_le_bytes());
        assert!(!is_wav_complete(&streaming));
        streaming.extend_from_slice(&0.5f32.to_le_bytes());
        assert!(is_wav_complete(&streaming));
    }

    fn make_streaming_float32_wav_header() -> Vec<u8> {
        let mut hdr = Vec::with_capacity(44);
        hdr.extend_from_slice(b"RIFF");
        hdr.extend_from_slice(&PIPER_STREAMING_RIFF_PLACEHOLDER.to_le_bytes());
        hdr.extend_from_slice(b"WAVE");
        hdr.extend_from_slice(b"fmt ");
        hdr.extend_from_slice(&16u32.to_le_bytes());
        hdr.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
        hdr.extend_from_slice(&1u16.to_le_bytes()); // mono
        hdr.extend_from_slice(&22_050u32.to_le_bytes());
        hdr.extend_from_slice(&(22_050u32 * 4).to_le_bytes());
        hdr.extend_from_slice(&4u16.to_le_bytes()); // block_align = 4
        hdr.extend_from_slice(&32u16.to_le_bytes()); // 32-bit float
        hdr.extend_from_slice(b"data");
        hdr.extend_from_slice(&PIPER_STREAMING_DATA_PLACEHOLDER.to_le_bytes());
        hdr
    }

    #[test]
    fn is_wav_complete_rejects_one_byte_and_misaligned_streaming_payloads() {
        let base_f32 = make_streaming_float32_wav_header();
        // 0 bytes, 1 byte, 2 bytes, 3 bytes are all incomplete for 32-bit mono float (frame=4)
        for bad_len in [0usize, 1, 2, 3, 5, 7] {
            let mut wav = base_f32.clone();
            wav.resize(base_f32.len() + bad_len, 0u8);
            assert!(
                !is_wav_complete(&wav),
                "expected float32 streaming WAV with {bad_len}-byte payload to be rejected"
            );
        }
        // Frame-aligned (4, 8 bytes) is accepted
        for good_len in [4usize, 8, 16] {
            let mut wav = base_f32.clone();
            wav.resize(base_f32.len() + good_len, 0u8);
            assert!(
                is_wav_complete(&wav),
                "expected float32 streaming WAV with {good_len}-byte payload to be accepted"
            );
        }

        // PCM16 mono streaming WAV (frame=2): 1-byte and 3-byte payloads rejected, 2-byte accepted
        let mut base_pcm16 = Vec::with_capacity(44);
        base_pcm16.extend_from_slice(b"RIFF");
        base_pcm16.extend_from_slice(&PIPER_STREAMING_RIFF_PLACEHOLDER.to_le_bytes());
        base_pcm16.extend_from_slice(b"WAVE");
        base_pcm16.extend_from_slice(b"fmt ");
        base_pcm16.extend_from_slice(&16u32.to_le_bytes());
        base_pcm16.extend_from_slice(&1u16.to_le_bytes()); // PCM
        base_pcm16.extend_from_slice(&1u16.to_le_bytes()); // mono
        base_pcm16.extend_from_slice(&22_050u32.to_le_bytes());
        base_pcm16.extend_from_slice(&(22_050u32 * 2).to_le_bytes());
        base_pcm16.extend_from_slice(&2u16.to_le_bytes()); // block_align = 2
        base_pcm16.extend_from_slice(&16u16.to_le_bytes());
        base_pcm16.extend_from_slice(b"data");
        base_pcm16.extend_from_slice(&PIPER_STREAMING_DATA_PLACEHOLDER.to_le_bytes());

        let mut one_byte_pcm16 = base_pcm16.clone();
        one_byte_pcm16.push(0x42);
        assert!(!is_wav_complete(&one_byte_pcm16));

        let mut aligned_pcm16 = base_pcm16.clone();
        aligned_pcm16.extend_from_slice(&[0x00, 0x01]);
        assert!(is_wav_complete(&aligned_pcm16));
    }

    #[tokio::test]
    async fn read_completed_wav_with_retry_hardens_streaming_and_errors_on_timeout() {
        let tmp = tempfile::tempdir().unwrap();

        // 1) 1-byte 0x7ffff000 streaming WAV must be rejected with TimedOut error (never returned)
        let one_byte_path = tmp.path().join("fyby_tts_one_byte_streaming.wav");
        let mut one_byte_wav = make_streaming_float32_wav_header();
        one_byte_wav.push(0x7f);
        std::fs::write(&one_byte_path, &one_byte_wav).unwrap();

        let err = read_completed_wav_with_retry(&one_byte_path, Duration::from_millis(60))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);

        // 2) Truncated standard WAV must return TimedOut error instead of truncated last_bytes
        let truncated_path = tmp.path().join("fyby_tts_truncated_std.wav");
        let pcm16: Vec<u8> = (0..2048i16).flat_map(|s| s.to_le_bytes()).collect();
        let full_std = pcm16_mono_to_wav(&pcm16, 22_050);
        std::fs::write(&truncated_path, &full_std[..1024]).unwrap();

        let err2 = read_completed_wav_with_retry(&truncated_path, Duration::from_millis(60))
            .await
            .unwrap_err();
        assert_eq!(err2.kind(), std::io::ErrorKind::TimedOut);

        // 3a) Incomplete unaligned streaming WAV transitions to complete frame-aligned WAV
        let transition_path = tmp.path().join("fyby_tts_unaligned_to_complete.wav");
        let mut unaligned_initial = make_streaming_float32_wav_header();
        unaligned_initial.push(0x42);
        std::fs::write(&transition_path, &unaligned_initial).unwrap();

        let mut initial_streaming = make_streaming_float32_wav_header();
        for s in [0.1f32, 0.2f32] {
            initial_streaming.extend_from_slice(&s.to_le_bytes());
        }
        let mut final_streaming = initial_streaming.clone();
        for s in [0.3f32, 0.4f32, 0.5f32, 0.6f32] {
            final_streaming.extend_from_slice(&s.to_le_bytes());
        }

        let transition_writer_path = transition_path.clone();
        let transition_writer_final = final_streaming.clone();
        let transition_writer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            std::fs::write(&transition_writer_path, &transition_writer_final).unwrap();
        });

        let transitioned_bytes =
            read_completed_wav_with_retry(&transition_path, Duration::from_millis(500))
                .await
                .unwrap();
        transition_writer.await.unwrap();
        assert_eq!(transitioned_bytes, final_streaming);

        // 3b) Growing frame-aligned 0x7ffff000 streaming WAV waits through the 25ms stability window
        // even on Windows 15.6ms timer ticks when growth finishes within < 15ms.
        let streaming_path = tmp.path().join("fyby_tts_growing_streaming.wav");
        std::fs::write(&streaming_path, &initial_streaming).unwrap();

        let writer_path = streaming_path.clone();
        let writer_final = final_streaming.clone();
        let writer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(2)).await;
            std::fs::write(&writer_path, &writer_final).unwrap();
        });

        let read_bytes = read_completed_wav_with_retry(&streaming_path, Duration::from_millis(500))
            .await
            .unwrap();
        writer.await.unwrap();
        assert_eq!(read_bytes, final_streaming);
    }

    #[tokio::test]
    async fn read_completed_wav_with_retry_waits_for_delayed_flush_and_creation() {
        let tmp = tempfile::tempdir().unwrap();
        let pcm16: Vec<u8> = (0..4410i16).flat_map(|s| s.to_le_bytes()).collect();
        let full_wav = pcm16_mono_to_wav(&pcm16, 22_050);
        assert!(full_wav.len() > 4096);

        // 1) Simulate partial flush (first 4096 bytes written, tail flushed after 30ms by ~ofstream)
        let wav_path = tmp.path().join("fyby_tts_flush_race.wav");
        std::fs::write(&wav_path, &full_wav[..4096]).unwrap();
        let writer_path = wav_path.clone();
        let writer_bytes = full_wav.clone();
        let writer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            tokio::fs::write(&writer_path, &writer_bytes).await.unwrap();
        });

        let read_bytes = read_completed_wav_with_retry(&wav_path, Duration::from_millis(500))
            .await
            .unwrap();
        writer.await.unwrap();
        assert_eq!(read_bytes.len(), full_wav.len());
        assert_eq!(read_bytes, full_wav);
        let norm = normalize_piper_wav(&read_bytes, 22_050).unwrap();
        assert_eq!(norm.duration_ms, 200);

        // 2) Simulate file not yet created when stdout line arrives, then written after 25ms
        let delayed_path = tmp.path().join("fyby_tts_delayed_create.wav");
        let delayed_writer_path = delayed_path.clone();
        let delayed_bytes = full_wav.clone();
        let writer2 = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(25)).await;
            tokio::fs::write(&delayed_writer_path, &delayed_bytes)
                .await
                .unwrap();
        });
        let read_bytes2 = read_completed_wav_with_retry(&delayed_path, Duration::from_millis(500))
            .await
            .unwrap();
        writer2.await.unwrap();
        assert_eq!(read_bytes2, full_wav);
    }

    #[tokio::test]
    async fn remove_temp_wav_with_retry_removes_file_even_after_transient_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let wav_path = tmp.path().join("fyby_tts_remove_retry.wav");
        std::fs::write(&wav_path, b"placeholder").unwrap();

        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Open with FILE_SHARE_READ only (no FILE_SHARE_DELETE), matching MSVC ofstream.
            let locked = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(1)
                .open(&wav_path)
                .unwrap();
            let releaser = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(35)).await;
                drop(locked);
            });
            remove_temp_wav_with_retry_budget(&wav_path, 20, Duration::from_millis(15)).await;
            releaser.await.unwrap();
        }
        #[cfg(not(windows))]
        {
            remove_temp_wav_with_retry(&wav_path).await;
        }

        assert!(
            !wav_path.exists(),
            "temp WAV should be deleted cleanly after transient lock release"
        );
        // Removing a non-existent file is a safe no-op.
        remove_temp_wav_with_retry(&wav_path).await;
    }

    #[tokio::test]
    async fn read_matching_completion_line_ignores_stray_stdout_and_enforces_timeout() {
        let expected = Path::new("tmp").join("fyby_tts_11111111-2222-3333-4444-555555555555.wav");
        let stream_data = concat!(
            "\n",
            "   \r\n",
            "[onnxruntime] Initializing CPU execution provider\n",
            "espeak-ng: fallback phoneme\n",
            "/tmp/fyby_tts_aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee.wav\n",
            "/other/dir/fyby_tts_11111111-2222-3333-4444-555555555555.wav\r\n",
            "trailing line\n"
        );
        let mut reader = BufReader::new(stream_data.as_bytes());
        let matched = read_matching_completion_line(&mut reader, &expected)
            .await
            .unwrap()
            .expect("should match expected filename");
        assert!(matched.contains("fyby_tts_11111111-2222-3333-4444-555555555555.wav"));

        // EOF after only stray lines returns None
        let mut stray_only = BufReader::new(b"stray 1\nstray 2\n".as_slice());
        assert_eq!(
            read_matching_completion_line(&mut stray_only, &expected)
                .await
                .unwrap(),
            None
        );

        // Continuous stray output must still obey overall timeout
        let (mut writer, reader_half) = tokio::io::duplex(256);
        let spammer = tokio::spawn(async move {
            for _ in 0..20 {
                if writer.write_all(b"[ort] noisy log line\n").await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        });
        let mut duplex_reader = BufReader::new(reader_half);
        let timed = tokio::time::timeout(
            Duration::from_millis(80),
            read_matching_completion_line(&mut duplex_reader, &expected),
        )
        .await;
        assert!(
            timed.is_err(),
            "overall timeout must fire despite stray stdout lines"
        );
        spammer.abort();
    }

    #[tokio::test]
    async fn tts_worker_manager_stop_short_circuits_future_synthesis_with_cancelled() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let voice_id = "fa_IR-mana-medium";
        let voice_dir = paths.tts_dir().join(voice_id);
        std::fs::create_dir_all(&voice_dir).unwrap();
        std::fs::write(voice_dir.join(format!("{voice_id}.onnx")), b"fake-onnx").unwrap();
        std::fs::write(
            voice_dir.join(format!("{voice_id}.onnx.json")),
            r#"{"audio":{"sample_rate":22050}}"#,
        )
        .unwrap();
        let bin_name = if cfg!(windows) { "piper.exe" } else { "piper" };
        let fake_bin = paths.bin_dir().join(bin_name);
        std::fs::create_dir_all(paths.bin_dir()).unwrap();
        std::fs::write(&fake_bin, b"not-a-real-binary").unwrap();

        let mgr = TtsWorkerManager::new(paths);
        mgr.stop().await;

        let err = mgr
            .synthesize_sentence(
                "سلام دنیا.",
                voice_id,
                1.0,
                Some(&fake_bin),
                CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Cancelled));
        assert!(!mgr.has_active_worker().await);

        // Also verify PoolState::shutting_down is enforced even if the fast flag were not checked
        let state = mgr.inner.lock().await;
        assert!(state.shutting_down);
    }

    #[test]
    fn detects_json_input_unsupported_stderr_variants() {
        assert!(is_json_input_unsupported_error(
            "piper: unrecognized option '--json-input'"
        ));
        assert!(is_json_input_unsupported_error(
            "error: unrecognized arguments: --json-input"
        ));
        assert!(is_json_input_unsupported_error(
            "Unknown option: --json-input\nUsage: piper --model ..."
        ));
        assert!(!is_json_input_unsupported_error(
            "Failed to load ONNX model file"
        ));
    }

    #[cfg(unix)]
    mod unix_worker_tests {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        fn install_fake_voice(paths: &AppPaths, voice_id: &str) {
            let dir = paths.tts_dir().join(voice_id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("{voice_id}.onnx")), b"fake-onnx").unwrap();
            std::fs::write(
                dir.join(format!("{voice_id}.onnx.json")),
                r#"{"audio":{"sample_rate":22050}}"#,
            )
            .unwrap();
        }

        fn write_mock_piper_script(script_path: &Path, body: &str) {
            std::fs::write(script_path, body).unwrap();
            let mut perms = std::fs::metadata(script_path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(script_path, perms).unwrap();
        }

        fn mock_warm_piper_script(pid_log: &Path) -> String {
            format!(
                r#"#!/usr/bin/env python3
import json, os, struct, sys, time

def write_wav(path, n_samples=2205):
    sr = 22050
    pcm = b"\x00\x00" * n_samples
    data_len = len(pcm)
    hdr = b"RIFF" + struct.pack("<I", 36 + data_len) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, sr, sr * 2, 2, 16) + b"data" + struct.pack("<I", data_len)
    with open(path, "wb") as f:
        f.write(hdr + pcm)

with open({pid_log:?}, "a") as lf:
    lf.write(f"{{os.getpid()}}\n")

if "--json-input" not in sys.argv:
    sys.stderr.write("expected --json-input\n")
    sys.exit(2)

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    text = req["text"]
    out = req["output_file"]
    if text == "SLOW":
        time.sleep(5.0)
    if text == "CRASH":
        sys.stderr.write("simulated crash\n")
        sys.stderr.flush()
        sys.exit(1)
    write_wav(out)
    sys.stdout.write(out + "\n")
    sys.stdout.flush()
"#,
                pid_log = pid_log.to_string_lossy()
            )
        }

        fn mock_legacy_oneshot_only_script(mode_log: &Path) -> String {
            format!(
                r#"#!/usr/bin/env python3
import struct, sys

def write_wav(path, n_samples=2205):
    sr = 22050
    pcm = b"\x00\x00" * n_samples
    data_len = len(pcm)
    hdr = b"RIFF" + struct.pack("<I", 36 + data_len) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, sr, sr * 2, 2, 16) + b"data" + struct.pack("<I", data_len)
    with open(path, "wb") as f:
        f.write(hdr + pcm)

if "--json-input" in sys.argv:
    with open({mode_log:?}, "a") as lf:
        lf.write("json\n")
    sys.stderr.write("piper: unrecognized option '--json-input'\n")
    sys.exit(2)

with open({mode_log:?}, "a") as lf:
    lf.write("oneshot\n")

out_idx = sys.argv.index("--output_file") + 1
out_path = sys.argv[out_idx]
_text = sys.stdin.read()
write_wav(out_path)
sys.stdout.write(out_path + "\n")
sys.stdout.flush()
"#,
                mode_log = mode_log.to_string_lossy()
            )
        }

        #[tokio::test]
        async fn warm_worker_reuses_single_process_and_invalidates_on_key_change() {
            let tmp = tempfile::tempdir().unwrap();
            let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
            install_fake_voice(&paths, "fa_IR-mana-medium");
            install_fake_voice(&paths, "fa_IR-amir-medium");

            let pid_log = tmp.path().join("pids.log");
            let piper_bin = paths.bin_dir().join("piper");
            write_mock_piper_script(&piper_bin, &mock_warm_piper_script(&pid_log));

            let mgr = TtsWorkerManager::with_timeouts(
                paths,
                Duration::from_secs(30),
                Duration::from_secs(5),
            );

            // Three consecutive sentences with same voice & speed reuse ONE piper process
            for sentence in ["سلام دنیا.", "این جمله دوم است.", "این هم جمله سوم."]
            {
                let audio = mgr
                    .synthesize_sentence(
                        sentence,
                        "fa_IR-mana-medium",
                        1.0,
                        Some(&piper_bin),
                        CancellationToken::new(),
                    )
                    .await
                    .unwrap();
                assert_eq!(audio.sample_rate, 22_050);
                assert_eq!(audio.duration_ms, 100);
            }
            let pids_after_3: Vec<String> = std::fs::read_to_string(&pid_log)
                .unwrap()
                .lines()
                .map(String::from)
                .collect();
            assert_eq!(
                pids_after_3.len(),
                1,
                "expected exactly 1 warm piper process"
            );

            // Changing speed invalidates key and spawns a new worker
            mgr.synthesize_sentence(
                "سرعت جدید.",
                "fa_IR-mana-medium",
                1.25,
                Some(&piper_bin),
                CancellationToken::new(),
            )
            .await
            .unwrap();
            let pids_after_speed: Vec<String> = std::fs::read_to_string(&pid_log)
                .unwrap()
                .lines()
                .map(String::from)
                .collect();
            assert_eq!(pids_after_speed.len(), 2);
            assert_ne!(pids_after_speed[0], pids_after_speed[1]);
            assert_eq!(
                mgr.active_worker_key().await.unwrap().length_scale_millis,
                800
            );

            // Changing voice_id invalidates key and spawns a new worker
            mgr.synthesize_sentence(
                "صدای جدید.",
                "fa_IR-amir-medium",
                1.25,
                Some(&piper_bin),
                CancellationToken::new(),
            )
            .await
            .unwrap();
            let pids_after_voice: Vec<String> = std::fs::read_to_string(&pid_log)
                .unwrap()
                .lines()
                .map(String::from)
                .collect();
            assert_eq!(pids_after_voice.len(), 3);
            assert_eq!(
                mgr.active_worker_key().await.unwrap().voice_id,
                "fa_IR-amir-medium"
            );

            // Evicting a different voice keeps the active worker warm
            mgr.evict_voice("fa_IR-mana-medium").await;
            assert!(mgr.has_active_worker().await);

            // Evicting the active voice stops and reaps it
            mgr.evict_voice("fa_IR-amir-medium").await;
            assert!(!mgr.has_active_worker().await);
        }

        #[tokio::test]
        async fn warm_worker_shuts_down_automatically_after_idle_timeout() {
            let tmp = tempfile::tempdir().unwrap();
            let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
            install_fake_voice(&paths, "fa_IR-mana-medium");

            let pid_log = tmp.path().join("pids_idle.log");
            let piper_bin = paths.bin_dir().join("piper");
            write_mock_piper_script(&piper_bin, &mock_warm_piper_script(&pid_log));

            let mgr = TtsWorkerManager::with_timeouts(
                paths,
                Duration::from_millis(150),
                Duration::from_secs(5),
            );

            mgr.synthesize_sentence(
                "جمله اول.",
                "fa_IR-mana-medium",
                1.0,
                Some(&piper_bin),
                CancellationToken::new(),
            )
            .await
            .unwrap();
            assert!(mgr.has_active_worker().await);

            tokio::time::sleep(Duration::from_millis(350)).await;
            assert!(
                !mgr.has_active_worker().await,
                "idle worker should have been shut down"
            );

            // Next sentence spawns a fresh worker
            mgr.synthesize_sentence(
                "جمله بعد از توقف.",
                "fa_IR-mana-medium",
                1.0,
                Some(&piper_bin),
                CancellationToken::new(),
            )
            .await
            .unwrap();
            let pids: Vec<String> = std::fs::read_to_string(&pid_log)
                .unwrap()
                .lines()
                .map(String::from)
                .collect();
            assert_eq!(pids.len(), 2);
            mgr.stop().await;
            assert!(!mgr.has_active_worker().await);
        }

        #[tokio::test]
        async fn warm_worker_recovers_after_cancellation_timeout_and_crash() {
            let tmp = tempfile::tempdir().unwrap();
            let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
            install_fake_voice(&paths, "fa_IR-mana-medium");

            let pid_log = tmp.path().join("pids_recover.log");
            let piper_bin = paths.bin_dir().join("piper");
            write_mock_piper_script(&piper_bin, &mock_warm_piper_script(&pid_log));

            let mgr = Arc::new(TtsWorkerManager::with_timeouts(
                paths,
                Duration::from_secs(30),
                Duration::from_millis(1000),
            ));

            // 1) Cancellation kills active worker promptly and next sentence recovers
            let cancel = CancellationToken::new();
            let cancel_trigger = cancel.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(150)).await;
                cancel_trigger.cancel();
            });
            let err = mgr
                .synthesize_sentence("SLOW", "fa_IR-mana-medium", 1.0, Some(&piper_bin), cancel)
                .await
                .unwrap_err();
            assert!(matches!(err, AppError::Cancelled));
            assert!(!mgr.has_active_worker().await);

            mgr.synthesize_sentence(
                "سلام پس از لغو.",
                "fa_IR-mana-medium",
                1.0,
                Some(&piper_bin),
                CancellationToken::new(),
            )
            .await
            .unwrap();
            assert!(mgr.has_active_worker().await);

            // 2) Per-sentence timeout kills active worker and next sentence recovers
            let err = mgr
                .synthesize_sentence(
                    "SLOW",
                    "fa_IR-mana-medium",
                    1.0,
                    Some(&piper_bin),
                    CancellationToken::new(),
                )
                .await
                .unwrap_err();
            assert!(matches!(err, AppError::TtsSynthesisFailed(_)));
            assert!(!mgr.has_active_worker().await);

            mgr.synthesize_sentence(
                "سلام پس از تایم‌اوت.",
                "fa_IR-mana-medium",
                1.0,
                Some(&piper_bin),
                CancellationToken::new(),
            )
            .await
            .unwrap();

            // 3) Unexpected process exit drops dead worker and next sentence spawns a fresh one
            let err = mgr
                .synthesize_sentence(
                    "CRASH",
                    "fa_IR-mana-medium",
                    1.0,
                    Some(&piper_bin),
                    CancellationToken::new(),
                )
                .await
                .unwrap_err();
            assert!(matches!(err, AppError::TtsSynthesisFailed(_)));
            assert!(!mgr.has_active_worker().await);

            mgr.synthesize_sentence(
                "سلام پس از کرش.",
                "fa_IR-mana-medium",
                1.0,
                Some(&piper_bin),
                CancellationToken::new(),
            )
            .await
            .unwrap();
            assert!(mgr.has_active_worker().await);

            mgr.stop().await;
        }

        #[tokio::test]
        async fn warm_worker_falls_back_to_oneshot_when_json_input_unsupported() {
            let tmp = tempfile::tempdir().unwrap();
            let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
            install_fake_voice(&paths, "fa_IR-mana-medium");

            let mode_log = tmp.path().join("modes.log");
            let piper_bin = paths.bin_dir().join("piper");
            write_mock_piper_script(&piper_bin, &mock_legacy_oneshot_only_script(&mode_log));

            let mgr = TtsWorkerManager::with_timeouts(
                paths,
                Duration::from_secs(30),
                Duration::from_secs(5),
            );

            // First sentence probes --json-input, detects rejection, and falls back to one-shot
            let audio1 = mgr
                .synthesize_sentence(
                    "جمله اول.",
                    "fa_IR-mana-medium",
                    1.0,
                    Some(&piper_bin),
                    CancellationToken::new(),
                )
                .await
                .unwrap();
            assert_eq!(audio1.sample_rate, 22_050);

            // Second sentence skips --json-input and goes straight to one-shot
            let audio2 = mgr
                .synthesize_sentence(
                    "جمله دوم.",
                    "fa_IR-mana-medium",
                    1.0,
                    Some(&piper_bin),
                    CancellationToken::new(),
                )
                .await
                .unwrap();
            assert_eq!(audio2.sample_rate, 22_050);

            let modes: Vec<String> = std::fs::read_to_string(&mode_log)
                .unwrap()
                .lines()
                .map(String::from)
                .collect();
            assert_eq!(modes, vec!["json", "oneshot", "oneshot"]);
        }

        fn mock_sherpa_script(info_log: &Path) -> String {
            format!(
                r#"#!/usr/bin/env python3
import json, os, struct, sys, time

def write_wav(path, n_samples=2205):
    sr = 22050
    pcm = b"\x00\x00" * n_samples
    data_len = len(pcm)
    hdr = b"RIFF" + struct.pack("<I", 36 + data_len) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, sr, sr * 2, 2, 16) + b"data" + struct.pack("<I", data_len)
    with open(path, "wb") as f:
        f.write(hdr + pcm)

def write_info(info_path, out_path):
    tmp_path = info_path + ".tmp"
    with open(tmp_path, "w") as lf:
        json.dump({{"cwd": os.getcwd(), "argv": sys.argv[1:], "out_path": out_path}}, lf)
    os.replace(tmp_path, info_path)

out_path = None
for arg in sys.argv[1:]:
    if arg.startswith("--output-filename="):
        out_path = arg.split("=", 1)[1]

text = sys.argv[-1]
info_path = {info_log:?}

if text == "SLOW":
    if out_path:
        with open(out_path, "wb") as f:
            f.write(b"partial-wav")
    write_info(info_path, out_path)
    time.sleep(5.0)
    sys.exit(0)

if text == "FAIL":
    if out_path:
        with open(out_path, "wb") as f:
            f.write(b"partial-wav")
    write_info(info_path, out_path)
    sys.stderr.write("simulated sherpa failure\n")
    sys.stderr.flush()
    sys.exit(3)

if text == "NO_OUTPUT":
    write_info(info_path, out_path)
    sys.exit(0)

write_info(info_path, out_path)
# Emit >64KB of stdout to verify concurrent stdout draining prevents pipe deadlocks
sys.stdout.write("sherpa-log-line\n" * 6000)
sys.stdout.flush()
write_wav(out_path)
"#,
                info_log = info_log.to_string_lossy()
            )
        }

        async fn wait_for_file(path: &Path) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
            while !path.exists() {
                if tokio::time::Instant::now() >= deadline {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }

        #[tokio::test]
        async fn sherpa_oneshot_success_sets_cwd_drains_stdout_and_cleans_up_temp_wav() {
            let tmp = tempfile::tempdir().unwrap();
            let bin_dir = tmp.path().join("bin");
            std::fs::create_dir_all(&bin_dir).unwrap();
            let sherpa_bin = bin_dir.join("sherpa-onnx-offline-tts");
            let onnx_path = tmp.path().join("voice.onnx");
            std::fs::write(&onnx_path, b"fake-onnx").unwrap();

            let info_log = tmp.path().join("sherpa_success.json");
            write_mock_piper_script(&sherpa_bin, &mock_sherpa_script(&info_log));

            let audio = synthesize_sherpa_oneshot(
                &sherpa_bin,
                &onnx_path,
                "سلام دنیا.",
                1.0,
                22_050,
                Duration::from_secs(5),
                CancellationToken::new(),
                None,
            )
            .await
            .unwrap();

            assert_eq!(audio.sample_rate, 22_050);
            assert_eq!(audio.duration_ms, 100);
            assert_eq!(&audio.wav_bytes[0..4], b"RIFF");

            let info: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&info_log).unwrap()).unwrap();
            assert_eq!(
                Path::new(info["cwd"].as_str().unwrap())
                    .canonicalize()
                    .unwrap(),
                bin_dir.canonicalize().unwrap()
            );
            let argv: Vec<&str> = info["argv"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            assert!(argv.iter().any(|a| a.starts_with("--vits-model=")));
            assert!(argv.contains(&"--vits-length-scale=1.000"));
            assert!(argv.contains(&"--provider=cpu"));
            assert_eq!(argv.last().copied(), Some("سلام دنیا."));

            let out_path = PathBuf::from(info["out_path"].as_str().unwrap());
            assert!(
                !out_path.exists(),
                "temporary WAV should be removed after successful Sherpa synthesis"
            );
        }

        #[tokio::test]
        async fn sherpa_oneshot_cancellation_kills_process_and_removes_temp_wav() {
            let tmp = tempfile::tempdir().unwrap();
            let bin_dir = tmp.path().join("bin");
            std::fs::create_dir_all(&bin_dir).unwrap();
            let sherpa_bin = bin_dir.join("sherpa-onnx-offline-tts");
            let onnx_path = tmp.path().join("voice.onnx");
            std::fs::write(&onnx_path, b"fake-onnx").unwrap();

            // 1) External cancellation token
            let info_log = tmp.path().join("sherpa_cancel_ext.json");
            write_mock_piper_script(&sherpa_bin, &mock_sherpa_script(&info_log));

            let cancel = CancellationToken::new();
            let cancel_trigger = cancel.clone();
            let info_log_wait = info_log.clone();
            tokio::spawn(async move {
                wait_for_file(&info_log_wait).await;
                cancel_trigger.cancel();
            });

            let err = synthesize_sherpa_oneshot(
                &sherpa_bin,
                &onnx_path,
                "SLOW",
                1.0,
                22_050,
                Duration::from_secs(5),
                cancel,
                None,
            )
            .await
            .unwrap_err();
            assert!(matches!(err, AppError::Cancelled));

            let info: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&info_log).unwrap()).unwrap();
            let out_path = PathBuf::from(info["out_path"].as_str().unwrap());
            assert!(
                !out_path.exists(),
                "temporary WAV should be removed after external cancellation"
            );

            // 2) Internal cancellation token
            let info_log_int = tmp.path().join("sherpa_cancel_int.json");
            write_mock_piper_script(&sherpa_bin, &mock_sherpa_script(&info_log_int));

            let internal_cancel = CancellationToken::new();
            let internal_trigger = internal_cancel.clone();
            let info_log_int_wait = info_log_int.clone();
            tokio::spawn(async move {
                wait_for_file(&info_log_int_wait).await;
                internal_trigger.cancel();
            });

            let err = synthesize_sherpa_oneshot(
                &sherpa_bin,
                &onnx_path,
                "SLOW",
                1.0,
                22_050,
                Duration::from_secs(5),
                CancellationToken::new(),
                Some(internal_cancel),
            )
            .await
            .unwrap_err();
            assert!(matches!(err, AppError::Cancelled));

            let info_int: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&info_log_int).unwrap()).unwrap();
            let out_path_int = PathBuf::from(info_int["out_path"].as_str().unwrap());
            assert!(
                !out_path_int.exists(),
                "temporary WAV should be removed after internal cancellation"
            );
        }

        #[tokio::test]
        async fn sherpa_oneshot_timeout_returns_error_and_removes_temp_wav() {
            let tmp = tempfile::tempdir().unwrap();
            let bin_dir = tmp.path().join("bin");
            std::fs::create_dir_all(&bin_dir).unwrap();
            let sherpa_bin = bin_dir.join("sherpa-onnx-offline-tts");
            let onnx_path = tmp.path().join("voice.onnx");
            std::fs::write(&onnx_path, b"fake-onnx").unwrap();

            let info_log = tmp.path().join("sherpa_timeout.json");
            write_mock_piper_script(&sherpa_bin, &mock_sherpa_script(&info_log));

            let err = synthesize_sherpa_oneshot(
                &sherpa_bin,
                &onnx_path,
                "SLOW",
                1.0,
                22_050,
                Duration::from_millis(600),
                CancellationToken::new(),
                None,
            )
            .await
            .unwrap_err();

            match err {
                AppError::TtsSynthesisFailed(msg) => {
                    assert_eq!(
                        msg,
                        "مهلت تبدیل جمله به گفتار توسط Sherpa-ONNX (0 ثانیه) به پایان رسید."
                    );
                }
                other => panic!("expected TtsSynthesisFailed, got {other:?}"),
            }

            let info: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&info_log).unwrap()).unwrap();
            let out_path = PathBuf::from(info["out_path"].as_str().unwrap());
            assert!(
                !out_path.exists(),
                "temporary WAV should be removed after Sherpa timeout"
            );
        }

        #[tokio::test]
        async fn sherpa_oneshot_nonzero_exit_formats_stderr_and_removes_temp_wav() {
            let tmp = tempfile::tempdir().unwrap();
            let bin_dir = tmp.path().join("bin");
            std::fs::create_dir_all(&bin_dir).unwrap();
            let sherpa_bin = bin_dir.join("sherpa-onnx-offline-tts");
            let onnx_path = tmp.path().join("voice.onnx");
            std::fs::write(&onnx_path, b"fake-onnx").unwrap();

            let info_log = tmp.path().join("sherpa_fail.json");
            write_mock_piper_script(&sherpa_bin, &mock_sherpa_script(&info_log));

            let err = synthesize_sherpa_oneshot(
                &sherpa_bin,
                &onnx_path,
                "FAIL",
                1.0,
                22_050,
                Duration::from_secs(5),
                CancellationToken::new(),
                None,
            )
            .await
            .unwrap_err();

            match err {
                AppError::TtsSynthesisFailed(msg) => {
                    assert!(
                        msg.starts_with("sherpa-onnx exited with "),
                        "unexpected error prefix: {msg}"
                    );
                    assert!(
                        msg.contains("simulated sherpa failure"),
                        "expected stderr in error message: {msg}"
                    );
                }
                other => panic!("expected TtsSynthesisFailed, got {other:?}"),
            }

            let info: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&info_log).unwrap()).unwrap();
            let out_path = PathBuf::from(info["out_path"].as_str().unwrap());
            assert!(
                !out_path.exists(),
                "temporary WAV should be removed after Sherpa non-zero exit"
            );
        }

        #[tokio::test]
        async fn sherpa_oneshot_missing_output_file_propagates_io_error() {
            let tmp = tempfile::tempdir().unwrap();
            let bin_dir = tmp.path().join("bin");
            std::fs::create_dir_all(&bin_dir).unwrap();
            let sherpa_bin = bin_dir.join("sherpa-onnx-offline-tts");
            let onnx_path = tmp.path().join("voice.onnx");
            std::fs::write(&onnx_path, b"fake-onnx").unwrap();

            let info_log = tmp.path().join("sherpa_no_output.json");
            write_mock_piper_script(&sherpa_bin, &mock_sherpa_script(&info_log));

            let err = synthesize_sherpa_oneshot(
                &sherpa_bin,
                &onnx_path,
                "NO_OUTPUT",
                1.0,
                22_050,
                Duration::from_secs(5),
                CancellationToken::new(),
                None,
            )
            .await
            .unwrap_err();

            assert!(
                matches!(err, AppError::Io(_)),
                "expected AppError::Io when Sherpa does not create output WAV, got {err:?}"
            );
        }

        fn mock_zero_sr_warm_piper_script() -> &'static str {
            r#"#!/usr/bin/env python3
import json, struct, sys

def write_wav_zero_sr(path, n_samples=1600):
    pcm = b"\x00\x00" * n_samples
    data_len = len(pcm)
    # Write sample_rate=0 in WAV fmt chunk so normalize_piper_wav uses the cached .onnx.json rate
    hdr = b"RIFF" + struct.pack("<I", 36 + data_len) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, 0, 0, 2, 16) + b"data" + struct.pack("<I", data_len)
    with open(path, "wb") as f:
        f.write(hdr + pcm)

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    out = req["output_file"]
    write_wav_zero_sr(out)
    sys.stdout.write(out + "\n")
    sys.stdout.flush()
"#
        }

        fn mock_zero_sr_oneshot_piper_script() -> &'static str {
            r#"#!/usr/bin/env python3
import struct, sys

def write_wav_zero_sr(path, n_samples=1600):
    pcm = b"\x00\x00" * n_samples
    data_len = len(pcm)
    hdr = b"RIFF" + struct.pack("<I", 36 + data_len) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, 0, 0, 2, 16) + b"data" + struct.pack("<I", data_len)
    with open(path, "wb") as f:
        f.write(hdr + pcm)

out_idx = sys.argv.index("--output_file") + 1
out_path = sys.argv[out_idx]
_text = sys.stdin.read()
write_wav_zero_sr(out_path)
sys.stdout.write(out_path + "\n")
sys.stdout.flush()
"#
        }

        #[tokio::test]
        async fn warm_worker_caches_voice_sample_rate_and_refreshes_after_evict_voice() {
            let tmp = tempfile::tempdir().unwrap();
            let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
            let voice_id = "fa_IR-mana-medium";
            install_fake_voice(&paths, voice_id);
            let cfg_path = paths
                .tts_dir()
                .join(voice_id)
                .join(format!("{voice_id}.onnx.json"));
            std::fs::write(&cfg_path, r#"{"audio":{"sample_rate":16000}}"#).unwrap();

            let piper_bin = paths.bin_dir().join("piper");
            write_mock_piper_script(&piper_bin, mock_zero_sr_warm_piper_script());

            let mgr = TtsWorkerManager::with_timeouts(
                paths,
                Duration::from_secs(30),
                Duration::from_secs(5),
            );

            // First sentence reads .onnx.json asynchronously and caches 16000 Hz
            let audio1 = mgr
                .synthesize_sentence(
                    "جمله اول.",
                    voice_id,
                    1.0,
                    Some(&piper_bin),
                    CancellationToken::new(),
                )
                .await
                .unwrap();
            assert_eq!(audio1.sample_rate, 16_000);

            // Mutate .onnx.json on disk without evicting: warm worker must use cached 16000 Hz
            std::fs::write(&cfg_path, r#"{"audio":{"sample_rate":24000}}"#).unwrap();
            let audio2 = mgr
                .synthesize_sentence(
                    "جمله دوم.",
                    voice_id,
                    1.0,
                    Some(&piper_bin),
                    CancellationToken::new(),
                )
                .await
                .unwrap();
            assert_eq!(audio2.sample_rate, 16_000);

            // Evicting the voice invalidates cached sample_rate so reinstalled metadata is reloaded
            mgr.evict_voice(voice_id).await;
            let audio3 = mgr
                .synthesize_sentence(
                    "جمله سوم.",
                    voice_id,
                    1.0,
                    Some(&piper_bin),
                    CancellationToken::new(),
                )
                .await
                .unwrap();
            assert_eq!(audio3.sample_rate, 24_000);

            mgr.stop().await;
        }

        #[tokio::test]
        async fn piper_onnx_provider_caches_voice_sample_rate_async() {
            let tmp = tempfile::tempdir().unwrap();
            let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
            let voice_id = "fa_IR-mana-medium";
            install_fake_voice(&paths, voice_id);
            let cfg_path = paths
                .tts_dir()
                .join(voice_id)
                .join(format!("{voice_id}.onnx.json"));
            std::fs::write(&cfg_path, r#"{"audio":{"sample_rate":16000}}"#).unwrap();

            let piper_bin = paths.bin_dir().join("piper");
            write_mock_piper_script(&piper_bin, mock_zero_sr_oneshot_piper_script());

            let provider = PiperOnnxProvider::new(paths, Some(piper_bin));

            let audio1 = provider
                .synthesize_sentence("جمله اول.", voice_id, 1.0, CancellationToken::new())
                .await
                .unwrap();
            assert_eq!(audio1.sample_rate, 16_000);

            // Mutating .onnx.json on disk does not affect cached sample_rate for the provider
            std::fs::write(&cfg_path, r#"{"audio":{"sample_rate":24000}}"#).unwrap();
            let audio2 = provider
                .synthesize_sentence("جمله دوم.", voice_id, 1.0, CancellationToken::new())
                .await
                .unwrap();
            assert_eq!(audio2.sample_rate, 16_000);
        }
    }
}
