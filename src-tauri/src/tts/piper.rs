use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::paths::{to_short_path_if_non_ascii, AppPaths};
use crate::sidecar::job_object::{configure_hidden_command, JobGuard};

use super::{
    pcm16_mono_to_wav, persian_voice_catalog, resolve_voice_files, SynthesizedAudio, TtsProvider,
    TtsRuntimeStatus,
};

const SYNTHESIS_TIMEOUT: Duration = Duration::from_secs(30);

/// Zero-Python CPU-only Piper / Sherpa-ONNX Persian TTS provider.
/// Runs on CPU (RTF ~0.15) so 100% of GPU VRAM remains dedicated to the local LLM,
/// binds spawned child processes to the Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`),
/// sets working directory + `--espeak_data` for Windows phonemizer stability, and enforces a
/// 30-second per-sentence watchdog timeout.
pub struct PiperOnnxProvider {
    paths: AppPaths,
    binary_override: Option<PathBuf>,
}

impl PiperOnnxProvider {
    pub fn new<P: Into<PathBuf>>(paths: AppPaths, binary_override: Option<P>) -> Self {
        Self {
            paths,
            binary_override: binary_override.map(Into::into),
        }
    }

    pub fn resolve_binary(&self) -> Option<(PathBuf, &'static str)> {
        let piper_names: &[&str] = if cfg!(windows) {
            &["piper.exe", "piper-x86_64-pc-windows-msvc.exe"]
        } else {
            &["piper", "piper-aarch64-apple-darwin", "piper-x86_64-apple-darwin"]
        };

        if let Some(p) = self
            .paths
            .find_binary(piper_names, self.binary_override.as_deref())
        {
            return Some((p, "piper-onnx"));
        }

        let sherpa_names: &[&str] = if cfg!(windows) {
            &["sherpa-onnx-offline-tts.exe"]
        } else {
            &["sherpa-onnx-offline-tts"]
        };

        if let Some(p) = self.paths.find_binary(sherpa_names, None) {
            return Some((p, "sherpa-onnx"));
        }

        None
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

    fn read_sample_rate(config_path: &Path) -> u32 {
        std::fs::read_to_string(config_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|v| {
                v.get("audio")
                    .and_then(|a| a.get("sample_rate"))
                    .and_then(|sr| sr.as_u64())
            })
            .map(|sr| sr as u32)
            .unwrap_or(22_050)
    }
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
    let mut cmd = Command::new(bin_path);
    configure_hidden_command(&mut cmd);

    let onnx_arg = to_short_path_if_non_ascii(onnx_path);
    let cfg_arg = to_short_path_if_non_ascii(cfg_path);
    let out_arg = to_short_path_if_non_ascii(output_wav_path);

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
        .arg("--output_file")
        .arg(&out_arg)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // Force CPU execution so GPU VRAM stays untouched for the local LLM
    cmd.env("ORT_DISABLE_CUDA", "1");
    cmd
}

/// Builds a unique temporary WAV file path whose parent directory is converted to an 8.3 short
/// path on Windows when needed so narrow-char C++ `fopen()` calls inside Piper/Sherpa succeed
/// reliably even under Persian/Unicode Windows usernames.
fn make_temp_wav_path() -> PathBuf {
    let base_dir = to_short_path_if_non_ascii(&std::env::temp_dir());
    base_dir.join(format!("fyby_tts_{}.wav", uuid::Uuid::new_v4()))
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
            bits_per_sample =
                u16::from_le_bytes([raw_wav[offset + 14], raw_wav[offset + 15]]);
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

        let sample_rate = Self::read_sample_rate(&cfg_path);
        // Piper uses length_scale = 1.0 / speed (higher length_scale = slower speech)
        let clamped_speed = speed.clamp(0.75, 1.6);
        let length_scale = 1.0 / clamped_speed;

        let job = JobGuard::new()?;

        if engine == "piper-onnx" {
            let tmp_wav = make_temp_wav_path();
            let mut cmd =
                build_piper_command(&bin_path, &onnx_path, &cfg_path, &tmp_wav, length_scale);

            let mut child = cmd.spawn().map_err(|e| {
                AppError::TtsSynthesisFailed(format!("Failed to launch piper: {e}"))
            })?;
            job.assign_child(&child)?;

            // Drain stdout/stderr concurrently BEFORE writing stdin so neither rhasspy/piper
            // nor piper1-gpl (which prints outputPath to stdout) can ever deadlock on a full pipe.
            let mut stdout_pipe = child.stdout.take();
            let mut stderr_pipe = child.stderr.take();
            let stdout_task = tokio::spawn(async move {
                let mut buf = Vec::new();
                if let Some(ref mut out) = stdout_pipe {
                    let _ = tokio::io::AsyncReadExt::read_to_end(out, &mut buf).await;
                }
                buf
            });
            let stderr_task = tokio::spawn(async move {
                let mut buf = Vec::new();
                if let Some(ref mut err) = stderr_pipe {
                    let _ = tokio::io::AsyncReadExt::read_to_end(err, &mut buf).await;
                }
                buf
            });

            if let Some(mut stdin) = child.stdin.take() {
                // Ignore BrokenPipe here so we still inspect Piper's real exit status & stderr below
                let _ = stdin.write_all(trimmed.as_bytes()).await;
                let _ = stdin.write_all(b"\n").await;
                let _ = stdin.shutdown().await;
            }

            let status = tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    let _ = tokio::fs::remove_file(&tmp_wav).await;
                    return Err(AppError::Cancelled);
                }
                wait_res = tokio::time::timeout(SYNTHESIS_TIMEOUT, child.wait()) => {
                    match wait_res {
                        Ok(res) => match res {
                            Ok(s) => s,
                            Err(e) => {
                                let _ = tokio::fs::remove_file(&tmp_wav).await;
                                return Err(e.into());
                            }
                        },
                        Err(_) => {
                            let _ = child.kill().await;
                            let _ = child.wait().await;
                            let _ = tokio::fs::remove_file(&tmp_wav).await;
                            return Err(AppError::TtsSynthesisFailed(
                                "مهلت تبدیل جمله به گفتار توسط Piper (۳۰ ثانیه) به پایان رسید."
                                    .to_string(),
                            ));
                        }
                    }
                }
            };

            let _stdout_bytes = stdout_task.await.unwrap_or_default();
            let stderr_bytes = stderr_task.await.unwrap_or_default();

            if !status.success() {
                let _ = tokio::fs::remove_file(&tmp_wav).await;
                let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
                return Err(AppError::TtsSynthesisFailed(format!(
                    "Piper exited with {}: {}",
                    status, stderr
                )));
            }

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
        } else {
            // Sherpa-ONNX offline TTS CLI path (CPU provider)
            let tmp_wav = make_temp_wav_path();
            let onnx_arg = to_short_path_if_non_ascii(&onnx_path);
            let tmp_wav_arg = to_short_path_if_non_ascii(&tmp_wav);

            let mut cmd = Command::new(&bin_path);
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
            cmd.arg(format!("--vits-model={}", onnx_arg.display()))
                .arg(format!("--vits-length-scale={length_scale:.3}"))
                .arg("--provider=cpu")
                .arg(format!("--output-filename={}", tmp_wav_arg.display()))
                .arg(trimmed)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            let mut child = cmd.spawn().map_err(|e| {
                AppError::TtsSynthesisFailed(format!("Failed to launch sherpa-onnx: {e}"))
            })?;
            job.assign_child(&child)?;

            let mut stderr_pipe = child.stderr.take();
            let stderr_task = tokio::spawn(async move {
                let mut buf = Vec::new();
                if let Some(ref mut err) = stderr_pipe {
                    let _ = tokio::io::AsyncReadExt::read_to_end(err, &mut buf).await;
                }
                buf
            });

            let status = tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    let _ = tokio::fs::remove_file(&tmp_wav).await;
                    return Err(AppError::Cancelled);
                }
                wait_res = tokio::time::timeout(SYNTHESIS_TIMEOUT, child.wait()) => {
                    match wait_res {
                        Ok(res) => res?,
                        Err(_) => {
                            let _ = child.kill().await;
                            let _ = child.wait().await;
                            let _ = tokio::fs::remove_file(&tmp_wav).await;
                            return Err(AppError::TtsSynthesisFailed(
                                "مهلت تبدیل جمله به گفتار توسط Sherpa-ONNX (۳۰ ثانیه) به پایان رسید."
                                    .to_string(),
                            ));
                        }
                    }
                }
            };

            let stderr_bytes = stderr_task.await.unwrap_or_default();
            if !status.success() {
                let _ = tokio::fs::remove_file(&tmp_wav).await;
                let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
                return Err(AppError::TtsSynthesisFailed(format!(
                    "sherpa-onnx exited with {}: {}",
                    status, stderr
                )));
            }

            let wav_bytes = tokio::fs::read(&tmp_wav).await?;
            let _ = tokio::fs::remove_file(&tmp_wav).await;
            let pcm_len = wav_bytes.len().saturating_sub(44);
            let duration_ms = (((pcm_len / 2) as u64) * 1000) / (sample_rate.max(1) as u64);

            Ok(SynthesizedAudio {
                wav_bytes,
                sample_rate,
                duration_ms,
            })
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
        let pcm16_in: Vec<u8> = (0..11_025i16)
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let legacy_wav = pcm16_mono_to_wav(&pcm16_in, 22_050);
        let norm1 = normalize_piper_wav(&legacy_wav, 16_000).unwrap();
        assert_eq!(norm1.sample_rate, 22_050);
        assert_eq!(norm1.duration_ms, 500);
        assert_eq!(&norm1.wav_bytes[0..4], b"RIFF");
        assert_eq!(&norm1.wav_bytes[8..12], b"WAVE");
        assert_eq!(u16::from_le_bytes([norm1.wav_bytes[20], norm1.wav_bytes[21]]), 1);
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
        assert_eq!(u16::from_le_bytes([norm2.wav_bytes[20], norm2.wav_bytes[21]]), 1);
        assert_eq!(u32::from_le_bytes([norm2.wav_bytes[4], norm2.wav_bytes[5], norm2.wav_bytes[6], norm2.wav_bytes[7]]), 36 + 12);
        assert_eq!(u32::from_le_bytes([norm2.wav_bytes[40], norm2.wav_bytes[41], norm2.wav_bytes[42], norm2.wav_bytes[43]]), 12);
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
}
