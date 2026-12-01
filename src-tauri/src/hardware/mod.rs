pub mod cuda_pack;
pub mod dxgi;
pub mod nvml;

use serde::{Deserialize, Serialize};
use sysinfo::System;

use crate::paths::AppPaths;

/// Minimum NVIDIA driver version required for CUDA 12.4 runtime DLLs (`cudart64_12.dll`).
pub const MIN_CUDA_12_4_DRIVER: (u32, u32) = (550, 54);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Apple,
    Unknown,
}

impl GpuVendor {
    pub fn from_pci_vendor_id(vendor_id: u32) -> Self {
        match vendor_id {
            0x10DE => Self::Nvidia,
            0x1002 | 0x1022 => Self::Amd,
            0x8086 => Self::Intel,
            0x106B => Self::Apple,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuAdapterInfo {
    pub name: String,
    pub vendor: GpuVendor,
    pub vram_total_mb: u64,
    pub vram_free_mb: Option<u64>,
    pub driver_version: Option<String>,
    pub cuda_capable: bool,
    pub compute_capability: Option<String>,
    pub pci_vendor_id: Option<u32>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelLaunchRecommendation {
    pub recommended_quant: String,
    pub n_gpu_layers: u32,
    pub ctx_size: u32,
    pub flash_attn: bool,
    pub kv_cache_type: String,
    pub threads: u32,
    pub estimated_vram_mb: u64,
    pub fit_status: String, // "full_gpu" | "partial_offload" | "cpu_only"
    pub summary_fa: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareProfile {
    pub os: String,
    pub arch: String,
    pub cpu_name: String,
    pub cpu_cores_physical: usize,
    pub cpu_cores_logical: usize,
    pub ram_total_mb: u64,
    pub ram_available_mb: u64,
    pub gpus: Vec<GpuAdapterInfo>,
    pub primary_gpu: Option<GpuAdapterInfo>,
    pub recommended_backend: String, // "metal" | "cuda" | "vulkan" | "cpu"
    pub nvidia_detected: bool,
    pub cuda_pack_installed: bool,
    pub cuda_pack_dir: String,
    pub default_recommendation: ModelLaunchRecommendation,
}

/// Parses an NVIDIA driver version string such as `"550.54"`, `"566.14"`, or `"551.86.01"`
/// into `(major, minor)`.
pub fn parse_nvidia_driver_version(version: &str) -> Option<(u32, u32)> {
    let trimmed = version.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.split('.');
    let major: u32 = parts.next()?.trim().parse().ok()?;
    let minor: u32 = parts
        .next()
        .and_then(|p| p.trim().parse().ok())
        .unwrap_or(0);
    Some((major, minor))
}

/// Returns `true` when the reported NVIDIA driver meets the CUDA 12.4 minimum (`>= 550.54`).
/// Returns `true` when driver version is unavailable (e.g., DXGI-only without NVML) so we
/// only block recommendation when an outdated driver is definitively detected.
pub fn is_nvidia_driver_cuda124_compatible(version: Option<&str>) -> bool {
    match version.and_then(parse_nvidia_driver_version) {
        Some((major, minor)) => {
            major > MIN_CUDA_12_4_DRIVER.0
                || (major == MIN_CUDA_12_4_DRIVER.0 && minor >= MIN_CUDA_12_4_DRIVER.1)
        }
        None => true,
    }
}

/// Selects the recommended inference backend (`"metal"`, `"cuda"`, `"vulkan"`, or `"cpu"`) from
/// detected GPUs and CUDA pack status:
/// - `"metal"` when an Apple GPU (`vendor == GpuVendor::Apple`) or macOS Metal GPU (`source == "metal"`)
///   with at least 2048 MB VRAM/unified memory is present.
/// - `"cuda"` requires an NVIDIA GPU, a complete CUDA pack, AND driver >= 550.54 (for CUDA 12.4).
/// - `"vulkan"` requires a primary GPU with at least 2048 MB VRAM (prevents forcing 128 MB–1 GB
///   Intel UHD iGPUs onto Vulkan).
/// - Otherwise `"cpu"`.
pub fn select_recommended_backend(
    gpus: &[GpuAdapterInfo],
    primary_gpu: Option<&GpuAdapterInfo>,
    cuda_pack_installed: bool,
) -> String {
    let metal_compatible = primary_gpu.is_some_and(|g| {
        g.vram_total_mb >= 2048
            && (g.vendor == GpuVendor::Apple || g.source.eq_ignore_ascii_case("metal"))
    }) || gpus.iter().any(|g| {
        g.vram_total_mb >= 2048
            && (g.vendor == GpuVendor::Apple || g.source.eq_ignore_ascii_case("metal"))
    });

    let nvidia_compatible = gpus.iter().any(|g| {
        g.vendor == GpuVendor::Nvidia
            && g.vram_total_mb >= 2048
            && is_nvidia_driver_cuda124_compatible(g.driver_version.as_deref())
    });

    if metal_compatible {
        "metal".to_string()
    } else if nvidia_compatible && cuda_pack_installed {
        "cuda".to_string()
    } else if primary_gpu.is_some_and(|g| g.vram_total_mb >= 2048) {
        "vulkan".to_string()
    } else {
        "cpu".to_string()
    }
}

/// Probes host CPU, RAM, and platform GPUs (Apple Metal on macOS; DXGI + dynamic `nvml.dll` on Windows;
/// sysfs + libnvidia-ml on Linux), merging live VRAM metrics and computing default launch recommendations.
pub fn probe_hardware(paths: &AppPaths) -> HardwareProfile {
    let mut sys = System::new_all();
    sys.refresh_memory();
    sys.refresh_cpu_all();

    let cpu_name = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown CPU".to_string());
    let cpu_cores_physical = sys
        .physical_core_count()
        .unwrap_or_else(|| sys.cpus().len().max(1));
    let cpu_cores_logical = sys.cpus().len().max(1);
    let ram_total_mb = sys.total_memory() / (1024 * 1024);
    let ram_available_mb = sys.available_memory() / (1024 * 1024);

    #[cfg(target_os = "macos")]
    let gpus = probe_macos_gpus(ram_total_mb);

    #[cfg(not(target_os = "macos"))]
    let gpus = {
        let nvml_gpus = nvml::probe_nvml_gpus();
        let dxgi_gpus = dxgi::probe_dxgi_gpus();
        merge_gpu_lists(nvml_gpus, dxgi_gpus)
    };

    // Pick primary GPU prioritizing Apple Metal / highest VRAM discrete GPU (Apple > NVIDIA > AMD > Intel)
    let primary_gpu = gpus
        .iter()
        .max_by_key(|g| {
            let vendor_bonus = match g.vendor {
                GpuVendor::Apple => 3_500_000,
                GpuVendor::Nvidia => 3_000_000,
                GpuVendor::Amd => 2_000_000,
                GpuVendor::Intel => 1_000_000,
                GpuVendor::Unknown => 0,
            };
            g.vram_total_mb * 100 + vendor_bonus
        })
        .cloned();

    let nvidia_detected = gpus.iter().any(|g| g.vendor == GpuVendor::Nvidia);
    let cuda_status = cuda_pack::inspect_cuda_pack(paths);

    let recommended_backend =
        select_recommended_backend(&gpus, primary_gpu.as_ref(), cuda_status.installed);

    let default_recommendation = recommend_for_model(
        primary_gpu.as_ref(),
        ram_total_mb,
        cpu_cores_physical,
        4_500, // default ~7B Q4_K_M model (~4.5 GB)
        7.0,
    );

    HardwareProfile {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        cpu_name,
        cpu_cores_physical,
        cpu_cores_logical,
        ram_total_mb,
        ram_available_mb,
        gpus,
        primary_gpu,
        recommended_backend,
        nvidia_detected,
        cuda_pack_installed: cuda_status.installed,
        cuda_pack_dir: cuda_status.install_dir,
        default_recommendation,
    }
}

#[cfg(target_os = "macos")]
fn probe_macos_gpus(ram_total_mb: u64) -> Vec<GpuAdapterInfo> {
    if cfg!(target_arch = "aarch64") {
        let chip_name = std::process::Command::new("sysctl")
            .args(["-n", "machdep.cpu.brand_string"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Apple Silicon".to_string());

        // Apple Silicon unified memory: ~75% macOS Metal wired memory budget
        let vram_total_mb = (ram_total_mb.saturating_mul(3)) / 4;
        return vec![GpuAdapterInfo {
            name: chip_name,
            vendor: GpuVendor::Apple,
            vram_total_mb,
            vram_free_mb: None,
            driver_version: None,
            cuda_capable: false,
            compute_capability: None,
            pci_vendor_id: None,
            source: "metal".to_string(),
        }];
    }

    // x86_64 macOS: inspect SPDisplaysDataType JSON via system_profiler
    let profiler_gpus = std::process::Command::new("system_profiler")
        .args(["SPDisplaysDataType", "-json"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|json| parse_macos_system_profiler_gpus(&json))
        .unwrap_or_default();

    if !profiler_gpus.is_empty() {
        return profiler_gpus;
    }

    // Fallback when system_profiler is unavailable on Intel Mac
    let fallback_vram_mb = (ram_total_mb / 2).min(4096);
    if fallback_vram_mb >= 2048 {
        vec![GpuAdapterInfo {
            name: "macOS Metal GPU".to_string(),
            vendor: GpuVendor::Unknown,
            vram_total_mb: fallback_vram_mb,
            vram_free_mb: None,
            driver_version: None,
            cuda_capable: false,
            compute_capability: None,
            pci_vendor_id: None,
            source: "metal".to_string(),
        }]
    } else {
        Vec::new()
    }
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_vram_mb(raw: &str) -> Option<u64> {
    let mut tokens = raw.split_whitespace();
    let num_str = tokens.next()?;
    let value: f64 = num_str.replace(',', ".").parse().ok()?;
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    let unit = tokens.next().unwrap_or("mb").to_ascii_lowercase();
    if unit.starts_with("gb") || unit.starts_with("gib") {
        Some((value * 1024.0).round() as u64)
    } else if unit.starts_with("mb") || unit.starts_with("mib") {
        Some(value.round() as u64)
    } else if unit.starts_with("tb") {
        Some((value * 1024.0 * 1024.0).round() as u64)
    } else {
        None
    }
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_system_profiler_gpus(json_str: &str) -> Vec<GpuAdapterInfo> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return Vec::new();
    };
    let Some(entries) = root
        .get("SPDisplaysDataType")
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };

    let mut gpus = Vec::new();
    for entry in entries {
        let name = entry
            .get("sppci_model")
            .or_else(|| entry.get("_name"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("macOS GPU")
            .to_string();

        let vendor_hint = format!(
            "{} {}",
            entry
                .get("sppci_vendor")
                .and_then(|v| v.as_str())
                .unwrap_or(""),
            name
        )
        .to_ascii_lowercase();

        let vendor = if vendor_hint.contains("apple") {
            GpuVendor::Apple
        } else if vendor_hint.contains("amd")
            || vendor_hint.contains("radeon")
            || vendor_hint.contains("ati")
        {
            GpuVendor::Amd
        } else if vendor_hint.contains("intel") {
            GpuVendor::Intel
        } else if vendor_hint.contains("nvidia") {
            GpuVendor::Nvidia
        } else {
            GpuVendor::Unknown
        };

        let vram_total_mb = entry
            .get("spdisplays_vram")
            .or_else(|| entry.get("spdisplays_vram_shared"))
            .and_then(|v| v.as_str())
            .and_then(parse_macos_vram_mb)
            .unwrap_or(0);

        let metal_declared = entry
            .get("spdisplays_mtlgpufamilysupport")
            .and_then(|v| v.as_str())
            .map(|s| s.to_ascii_lowercase().contains("metal"))
            .unwrap_or(true);

        let source = if metal_declared && vram_total_mb >= 2048 {
            "metal".to_string()
        } else {
            "system_profiler".to_string()
        };

        gpus.push(GpuAdapterInfo {
            name,
            vendor,
            vram_total_mb,
            vram_free_mb: None,
            driver_version: None,
            cuda_capable: false,
            compute_capability: None,
            pci_vendor_id: None,
            source,
        });
    }

    gpus
}

#[cfg(not(target_os = "macos"))]
fn merge_gpu_lists(
    nvml_gpus: Vec<GpuAdapterInfo>,
    dxgi_gpus: Vec<GpuAdapterInfo>,
) -> Vec<GpuAdapterInfo> {
    let mut merged = nvml_gpus;
    for dx in dxgi_gpus {
        let already_present = merged.iter().any(|nv| {
            nv.vendor == dx.vendor
                && (nv.name.eq_ignore_ascii_case(&dx.name)
                    || (nv.vendor == GpuVendor::Nvidia
                        && nv.vram_total_mb.abs_diff(dx.vram_total_mb) < 512))
        });
        if !already_present {
            merged.push(dx);
        }
    }
    merged
}

/// Computes recommended quantization, GPU offload layers (`-ngl`), FlashAttention,
/// KV cache quantization (`q8_0`), and context size for a given model size.
/// Factors in live `vram_free_mb` (when reported by NVML) so active games/browsers
/// occupying GPU memory don't trigger immediate OOM crashes.
pub fn recommend_for_model(
    primary_gpu: Option<&GpuAdapterInfo>,
    ram_total_mb: u64,
    cpu_cores_physical: usize,
    model_size_mb: u64,
    params_b: f32,
) -> ModelLaunchRecommendation {
    recommend_for_model_detailed(
        primary_gpu,
        ram_total_mb,
        cpu_cores_physical,
        model_size_mb,
        params_b,
        None,
        false,
    )
}

/// Hardware-aware recommendation that incorporates parsed GGUF layer count (`block_count`)
/// and hybrid recurrent-state (`rs cache`, e.g., Qwen3-Next / Qwen3.8 / Mamba / DeltaNet)
/// memory overhead so large imported models never overshoot GPU VRAM on first load.
pub fn recommend_for_model_detailed(
    primary_gpu: Option<&GpuAdapterInfo>,
    ram_total_mb: u64,
    cpu_cores_physical: usize,
    model_size_mb: u64,
    params_b: f32,
    actual_block_count: Option<u32>,
    has_recurrent_state: bool,
) -> ModelLaunchRecommendation {
    let threads = (cpu_cores_physical.saturating_sub(1)).clamp(2, 16) as u32;
    let total_vram = primary_gpu.map(|g| g.vram_total_mb).unwrap_or(0);
    // Keep ~1.25 GB VRAM headroom from total (Windows DWM + WebView2 + Vulkan allocator fragmentation),
    // and when live free VRAM is known from NVML, cap by `vram_free_mb - 640 MB` headroom.
    let from_total = total_vram.saturating_sub(1250);
    let usable_vram = match primary_gpu.and_then(|g| g.vram_free_mb) {
        Some(free_mb) => from_total.min(free_mb.saturating_sub(640)),
        None => from_total,
    };

    let kv_overhead_4k = ((params_b.max(1.0) * 70.0) as u64).max(320);
    // Compute graph scratchpad + output head + hybrid recurrent-state (`rs cache`, ~600-800 MB on 27B DeltaNet)
    let compute_and_rs_overhead_mb: u64 = {
        let base_compute = ((params_b.max(1.0) * 32.0) as u64).clamp(320, 1280);
        let rs_cache_mb = if has_recurrent_state {
            ((params_b.max(4.0) * 28.0) as u64).clamp(384, 1024)
        } else if params_b >= 20.0 {
            // Conservative guard for modern 24B-32B hybrid models even if metadata lacked SSM tags
            512
        } else {
            0
        };
        base_compute.saturating_add(rs_cache_mb)
    };
    let runtime_overhead_4k = kv_overhead_4k.saturating_add(compute_and_rs_overhead_mb);

    let recommended_quant = if total_vram >= 12_000 {
        "Q6_K".to_string()
    } else if total_vram >= 8_000 {
        "Q5_K_M".to_string()
    } else if total_vram >= 4_500 || ram_total_mb >= 12_000 {
        "Q4_K_M".to_string()
    } else {
        "Q3_K_M".to_string()
    };

    let is_apple_metal = primary_gpu.is_some_and(|g| g.vendor == GpuVendor::Apple);

    if usable_vram >= model_size_mb.saturating_add(runtime_overhead_4k) {
        let ctx_size = if usable_vram >= model_size_mb + runtime_overhead_4k + kv_overhead_4k * 3 {
            16_384
        } else if usable_vram >= model_size_mb + runtime_overhead_4k + kv_overhead_4k {
            8_192
        } else {
            4_096
        };
        let kv_cache_type = if usable_vram >= model_size_mb + runtime_overhead_4k + kv_overhead_4k * 3
        {
            "f16".to_string()
        } else {
            "q8_0".to_string()
        };
        let summary_fa = if is_apple_metal {
            format!(
                "اجرای کامل روی Apple Metal ({} گیگابایت حافظه یکپارچه) با FlashAttention و زمینه {} توکن.",
                total_vram / 1024,
                ctx_size
            )
        } else {
            format!(
                "اجرای کامل روی کارت گرافیک ({} گیگابایت VRAM) با FlashAttention و زمینه {} توکن.",
                total_vram / 1024,
                ctx_size
            )
        };
        ModelLaunchRecommendation {
            recommended_quant,
            n_gpu_layers: 999,
            ctx_size,
            flash_attn: true,
            kv_cache_type,
            threads,
            estimated_vram_mb: model_size_mb.saturating_add(runtime_overhead_4k),
            fit_status: "full_gpu".to_string(),
            summary_fa,
        }
    } else if usable_vram >= 1_800 && model_size_mb > 0 {
        // Use real GGUF `block_count` when inspected; otherwise realistic transformer layer curve
        let total_layers: u32 = actual_block_count
            .filter(|&n| (4..=256).contains(&n))
            .unwrap_or_else(|| {
                if params_b <= 4.0 {
                    32
                } else if params_b <= 9.0 {
                    36
                } else if params_b <= 16.0 {
                    48
                } else if params_b <= 35.0 {
                    64
                } else {
                    80
                }
            });
        // Reserve full compute + KV + recurrent-state cache BEFORE slicing GPU weight layers
        let weight_budget = usable_vram.saturating_sub(runtime_overhead_4k);
        if weight_budget < 512 {
            let ctx_size = if ram_total_mb >= 16_000 { 4_096 } else { 2_048 };
            return ModelLaunchRecommendation {
                recommended_quant,
                n_gpu_layers: 0,
                ctx_size,
                flash_attn: false,
                kv_cache_type: "f16".to_string(),
                threads,
                estimated_vram_mb: 0,
                fit_status: "cpu_only".to_string(),
                summary_fa: format!(
                    "اجرا روی پردازنده ({} هسته) و رم سیستم ({} گیگابایت) برای جلوگیری از سرریز VRAM.",
                    threads,
                    ram_total_mb / 1024
                ),
            };
        }
        let ratio = (weight_budget as f64 / model_size_mb as f64).clamp(0.10, 0.82);
        let ngl = ((total_layers as f64 * ratio).floor() as u32)
            .clamp(4, total_layers.saturating_sub(4).max(4));
        let summary_fa = if is_apple_metal {
            format!(
                "اجرای ترکیبی Apple Metal + حافظه سیستم: {} از {} لایه روی GPU و مابقی روی RAM با حافظه KV فشرده (q8_0).",
                ngl, total_layers
            )
        } else {
            format!(
                "اجرای ترکیبی گرافیک + رم: {} از {} لایه روی GPU و مابقی روی RAM با حافظه KV فشرده (q8_0).",
                ngl, total_layers
            )
        };
        ModelLaunchRecommendation {
            recommended_quant,
            n_gpu_layers: ngl,
            ctx_size: 4_096,
            flash_attn: true,
            kv_cache_type: "q8_0".to_string(),
            threads,
            estimated_vram_mb: usable_vram,
            fit_status: "partial_offload".to_string(),
            summary_fa,
        }
    } else {
        let ctx_size = if ram_total_mb >= 16_000 { 4_096 } else { 2_048 };
        ModelLaunchRecommendation {
            recommended_quant,
            n_gpu_layers: 0,
            ctx_size,
            flash_attn: false,
            kv_cache_type: "f16".to_string(),
            threads,
            estimated_vram_mb: 0,
            fit_status: "cpu_only".to_string(),
            summary_fa: format!(
                "اجرا روی پردازنده ({} هسته) و رم سیستم ({} گیگابایت) بدون فشار بر VRAM.",
                threads,
                ram_total_mb / 1024
            ),
        }
    }
}

/// Computes a safe fallback launch config after detecting a VRAM OOM crash.
pub fn compute_oom_fallback(current_ngl: u32, current_ctx: u32) -> (u32, u32, String) {
    compute_smart_oom_fallback(current_ngl, current_ctx, None)
}

/// Layer-count-aware VRAM OOM step-down: prevents the classic bug where halving `99` -> `49`
/// on a 32-layer model still offloads all 32 layers with zero VRAM reduction.
pub fn compute_smart_oom_fallback(
    current_ngl: u32,
    current_ctx: u32,
    actual_block_count: Option<u32>,
) -> (u32, u32, String) {
    let blocks_opt = actual_block_count.filter(|&n| n > 0);
    let next_ngl = if let Some(blocks) = blocks_opt {
        if current_ngl >= blocks {
            // Step down meaningfully from full offload (e.g., 64 -> 38, 32 -> 19)
            ((blocks * 6) / 10).min(blocks.saturating_sub(4))
        } else if current_ngl > 16 {
            current_ngl / 2
        } else if current_ngl > 8 {
            current_ngl / 2
        } else {
            0
        }
    } else if current_ngl >= 999 {
        24
    } else if current_ngl > 16 {
        current_ngl / 2
    } else {
        0
    };
    let next_ctx = if current_ctx > 8192 {
        8192
    } else if current_ctx > 4096 {
        4096
    } else if current_ctx > 2048 {
        2048
    } else {
        current_ctx
    };
    (next_ngl, next_ctx, "q8_0".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recommends_full_gpu_for_12gb_nvidia_card() {
        let gpu = GpuAdapterInfo {
            name: "NVIDIA GeForce RTX 4070".to_string(),
            vendor: GpuVendor::Nvidia,
            vram_total_mb: 12_288,
            vram_free_mb: Some(11_500),
            driver_version: Some("566.14".to_string()),
            cuda_capable: true,
            compute_capability: Some("8.9".to_string()),
            pci_vendor_id: Some(0x10DE),
            source: "nvml".to_string(),
        };
        let rec = recommend_for_model(Some(&gpu), 32_768, 8, 4_600, 7.0);
        assert_eq!(rec.fit_status, "full_gpu");
        assert_eq!(rec.n_gpu_layers, 999);
        assert!(rec.flash_attn);
        assert_eq!(rec.recommended_quant, "Q6_K");
    }

    #[test]
    fn factors_live_free_vram_into_recommendation() {
        // 12 GB card under heavy load with only 3.5 GB free VRAM should downgrade to partial offload
        let busy_gpu = GpuAdapterInfo {
            name: "NVIDIA GeForce RTX 4070".to_string(),
            vendor: GpuVendor::Nvidia,
            vram_total_mb: 12_288,
            vram_free_mb: Some(3_500),
            driver_version: Some("566.14".to_string()),
            cuda_capable: true,
            compute_capability: Some("8.9".to_string()),
            pci_vendor_id: Some(0x10DE),
            source: "nvml".to_string(),
        };
        let rec = recommend_for_model(Some(&busy_gpu), 32_768, 8, 4_600, 7.0);
        assert_eq!(rec.fit_status, "partial_offload");
        assert!(rec.n_gpu_layers > 0 && rec.n_gpu_layers < 36);
    }

    #[test]
    fn recommends_partial_offload_for_4gb_gpu() {
        let gpu = GpuAdapterInfo {
            name: "NVIDIA GTX 1650".to_string(),
            vendor: GpuVendor::Nvidia,
            vram_total_mb: 4_096,
            vram_free_mb: Some(3_400),
            driver_version: None,
            cuda_capable: true,
            compute_capability: None,
            pci_vendor_id: Some(0x10DE),
            source: "dxgi".to_string(),
        };
        let rec = recommend_for_model(Some(&gpu), 16_384, 6, 4_600, 7.0);
        assert_eq!(rec.fit_status, "partial_offload");
        assert!(rec.n_gpu_layers > 0 && rec.n_gpu_layers < 36);
        assert_eq!(rec.kv_cache_type, "q8_0");
    }

    #[test]
    fn low_vram_igpu_defaults_to_cpu_and_old_nvidia_driver_blocks_cuda() {
        let igpu = GpuAdapterInfo {
            name: "Intel(R) UHD Graphics 630".to_string(),
            vendor: GpuVendor::Intel,
            vram_total_mb: 128,
            vram_free_mb: None,
            driver_version: None,
            cuda_capable: false,
            compute_capability: None,
            pci_vendor_id: Some(0x8086),
            source: "dxgi".to_string(),
        };
        assert_eq!(
            select_recommended_backend(&[igpu.clone()], Some(&igpu), false),
            "cpu"
        );

        let old_nv = GpuAdapterInfo {
            name: "NVIDIA RTX 3060".to_string(),
            vendor: GpuVendor::Nvidia,
            vram_total_mb: 12_288,
            vram_free_mb: Some(11_000),
            driver_version: Some("536.23".to_string()),
            cuda_capable: true,
            compute_capability: Some("8.6".to_string()),
            pci_vendor_id: Some(0x10DE),
            source: "nvml".to_string(),
        };
        // Even with CUDA pack installed, driver 536.23 < 550.54 must fall back to vulkan
        assert!(!is_nvidia_driver_cuda124_compatible(Some("536.23")));
        assert!(!is_nvidia_driver_cuda124_compatible(Some("550.53")));
        assert!(is_nvidia_driver_cuda124_compatible(Some("550.54")));
        assert!(is_nvidia_driver_cuda124_compatible(Some("566.14")));
        assert_eq!(
            select_recommended_backend(&[old_nv.clone()], Some(&old_nv), true),
            "vulkan"
        );

        let new_nv = GpuAdapterInfo {
            driver_version: Some("550.54".to_string()),
            ..old_nv
        };
        assert_eq!(
            select_recommended_backend(&[new_nv.clone()], Some(&new_nv), true),
            "cuda"
        );
    }

    #[test]
    fn oom_fallback_steps_down_safely() {
        assert_eq!(compute_oom_fallback(999, 8192), (24, 4096, "q8_0".to_string()));
        assert_eq!(compute_oom_fallback(24, 4096), (12, 2048, "q8_0".to_string()));
        assert_eq!(compute_oom_fallback(12, 2048), (0, 2048, "q8_0".to_string()));
        // Layer-aware OOM fallback for 64-layer 27B hybrid model
        assert_eq!(
            compute_smart_oom_fallback(999, 8192, Some(64)),
            (38, 4096, "q8_0".to_string())
        );
        // On a 32-layer model, `99` must step below 32 (not to 49 which is still full offload!)
        assert_eq!(
            compute_smart_oom_fallback(99, 4096, Some(32)),
            (19, 2048, "q8_0".to_string())
        );
    }

    #[test]
    fn recommends_partial_offload_with_rs_cache_headroom_for_27b_hybrid_on_16gb_gpu() {
        let gpu_16gb = GpuAdapterInfo {
            name: "NVIDIA RTX 4080 16GB".to_string(),
            vendor: GpuVendor::Nvidia,
            vram_total_mb: 16_384,
            vram_free_mb: Some(15_200),
            driver_version: Some("566.14".to_string()),
            cuda_capable: true,
            compute_capability: Some("8.9".to_string()),
            pci_vendor_id: Some(0x10DE),
            source: "nvml".to_string(),
        };
        // 16.5 GB Qwen3.8-27B Q4_K_M with 64 layers & recurrent-state cache MUST partial-offload safely
        let rec = recommend_for_model_detailed(
            Some(&gpu_16gb),
            32_768,
            8,
            16_900,
            27.0,
            Some(64),
            true,
        );
        assert_eq!(rec.fit_status, "partial_offload");
        assert!(rec.n_gpu_layers >= 20 && rec.n_gpu_layers <= 52, "got {}", rec.n_gpu_layers);
        assert_eq!(rec.kv_cache_type, "q8_0");
    }

    #[test]
    fn recommends_metal_and_full_gpu_offload_for_apple_silicon() {
        assert_eq!(serde_json::to_string(&GpuVendor::Apple).unwrap(), "\"apple\"");

        // 16 GB Apple Silicon Mac -> ~12 GB (75%) Metal wired unified memory
        let ram_total_mb = 16_384;
        let apple_gpu = GpuAdapterInfo {
            name: "Apple M3 Pro".to_string(),
            vendor: GpuVendor::Apple,
            vram_total_mb: (ram_total_mb * 3) / 4,
            vram_free_mb: None,
            driver_version: None,
            cuda_capable: false,
            compute_capability: None,
            pci_vendor_id: None,
            source: "metal".to_string(),
        };

        assert_eq!(
            select_recommended_backend(&[apple_gpu.clone()], Some(&apple_gpu), false),
            "metal"
        );

        let rec = recommend_for_model(Some(&apple_gpu), ram_total_mb, 11, 4_600, 7.0);
        assert_eq!(rec.fit_status, "full_gpu");
        assert_eq!(rec.n_gpu_layers, 999);
        assert!(rec.flash_attn);
        assert!(rec.summary_fa.contains("Apple Metal"));
    }

    #[test]
    fn parses_macos_system_profiler_json_for_intel_macs() {
        let json = r#"{
            "SPDisplaysDataType": [
                {
                    "_name": "Intel UHD Graphics 630",
                    "sppci_model": "Intel UHD Graphics 630",
                    "sppci_vendor": "sppci_vendor_intel",
                    "spdisplays_vram_shared": "1536 MB",
                    "spdisplays_mtlgpufamilysupport": "spdisplays_metal"
                },
                {
                    "_name": "AMD Radeon Pro 5500M",
                    "sppci_model": "AMD Radeon Pro 5500M",
                    "sppci_vendor": "sppci_vendor_amd",
                    "spdisplays_vram": "8 GB",
                    "spdisplays_mtlgpufamilysupport": "spdisplays_metal"
                }
            ]
        }"#;

        let gpus = parse_macos_system_profiler_gpus(json);
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].vendor, GpuVendor::Intel);
        assert_eq!(gpus[0].vram_total_mb, 1536);
        assert_eq!(
            select_recommended_backend(&[gpus[0].clone()], Some(&gpus[0]), false),
            "cpu"
        );

        assert_eq!(gpus[1].vendor, GpuVendor::Amd);
        assert_eq!(gpus[1].vram_total_mb, 8192);
        assert_eq!(gpus[1].source, "metal");
        assert_eq!(
            select_recommended_backend(&gpus, Some(&gpus[1]), false),
            "metal"
        );
    }
}
