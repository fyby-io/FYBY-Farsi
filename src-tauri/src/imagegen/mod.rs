pub mod server;
pub use server::{ImageServerError, ImageServerLaunchConfig, ImageSidecarManager};

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Instant;

use chrono::Utc;
use rand::Rng;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::error::{describe_windows_exit_code, AppError};
use crate::hardware::{
    effective_compute_cores, validated_performance_cores, GpuVendor, HardwareProfile,
};
use crate::models::downloader::{
    download_file_resumable_with_options, DownloadOptions, DownloadProgressEvent,
};
use crate::paths::{
    atomic_write_sync, remove_file_with_retry, to_short_path_if_non_ascii, AppPaths,
};
use crate::sidecar::job_object::{configure_hidden_command, JobGuard};

pub const SD_CPP_RELEASE_TAG: &str = "master-1163-0915ceb";
pub const SD_CPP_COMMIT_SHORT: &str = "0915ceb";

const SHARED_TEXT_ENCODER_FILENAME: &str = "Qwen3-4B-Instruct-2507-Q4_K_M.gguf";
const SHARED_TEXT_ENCODER_URL: &str = "https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF/resolve/main/Qwen3-4B-Instruct-2507-Q4_K_M.gguf";
const SHARED_TEXT_ENCODER_BYTES: u64 = 2_497_315_000;

const SHARED_VAE_FILENAME: &str = "ae.safetensors";
const SHARED_VAE_URL: &str =
    "https://huggingface.co/Comfy-Org/z_image_turbo/resolve/main/split_files/vae/ae.safetensors";
const SHARED_VAE_BYTES: u64 = 335_304_388;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageEnginePackSpec {
    pub id: String,
    pub release_tag: String,
    pub backend: String, // "cuda" | "vulkan" | "metal" | "cpu"
    pub label_en: String,
    pub label_fa: String,
    pub download_url: String,
    pub approx_size_mb: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageModelSpec {
    pub id: String,
    pub name: String,
    pub display_name_fa: String,
    pub family: String,
    pub quantization: String,
    pub license: String,
    pub description_fa: String,
    pub description_en: String,
    pub diffusion_filename: String,
    pub diffusion_url: String,
    pub diffusion_bytes: u64,
    pub text_encoder_filename: String,
    pub text_encoder_url: String,
    pub text_encoder_bytes: u64,
    pub vae_filename: String,
    pub vae_url: String,
    pub vae_bytes: u64,
    pub total_bytes: u64,
    pub remaining_download_bytes: u64,
    pub min_vram_mb: u64,
    pub recommended_vram_mb: u64,
    pub default_steps: u32,
    pub default_cfg_scale: f32,
    pub default_width: u32,
    pub default_height: u32,
    pub recommended: bool,
    pub diffusion_installed: bool,
    pub shared_components_installed: bool,
    pub installed: bool,
    pub local_diffusion_path: Option<String>,
    pub local_text_encoder_path: Option<String>,
    pub local_vae_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageGenOptimizationPlan {
    pub backend: String, // "metal" | "vulkan" | "cuda" | "cpu"
    pub recommended_model_id: String,
    pub diffusion_fa: bool,
    pub offload_to_cpu: bool,
    pub clip_on_cpu: bool,
    pub vae_tiling: bool,
    pub auto_unload_llm: bool,
    pub threads: u32,
    pub default_width: u32,
    pub default_height: u32,
    pub summary_fa: String,
    pub summary_en: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageGenRuntimeStatus {
    pub binary_found: bool,
    pub binary_path: Option<String>,
    pub engine_name: String,
    pub engine_release: Option<String>,
    pub engine_backend: String,
    pub sd_dir: String,
    pub image_models_dir: String,
    pub images_dir: String,
    pub engine_pack: Option<ImageEnginePackSpec>,
    pub optimization: ImageGenOptimizationPlan,
    pub models: Vec<ImageModelSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageGenProgressEvent {
    pub job_id: String,
    pub stage: String, // "unloading_llm" | "loading" | "encoding" | "sampling" | "decoding" | "saving" | "completed" | "cancelled"
    pub current_step: u32,
    pub total_steps: u32,
    pub percent: f64,
    pub message_fa: String,
    pub message_en: String,
    pub unloaded_llm_for_vram: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateImageRequest {
    pub prompt: String,
    pub enhanced_prompt: Option<String>,
    pub negative_prompt: Option<String>,
    pub style_preset: Option<String>,
    pub model_id: String,
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub cfg_scale: f32,
    pub seed: i64,
    pub offload_to_cpu: Option<bool>,
    pub clip_on_cpu: Option<bool>,
    pub vae_tiling: Option<bool>,
    pub diffusion_fa: Option<bool>,
    pub auto_unload_llm: Option<bool>,
    pub binary_override: Option<String>,
    pub custom_diffusion_path: Option<String>,
    pub custom_vae_path: Option<String>,
    pub custom_llm_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledSdManifest {
    pub pack_id: String,
    pub release_tag: String,
    pub backend: String,
    pub binary_name: String,
    pub installed_at: String,
}

pub fn sd_binary_names() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["sd-cli.exe", "sd.exe"]
    }
    #[cfg(not(windows))]
    {
        &["sd-cli", "sd"]
    }
}

pub fn sd_server_binary_names() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["sd-server.exe"]
    }
    #[cfg(not(windows))]
    {
        &["sd-server"]
    }
}

pub fn shared_components_dir(paths: &AppPaths) -> PathBuf {
    paths.image_models_dir().join("shared")
}

pub fn recommended_engine_pack(hw: &HardwareProfile) -> Option<ImageEnginePackSpec> {
    // macOS arm64 bundles static Metal `sd-cli` + `sd-server` (minos 13.3) directly inside the DMG,
    // and upstream stable-diffusion.cpp macOS zips target macOS 26.0 (crashing on macOS 13-15),
    // so do not offer an upstream macOS auto-download pack.
    // On Windows, always recommend the self-contained Vulkan GPU+CPU pack (never the upstream
    // CUDA 12.8 zip which omits cudart/cublas DLLs and crashes with STATUS_DLL_NOT_FOUND).
    if hw.os == "windows" {
        let has_vulkan_gpu = hw
            .primary_gpu
            .as_ref()
            .is_some_and(|g| g.vram_total_mb >= 2048);
        if has_vulkan_gpu {
            return Some(ImageEnginePackSpec {
                id: "sd-cpp-win-vulkan-x64".to_string(),
                release_tag: SD_CPP_RELEASE_TAG.to_string(),
                backend: "vulkan".to_string(),
                label_en: "stable-diffusion.cpp (Windows Vulkan GPU + CPU)".to_string(),
                label_fa: "موتور تصویر stable-diffusion.cpp (ویندوز Vulkan GPU + CPU)".to_string(),
                download_url: format!(
                    "https://github.com/leejet/stable-diffusion.cpp/releases/download/{SD_CPP_RELEASE_TAG}/sd-master-{SD_CPP_COMMIT_SHORT}-bin-win-vulkan-x64.zip"
                ),
                approx_size_mb: 30,
            });
        }
        return Some(ImageEnginePackSpec {
            id: "sd-cpp-win-cpu-x64".to_string(),
            release_tag: SD_CPP_RELEASE_TAG.to_string(),
            backend: "cpu".to_string(),
            label_en: "stable-diffusion.cpp (Windows CPU x64)".to_string(),
            label_fa: "موتور تصویر stable-diffusion.cpp (ویندوز CPU)".to_string(),
            download_url: format!(
                "https://github.com/leejet/stable-diffusion.cpp/releases/download/{SD_CPP_RELEASE_TAG}/sd-master-{SD_CPP_COMMIT_SHORT}-bin-win-cpu-x64.zip"
            ),
            approx_size_mb: 19,
        });
    }

    None
}

/// Computes cross-platform hardware-optimized `sd-cli` memory and threading defaults
/// for Z-Image-Turbo across Windows (CUDA/Vulkan/CPU) and macOS (Apple Silicon Metal / Intel CPU).
pub fn recommend_image_gen_plan(hw: &HardwareProfile) -> ImageGenOptimizationPlan {
    let compute_cores = effective_compute_cores(hw.cpu_cores_physical, hw.cpu_cores_performance);
    let threads =
        if validated_performance_cores(hw.cpu_cores_physical, hw.cpu_cores_performance).is_some() {
            compute_cores.clamp(1, 12) as u32
        } else {
            compute_cores.saturating_sub(1).clamp(2, 12) as u32
        };
    let is_apple_metal = hw.os == "macos"
        && (hw.recommended_backend == "metal"
            || hw
                .primary_gpu
                .as_ref()
                .is_some_and(|g| g.vendor == GpuVendor::Apple));

    if is_apple_metal {
        if hw.ram_total_mb >= 24_576 {
            return ImageGenOptimizationPlan {
                backend: "metal".to_string(),
                recommended_model_id: "z-image-turbo-q6_k".to_string(),
                diffusion_fa: true,
                offload_to_cpu: false,
                clip_on_cpu: false,
                vae_tiling: false,
                auto_unload_llm: false,
                threads,
                default_width: 1024,
                default_height: 1024,
                summary_fa: "Apple Silicon با حافظه یکپارچه بالا شناسایی شد — اجرای کامل Z-Image-Turbo روی Metal با Flash Attention.".to_string(),
                summary_en: "High-memory Apple Silicon detected — full Metal acceleration with Flash Attention enabled.".to_string(),
            };
        }
        if hw.ram_total_mb >= 16_384 {
            return ImageGenOptimizationPlan {
                backend: "metal".to_string(),
                recommended_model_id: "z-image-turbo-q4_0".to_string(),
                diffusion_fa: true,
                offload_to_cpu: false,
                clip_on_cpu: false,
                vae_tiling: true,
                auto_unload_llm: true,
                threads,
                default_width: 1024,
                default_height: 1024,
                summary_fa: "Apple Silicon ۱۶ گیگابایتی — اجرای سریع Z-Image-Turbo Q4_0 روی Metal با VAE Tiling و مدیریت خودکار حافظه چت.".to_string(),
                summary_en: "16 GB Apple Silicon — Z-Image-Turbo Q4_0 on Metal with VAE tiling and automatic LLM memory handoff.".to_string(),
            };
        }
        return ImageGenOptimizationPlan {
            backend: "metal".to_string(),
            recommended_model_id: "z-image-turbo-q3_k".to_string(),
            diffusion_fa: true,
            offload_to_cpu: true,
            clip_on_cpu: true,
            vae_tiling: true,
            auto_unload_llm: true,
            threads,
            default_width: 768,
            default_height: 768,
            summary_fa: "حافظه محدود مک — حالت بهینه Q3_K با VAE Tiling و ابعاد ۷۶۸×۷۶۸ برای پایداری کامل.".to_string(),
            summary_en: "Compact macOS memory profile — Z-Image-Turbo Q3_K with CPU offload, VAE tiling, and 768×768 default.".to_string(),
        };
    }

    let vram_mb = hw
        .primary_gpu
        .as_ref()
        .map(|g| g.vram_total_mb)
        .unwrap_or(0);
    let backend = if vram_mb >= 2048 {
        if hw.recommended_backend == "cuda" {
            "vulkan".to_string()
        } else {
            hw.recommended_backend.clone()
        }
    } else {
        "cpu".to_string()
    };

    if vram_mb >= 12_288 {
        ImageGenOptimizationPlan {
            backend,
            recommended_model_id: "z-image-turbo-q6_k".to_string(),
            diffusion_fa: true,
            offload_to_cpu: false,
            clip_on_cpu: false,
            vae_tiling: false,
            auto_unload_llm: vram_mb < 16_384,
            threads,
            default_width: 1024,
            default_height: 1024,
            summary_fa: format!(
                "کارت گرافیک پرظرفیت ({:.0} GB VRAM) — اجرای مستقیم Z-Image-Turbo با شتاب کامل GPU و Flash Attention.",
                vram_mb as f64 / 1024.0
            ),
            summary_en: format!(
                "High-VRAM GPU ({:.0} GB) — direct GPU execution for Z-Image-Turbo with Flash Attention.",
                vram_mb as f64 / 1024.0
            ),
        }
    } else if vram_mb >= 7_500 {
        ImageGenOptimizationPlan {
            backend,
            recommended_model_id: "z-image-turbo-q4_0".to_string(),
            diffusion_fa: true,
            offload_to_cpu: true,
            clip_on_cpu: true,
            vae_tiling: true,
            auto_unload_llm: true,
            threads,
            default_width: 1024,
            default_height: 1024,
            summary_fa: format!(
                "کارت گرافیک میان‌رده ({:.0} GB VRAM) — نسخه پیشنهادی Z-Image-Turbo Q4_0 با انتقال لایه‌های کمکی به RAM، VAE Tiling و آزادسازی خودکار VRAM.",
                vram_mb as f64 / 1024.0
            ),
            summary_en: format!(
                "Mid-VRAM GPU ({:.0} GB) — Z-Image-Turbo Q4_0 with CPU offload, VAE tiling, and automatic LLM VRAM handoff.",
                vram_mb as f64 / 1024.0
            ),
        }
    } else if vram_mb >= 3_500 {
        ImageGenOptimizationPlan {
            backend,
            recommended_model_id: "z-image-turbo-q3_k".to_string(),
            diffusion_fa: true,
            offload_to_cpu: true,
            clip_on_cpu: true,
            vae_tiling: true,
            auto_unload_llm: true,
            threads,
            default_width: 768,
            default_height: 768,
            summary_fa: format!(
                "کارت گرافیک سبک ({:.0} GB VRAM) — نسخه کم‌حجم Z-Image-Turbo Q3_K با CPU Offload و ابعاد ۷۶۸×۷۶۸ بدون خطای کمبود حافظه.",
                vram_mb as f64 / 1024.0
            ),
            summary_en: format!(
                "Entry GPU ({:.0} GB VRAM) — compact Z-Image-Turbo Q3_K with CPU offload, VAE tiling, and 768×768 default.",
                vram_mb as f64 / 1024.0
            ),
        }
    } else {
        ImageGenOptimizationPlan {
            backend: "cpu".to_string(),
            recommended_model_id: "z-image-turbo-q3_k".to_string(),
            diffusion_fa: true,
            offload_to_cpu: true,
            clip_on_cpu: true,
            vae_tiling: true,
            auto_unload_llm: true,
            threads,
            default_width: 512,
            default_height: 512,
            summary_fa: "حالت پردازنده (CPU) — نسخه سبک Z-Image-Turbo Q3_K با ابعاد ۵۱۲×۵۱۲ برای تولید آفلاین بدون کارت گرافیک مجزا.".to_string(),
            summary_en: "CPU fallback mode — compact Z-Image-Turbo Q3_K at 512×512 for offline generation without discrete GPU.".to_string(),
        }
    }
}

pub fn curated_image_models(paths: &AppPaths, recommended_id: &str) -> Vec<ImageModelSpec> {
    let models_dir = paths.image_models_dir();
    let shared_dir = shared_components_dir(paths);
    let llm_path = shared_dir.join(SHARED_TEXT_ENCODER_FILENAME);
    let vae_path = shared_dir.join(SHARED_VAE_FILENAME);
    let llm_exists = llm_path.is_file();
    let vae_exists = vae_path.is_file();
    let shared_installed = llm_exists && vae_exists;

    let raw_specs = [
        (
            "z-image-turbo-q4_0",
            "Z-Image-Turbo (Q4_0)",
            "Z-Image-Turbo متعادل (Q4_0)",
            "Q4_0",
            "گزینه اول پیشنهادی — تولید تصاویر بسیار باکیفیت و فوتورئالیستیک تنها در ۸ گام؛ سازگار با کارت‌های ۸ گیگابایتی و اپل سیلیکون.",
            "Primary choice — crisp photorealistic & artistic output in just 8 steps; balanced for 8 GB+ GPUs and Apple Silicon.",
            "z_image_turbo-Q4_0.gguf",
            "https://huggingface.co/leejet/Z-Image-Turbo-GGUF/resolve/main/z_image_turbo-Q4_0.gguf",
            3_683_332_000u64,
            6144u64,
            8192u64,
        ),
        (
            "z-image-turbo-q3_k",
            "Z-Image-Turbo (Q3_K)",
            "Z-Image-Turbo سبک (Q3_K)",
            "Q3_K",
            "نسخه کم‌حجم برای لپ‌تاپ‌ها و کارت‌های ۶ گیگابایتی یا حافظه محدود — سریع و پایدار با حفظ کیفیت بالا.",
            "Compact quantization for 6 GB GPUs, laptops, and tighter unified memory while keeping crisp 8-step results.",
            "z_image_turbo-Q3_K.gguf",
            "https://huggingface.co/leejet/Z-Image-Turbo-GGUF/resolve/main/z_image_turbo-Q3_K.gguf",
            3_143_530_000u64,
            4096u64,
            6144u64,
        ),
        (
            "z-image-turbo-q6_k",
            "Z-Image-Turbo (Q6_K)",
            "Z-Image-Turbo استودیویی (Q6_K)",
            "Q6_K",
            "حداکثر جزئیات بافت، نورپردازی و تایپوگرافی برای کارت‌های ۱۲ گیگابایت به بالا یا مک‌های ۲۴ گیگابایتی.",
            "Maximum fidelity for textures, lighting, and fine detail on 12 GB+ GPUs or 24 GB+ Apple Silicon.",
            "z_image_turbo-Q6_K.gguf",
            "https://huggingface.co/leejet/Z-Image-Turbo-GGUF/resolve/main/z_image_turbo-Q6_K.gguf",
            5_263_210_000u64,
            8192u64,
            12288u64,
        ),
    ];

    raw_specs
        .into_iter()
        .map(
            |(
                id,
                name,
                display_name_fa,
                quant,
                desc_fa,
                desc_en,
                diff_file,
                diff_url,
                diff_bytes,
                min_vram_mb,
                recommended_vram_mb,
            )| {
                let diff_path = models_dir.join(diff_file);
                let diff_installed = diff_path.is_file();
                let installed = diff_installed && shared_installed;
                let total_bytes = diff_bytes + SHARED_TEXT_ENCODER_BYTES + SHARED_VAE_BYTES;
                let mut remaining = 0u64;
                if !diff_installed {
                    remaining += diff_bytes;
                }
                if !llm_exists {
                    remaining += SHARED_TEXT_ENCODER_BYTES;
                }
                if !vae_exists {
                    remaining += SHARED_VAE_BYTES;
                }

                ImageModelSpec {
                    id: id.to_string(),
                    name: name.to_string(),
                    display_name_fa: display_name_fa.to_string(),
                    family: "Z-Image-Turbo (S3-DiT 6B)".to_string(),
                    quantization: quant.to_string(),
                    license: "Apache 2.0".to_string(),
                    description_fa: desc_fa.to_string(),
                    description_en: desc_en.to_string(),
                    diffusion_filename: diff_file.to_string(),
                    diffusion_url: diff_url.to_string(),
                    diffusion_bytes: diff_bytes,
                    text_encoder_filename: SHARED_TEXT_ENCODER_FILENAME.to_string(),
                    text_encoder_url: SHARED_TEXT_ENCODER_URL.to_string(),
                    text_encoder_bytes: SHARED_TEXT_ENCODER_BYTES,
                    vae_filename: SHARED_VAE_FILENAME.to_string(),
                    vae_url: SHARED_VAE_URL.to_string(),
                    vae_bytes: SHARED_VAE_BYTES,
                    total_bytes,
                    remaining_download_bytes: remaining,
                    min_vram_mb,
                    recommended_vram_mb,
                    default_steps: 8,
                    default_cfg_scale: 1.0,
                    default_width: 1024,
                    default_height: 1024,
                    recommended: id == recommended_id,
                    diffusion_installed: diff_installed,
                    shared_components_installed: shared_installed,
                    installed,
                    local_diffusion_path: diff_installed
                        .then(|| diff_path.to_string_lossy().to_string()),
                    local_text_encoder_path: llm_exists
                        .then(|| llm_path.to_string_lossy().to_string()),
                    local_vae_path: vae_exists.then(|| vae_path.to_string_lossy().to_string()),
                }
            },
        )
        .collect()
}

pub fn load_installed_sd_manifest(paths: &AppPaths) -> Option<InstalledSdManifest> {
    let raw = std::fs::read_to_string(paths.sd_dir().join("manifest.json")).ok()?;
    serde_json::from_str(&raw).ok()
}

fn detect_installed_sd_backend(bin_path: Option<&Path>, fallback_backend: &str) -> String {
    if let Some(bin_dir) = bin_path.and_then(Path::parent) {
        if let Ok(entries) = std::fs::read_dir(bin_dir) {
            let mut has_cuda = false;
            let mut has_vulkan = false;
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    let lower = name.to_ascii_lowercase();
                    if lower.starts_with("ggml-cuda")
                        || lower.starts_with("libggml-cuda")
                        || lower.starts_with("cudart64")
                    {
                        has_cuda = true;
                    } else if lower.starts_with("ggml-vulkan")
                        || lower.starts_with("libggml-vulkan")
                    {
                        has_vulkan = true;
                    }
                }
            }
            if has_cuda {
                return "cuda".to_string();
            }
            if has_vulkan {
                return "vulkan".to_string();
            }
        }
    }
    fallback_backend.to_string()
}

pub fn runtime_status(
    paths: &AppPaths,
    hw: &HardwareProfile,
    binary_override: Option<&Path>,
) -> ImageGenRuntimeStatus {
    let cli_bin = paths.find_image_binary(sd_binary_names(), binary_override);
    let server_bin = if binary_override.is_none() {
        paths.find_image_binary(sd_server_binary_names(), None)
    } else {
        None
    };
    let bin = cli_bin.or_else(|| server_bin.clone());
    let engine_name = if server_bin.is_some() {
        "stable-diffusion.cpp (sd-server)".to_string()
    } else {
        "stable-diffusion.cpp (sd-cli)".to_string()
    };
    let manifest = load_installed_sd_manifest(paths);
    let optimization = recommend_image_gen_plan(hw);
    let models = curated_image_models(paths, &optimization.recommended_model_id);
    let engine_pack = recommended_engine_pack(hw);

    let engine_backend = manifest
        .as_ref()
        .map(|m| m.backend.clone())
        .unwrap_or_else(|| detect_installed_sd_backend(bin.as_deref(), &optimization.backend));

    ImageGenRuntimeStatus {
        binary_found: bin.is_some(),
        binary_path: bin.map(|p| p.to_string_lossy().to_string()),
        engine_name,
        engine_release: manifest.map(|m| m.release_tag),
        engine_backend,
        sd_dir: paths.sd_dir().to_string_lossy().to_string(),
        image_models_dir: paths.image_models_dir().to_string_lossy().to_string(),
        images_dir: paths.images_dir().to_string_lossy().to_string(),
        engine_pack,
        optimization,
        models,
    }
}

/// Downloads and safely extracts the platform-appropriate `stable-diffusion.cpp` release zip
/// (`sd-cli` + companion DLLs/dylibs) into the isolated `backends/sd/` directory.
pub async fn install_image_engine_pack<F>(
    client: &Client,
    paths: &AppPaths,
    pack: &ImageEnginePackSpec,
    cancel: CancellationToken,
    mut on_progress: F,
) -> Result<InstalledSdManifest, AppError>
where
    F: FnMut(DownloadProgressEvent) + Send,
{
    let sd_dir = paths.sd_dir();
    tokio::fs::create_dir_all(&sd_dir).await?;
    let archive_path = sd_dir.join(format!("{}.zip", pack.id));
    let dl_id = "image-engine-pack";

    download_file_resumable_with_options(
        client,
        dl_id,
        &pack.download_url,
        &archive_path,
        DownloadOptions {
            expected_size_bytes: Some((pack.approx_size_mb as u64) * 1024 * 1024),
            ..Default::default()
        },
        cancel.clone(),
        &mut on_progress,
    )
    .await?;

    if cancel.is_cancelled() {
        let _ = remove_file_with_retry(&archive_path).await;
        return Err(AppError::Cancelled);
    }

    on_progress(DownloadProgressEvent {
        download_id: dl_id.to_string(),
        filename: format!("{}.zip", pack.id),
        stage: "verifying".to_string(),
        downloaded_bytes: 1,
        total_bytes: Some(1),
        percent: 99.0,
        speed_bytes_per_sec: 0.0,
        eta_seconds: Some(1),
    });

    let extract_archive = archive_path.clone();
    let extract_dest = sd_dir.clone();
    let binary_name =
        tokio::task::spawn_blocking(move || extract_sd_zip_safely(&extract_archive, &extract_dest))
            .await
            .map_err(|e| AppError::Io(format!("Extraction task failed: {e}")))??;

    let _ = remove_file_with_retry(&archive_path).await;

    let manifest = InstalledSdManifest {
        pack_id: pack.id.clone(),
        release_tag: pack.release_tag.clone(),
        backend: pack.backend.clone(),
        binary_name,
        installed_at: Utc::now().to_rfc3339(),
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    atomic_write_sync(&sd_dir.join("manifest.json"), &manifest_bytes)?;

    on_progress(DownloadProgressEvent {
        download_id: dl_id.to_string(),
        filename: manifest.binary_name.clone(),
        stage: "completed".to_string(),
        downloaded_bytes: 1,
        total_bytes: Some(1),
        percent: 100.0,
        speed_bytes_per_sec: 0.0,
        eta_seconds: Some(0),
    });

    Ok(manifest)
}

fn extract_sd_zip_safely(zip_path: &Path, dest_dir: &Path) -> Result<String, AppError> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| {
        AppError::DownloadFailed(format!("بسته فشرده موتور تصویر نامعتبر است: {e}"))
    })?;

    let expected_cli_bins = sd_binary_names();
    let expected_server_bins = sd_server_binary_names();
    let mut found_cli_binary: Option<String> = None;
    let mut found_server_binary: Option<String> = None;

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| AppError::Io(format!("ZIP read error: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let Some(enclosed) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let Some(fname) = enclosed.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = fname.to_ascii_lowercase();
        let is_cli_binary = expected_cli_bins
            .iter()
            .any(|b| b.eq_ignore_ascii_case(fname));
        let is_server_binary = expected_server_bins
            .iter()
            .any(|b| b.eq_ignore_ascii_case(fname));
        let is_binary = is_cli_binary || is_server_binary;
        let is_runtime_lib = lower.ends_with(".dll")
            || lower.ends_with(".dylib")
            || lower.ends_with(".so")
            || lower.contains(".so.")
            || lower.ends_with(".metal");

        if !is_binary && !is_runtime_lib {
            continue;
        }

        let out_path = dest_dir.join(fname);
        let mut buf = Vec::with_capacity(entry.size().min(64 * 1024 * 1024) as usize);
        entry.read_to_end(&mut buf)?;
        atomic_write_sync(&out_path, &buf)?;

        #[cfg(unix)]
        if is_binary {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(0o755));
        }

        if is_cli_binary {
            found_cli_binary = Some(fname.to_string());
        } else if is_server_binary {
            found_server_binary = Some(fname.to_string());
        }
    }

    found_cli_binary.or(found_server_binary).ok_or_else(|| {
        AppError::DownloadFailed("فایل اجرایی sd-cli درون آرشیو دانلودشده یافت نشد.".to_string())
    })
}

/// Downloads all missing files for a curated Z-Image-Turbo pack (diffusion GGUF + shared
/// Qwen3-4B text encoder + shared `ae.safetensors` VAE) with combined progress reporting.
#[allow(clippy::too_many_arguments)]
pub async fn download_image_model_pack<F>(
    client: &Client,
    paths: &AppPaths,
    hw: &HardwareProfile,
    model_id: &str,
    hf_token: Option<String>,
    hf_mirror: Option<String>,
    cancel: CancellationToken,
    mut on_progress: F,
) -> Result<ImageModelSpec, AppError>
where
    F: FnMut(DownloadProgressEvent) + Send,
{
    let plan = recommend_image_gen_plan(hw);
    let spec = curated_image_models(paths, &plan.recommended_model_id)
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| AppError::ImageModelNotInstalled(model_id.to_string()))?;

    let shared_dir = shared_components_dir(paths);
    tokio::fs::create_dir_all(&shared_dir).await?;
    tokio::fs::create_dir_all(paths.image_models_dir()).await?;

    let components: Vec<(String, String, PathBuf, u64)> = vec![
        (
            spec.vae_filename.clone(),
            spec.vae_url.clone(),
            shared_dir.join(&spec.vae_filename),
            spec.vae_bytes,
        ),
        (
            spec.text_encoder_filename.clone(),
            spec.text_encoder_url.clone(),
            shared_dir.join(&spec.text_encoder_filename),
            spec.text_encoder_bytes,
        ),
        (
            spec.diffusion_filename.clone(),
            spec.diffusion_url.clone(),
            paths.image_models_dir().join(&spec.diffusion_filename),
            spec.diffusion_bytes,
        ),
    ];

    let pending: Vec<(String, String, PathBuf, u64)> = components
        .into_iter()
        .filter(|(_, _, dest, _)| !dest.is_file())
        .collect();

    let total_pack_bytes: u64 = pending.iter().map(|(_, _, _, sz)| *sz).sum();
    let dl_id = format!("img-{model_id}");
    let mut completed_prefix_bytes: u64 = 0;

    for (filename, url, dest, est_size) in pending {
        if cancel.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let mut last_file_total = est_size;
        download_file_resumable_with_options(
            client,
            &dl_id,
            &url,
            &dest,
            DownloadOptions {
                expected_size_bytes: Some(est_size),
                hf_token: hf_token.clone(),
                hf_mirror: hf_mirror.clone(),
                expected_sha256: None,
            },
            cancel.clone(),
            |ev| {
                let file_total = ev.total_bytes.unwrap_or(est_size);
                last_file_total = file_total;
                let agg_downloaded = completed_prefix_bytes.saturating_add(ev.downloaded_bytes);
                let agg_total = total_pack_bytes.max(agg_downloaded);
                let pct = if agg_total > 0 {
                    ((agg_downloaded as f64 / agg_total as f64) * 100.0).min(99.9)
                } else {
                    ev.percent
                };
                let remaining = agg_total.saturating_sub(agg_downloaded);
                let eta = if ev.speed_bytes_per_sec > 1024.0 {
                    Some((remaining as f64 / ev.speed_bytes_per_sec) as u64)
                } else {
                    ev.eta_seconds
                };

                on_progress(DownloadProgressEvent {
                    download_id: dl_id.clone(),
                    filename: filename.clone(),
                    stage: if ev.stage == "completed" {
                        "downloading".to_string()
                    } else {
                        ev.stage
                    },
                    downloaded_bytes: agg_downloaded,
                    total_bytes: Some(agg_total),
                    percent: pct,
                    speed_bytes_per_sec: ev.speed_bytes_per_sec,
                    eta_seconds: eta,
                });
            },
        )
        .await?;

        completed_prefix_bytes = completed_prefix_bytes.saturating_add(last_file_total);
    }

    on_progress(DownloadProgressEvent {
        download_id: dl_id,
        filename: spec.diffusion_filename.clone(),
        stage: "completed".to_string(),
        downloaded_bytes: total_pack_bytes.max(1),
        total_bytes: Some(total_pack_bytes.max(1)),
        percent: 100.0,
        speed_bytes_per_sec: 0.0,
        eta_seconds: Some(0),
    });

    curated_image_models(paths, &plan.recommended_model_id)
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| AppError::ImageModelNotInstalled(model_id.to_string()))
}

pub async fn remove_image_model_pack(
    paths: &AppPaths,
    hw: &HardwareProfile,
    model_id: &str,
    remove_shared_if_unused: bool,
) -> Result<(), AppError> {
    let plan = recommend_image_gen_plan(hw);
    let models = curated_image_models(paths, &plan.recommended_model_id);
    let spec = models
        .iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| AppError::ImageModelNotInstalled(model_id.to_string()))?;

    let diff_path = paths.image_models_dir().join(&spec.diffusion_filename);
    if diff_path.is_file() {
        remove_file_with_retry(&diff_path).await?;
    }
    let diff_part = PathBuf::from(format!("{}.part", diff_path.display()));
    let diff_meta = PathBuf::from(format!("{}.part.meta", diff_path.display()));
    let _ = remove_file_with_retry(&diff_part).await;
    let _ = remove_file_with_retry(&diff_meta).await;

    if remove_shared_if_unused {
        let any_other_installed = models
            .iter()
            .any(|m| m.id != model_id && m.diffusion_installed);
        if !any_other_installed {
            let shared_dir = shared_components_dir(paths);
            for fname in [SHARED_TEXT_ENCODER_FILENAME, SHARED_VAE_FILENAME] {
                let p = shared_dir.join(fname);
                if p.is_file() {
                    let _ = remove_file_with_retry(&p).await;
                }
                let _ =
                    remove_file_with_retry(&PathBuf::from(format!("{}.part", p.display()))).await;
                let _ =
                    remove_file_with_retry(&PathBuf::from(format!("{}.part.meta", p.display())))
                        .await;
            }
        }
    }

    Ok(())
}

#[derive(Debug, Clone)]
pub struct ResolvedModelFiles {
    pub diffusion_path: PathBuf,
    pub vae_path: Option<PathBuf>,
    pub llm_path: Option<PathBuf>,
    pub is_standalone_checkpoint: bool,
}

pub fn resolve_model_files(
    paths: &AppPaths,
    hw: &HardwareProfile,
    req: &GenerateImageRequest,
) -> Result<ResolvedModelFiles, AppError> {
    if req.model_id == "custom" {
        let diff_raw = req
            .custom_diffusion_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::InvalidInput(
                    "مسیر فایل مدل تصویری سفارشی (.gguf یا .safetensors) را انتخاب کنید."
                        .to_string(),
                )
            })?;
        let diffusion_path = PathBuf::from(diff_raw);
        if !diffusion_path.is_file() {
            return Err(AppError::ImageModelNotInstalled(diff_raw.to_string()));
        }

        let vae_path = req
            .custom_vae_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        if let Some(ref p) = vae_path {
            if !p.is_file() {
                return Err(AppError::InvalidInput(format!(
                    "فایل VAE یافت نشد: {}",
                    p.display()
                )));
            }
        }

        let llm_path = req
            .custom_llm_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        if let Some(ref p) = llm_path {
            if !p.is_file() {
                return Err(AppError::InvalidInput(format!(
                    "فایل Text Encoder یافت نشد: {}",
                    p.display()
                )));
            }
        }

        let is_standalone = vae_path.is_none() && llm_path.is_none();
        return Ok(ResolvedModelFiles {
            diffusion_path,
            vae_path,
            llm_path,
            is_standalone_checkpoint: is_standalone,
        });
    }

    let plan = recommend_image_gen_plan(hw);
    let spec = curated_image_models(paths, &plan.recommended_model_id)
        .into_iter()
        .find(|m| m.id == req.model_id)
        .ok_or_else(|| AppError::ImageModelNotInstalled(req.model_id.clone()))?;

    if !spec.installed {
        return Err(AppError::ImageModelNotInstalled(spec.name));
    }

    Ok(ResolvedModelFiles {
        diffusion_path: PathBuf::from(spec.local_diffusion_path.unwrap()),
        vae_path: spec.local_vae_path.map(PathBuf::from),
        llm_path: spec.local_text_encoder_path.map(PathBuf::from),
        is_standalone_checkpoint: false,
    })
}

pub fn snap_dimension(val: u32) -> u32 {
    let clamped = val.clamp(256, 2048);
    ((clamped + 8) / 16) * 16
}

#[allow(clippy::too_many_arguments)]
pub fn build_sd_cli_args(
    files: &ResolvedModelFiles,
    prompt: &str,
    negative_prompt: &str,
    output_path: &Path,
    width: u32,
    height: u32,
    steps: u32,
    cfg_scale: f32,
    seed: i64,
    diffusion_fa: bool,
    offload_to_cpu: bool,
    clip_on_cpu: bool,
    vae_tiling: bool,
    threads: u32,
) -> Vec<String> {
    let mut args = Vec::with_capacity(28);

    let diff = to_short_path_if_non_ascii(&files.diffusion_path);
    if files.is_standalone_checkpoint {
        args.push("-m".to_string());
        args.push(diff.to_string_lossy().to_string());
    } else {
        args.push("--diffusion-model".to_string());
        args.push(diff.to_string_lossy().to_string());
        if let Some(ref vae) = files.vae_path {
            args.push("--vae".to_string());
            args.push(
                to_short_path_if_non_ascii(vae)
                    .to_string_lossy()
                    .to_string(),
            );
        }
        if let Some(ref llm) = files.llm_path {
            args.push("--llm".to_string());
            args.push(
                to_short_path_if_non_ascii(llm)
                    .to_string_lossy()
                    .to_string(),
            );
        }
    }

    args.push("-p".to_string());
    args.push(prompt.to_string());

    if !negative_prompt.trim().is_empty() {
        args.push("-n".to_string());
        args.push(negative_prompt.trim().to_string());
    }

    args.push("-o".to_string());
    args.push(
        to_short_path_if_non_ascii(output_path)
            .to_string_lossy()
            .to_string(),
    );

    args.push("-W".to_string());
    args.push(snap_dimension(width).to_string());
    args.push("-H".to_string());
    args.push(snap_dimension(height).to_string());

    args.push("--steps".to_string());
    args.push(steps.clamp(1, 50).to_string());

    args.push("--cfg-scale".to_string());
    args.push(format!("{:.2}", cfg_scale.clamp(1.0, 15.0)));

    args.push("-s".to_string());
    args.push(seed.to_string());

    if diffusion_fa {
        args.push("--diffusion-fa".to_string());
    }
    if offload_to_cpu {
        args.push("--offload-to-cpu".to_string());
    }
    if clip_on_cpu {
        args.push("--clip-on-cpu".to_string());
    }
    if vae_tiling {
        args.push("--vae-tiling".to_string());
    }

    args.push("-t".to_string());
    args.push(threads.clamp(1, 32).to_string());
    args.push("-v".to_string());

    args
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedSdProgress {
    pub stage: String,
    pub current_step: u32,
    pub total_steps: u32,
    pub percent: f64,
    pub message_fa: String,
    pub message_en: String,
}

/// Parses verbose `sd-cli -v` output lines (including carriage-return progress bars like
/// `|=====>   | 4/8 - 1.2s/it`) into structured frontend progress updates.
pub fn parse_sd_progress_line(line: &str, expected_steps: u32) -> Option<ParsedSdProgress> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();

    // Parse step progress patterns: "| 4/8", "4/8 -", "step 4/8"
    if let Some((cur, tot)) = extract_step_fraction(trimmed, expected_steps) {
        let ratio = (cur as f64 / tot.max(1) as f64).clamp(0.0, 1.0);
        // Map sampling steps cleanly to 20%..88% of total generation progress
        let pct = 20.0 + ratio * 68.0;
        return Some(ParsedSdProgress {
            stage: "sampling".to_string(),
            current_step: cur,
            total_steps: tot,
            percent: pct,
            message_fa: format!("در حال رندر تصویر (گام {cur} از {tot})…"),
            message_en: format!("Denoising image (step {cur} / {tot})…"),
        });
    }

    if lower.contains("decode_first_stage")
        || lower.contains("decoding latent")
        || lower.contains("vae decode")
        || lower.contains("sampling completed")
    {
        return Some(ParsedSdProgress {
            stage: "decoding".to_string(),
            current_step: expected_steps,
            total_steps: expected_steps,
            percent: 90.0,
            message_fa: "در حال بازسازی نهایی پیکسل‌ها (VAE Decode)…".to_string(),
            message_en: "Decoding final pixels (VAE)…".to_string(),
        });
    }

    if lower.contains("get_learned_condition")
        || lower.contains("conditioning")
        || lower.contains("prompt") && lower.contains("token")
    {
        return Some(ParsedSdProgress {
            stage: "encoding".to_string(),
            current_step: 0,
            total_steps: expected_steps,
            percent: 15.0,
            message_fa: "در حال درک و کدگذاری متن پرامپت با Qwen3-4B…".to_string(),
            message_en: "Encoding prompt with Qwen3-4B text encoder…".to_string(),
        });
    }

    if lower.contains("loading") || lower.contains("create_from_file") || lower.contains("gguf") {
        return Some(ParsedSdProgress {
            stage: "loading".to_string(),
            current_step: 0,
            total_steps: expected_steps,
            percent: 8.0,
            message_fa: "در حال بارگذاری وزن‌های Z-Image-Turbo روی سخت‌افزار…".to_string(),
            message_en: "Loading Z-Image-Turbo weights onto device…".to_string(),
        });
    }

    if lower.contains("save result image") || lower.contains("saved to") {
        return Some(ParsedSdProgress {
            stage: "saving".to_string(),
            current_step: expected_steps,
            total_steps: expected_steps,
            percent: 97.0,
            message_fa: "در حال ذخیره تصویر PNG در نگارخانه محلی…".to_string(),
            message_en: "Saving PNG to local gallery…".to_string(),
        });
    }

    None
}

fn extract_step_fraction(line: &str, expected_steps: u32) -> Option<(u32, u32)> {
    // Only consider lines that look like a progress bar or explicit step indicator
    let lower = line.to_ascii_lowercase();
    let looks_like_progress = line.contains('|')
        || lower.contains("step")
        || lower.contains("it/s")
        || lower.contains("s/it");
    if !looks_like_progress {
        return None;
    }

    for token in line.split(|c: char| {
        c.is_whitespace() || c == '|' || c == '[' || c == ']' || c == '(' || c == ')'
    }) {
        if let Some((a, b)) = token.split_once('/') {
            if let (Ok(cur), Ok(tot)) = (a.parse::<u32>(), b.parse::<u32>()) {
                if tot > 0 && tot <= 100 && cur <= tot {
                    // Prefer fractions matching expected_steps or clearly plausible step counts
                    if tot == expected_steps || (expected_steps == 0 && tot <= 60) {
                        return Some((cur, tot));
                    }
                }
            }
        }
    }
    None
}

pub struct GenerationExecutionOutput {
    pub resolved_seed: i64,
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub cfg_scale: f32,
    pub generation_ms: u64,
    pub output_path: PathBuf,
    pub file_size_bytes: u64,
}

/// Runs `sd-cli` as a hidden, Job-Object-guarded cross-platform child process with live
/// stderr/stdout progress streaming and instant cancellation.
#[allow(clippy::too_many_arguments)]
pub async fn run_sd_cli_generation<F>(
    paths: &AppPaths,
    hw: &HardwareProfile,
    job_id: &str,
    req: &GenerateImageRequest,
    effective_prompt: &str,
    unloaded_llm_for_vram: bool,
    cancel: CancellationToken,
    mut on_progress: F,
) -> Result<GenerationExecutionOutput, AppError>
where
    F: FnMut(ImageGenProgressEvent) + Send,
{
    let bin_override = req
        .binary_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let binary = paths
        .find_image_binary(sd_binary_names(), bin_override.as_deref())
        .ok_or_else(|| {
            AppError::ImageBinaryNotFound(
                sd_binary_names()
                    .first()
                    .copied()
                    .unwrap_or("sd-cli")
                    .to_string(),
            )
        })?;

    let files = resolve_model_files(paths, hw, req)?;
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

    tokio::fs::create_dir_all(paths.images_dir()).await?;
    let output_path = paths.images_dir().join(format!("fyby-{job_id}.png"));

    let args = build_sd_cli_args(
        &files,
        effective_prompt,
        req.negative_prompt.as_deref().unwrap_or(""),
        &output_path,
        width,
        height,
        steps,
        cfg_scale,
        resolved_seed,
        diffusion_fa,
        offload_to_cpu,
        clip_on_cpu,
        vae_tiling,
        plan.threads,
    );

    on_progress(ImageGenProgressEvent {
        job_id: job_id.to_string(),
        stage: "loading".to_string(),
        current_step: 0,
        total_steps: steps,
        percent: 5.0,
        message_fa: "در حال آماده‌سازی موتور stable-diffusion.cpp و بارگذاری مدل…".to_string(),
        message_en: "Starting stable-diffusion.cpp and loading model…".to_string(),
        unloaded_llm_for_vram,
    });

    let mut cmd = Command::new(&binary);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    if let Some(bin_dir) = binary.parent() {
        cmd.current_dir(bin_dir);
        #[cfg(target_os = "windows")]
        {
            let cuda_dir = paths.cuda_dir();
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

    let started = Instant::now();
    let job_guard = JobGuard::new()?;
    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::ImageGenFailed(format!("خطا در اجرای sd-cli: {e}")))?;
    let _ = job_guard.assign_child(&child);

    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(128);

    if let Some(mut stdout) = child.stdout.take() {
        let tx_out = tx.clone();
        tokio::spawn(async move {
            stream_pipe_chunks(&mut stdout, tx_out).await;
        });
    }
    if let Some(mut stderr) = child.stderr.take() {
        let tx_err = tx.clone();
        tokio::spawn(async move {
            stream_pipe_chunks(&mut stderr, tx_err).await;
        });
    }
    drop(tx);

    let mut recent_logs: Vec<String> = Vec::new();
    let mut last_percent = 5.0f64;

    let exit_status = loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                let _ = child.wait().await;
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
                return Err(AppError::Cancelled);
            }
            maybe_line = rx.recv() => {
                match maybe_line {
                    Some(line) => {
                        if recent_logs.len() >= 40 {
                            recent_logs.remove(0);
                        }
                        recent_logs.push(line.clone());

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
                    None => {
                        break child.wait().await.map_err(|e| {
                            AppError::ImageGenFailed(format!("خطا در انتظار پایان sd-cli: {e}"))
                        })?;
                    }
                }
            }
        }
    };

    if !exit_status.success() {
        let _ = remove_file_with_retry(&output_path).await;
        if let Some((diag, _)) = describe_windows_exit_code(exit_status.code()) {
            return Err(AppError::ImageGenFailed(diag.to_string()));
        }
        let tail = recent_logs
            .iter()
            .rev()
            .take(6)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(AppError::ImageGenFailed(if tail.is_empty() {
            format!("sd-cli exited with status {exit_status}")
        } else {
            tail
        }));
    }

    let meta = tokio::fs::metadata(&output_path).await.map_err(|_| {
        AppError::ImageGenFailed("موتور تصویر پایان یافت اما فایل خروجی PNG ایجاد نشد.".to_string())
    })?;
    if meta.len() == 0 {
        let _ = remove_file_with_retry(&output_path).await;
        return Err(AppError::ImageGenFailed(
            "فایل خروجی PNG خالی است.".to_string(),
        ));
    }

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
        file_size_bytes: meta.len(),
    })
}

/// Reads stdout/stderr bytes and splits on both `\n` and `\r` so carriage-return progress bars
/// from `stable-diffusion.cpp` stream step-by-step in real time.
pub(crate) async fn stream_pipe_chunks<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut R,
    tx: tokio::sync::mpsc::Sender<String>,
) {
    let mut buf = [0u8; 1024];
    let mut pending = Vec::<u8>::with_capacity(512);
    loop {
        match reader.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                for &b in &buf[..n] {
                    if b == b'\n' || b == b'\r' {
                        if !pending.is_empty() {
                            let line = String::from_utf8_lossy(&pending).trim().to_string();
                            pending.clear();
                            if !line.is_empty() && tx.send(line).await.is_err() {
                                return;
                            }
                        }
                    } else if pending.len() < 4096 {
                        pending.push(b);
                    }
                }
            }
            Err(_) => break,
        }
    }
    if !pending.is_empty() {
        let line = String::from_utf8_lossy(&pending).trim().to_string();
        if !line.is_empty() {
            let _ = tx.send(line).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::{GpuAdapterInfo, ModelLaunchRecommendation};

    fn mock_hw(os: &str, arch: &str, ram_mb: u64, gpu: Option<GpuAdapterInfo>) -> HardwareProfile {
        let recommended_backend = if os == "macos" && gpu.is_some() {
            "metal".to_string()
        } else if gpu.as_ref().is_some_and(|g| g.vram_total_mb >= 2048) {
            "vulkan".to_string()
        } else {
            "cpu".to_string()
        };
        HardwareProfile {
            os: os.to_string(),
            arch: arch.to_string(),
            cpu_name: "Test CPU".to_string(),
            cpu_cores_physical: 8,
            cpu_cores_logical: 16,
            cpu_cores_performance: None,
            ram_total_mb: ram_mb,
            ram_available_mb: ram_mb / 2,
            gpus: gpu.clone().into_iter().collect(),
            primary_gpu: gpu,
            recommended_backend,
            nvidia_detected: false,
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

    #[test]
    fn hardware_optimization_tunes_windows_and_macos_profiles() {
        // 8 GB Windows GPU -> Q4_0 + offload + tiling + LLM handoff
        let win_8g = mock_hw(
            "windows",
            "x86_64",
            16384,
            Some(GpuAdapterInfo {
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
        );
        let plan_8g = recommend_image_gen_plan(&win_8g);
        assert_eq!(plan_8g.recommended_model_id, "z-image-turbo-q4_0");
        assert_eq!(plan_8g.threads, 7);
        assert!(plan_8g.diffusion_fa);
        assert!(plan_8g.offload_to_cpu);
        assert!(plan_8g.vae_tiling);
        assert!(plan_8g.auto_unload_llm);

        // 16 GB Windows GPU -> Q6_K direct GPU without offload
        let win_16g = mock_hw(
            "windows",
            "x86_64",
            32768,
            Some(GpuAdapterInfo {
                name: "RTX 4080".to_string(),
                vendor: GpuVendor::Nvidia,
                vram_total_mb: 16384,
                vram_free_mb: Some(15000),
                driver_version: Some("566.14".to_string()),
                cuda_capable: true,
                compute_capability: None,
                pci_vendor_id: Some(0x10DE),
                source: "nvml".to_string(),
            }),
        );
        let plan_16g = recommend_image_gen_plan(&win_16g);
        assert_eq!(plan_16g.recommended_model_id, "z-image-turbo-q6_k");
        assert!(!plan_16g.offload_to_cpu);
        assert!(!plan_16g.auto_unload_llm);

        // 32 GB Apple Silicon -> Metal Q6_K direct
        let mut mac_32g = mock_hw(
            "macos",
            "aarch64",
            32768,
            Some(GpuAdapterInfo {
                name: "Apple M3 Max".to_string(),
                vendor: GpuVendor::Apple,
                vram_total_mb: 24576,
                vram_free_mb: None,
                driver_version: None,
                cuda_capable: false,
                compute_capability: None,
                pci_vendor_id: Some(0x106B),
                source: "metal".to_string(),
            }),
        );
        mac_32g.cpu_cores_physical = 8;
        mac_32g.cpu_cores_logical = 8;
        mac_32g.cpu_cores_performance = Some(4);
        let plan_mac = recommend_image_gen_plan(&mac_32g);
        assert_eq!(plan_mac.backend, "metal");
        assert_eq!(plan_mac.recommended_model_id, "z-image-turbo-q6_k");
        assert_eq!(plan_mac.threads, 4);
        assert!(!plan_mac.offload_to_cpu);

        // Single P-core clamp guard never returns 0 threads
        let mut mac_1p = mac_32g.clone();
        mac_1p.cpu_cores_physical = 2;
        mac_1p.cpu_cores_performance = Some(1);
        assert_eq!(recommend_image_gen_plan(&mac_1p).threads, 1);
        assert!(
            recommended_engine_pack(&mac_32g).is_none(),
            "macOS arm64 bundles static sd-cli (minos 13.3) and must not point to broken macOS-26 upstream zips"
        );

        let mac_x64 = mock_hw("macos", "x86_64", 16384, None);
        assert!(recommended_engine_pack(&mac_x64).is_none());

        let win_pack = recommended_engine_pack(&win_8g).unwrap();
        assert_eq!(win_pack.id, "sd-cpp-win-vulkan-x64");
        assert!(win_pack.download_url.contains("win-vulkan-x64.zip"));

        let win_cpu = mock_hw("windows", "x86_64", 16384, None);
        let win_cpu_pack = recommended_engine_pack(&win_cpu).unwrap();
        assert_eq!(win_cpu_pack.id, "sd-cpp-win-cpu-x64");
        assert!(win_cpu_pack.download_url.contains("win-cpu-x64.zip"));
    }

    #[test]
    fn builds_z_image_turbo_and_standalone_cli_arguments() {
        let files = ResolvedModelFiles {
            diffusion_path: PathBuf::from("z_image_turbo-Q4_0.gguf"),
            vae_path: Some(PathBuf::from("ae.safetensors")),
            llm_path: Some(PathBuf::from("Qwen3-4B-Instruct-2507-Q4_K_M.gguf")),
            is_standalone_checkpoint: false,
        };
        let args = build_sd_cli_args(
            &files,
            "Persian courtyard at twilight",
            "blurry",
            Path::new("out.png"),
            1020,
            766,
            8,
            1.0,
            42,
            true,
            true,
            true,
            true,
            6,
        );
        assert!(args.contains(&"--diffusion-model".to_string()));
        assert!(args.contains(&"--vae".to_string()));
        assert!(args.contains(&"--llm".to_string()));
        assert!(args.contains(&"--diffusion-fa".to_string()));
        assert!(args.contains(&"--offload-to-cpu".to_string()));
        assert!(args.contains(&"--clip-on-cpu".to_string()));
        assert!(args.contains(&"--vae-tiling".to_string()));
        // Snapped to multiples of 16
        assert!(args.contains(&"1024".to_string()));
        assert!(args.contains(&"768".to_string()));
    }

    #[test]
    fn parses_sd_cli_progress_bars_and_phases() {
        let step4 = parse_sd_progress_line("  |=========>         | 4/8 - 1.12s/it", 8).unwrap();
        assert_eq!(step4.stage, "sampling");
        assert_eq!(step4.current_step, 4);
        assert_eq!(step4.total_steps, 8);
        assert!(step4.percent > 50.0 && step4.percent < 60.0);

        let vae =
            parse_sd_progress_line("[INFO] sampling completed, decoding latent...", 8).unwrap();
        assert_eq!(vae.stage, "decoding");
        assert_eq!(vae.percent, 90.0);
    }

    #[test]
    fn generated_images_db_crud_and_sd_binary_isolation() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = crate::db::Database::open(&paths.db_path()).unwrap();

        let rec = crate::db::GeneratedImageRecord {
            id: "img-test-1".to_string(),
            prompt: "باغ ایرانی در غروب".to_string(),
            enhanced_prompt: Some("Sunlit Persian garden courtyard at golden hour".to_string()),
            negative_prompt: "blurry".to_string(),
            style_preset: "photorealistic".to_string(),
            model_id: "z-image-turbo-q4_0".to_string(),
            width: 1024,
            height: 1024,
            steps: 8,
            cfg_scale: 1.0,
            seed: 123456,
            generation_ms: 4200,
            file_path: paths
                .images_dir()
                .join("fyby-img-test-1.png")
                .to_string_lossy()
                .to_string(),
            file_size_bytes: 512_000,
            created_at: Utc::now().to_rfc3339(),
        };

        db.insert_generated_image(&rec).unwrap();
        let listed = db.list_generated_images(50).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "img-test-1");
        assert_eq!(listed[0].seed, 123456);

        let deleted = db.delete_generated_image("img-test-1").unwrap();
        assert!(deleted.is_some());
        assert!(db.list_generated_images(50).unwrap().is_empty());

        // Verify isolated backends/sd/ takes precedence over bin/
        let bin_name = sd_binary_names()[0];
        let sd_bin = paths.sd_dir().join(bin_name);
        let fallback_bin = paths.bin_dir().join(bin_name);
        std::fs::write(&sd_bin, b"sd-isolated").unwrap();
        std::fs::write(&fallback_bin, b"sd-bin").unwrap();
        assert_eq!(
            paths.find_image_binary(sd_binary_names(), None),
            Some(sd_bin)
        );
    }

    #[test]
    fn windows_nvidia_selects_working_vulkan_pack_and_runtime_status_inspects_actual_binary() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();

        // Eligible Windows NVIDIA machine with recommended_backend == "cuda" for LLM:
        // image engine pack MUST stay on self-contained Vulkan (never DLL-less CUDA 12.8 zip)
        let mut win_cuda = mock_hw(
            "windows",
            "x86_64",
            32768,
            Some(GpuAdapterInfo {
                name: "RTX 4070".to_string(),
                vendor: GpuVendor::Nvidia,
                vram_total_mb: 12288,
                vram_free_mb: Some(11000),
                driver_version: Some("566.14".to_string()),
                cuda_capable: true,
                compute_capability: Some("8.9".to_string()),
                pci_vendor_id: Some(0x10DE),
                source: "nvml".to_string(),
            }),
        );
        win_cuda.recommended_backend = "cuda".to_string();
        win_cuda.nvidia_detected = true;
        win_cuda.cuda_pack_installed = true;

        let win_pack = recommended_engine_pack(&win_cuda).expect("vulkan pack");
        assert_eq!(win_pack.id, "sd-cpp-win-vulkan-x64");
        assert_eq!(win_pack.backend, "vulkan");
        assert!(win_pack.download_url.contains("win-vulkan-x64.zip"));
        assert!(!win_pack.download_url.contains("win-cuda12-x64.zip"));

        let win_plan = recommend_image_gen_plan(&win_cuda);
        assert_eq!(win_plan.backend, "vulkan");

        // Bundled Vulkan binary with no manifest must report "vulkan", NOT falsely "cuda"
        std::fs::write(paths.sd_dir().join(sd_binary_names()[0]), b"vulkan-sd").unwrap();
        std::fs::write(paths.sd_dir().join("ggml-vulkan.dll"), b"vk-dll").unwrap();
        let status = runtime_status(&paths, &win_cuda, None);
        assert_eq!(status.optimization.backend, "vulkan");
        assert_eq!(status.engine_backend, "vulkan");
        assert_eq!(
            status.engine_pack.as_ref().map(|p| p.backend.as_str()),
            Some("vulkan")
        );

        // User-dropped CUDA binary with ggml-cuda.dll IS detected accurately as "cuda"
        std::fs::write(paths.sd_dir().join("ggml-cuda.dll"), b"cuda-dll").unwrap();
        let cuda_status = runtime_status(&paths, &win_cuda, None);
        assert_eq!(cuda_status.engine_backend, "cuda");

        // Windows AMD GPU -> Vulkan
        let win_amd = mock_hw(
            "windows",
            "x86_64",
            16384,
            Some(GpuAdapterInfo {
                name: "AMD Radeon RX 7800 XT".to_string(),
                vendor: GpuVendor::Amd,
                vram_total_mb: 16384,
                vram_free_mb: Some(15000),
                driver_version: None,
                cuda_capable: false,
                compute_capability: None,
                pci_vendor_id: Some(0x1002),
                source: "dxgi".to_string(),
            }),
        );
        let amd_pack = recommended_engine_pack(&win_amd).expect("vulkan pack");
        assert_eq!(amd_pack.id, "sd-cpp-win-vulkan-x64");
        assert_eq!(amd_pack.backend, "vulkan");
        assert_eq!(recommend_image_gen_plan(&win_amd).backend, "vulkan");
    }

    #[test]
    fn extract_sd_zip_extracts_both_sd_cli_and_sd_server_with_runtime_libs() {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("sd-pack.zip");
        let dest_dir = tmp.path().join("sd_out");
        std::fs::create_dir_all(&dest_dir).unwrap();

        let cli_name = sd_binary_names()[0];
        let server_name = sd_server_binary_names()[0];

        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();

            zip.start_file(format!("bin/{cli_name}"), options).unwrap();
            zip.write_all(b"cli-binary").unwrap();

            zip.start_file(format!("bin/{server_name}"), options)
                .unwrap();
            zip.write_all(b"server-binary").unwrap();

            zip.start_file("bin/ggml-cuda.dll", options).unwrap();
            zip.write_all(b"cuda-dll").unwrap();

            zip.start_file("README.txt", options).unwrap();
            zip.write_all(b"ignored").unwrap();

            zip.finish().unwrap();
        }

        let primary = extract_sd_zip_safely(&zip_path, &dest_dir).unwrap();
        assert_eq!(primary, cli_name);
        assert!(dest_dir.join(cli_name).is_file());
        assert!(dest_dir.join(server_name).is_file());
        assert!(dest_dir.join("ggml-cuda.dll").is_file());
        assert!(!dest_dir.join("README.txt").exists());
    }
}
