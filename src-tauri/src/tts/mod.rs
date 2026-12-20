pub mod downloader;
pub mod piper;

pub use piper::TtsWorkerManager;

use std::path::PathBuf;

use async_trait::async_trait;
use base64::Engine;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::paths::AppPaths;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsVoiceSpec {
    pub id: String,
    pub name_fa: String,
    pub name_en: String,
    pub gender_fa: String,
    pub quality: String,
    pub engine: String, // "piper-onnx" | "sherpa-onnx"
    pub description_fa: String,
    pub approx_size_mb: u64,
    pub sample_rate: u32,
    pub onnx_filename: String,
    pub config_filename: String,
    pub onnx_url: String,
    pub config_url: String,
    pub onnx_sha256: Option<String>,
    pub installed: bool,
    pub local_onnx_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SynthesizedAudio {
    pub wav_bytes: Vec<u8>,
    pub sample_rate: u32,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsAudioChunkEvent {
    pub session_id: String,
    pub sentence_index: usize,
    pub total_sentences: Option<usize>,
    pub sentence_text: String,
    pub wav_base64: String,
    pub sample_rate: u32,
    pub duration_ms: u64,
    pub is_final: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl TtsAudioChunkEvent {
    pub fn from_audio(
        session_id: String,
        sentence_index: usize,
        total_sentences: Option<usize>,
        sentence_text: String,
        audio: &SynthesizedAudio,
        is_final: bool,
    ) -> Self {
        Self {
            session_id,
            sentence_index,
            total_sentences,
            sentence_text,
            wav_base64: base64::engine::general_purpose::STANDARD.encode(&audio.wav_bytes),
            sample_rate: audio.sample_rate,
            duration_ms: audio.duration_ms,
            is_final,
            error: None,
        }
    }

    pub fn from_error(
        session_id: String,
        sentence_index: usize,
        total_sentences: Option<usize>,
        sentence_text: String,
        error_message: String,
    ) -> Self {
        Self {
            session_id,
            sentence_index,
            total_sentences,
            sentence_text,
            wav_base64: String::new(),
            sample_rate: 22_050,
            duration_ms: 0,
            is_final: true,
            error: Some(error_message),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsRuntimeStatus {
    pub binary_found: bool,
    pub binary_path: Option<String>,
    pub engine_name: String,
    pub tts_dir: String,
    pub voices: Vec<TtsVoiceSpec>,
}

/// Pluggable local Text-to-Speech backend trait.
/// Default: `PiperOnnxProvider` (CPU-only Piper / Sherpa-ONNX, RTF ~0.15, leaves GPU VRAM free).
/// Open for future neural Persian providers such as Kokoro `Ava-82M` or `pocket-tts-farsi-v2-onnx`.
#[async_trait]
pub trait TtsProvider: Send + Sync {
    fn id(&self) -> &str;

    async fn synthesize_sentence(
        &self,
        sentence: &str,
        voice_id: &str,
        speed: f32,
        cancel: CancellationToken,
    ) -> Result<SynthesizedAudio, AppError>;
}

/// Curated open Persian Piper / Sherpa-ONNX voice packs stored under `%LOCALAPPDATA%\FYBY\tts\`.
pub fn persian_voice_catalog(paths: &AppPaths) -> Vec<TtsVoiceSpec> {
    let raw_specs = vec![
        (
            "fa_IR-mana-medium",
            "مانا (استاندارد و شفاف)",
            "Mana (Medium)",
            "زن",
            "medium",
            "صدای فارسی بسیار طبیعی و رسا مبتنی بر پروژه Mana-Persian-Piper؛ مناسب خوانش متون بلند و گفت‌وگو.",
            63u64,
            22050u32,
            "fa_IR-mana-medium.onnx",
            "fa_IR-mana-medium.onnx.json",
            "https://huggingface.co/MahtaFetrat/Mana-Persian-Piper/resolve/main/fa_IR-mana-medium.onnx",
            "https://huggingface.co/MahtaFetrat/Mana-Persian-Piper/resolve/main/fa_IR-mana-medium.onnx.json",
        ),
        (
            "fa_IR-amir-medium",
            "امیر (طبیعی و گرم)",
            "Amir (Medium)",
            "مرد",
            "medium",
            "صدای فارسی مردانه با لحن محاوره‌ای و شمرده؛ بسیار سریع روی پردازنده.",
            63u64,
            22050u32,
            "fa_IR-amir-medium.onnx",
            "fa_IR-amir-medium.onnx.json",
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/fa/fa_IR/amir/medium/fa_IR-amir-medium.onnx",
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/fa/fa_IR/amir/medium/fa_IR-amir-medium.onnx.json",
        ),
        (
            "fa_IR-ganji-medium",
            "گنجی (راوی داستان)",
            "Ganji (Medium)",
            "مرد",
            "medium",
            "صدای گرم و آرام مناسب مطالعه کتاب، مقالات و پاسخ‌های آموزشی فارسی.",
            63u64,
            22050u32,
            "fa_IR-ganji-medium.onnx",
            "fa_IR-ganji-medium.onnx.json",
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/fa/fa_IR/ganji/medium/fa_IR-ganji-medium.onnx",
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/fa/fa_IR/ganji/medium/fa_IR-ganji-medium.onnx.json",
        ),
        (
            "fa_IR-gyro-medium",
            "جایرو (خبری و شفاف)",
            "Gyro (Medium)",
            "مرد",
            "medium",
            "تلفظ دقیق و سریع برای مرور خلاصه‌ها، اخبار و مستندات فنی.",
            63u64,
            22050u32,
            "fa_IR-gyro-medium.onnx",
            "fa_IR-gyro-medium.onnx.json",
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/fa/fa_IR/gyro/medium/fa_IR-gyro-medium.onnx",
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/fa/fa_IR/gyro/medium/fa_IR-gyro-medium.onnx.json",
        ),
    ];

    raw_specs
        .into_iter()
        .map(
            |(
                id,
                name_fa,
                name_en,
                gender_fa,
                quality,
                description_fa,
                approx_size_mb,
                sample_rate,
                onnx_filename,
                config_filename,
                onnx_url,
                config_url,
            )| {
                let voice_dir = paths.tts_dir().join(id);
                let onnx_path = voice_dir.join(onnx_filename);
                let cfg_path = voice_dir.join(config_filename);
                let installed = onnx_path.is_file() && cfg_path.is_file();

                TtsVoiceSpec {
                    id: id.to_string(),
                    name_fa: name_fa.to_string(),
                    name_en: name_en.to_string(),
                    gender_fa: gender_fa.to_string(),
                    quality: quality.to_string(),
                    engine: "piper-onnx".to_string(),
                    description_fa: description_fa.to_string(),
                    approx_size_mb,
                    sample_rate,
                    onnx_filename: onnx_filename.to_string(),
                    config_filename: config_filename.to_string(),
                    onnx_url: onnx_url.to_string(),
                    config_url: config_url.to_string(),
                    onnx_sha256: None,
                    installed,
                    local_onnx_path: if installed {
                        Some(onnx_path.to_string_lossy().to_string())
                    } else {
                        None
                    },
                }
            },
        )
        .collect()
}

pub fn resolve_voice_files(paths: &AppPaths, voice_id: &str) -> Option<(PathBuf, PathBuf)> {
    let spec = persian_voice_catalog(paths)
        .into_iter()
        .find(|v| v.id == voice_id)?;
    let dir = paths.tts_dir().join(&spec.id);
    let onnx = dir.join(&spec.onnx_filename);
    let cfg = dir.join(&spec.config_filename);
    if onnx.is_file() && cfg.is_file() {
        Some((onnx, cfg))
    } else {
        None
    }
}

/// Encodes raw signed 16-bit mono little-endian PCM bytes into a standard RIFF WAV container.
pub fn pcm16_mono_to_wav(pcm_bytes: &[u8], sample_rate: u32) -> Vec<u8> {
    let data_len = pcm_bytes.len() as u32;
    let riff_chunk_size = 36u32.saturating_add(data_len);
    let byte_rate = sample_rate * 2; // mono * 16-bit
    let mut wav = Vec::with_capacity(44 + pcm_bytes.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_chunk_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // Mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes()); // Block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // Bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(pcm_bytes);
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_valid_riff_wav_header() {
        let pcm = vec![0u8; 4410]; // 100ms at 22050 Hz, 16-bit mono
        let wav = pcm16_mono_to_wav(&pcm, 22050);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(wav.len(), 44 + pcm.len());
    }

    #[test]
    fn mana_voice_uses_valid_mahtafetrat_huggingface_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let voices = persian_voice_catalog(&paths);
        let mana = voices.iter().find(|v| v.id == "fa_IR-mana-medium").unwrap();
        assert_eq!(
            mana.onnx_url,
            "https://huggingface.co/MahtaFetrat/Mana-Persian-Piper/resolve/main/fa_IR-mana-medium.onnx"
        );
        assert_eq!(
            mana.config_url,
            "https://huggingface.co/MahtaFetrat/Mana-Persian-Piper/resolve/main/fa_IR-mana-medium.onnx.json"
        );
    }
}
