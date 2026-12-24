pub mod worker;

pub use worker::SttWorkerManager;

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use base64::Engine;
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use uuid::Uuid;

use crate::error::AppError;
use crate::normalization::normalize_persian_preserve_zwnj;
use crate::paths::{to_short_path_if_non_ascii, AppPaths};
use crate::sidecar::job_object::{configure_hidden_command, JobGuard};

pub const MAX_STT_WAV_BYTES: usize = 25 * 1024 * 1024; // 25 MiB (~13 min 16kHz PCM16 mono)
pub const WHISPER_RELEASE_TAG: &str = "b5907";
/// Prebuilt Windows x64 archive for in-app one-click installation when bundled
/// binaries (`bin/whisper/whisper-server.exe` & `whisper-cli.exe`) are absent.
pub const WHISPER_WIN_X64_ZIP_URL: &str =
    "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttModelSpec {
    pub id: String,
    pub name: String,
    pub display_name_fa: String,
    pub filename: String,
    pub download_url: String,
    pub approx_size_bytes: u64,
    pub persian_quality: u8,
    pub description_fa: String,
    pub description_en: String,
    pub recommended: bool,
    pub installed: bool,
    pub file_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttRuntimeStatus {
    pub binary_found: bool,
    pub binary_path: Option<String>,
    pub can_auto_install_engine: bool,
    pub models_dir: String,
    pub whisper_dir: String,
    pub models: Vec<SttModelSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttTranscriptionResult {
    pub text: String,
    pub language: String,
    pub model_id: String,
    pub elapsed_ms: u64,
}

pub fn whisper_server_binary_names() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &["whisper-server.exe"]
    }
    #[cfg(not(target_os = "windows"))]
    {
        &["whisper-server"]
    }
}

pub fn whisper_cli_binary_names() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &["whisper-cli.exe", "whisper.exe", "main.exe"]
    }
    #[cfg(not(target_os = "windows"))]
    {
        &["whisper-cli", "whisper"]
    }
}

pub fn whisper_binary_names() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &[
            "whisper-server.exe",
            "whisper-cli.exe",
            "whisper.exe",
            "main.exe",
        ]
    }
    #[cfg(not(target_os = "windows"))]
    {
        &["whisper-server", "whisper-cli", "whisper"]
    }
}

/// Returns `true` when `path` appears to be a `whisper-server` executable.
pub fn is_whisper_server_binary(path: &Path) -> bool {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase().contains("whisper-server"))
        .unwrap_or(false)
}

pub(crate) fn normalize_whisper_language(language: &str) -> &'static str {
    match language.trim().to_ascii_lowercase().as_str() {
        "fa" | "persian" | "farsi" => "fa",
        "en" | "english" => "en",
        _ => "auto",
    }
}

pub(crate) fn default_whisper_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(2, 8))
        .unwrap_or(4)
}

/// Detects stderr output indicating a user-supplied whisper binary rejected the `-fa` flag.
pub fn is_flash_attn_unsupported_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    let mentions_fa =
        lower.contains("-fa") || lower.contains("flash-attn") || lower.contains("flash_attn");
    let mentions_unknown_arg = lower.contains("unknown argument")
        || lower.contains("unrecognized option")
        || lower.contains("unrecognized argument")
        || lower.contains("unknown option")
        || lower.contains("invalid option")
        || lower.contains("unexpected argument")
        || lower.contains("error: unknown");
    mentions_fa && mentions_unknown_arg
}

/// Detects stderr output indicating GPU (Vulkan/CUDA/Metal/driver) initialization failed and
/// Whisper should automatically fall back to CPU execution with `-ng`.
/// Deliberately excludes non-GPU errors (e.g. corrupt or missing model files) so they never
/// poison GPU acceleration for subsequent valid transcriptions.
pub fn is_gpu_init_failure(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("ggml_vulkan")
        || lower.contains("vulkan")
        || lower.contains("vk::")
        || lower.contains("vkresult")
        || lower.contains("vkcreateinstance")
        || lower.contains("vkcreatedevice")
        || lower.contains("cuda error")
        || lower.contains("ggml_cuda")
        || lower.contains("cublas")
        || lower.contains("ggml_metal")
        || lower.contains("metal:")
        || lower.contains("mtlcommand")
        || lower.contains("mtldevice")
        || lower.contains("opencl")
        || lower.contains("directml")
        || lower.contains("gpu driver")
        || lower.contains("failed to initialize gpu")
        || lower.contains("failed to init gpu")
        || lower.contains("no gpu device")
        || lower.contains("device lost")
        || lower.contains("out of device memory")
}

pub fn whisper_model_catalog(paths: &AppPaths) -> Vec<SttModelSpec> {
    let dir = paths.stt_models_dir();
    let specs = vec![
        (
            "whisper-large-v3-turbo-q5_0",
            "Whisper Large v3 Turbo (Q5_0)",
            "ویسپر لارج ۳ توربو (پیشنهادی فارسی)",
            "ggml-large-v3-turbo-q5_0.bin",
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
            574_041_195u64,
            5u8,
            "دقیق‌ترین و سریع‌ترین مدل برای فارسی محاوره‌ای و دوزبانه فارسی/انگلیسی (۴ برابر سریع‌تر از Large v3).",
            "Best Persian & bilingual Persian/English accuracy with 4× faster decoding than Large v3.",
            true,
        ),
        (
            "whisper-medium-q5_0",
            "Whisper Medium (Q5_0)",
            "ویسپر مدیوم (دوزبانه متعادل)",
            "ggml-medium-q5_0.bin",
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium-q5_0.bin",
            539_212_467u64,
            4u8,
            "دقت بسیار خوب روی فارسی و انگلیسی با پایداری عالی روی پردازنده مرکزی (CPU).",
            "Balanced Persian and English transcription quality with steady CPU performance.",
            false,
        ),
        (
            "whisper-small-q5_1",
            "Whisper Small (Q5_1)",
            "ویسپر کوچک و سبک (۱۹۰ مگابایت)",
            "ggml-small-q5_1.bin",
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin",
            190_085_487u64,
            3u8,
            "فوق‌العاده سبک و سریع برای لپ‌تاپ‌های کم‌حافظه یا تست سریع گفتار به متن آفلاین.",
            "Ultra-lightweight model ideal for low-RAM laptops and instant offline CPU dictation.",
            false,
        ),
    ];

    specs
        .into_iter()
        .map(
            |(id, name, fa, filename, url, size, rating, desc_fa, desc_en, rec)| {
                let path = dir.join(filename);
                let installed =
                    path.is_file() && std::fs::metadata(&path).is_ok_and(|m| m.len() > 1_000_000);
                SttModelSpec {
                    id: id.to_string(),
                    name: name.to_string(),
                    display_name_fa: fa.to_string(),
                    filename: filename.to_string(),
                    download_url: url.to_string(),
                    approx_size_bytes: size,
                    persian_quality: rating,
                    description_fa: desc_fa.to_string(),
                    description_en: desc_en.to_string(),
                    recommended: rec,
                    installed,
                    file_path: installed.then(|| path.to_string_lossy().to_string()),
                }
            },
        )
        .collect()
}

pub fn inspect_stt_runtime(paths: &AppPaths, binary_override: Option<&Path>) -> SttRuntimeStatus {
    let bin = paths.find_whisper_binary(whisper_binary_names(), binary_override);
    let models = whisper_model_catalog(paths);
    SttRuntimeStatus {
        binary_found: bin.is_some(),
        binary_path: bin.map(|p| p.to_string_lossy().to_string()),
        can_auto_install_engine: cfg!(target_os = "windows"),
        models_dir: paths.stt_models_dir().to_string_lossy().to_string(),
        whisper_dir: paths.whisper_dir().to_string_lossy().to_string(),
        models,
    }
}

/// Validates and decodes a base64 PCM16 WAV payload (checking RIFF/WAVE header and max size).
pub fn decode_stt_wav_base64(raw: &str) -> Result<Vec<u8>, AppError> {
    let trimmed = raw.trim();
    let payload = trimmed
        .split_once(";base64,")
        .map(|(_, b)| b)
        .unwrap_or(trimmed);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload)
        .map_err(|_| AppError::InvalidInput("داده صوتی ضبط‌شده معتبر نیست.".into()))?;
    if bytes.len() < 44 || bytes.len() > MAX_STT_WAV_BYTES {
        return Err(AppError::InvalidInput(
            "طول فایل صوتی نامعتبر یا بیش از حد مجاز (۲۵ مگابایت) است.".into(),
        ));
    }
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(AppError::InvalidInput(
            "فرمت صوتی باید WAV (RIFF/WAVE) باشد.".into(),
        ));
    }
    Ok(bytes)
}

/// Cleans whisper.cpp CLI output: strips `[BLANK_AUDIO]`, `(music)`, extra whitespace,
/// and normalizes Arabic Kaf/Yeh to Persian Kaf/Yeh while preserving ZWNJ.
pub fn clean_whisper_transcript(raw: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let upper = trimmed.to_ascii_uppercase();
        if upper == "[BLANK_AUDIO]"
            || upper == "(BLANK AUDIO)"
            || upper == "[SILENCE]"
            || upper == "(MUSIC)"
            || upper == "[MUSIC]"
        {
            continue;
        }
        // Remove inline [BLANK_AUDIO] artifacts if any
        let cleaned = trimmed
            .replace("[BLANK_AUDIO]", "")
            .replace("[blank_audio]", "")
            .trim()
            .to_string();
        if !cleaned.is_empty() {
            lines.push(cleaned);
        }
    }
    let joined = lines.join(" ");
    let collapsed = joined.split_whitespace().collect::<Vec<_>>().join(" ");
    normalize_persian_preserve_zwnj(&collapsed)
}

/// Builds a sanitized `whisper-cli` command with isolated DLL/dylib library resolution,
/// flash attention (`-fa`) enabled by default, and UTF-8 `-otxt -of` file output
/// (immune to Windows console codepage corruption on Persian).
pub fn build_whisper_command(
    bin_path: &Path,
    model_path: &Path,
    wav_path: &Path,
    output_prefix: Option<&Path>,
    language: &str,
    threads: usize,
) -> Command {
    build_whisper_command_with_options(
        bin_path,
        model_path,
        wav_path,
        output_prefix,
        language,
        threads,
        true,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_whisper_command_with_options(
    bin_path: &Path,
    model_path: &Path,
    wav_path: &Path,
    output_prefix: Option<&Path>,
    language: &str,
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
    let safe_wav = to_short_path_if_non_ascii(wav_path);
    let lang = normalize_whisper_language(language);

    cmd.arg("-m")
        .arg(safe_model)
        .arg("-f")
        .arg(safe_wav)
        .arg("-l")
        .arg(lang)
        .arg("-nt")
        .arg("-np")
        .arg("-t")
        .arg(threads.clamp(1, 16).to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    if flash_attn {
        cmd.arg("-fa");
    }
    if !use_gpu {
        cmd.arg("-ng");
    }

    if let Some(prefix) = output_prefix {
        cmd.arg("-otxt")
            .arg("-of")
            .arg(to_short_path_if_non_ascii(prefix));
    }

    configure_hidden_command(&mut cmd);

    cmd
}

struct TempFileGuard(PathBuf);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Runs isolated `whisper-cli` offline on a decoded PCM16 WAV buffer with Job Object cleanup,
/// flash attention (`-fa`) with automatic flag fallback, GPU->CPU (`-ng`) fallback,
/// and UTF-8 `.txt` output so Persian transcription is never mangled by Windows console codepages.
pub async fn run_whisper_transcription(
    bin_path: &Path,
    model_path: &Path,
    model_id: &str,
    wav_bytes: &[u8],
    language: &str,
) -> Result<SttTranscriptionResult, AppError> {
    let started = Instant::now();
    let run_id = Uuid::new_v4();
    let tmp_wav = std::env::temp_dir().join(format!("fyby-stt-{run_id}.wav"));
    let out_prefix = std::env::temp_dir().join(format!("fyby-stt-{run_id}-out"));
    let out_txt = PathBuf::from(format!("{}.txt", out_prefix.to_string_lossy()));

    tokio::fs::write(&tmp_wav, wav_bytes).await?;
    let _wav_guard = TempFileGuard(tmp_wav.clone());
    let _txt_guard = TempFileGuard(out_txt.clone());

    let threads = default_whisper_threads();
    let mut flash_attn = true;
    let mut use_gpu = true;

    let output = loop {
        let mut cmd = build_whisper_command_with_options(
            bin_path,
            model_path,
            &tmp_wav,
            Some(&out_prefix),
            language,
            threads,
            flash_attn,
            use_gpu,
        );
        let child = cmd
            .spawn()
            .map_err(|e| AppError::Io(format!("اجرای موتور whisper-cli ناموفق بود: {e}")))?;
        let _job = JobGuard::new()
            .ok()
            .and_then(|guard| guard.assign_child(&child).ok().map(|()| guard));

        let output = tokio::time::timeout(Duration::from_secs(90), child.wait_with_output())
            .await
            .map_err(|_| {
                AppError::Provider("تبدیل گفتار به متن بیش از ۹۰ ثانیه طول کشید و متوقف شد.".into())
            })?
            .map_err(|e| AppError::Io(format!("اجرای موتور whisper-cli ناموفق بود: {e}")))?;

        if output.status.success() {
            break output;
        }

        let stderr = String::from_utf8_lossy(&output.stderr);
        if flash_attn && is_flash_attn_unsupported_error(&stderr) {
            tracing::warn!(
                bin = %bin_path.display(),
                "whisper-cli rejected -fa; retrying without flash attention"
            );
            flash_attn = false;
            continue;
        }
        if use_gpu && is_gpu_init_failure(&stderr) {
            tracing::warn!(
                bin = %bin_path.display(),
                "whisper-cli GPU execution failed; retrying on CPU (-ng)"
            );
            use_gpu = false;
            continue;
        }

        let snippet: String = stderr.trim().chars().take(240).collect();
        return Err(AppError::Provider(format!(
            "موتور whisper.cpp با خطا متوقف شد: {snippet}"
        )));
    };

    // Prefer pure UTF-8 `-otxt` output file; fallback to stdout if absent
    let raw_text = match tokio::fs::read_to_string(&out_txt).await {
        Ok(file_text) if !file_text.trim().is_empty() => file_text,
        _ => String::from_utf8_lossy(&output.stdout).into_owned(),
    };
    let text = clean_whisper_transcript(&raw_text);

    Ok(SttTranscriptionResult {
        text,
        language: language.to_string(),
        model_id: model_id.to_string(),
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// Extracts downloaded `whisper-bin-x64.zip` safely into `paths.whisper_dir()` with Zip-Slip guard.
pub fn extract_whisper_zip_to_dir(zip_path: &Path, target_dir: &Path) -> Result<usize, AppError> {
    std::fs::create_dir_all(target_dir)?;
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| AppError::Io(format!("بایگانی whisper.cpp نامعتبر است: {e}")))?;

    let mut extracted = 0usize;
    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| AppError::Io(format!("خطا در خواندن فایل ZIP: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let Some(enclosed) = entry.enclosed_name() else {
            continue;
        };
        let Some(file_name) = enclosed.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = file_name.to_ascii_lowercase();
        let is_runtime_file = lower == "whisper-server.exe"
            || lower == "whisper-cli.exe"
            || lower == "whisper.dll"
            || (lower.starts_with("ggml") && lower.ends_with(".dll"))
            || lower.ends_with(".dylib")
            || lower.ends_with(".so")
            || lower == "whisper-server"
            || lower == "whisper-cli"
            || lower == "whisper";
        if !is_runtime_file {
            continue;
        }

        let dest = target_dir.join(file_name);
        let mut out_file = std::fs::File::create(&dest)?;
        std::io::copy(&mut entry, &mut out_file)?;
        extracted += 1;
    }

    if extracted == 0 {
        return Err(AppError::Io(
            "فایل اجرایی whisper-server یا whisper-cli در بسته دانلودشده یافت نشد.".into(),
        ));
    }
    Ok(extracted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_riff_wave_and_rejects_invalid_audio() {
        let mut wav = vec![0u8; 64];
        wav[0..4].copy_from_slice(b"RIFF");
        wav[8..12].copy_from_slice(b"WAVE");
        let b64 = base64::engine::general_purpose::STANDARD.encode(&wav);
        let decoded = decode_stt_wav_base64(&format!("data:audio/wav;base64,{b64}")).unwrap();
        assert_eq!(decoded.len(), 64);

        assert!(decode_stt_wav_base64("not-a-wav").is_err());
        let bad_hdr = base64::engine::general_purpose::STANDARD.encode(vec![1u8; 64]);
        assert!(decode_stt_wav_base64(&bad_hdr).is_err());
    }

    #[test]
    fn cleans_whisper_blank_audio_and_normalizes_persian() {
        let raw = "  [BLANK_AUDIO]\n  سلام دنيا، كتاب‌هاي خوبي مي‌خوانم  \n(music)\n";
        let cleaned = clean_whisper_transcript(raw);
        assert_eq!(cleaned, "سلام دنیا، کتاب‌های خوبی می‌خوانم");
    }

    #[test]
    fn builds_whisper_cli_command_with_expected_flags() {
        let cmd = build_whisper_command(
            Path::new("whisper-cli.exe"),
            Path::new("ggml-large-v3-turbo-q5_0.bin"),
            Path::new("sample.wav"),
            Some(Path::new("out-prefix")),
            "fa",
            4,
        );
        let args: Vec<String> = cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(args.contains(&"-m".to_string()));
        assert!(args.contains(&"-l".to_string()));
        assert!(args.contains(&"fa".to_string()));
        assert!(args.contains(&"-nt".to_string()));
        assert!(args.contains(&"-np".to_string()));
        assert!(args.contains(&"-fa".to_string()));
        assert!(args.contains(&"-otxt".to_string()));
        assert!(args.contains(&"-of".to_string()));
    }

    #[test]
    fn whisper_binary_names_include_both_server_and_cli() {
        let names = whisper_binary_names();
        #[cfg(target_os = "windows")]
        {
            assert!(names.contains(&"whisper-server.exe"));
            assert!(names.contains(&"whisper-cli.exe"));
        }
        #[cfg(not(target_os = "windows"))]
        {
            assert!(names.contains(&"whisper-server"));
            assert!(names.contains(&"whisper-cli"));
        }
        assert!(is_whisper_server_binary(Path::new("/bin/whisper-server")));
        assert!(is_whisper_server_binary(Path::new("whisper-server.exe")));
        assert!(!is_whisper_server_binary(Path::new("/bin/whisper-cli")));
    }

    #[test]
    fn detects_flash_attn_and_gpu_fallback_errors() {
        assert!(is_flash_attn_unsupported_error(
            "error: unknown argument: -fa"
        ));
        assert!(!is_flash_attn_unsupported_error("failed to load model"));
        assert!(is_gpu_init_failure(
            "ggml_vulkan: failed to initialize Vulkan device"
        ));
        assert!(is_gpu_init_failure(
            "ggml_metal_init: error: failed to allocate Metal buffer"
        ));
        assert!(is_gpu_init_failure(
            "CUDA error: no CUDA-capable device is detected"
        ));
        assert!(!is_gpu_init_failure("invalid wav header"));
        assert!(!is_gpu_init_failure(
            "whisper_init_from_file_with_params_no_state: failed to open '/tmp/bad.bin'"
        ));
        assert!(!is_gpu_init_failure(
            "error: invalid model file (bad magic)"
        ));
    }
}
