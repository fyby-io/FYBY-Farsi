pub mod cuda_pack;
pub mod dxgi;
pub mod nvml;

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

use crate::error::AppError;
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

/// Hardware-derived runtime tuning parameters passed to `llama-server`
/// (`-tb`, `-b`, `-ub`, `-np`, and `--cache-reuse`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarPerformanceTuning {
    pub threads_batch: u32,
    pub batch_size: u32,
    pub ubatch_size: u32,
    pub parallel_slots: u32,
    pub cache_reuse_tokens: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareProfile {
    pub os: String,
    pub arch: String,
    pub cpu_name: String,
    pub cpu_cores_physical: usize,
    pub cpu_cores_logical: usize,
    #[serde(default)]
    pub cpu_cores_performance: Option<usize>,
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

const HARDWARE_CACHE_TTL: Duration = Duration::from_secs(5);

struct StaticHardwareInfo {
    cpu_name: String,
    cpu_cores_physical: usize,
    cpu_cores_logical: usize,
    cpu_cores_performance: Option<usize>,
    ram_total_mb: u64,
    #[cfg(target_os = "macos")]
    macos_gpus: Vec<GpuAdapterInfo>,
    #[cfg(not(target_os = "macos"))]
    dxgi_gpus: Vec<GpuAdapterInfo>,
}

#[derive(Clone)]
struct CachedCudaStatus {
    captured_at: Instant,
    cuda_dir: PathBuf,
    status: cuda_pack::CudaPackStatus,
}

#[derive(Clone)]
struct LiveHardwareSnapshot {
    captured_at: Instant,
    cuda_dir: PathBuf,
    ram_available_mb: u64,
    #[cfg(not(target_os = "macos"))]
    nvml_gpus: Vec<GpuAdapterInfo>,
    cuda_status: cuda_pack::CudaPackStatus,
}

#[derive(Default)]
struct LiveHardwareCache {
    generation: u64,
    snapshot: Option<LiveHardwareSnapshot>,
    cuda_status: Option<CachedCudaStatus>,
}

static STATIC_HARDWARE: OnceLock<StaticHardwareInfo> = OnceLock::new();
static LIVE_HARDWARE_CACHE: OnceLock<Mutex<LiveHardwareCache>> = OnceLock::new();

fn live_cache_mutex() -> &'static Mutex<LiveHardwareCache> {
    LIVE_HARDWARE_CACHE.get_or_init(|| Mutex::new(LiveHardwareCache::default()))
}

fn static_hardware_info() -> &'static StaticHardwareInfo {
    STATIC_HARDWARE.get_or_init(|| {
        let sys = System::new_with_specifics(
            RefreshKind::nothing()
                .with_memory(MemoryRefreshKind::nothing().with_ram())
                .with_cpu(CpuRefreshKind::nothing()),
        );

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
        #[cfg(target_os = "macos")]
        let cpu_cores_performance = probe_macos_performance_cores(cpu_cores_physical);
        #[cfg(not(target_os = "macos"))]
        let cpu_cores_performance = None;
        let ram_total_mb = sys.total_memory() / (1024 * 1024);

        #[cfg(target_os = "macos")]
        let macos_gpus = probe_macos_gpus(ram_total_mb);

        #[cfg(not(target_os = "macos"))]
        let dxgi_gpus = dxgi::probe_dxgi_gpus();

        StaticHardwareInfo {
            cpu_name,
            cpu_cores_physical,
            cpu_cores_logical,
            cpu_cores_performance,
            ram_total_mb,
            #[cfg(target_os = "macos")]
            macos_gpus,
            #[cfg(not(target_os = "macos"))]
            dxgi_gpus,
        }
    })
}

fn inspect_cuda_pack_with_ttl(paths: &AppPaths, ttl: Duration) -> cuda_pack::CudaPackStatus {
    let cuda_dir = paths.cuda_dir();
    let gen_before = {
        let guard = live_cache_mutex().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref entry) = guard.snapshot {
            if entry.cuda_dir == cuda_dir && entry.captured_at.elapsed() < ttl {
                return entry.cuda_status.clone();
            }
        }
        if let Some(ref entry) = guard.cuda_status {
            if entry.cuda_dir == cuda_dir && entry.captured_at.elapsed() < ttl {
                return entry.status.clone();
            }
        }
        guard.generation
    };

    let status = cuda_pack::inspect_cuda_pack(paths);

    let mut guard = live_cache_mutex().lock().unwrap_or_else(|e| e.into_inner());
    if guard.generation == gen_before {
        guard.cuda_status = Some(CachedCudaStatus {
            captured_at: Instant::now(),
            cuda_dir,
            status: status.clone(),
        });
    }
    status
}

fn probe_live_hardware(paths: &AppPaths, ttl: Duration) -> LiveHardwareSnapshot {
    let cuda_dir = paths.cuda_dir();
    let (gen_before, cached_cuda) = {
        let guard = live_cache_mutex().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref entry) = guard.snapshot {
            if entry.cuda_dir == cuda_dir && entry.captured_at.elapsed() < ttl {
                return entry.clone();
            }
        }
        let reusable_cuda = if ttl > Duration::ZERO {
            guard
                .cuda_status
                .as_ref()
                .filter(|c| c.cuda_dir == cuda_dir && c.captured_at.elapsed() < ttl)
                .map(|c| c.status.clone())
        } else {
            None
        };
        (guard.generation, reusable_cuda)
    };

    let mut sys = System::new();
    sys.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
    #[cfg(target_os = "macos")]
    let ram_available_mb = {
        let total_mb = sys.total_memory() / (1024 * 1024);
        let probed_mb = probe_macos_available_memory_mb().unwrap_or_else(|| {
            sys.total_memory().saturating_sub(sys.used_memory()) / (1024 * 1024)
        });
        if total_mb > 0 {
            probed_mb.min(total_mb)
        } else {
            probed_mb
        }
    };
    #[cfg(not(target_os = "macos"))]
    let ram_available_mb = sys.available_memory() / (1024 * 1024);

    #[cfg(not(target_os = "macos"))]
    let nvml_gpus = nvml::probe_nvml_gpus();

    let cuda_status = cached_cuda.unwrap_or_else(|| cuda_pack::inspect_cuda_pack(paths));
    let now = Instant::now();

    let snapshot = LiveHardwareSnapshot {
        captured_at: now,
        cuda_dir: cuda_dir.clone(),
        ram_available_mb,
        #[cfg(not(target_os = "macos"))]
        nvml_gpus,
        cuda_status: cuda_status.clone(),
    };

    let mut guard = live_cache_mutex().lock().unwrap_or_else(|e| e.into_inner());
    if guard.generation == gen_before {
        guard.snapshot = Some(snapshot.clone());
        guard.cuda_status = Some(CachedCudaStatus {
            captured_at: now,
            cuda_dir,
            status: cuda_status,
        });
    }
    snapshot
}

/// Clears the cached live hardware snapshot and CUDA pack status so the next probe
/// immediately refreshes available RAM, NVML free VRAM, and CUDA pack status.
pub fn invalidate_hardware_cache() {
    let mut guard = live_cache_mutex().lock().unwrap_or_else(|e| e.into_inner());
    guard.generation = guard.generation.wrapping_add(1);
    guard.snapshot = None;
    guard.cuda_status = None;
}

/// Populates live `vram_free_mb` for Apple Silicon Metal unified-memory GPUs by
/// clamping live macOS available RAM to the Metal working-set limit (`vram_total_mb`).
fn apply_apple_silicon_live_memory(gpus: &mut [GpuAdapterInfo], ram_available_mb: u64) {
    for gpu in gpus {
        if gpu.vendor == GpuVendor::Apple && gpu.source == "metal" {
            gpu.vram_free_mb = Some(ram_available_mb.min(gpu.vram_total_mb));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_hardware_profile_from_parts(
    cpu_name: String,
    cpu_cores_physical: usize,
    cpu_cores_logical: usize,
    cpu_cores_performance: Option<usize>,
    ram_total_mb: u64,
    ram_available_mb: u64,
    mut gpus: Vec<GpuAdapterInfo>,
    cuda_status: cuda_pack::CudaPackStatus,
) -> HardwareProfile {
    apply_apple_silicon_live_memory(&mut gpus, ram_available_mb);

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

    let recommended_backend =
        select_recommended_backend(&gpus, primary_gpu.as_ref(), cuda_status.installed);

    let default_recommendation = recommend_for_model(
        primary_gpu.as_ref(),
        ram_total_mb,
        cpu_cores_physical,
        cpu_cores_performance,
        4_500, // default ~7B Q4_K_M model (~4.5 GB)
        7.0,
    );

    HardwareProfile {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        cpu_name,
        cpu_cores_physical,
        cpu_cores_logical,
        cpu_cores_performance,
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

fn build_hardware_profile(paths: &AppPaths, ttl: Duration) -> HardwareProfile {
    let static_hw = static_hardware_info();
    let live = probe_live_hardware(paths, ttl);

    #[cfg(target_os = "macos")]
    let gpus = static_hw.macos_gpus.clone();

    #[cfg(not(target_os = "macos"))]
    let gpus = merge_gpu_lists(live.nvml_gpus, static_hw.dxgi_gpus.clone());

    build_hardware_profile_from_parts(
        static_hw.cpu_name.clone(),
        static_hw.cpu_cores_physical,
        static_hw.cpu_cores_logical,
        static_hw.cpu_cores_performance,
        static_hw.ram_total_mb,
        live.ram_available_mb,
        gpus,
        live.cuda_status,
    )
}

/// Probes host CPU, RAM, and platform GPUs (Apple Metal on macOS; DXGI + dynamic `nvml.dll` on Windows;
/// sysfs + libnvidia-ml on Linux), merging live VRAM metrics and computing default launch recommendations.
/// Static CPU/GPU topology is cached for the process lifetime while live metrics (available RAM,
/// NVML free VRAM, CUDA pack status) are cached lock-free for 5 seconds.
pub fn probe_hardware(paths: &AppPaths) -> HardwareProfile {
    build_hardware_profile(paths, HARDWARE_CACHE_TTL)
}

/// Invalidates the live hardware cache and immediately probes fresh available RAM, NVML free
/// VRAM, and CUDA pack status, repopulating the shared cache with the fresh snapshot.
pub fn probe_hardware_fresh(paths: &AppPaths) -> HardwareProfile {
    invalidate_hardware_cache();
    build_hardware_profile(paths, Duration::ZERO)
}

/// Async wrapper around [`probe_hardware`] that clones [`AppPaths`] and executes
/// the blocking OS/GPU hardware inspection on Tokio's blocking thread pool.
pub async fn probe_hardware_async(paths: &AppPaths) -> Result<HardwareProfile, AppError> {
    let paths = paths.clone();
    tokio::task::spawn_blocking(move || probe_hardware(&paths))
        .await
        .map_err(|e| AppError::Io(format!("Hardware probe task failed: {e}")))
}

/// Async wrapper around [`probe_hardware_fresh`] for manual hardware refreshes and
/// post-unload / VRAM-handoff probes.
pub async fn probe_hardware_fresh_async(paths: &AppPaths) -> Result<HardwareProfile, AppError> {
    let paths = paths.clone();
    tokio::task::spawn_blocking(move || probe_hardware_fresh(&paths))
        .await
        .map_err(|e| AppError::Io(format!("Hardware probe task failed: {e}")))
}

/// Inspects CUDA runtime pack status backed by the shared TTL + generation-invalidated
/// `LiveHardwareCache` so concurrent startup `probe_system_hardware` + `get_cuda_pack_status`
/// calls share results without double-scanning the CUDA directory.
pub fn inspect_cuda_pack_cached(paths: &AppPaths) -> cuda_pack::CudaPackStatus {
    inspect_cuda_pack_with_ttl(paths, HARDWARE_CACHE_TTL)
}

/// Async wrapper around [`inspect_cuda_pack_cached`] running on Tokio's blocking pool.
pub async fn inspect_cuda_pack_cached_async(
    paths: &AppPaths,
) -> Result<cuda_pack::CudaPackStatus, AppError> {
    let paths = paths.clone();
    tokio::task::spawn_blocking(move || inspect_cuda_pack_cached(&paths))
        .await
        .map_err(|e| AppError::Io(format!("CUDA pack inspection task failed: {e}")))
}

/// Validates an optional performance-core count against the host's physical core count.
/// Returns `Some(p)` only when `1 <= p <= cpu_cores_physical.max(1)`.
pub fn validated_performance_cores(
    cpu_cores_physical: usize,
    cpu_cores_performance: Option<usize>,
) -> Option<usize> {
    let physical = cpu_cores_physical.max(1);
    cpu_cores_performance.filter(|&p| p >= 1 && p <= physical)
}

/// Returns the effective compute core count for GGML worker sizing:
/// validated performance cores (e.g., Apple Silicon P-cores) when available,
/// otherwise physical CPU cores (clamped to at least 1).
pub fn effective_compute_cores(
    cpu_cores_physical: usize,
    cpu_cores_performance: Option<usize>,
) -> usize {
    validated_performance_cores(cpu_cores_physical, cpu_cores_performance)
        .unwrap_or_else(|| cpu_cores_physical.max(1))
}

/// Parses macOS `vm_stat` output to compute reclaimable/available RAM in MiB as
/// `(free.saturating_sub(speculative) + inactive + purgeable) * page_size / 1 MiB`.
///
/// Avoids `sysinfo 0.33.1`'s macOS `available_memory()` bug which double-subtracts
/// `compressor_page_count` from `free + inactive + purgeable` and severely under-reports
/// live unified memory on active Apple Silicon Macs.
#[cfg(any(target_os = "macos", test))]
fn parse_macos_vm_stat_available_mb(raw: &str) -> Option<u64> {
    let mut page_size: Option<u64> = None;
    let mut pages_free: Option<u64> = None;
    let mut pages_inactive: Option<u64> = None;
    let mut pages_speculative: u64 = 0;
    let mut pages_purgeable: u64 = 0;

    for line in raw.lines() {
        let trimmed = line.trim();
        if page_size.is_none() {
            if let Some(pos) = trimmed.find("page size of ") {
                let after = &trimmed[pos + "page size of ".len()..];
                let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(ps) = digits.parse::<u64>() {
                    if ps > 0 {
                        page_size = Some(ps);
                    }
                }
            }
            continue;
        }

        let Some((label, value_part)) = trimmed.split_once(':') else {
            continue;
        };
        let value_str = value_part.trim().trim_end_matches('.');
        let Ok(count) = value_str.parse::<u64>() else {
            continue;
        };
        match label.trim() {
            "Pages free" => pages_free = Some(count),
            "Pages inactive" => pages_inactive = Some(count),
            "Pages speculative" => pages_speculative = count,
            "Pages purgeable" => pages_purgeable = count,
            _ => {}
        }
    }

    let ps = page_size?;
    let free = pages_free?;
    let inactive = pages_inactive?;
    let reclaimable_pages = free
        .saturating_sub(pages_speculative)
        .saturating_add(inactive)
        .saturating_add(pages_purgeable);
    let available_bytes = (reclaimable_pages as u128).saturating_mul(ps as u128);
    Some((available_bytes / (1024 * 1024)) as u64)
}

#[cfg(target_os = "macos")]
fn probe_macos_available_memory_mb() -> Option<u64> {
    let raw = std::process::Command::new("/usr/bin/vm_stat")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())?;
    parse_macos_vm_stat_available_mb(&raw)
}

#[cfg(any(target_os = "macos", test))]
fn parse_performance_core_count(raw: &str, cpu_cores_physical: usize) -> Option<usize> {
    let parsed = raw.trim().parse::<usize>().ok()?;
    validated_performance_cores(cpu_cores_physical, Some(parsed))
}

#[cfg(target_os = "macos")]
fn probe_macos_performance_cores(cpu_cores_physical: usize) -> Option<usize> {
    if !cfg!(target_arch = "aarch64") {
        return None;
    }
    let raw = std::process::Command::new("sysctl")
        .args(["-n", "hw.perflevel0.physicalcpu"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())?;
    parse_performance_core_count(&raw, cpu_cores_physical)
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
    let Some(entries) = root.get("SPDisplaysDataType").and_then(|v| v.as_array()) else {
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

/// Optional GGUF attention metadata extracted from a local model header.
/// Enables exact per-token KV cache sizing instead of parameter-count heuristics.
#[derive(Debug, Clone, Copy, Default)]
pub struct GgufKvMetadata {
    pub context_length: Option<u32>,
    pub head_count: Option<u32>,
    pub head_count_kv: Option<f64>,
    pub key_length: Option<u32>,
    pub value_length: Option<u32>,
    pub embedding_length: Option<u32>,
}

/// Returns effective bytes per KV cache element matching `llama.cpp` ggml block layouts:
/// - `f16` / `bf16`: 2.0 bytes/element
/// - `q8_0`: 34 bytes per 32-element block (1.0625 bytes/element)
/// - `q4_0`: 18 bytes per 32-element block (0.5625 bytes/element)
/// - `q4_1`: 20 bytes per 32-element block (0.625 bytes/element: 2B scale + 2B min + 16B nibbles)
/// - `f32`: 4.0 bytes/element
pub fn kv_cache_bytes_per_element(kv_cache_type: &str) -> f64 {
    match kv_cache_type.trim().to_ascii_lowercase().as_str() {
        "f16" | "bf16" => 2.0,
        "q8_0" => 34.0 / 32.0,
        "q4_0" => 18.0 / 32.0,
        "q4_1" => 20.0 / 32.0,
        "f32" => 4.0,
        _ => 2.0,
    }
}

/// Estimates KV cache footprint in MiB for a given context length and KV quantization type.
/// Returns `(estimated_mb, used_exact_gguf_math)`.
///
/// When GGUF `block_count`, `head_count_kv`, and head dimensions (`key_length`/`value_length`,
/// or derived `embedding_length / head_count`) are available, computes exact `llama.cpp` KV memory:
/// `block_count * head_count_kv * (key_dim + value_dim) * bytes_per_element * ctx_size / 1_048_576`.
/// Otherwise falls back to the parameter-count heuristic scaled by context length and KV type.
pub fn estimate_kv_cache_mb(
    params_b: f32,
    block_count: Option<u32>,
    kv_meta: Option<&GgufKvMetadata>,
    ctx_size: u32,
    kv_cache_type: &str,
) -> (u64, bool) {
    let bytes_per_elem = kv_cache_bytes_per_element(kv_cache_type);

    if let (Some(layers), Some(meta)) = (block_count.filter(|&n| n > 0), kv_meta) {
        if let Some(n_head_kv) = meta.head_count_kv.filter(|&n| n.is_finite() && n > 0.0) {
            let derived_head_dim = match (
                meta.embedding_length.filter(|&n| n > 0),
                meta.head_count.filter(|&n| n > 0),
            ) {
                (Some(emb), Some(hc)) => {
                    let d = emb / hc;
                    (d > 0).then_some(d)
                }
                _ => None,
            };

            let key_dim = meta
                .key_length
                .filter(|&n| n > 0)
                .or(derived_head_dim)
                .or_else(|| meta.value_length.filter(|&n| n > 0));
            let val_dim = meta
                .value_length
                .filter(|&n| n > 0)
                .or(derived_head_dim)
                .or(key_dim);

            if let (Some(dk), Some(dv)) = (key_dim, val_dim) {
                let elements_per_token = (layers as f64) * n_head_kv * ((dk as f64) + (dv as f64));
                let total_bytes = elements_per_token * bytes_per_elem * (ctx_size as f64);
                let mb = (total_bytes / (1024.0 * 1024.0)).ceil() as u64;
                return (mb.max(1), true);
            }
        }
    }

    // Fallback: parameter-based heuristic (baseline calibrated at 4096 tokens with q8_0)
    let base_4k_q8 = ((params_b.max(1.0) * 70.0) as f64).max(320.0);
    let ctx_scale = (ctx_size as f64) / 4_096.0;
    let quant_scale = bytes_per_elem / (34.0 / 32.0);
    let fallback_mb = (base_4k_q8 * ctx_scale * quant_scale).ceil() as u64;
    (fallback_mb.max(1), false)
}

/// Vision encoder scratchpad memory (MiB) reserved alongside `mmproj` weights
/// when a multimodal projector is attached.
pub const MMPROJ_VISION_SCRATCHPAD_MB: u64 = 512;

/// Computes total GPU VRAM overhead in MiB for an attached `mmproj` vision projector:
/// projector weights plus vision encoder compute scratchpad (`MMPROJ_VISION_SCRATCHPAD_MB`).
/// Returns `0` when `mmproj_size_mb == 0` so text-only model budgets stay unchanged.
pub fn estimate_mmproj_vram_overhead_mb(mmproj_size_mb: u64) -> u64 {
    if mmproj_size_mb == 0 {
        0
    } else {
        mmproj_size_mb.saturating_add(MMPROJ_VISION_SCRATCHPAD_MB)
    }
}

/// Computes recommended quantization, GPU offload layers (`-ngl`), FlashAttention,
/// KV cache quantization (`q8_0`), and context size for a given model size.
/// Factors in live `vram_free_mb` (when reported by NVML or Apple Silicon unified memory)
/// so active games/browsers occupying memory don't trigger immediate OOM crashes.
pub fn recommend_for_model(
    primary_gpu: Option<&GpuAdapterInfo>,
    ram_total_mb: u64,
    cpu_cores_physical: usize,
    cpu_cores_performance: Option<usize>,
    model_size_mb: u64,
    params_b: f32,
) -> ModelLaunchRecommendation {
    recommend_for_model_detailed(
        primary_gpu,
        ram_total_mb,
        cpu_cores_physical,
        cpu_cores_performance,
        model_size_mb,
        params_b,
        None,
        false,
        None,
        0,
    )
}

/// Hardware-aware recommendation that incorporates parsed GGUF layer count (`block_count`),
/// GGUF attention dimensions (`GgufKvMetadata`) for exact quantized KV cache math,
/// hybrid recurrent-state (`rs cache`, e.g., Qwen3-Next / Qwen3.8 / Mamba / DeltaNet)
/// memory overhead, and optional `mmproj` vision projector weights + scratchpad memory
/// so large or multimodal imported models never overshoot GPU VRAM on first load.
#[allow(clippy::too_many_arguments)]
pub fn recommend_for_model_detailed(
    primary_gpu: Option<&GpuAdapterInfo>,
    ram_total_mb: u64,
    cpu_cores_physical: usize,
    cpu_cores_performance: Option<usize>,
    model_size_mb: u64,
    params_b: f32,
    actual_block_count: Option<u32>,
    has_recurrent_state: bool,
    kv_meta: Option<&GgufKvMetadata>,
    mmproj_size_mb: u64,
) -> ModelLaunchRecommendation {
    let threads = match validated_performance_cores(cpu_cores_physical, cpu_cores_performance) {
        Some(p_cores) => p_cores.clamp(1, 16) as u32,
        None => (cpu_cores_physical.saturating_sub(1)).clamp(2, 16) as u32,
    };
    let total_vram = primary_gpu.map(|g| g.vram_total_mb).unwrap_or(0);
    // Keep ~1.25 GB VRAM headroom from total (Windows DWM + WebView2 + Vulkan allocator fragmentation),
    // and when live free VRAM is known from NVML, cap by `vram_free_mb - 640 MB` headroom.
    let from_total = total_vram.saturating_sub(1250);
    let usable_vram = match primary_gpu.and_then(|g| g.vram_free_mb) {
        Some(free_mb) => from_total.min(free_mb.saturating_sub(640)),
        None => from_total,
    };

    let ctx_ceiling = kv_meta.and_then(|m| m.context_length).filter(|&c| c >= 512);
    let clamp_ctx = |c: u32| ctx_ceiling.map(|limit| c.min(limit)).unwrap_or(c);
    let tier_4k = clamp_ctx(4_096);
    let tier_8k = clamp_ctx(8_192);
    let tier_16k = clamp_ctx(16_384);

    let (kv_4k_q8, used_exact_kv) =
        estimate_kv_cache_mb(params_b, actual_block_count, kv_meta, tier_4k, "q8_0");

    // Compute graph scratchpad + output head + hybrid recurrent-state (`rs cache`, ~600-800 MB on 27B DeltaNet)
    // + optional mmproj vision projector weights and vision encoder scratchpad.
    let mmproj_overhead_mb = estimate_mmproj_vram_overhead_mb(mmproj_size_mb);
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
        base_compute
            .saturating_add(rs_cache_mb)
            .saturating_add(mmproj_overhead_mb)
    };
    let runtime_overhead_4k = kv_4k_q8.saturating_add(compute_and_rs_overhead_mb);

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
        let base_vram = model_size_mb.saturating_add(compute_and_rs_overhead_mb);
        let (kv_16k_f16, _) =
            estimate_kv_cache_mb(params_b, actual_block_count, kv_meta, tier_16k, "f16");
        let (kv_16k_q8, _) =
            estimate_kv_cache_mb(params_b, actual_block_count, kv_meta, tier_16k, "q8_0");
        let (kv_8k_q8, _) =
            estimate_kv_cache_mb(params_b, actual_block_count, kv_meta, tier_8k, "q8_0");

        let (ctx_size, kv_cache_type, chosen_kv_mb) =
            if usable_vram >= base_vram.saturating_add(kv_16k_f16) {
                (tier_16k, "f16".to_string(), kv_16k_f16)
            } else if usable_vram >= base_vram.saturating_add(kv_16k_q8) {
                (tier_16k, "q8_0".to_string(), kv_16k_q8)
            } else if usable_vram >= base_vram.saturating_add(kv_8k_q8) {
                (tier_8k, "q8_0".to_string(), kv_8k_q8)
            } else {
                (tier_4k, "q8_0".to_string(), kv_4k_q8)
            };

        let estimated_vram_mb = base_vram.saturating_add(chosen_kv_mb);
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
            estimated_vram_mb,
            fit_status: "full_gpu".to_string(),
            summary_fa,
        }
    } else if usable_vram >= 1_800 && model_size_mb > 0 {
        let valid_actual_layers = actual_block_count.filter(|&n| (4..=256).contains(&n));
        // Use real GGUF `block_count` when inspected; otherwise realistic transformer layer curve
        let total_layers: u32 = valid_actual_layers.unwrap_or(if params_b <= 4.0 {
            32
        } else if params_b <= 9.0 {
            36
        } else if params_b <= 16.0 {
            48
        } else if params_b <= 35.0 {
            64
        } else {
            80
        });
        let has_exact_layer_and_kv = valid_actual_layers.is_some() && used_exact_kv;

        // Reserve full compute + KV + recurrent-state cache BEFORE slicing GPU weight layers
        let min_weight_budget = usable_vram.saturating_sub(runtime_overhead_4k);
        if min_weight_budget < 512 {
            let ctx_size = clamp_ctx(if ram_total_mb >= 16_000 { 4_096 } else { 2_048 });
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

        let (ctx_size, ngl, estimated_vram_mb) = if has_exact_layer_and_kv {
            // Reserve ~20% OS RAM headroom (clamped 2 GB .. 6 GB) so CPU-resident layers never exhaust RAM
            let usable_ram_mb = ram_total_mb.saturating_sub((ram_total_mb / 5).clamp(2_048, 6_144));
            let max_ngl = total_layers.saturating_sub(1).max(1);

            let eval_tier = |candidate_ctx: u32| -> Option<(u32, u32, u64, u64, u64, u64)> {
                let (kv_mb, _) = estimate_kv_cache_mb(
                    params_b,
                    actual_block_count,
                    kv_meta,
                    candidate_ctx,
                    "q8_0",
                );
                let overhead = compute_and_rs_overhead_mb.saturating_add(kv_mb);
                let weight_budget = usable_vram.saturating_sub(overhead);
                if weight_budget < 512 {
                    return None;
                }
                let ratio = (weight_budget as f64 / model_size_mb as f64).clamp(0.10, 0.95);
                let candidate_ngl =
                    ((total_layers as f64 * ratio).floor() as u32).clamp(1, max_ngl);
                let gpu_weights_mb = ((model_size_mb as f64)
                    * (candidate_ngl as f64 / total_layers as f64))
                    .round() as u64;
                let cpu_weights_mb = model_size_mb.saturating_sub(gpu_weights_mb);
                let est_vram = gpu_weights_mb.saturating_add(overhead).min(usable_vram);
                Some((
                    candidate_ctx,
                    candidate_ngl,
                    kv_mb,
                    overhead,
                    cpu_weights_mb,
                    est_vram,
                ))
            };

            let mut selected: Option<(u32, u32, u64)> = None;
            for candidate_ctx in [tier_16k, tier_8k] {
                if candidate_ctx <= tier_4k {
                    continue;
                }
                if candidate_ctx >= 16_384 && (usable_vram < 8_192 || ram_total_mb < 24_000) {
                    continue;
                }
                if let Some((ctx, candidate_ngl, kv_mb, overhead, cpu_weights_mb, est_vram)) =
                    eval_tier(candidate_ctx)
                {
                    let weight_budget = usable_vram.saturating_sub(overhead);
                    // On Apple Silicon unified memory, GPU weights + KV + compute + CPU weights all
                    // come out of the same physical RAM pool (do not double-count unified memory).
                    let ram_needed_mb = if is_apple_metal {
                        model_size_mb.saturating_add(overhead).saturating_add(512)
                    } else {
                        cpu_weights_mb.saturating_add(512)
                    };
                    let max_kv_share = if candidate_ctx >= 16_384 {
                        usable_vram / 6
                    } else {
                        usable_vram / 4
                    };
                    if weight_budget >= 1_024
                        && kv_mb <= max_kv_share
                        && ram_needed_mb <= usable_ram_mb
                    {
                        selected = Some((ctx, candidate_ngl, est_vram));
                        break;
                    }
                }
            }

            if let Some(choice) = selected {
                choice
            } else {
                let (
                    mut chosen_ctx,
                    mut chosen_ngl,
                    _kv,
                    overhead_4k,
                    cpu_weights_mb,
                    mut est_vram,
                ) = eval_tier(tier_4k).unwrap_or((
                    tier_4k,
                    1,
                    kv_4k_q8,
                    runtime_overhead_4k,
                    model_size_mb,
                    usable_vram,
                ));
                let ram_needed_4k = if is_apple_metal {
                    model_size_mb
                        .saturating_add(overhead_4k)
                        .saturating_add(512)
                } else {
                    cpu_weights_mb.saturating_add(512)
                };
                // If system RAM is tight even at 4K, step context down to 2K when possible
                if ram_needed_4k > usable_ram_mb && chosen_ctx > 2_048 {
                    let tight_ctx = clamp_ctx(2_048);
                    if let Some((ctx, c_ngl, _kv2, _ov2, _cpu2, ev2)) = eval_tier(tight_ctx) {
                        chosen_ctx = ctx;
                        chosen_ngl = c_ngl;
                        est_vram = ev2;
                    }
                }
                (chosen_ctx, chosen_ngl, est_vram)
            }
        } else {
            let ratio = (min_weight_budget as f64 / model_size_mb as f64).clamp(0.10, 0.82);
            let ngl = ((total_layers as f64 * ratio).floor() as u32)
                .clamp(4, total_layers.saturating_sub(4).max(4));
            (tier_4k, ngl, usable_vram)
        };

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
            ctx_size,
            flash_attn: true,
            kv_cache_type: "q8_0".to_string(),
            threads,
            estimated_vram_mb,
            fit_status: "partial_offload".to_string(),
            summary_fa,
        }
    } else {
        let ctx_size = clamp_ctx(if ram_total_mb >= 16_000 { 4_096 } else { 2_048 });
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

/// Derives safe hardware-aware prompt-processing threads (`-tb`), logical/physical batch sizes
/// (`-b`/`-ub`), parallel server slots (`-np`), and prefix cache reuse threshold (`--cache-reuse`)
/// from the detected `HardwareProfile`, active backend, target context size, and model architecture.
///
/// Guardrails:
/// - Always clamps `batch_size` and `ubatch_size` to `ctx_size` (and `ubatch_size <= batch_size`).
/// - Steps down `ubatch_size` on CPU-only and VRAM OOM recovery launches to avoid scratchpad spikes.
/// - Forces `parallel_slots = 1` on CPU-only, low-VRAM, OOM recovery, small context (`< 2048`),
///   and hybrid SSM/DeltaNet models (`has_recurrent_state`, where extra slots multiply `rs cache`
///   VRAM); enables `2` slots (paired with `--kv-unified`) only on capable GPUs with `>= 2048` ctx.
pub fn derive_sidecar_performance_tuning(
    hw: &HardwareProfile,
    backend: &str,
    ctx_size: u32,
    is_oom_recovery: bool,
    has_recurrent_state: bool,
) -> SidecarPerformanceTuning {
    let safe_ctx = ctx_size.max(512);
    let decode_threads = hw.default_recommendation.threads.clamp(1, 32);
    let compute_cores = effective_compute_cores(hw.cpu_cores_physical, hw.cpu_cores_performance);
    let threads_batch = (compute_cores as u32).clamp(decode_threads, 32);

    let cache_reuse_tokens = 256u32.min(safe_ctx);

    if is_oom_recovery {
        let batch_size = 512u32.min(safe_ctx);
        let ubatch_size = 256u32.min(batch_size);
        return SidecarPerformanceTuning {
            threads_batch,
            batch_size,
            ubatch_size,
            parallel_slots: 1,
            cache_reuse_tokens,
        };
    }

    if backend == "cpu" {
        let raw_batch = if hw.ram_total_mb >= 16_000 { 1024 } else { 512 };
        let batch_size = raw_batch.min(safe_ctx);
        let ubatch_size = 256u32.min(batch_size);
        return SidecarPerformanceTuning {
            threads_batch,
            batch_size,
            ubatch_size,
            parallel_slots: 1,
            cache_reuse_tokens,
        };
    }

    let primary_vram_mb = hw
        .primary_gpu
        .as_ref()
        .map(|g| g.vram_total_mb)
        .unwrap_or(0);
    let usable_vram_mb = hw
        .primary_gpu
        .as_ref()
        .and_then(|g| g.vram_free_mb)
        .map(|free| primary_vram_mb.min(free))
        .unwrap_or(primary_vram_mb);

    let capable_gpu = usable_vram_mb >= 8_000 && hw.ram_total_mb >= 16_000;
    let (raw_batch, raw_ubatch) = if capable_gpu {
        (2048u32, 512u32)
    } else {
        (1024u32, 256u32)
    };
    let parallel_slots = if capable_gpu && !has_recurrent_state && safe_ctx >= 2_048 {
        2u32
    } else {
        1u32
    };

    let batch_size = raw_batch.min(safe_ctx);
    let ubatch_size = raw_ubatch.min(batch_size);

    SidecarPerformanceTuning {
        threads_batch,
        batch_size,
        ubatch_size,
        parallel_slots,
        cache_reuse_tokens,
    }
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
        let rec = recommend_for_model(Some(&gpu), 32_768, 8, None, 4_600, 7.0);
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
        let rec = recommend_for_model(Some(&busy_gpu), 32_768, 8, None, 4_600, 7.0);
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
        let rec = recommend_for_model(Some(&gpu), 16_384, 6, None, 4_600, 7.0);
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
            select_recommended_backend(std::slice::from_ref(&igpu), Some(&igpu), false),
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
            select_recommended_backend(std::slice::from_ref(&old_nv), Some(&old_nv), true),
            "vulkan"
        );

        let new_nv = GpuAdapterInfo {
            driver_version: Some("550.54".to_string()),
            ..old_nv
        };
        assert_eq!(
            select_recommended_backend(std::slice::from_ref(&new_nv), Some(&new_nv), true),
            "cuda"
        );
    }

    #[test]
    fn oom_fallback_steps_down_safely() {
        assert_eq!(
            compute_oom_fallback(999, 8192),
            (24, 4096, "q8_0".to_string())
        );
        assert_eq!(
            compute_oom_fallback(24, 4096),
            (12, 2048, "q8_0".to_string())
        );
        assert_eq!(
            compute_oom_fallback(12, 2048),
            (0, 2048, "q8_0".to_string())
        );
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
            None,
            16_900,
            27.0,
            Some(64),
            true,
            None,
            0,
        );
        assert_eq!(rec.fit_status, "partial_offload");
        assert!(
            rec.n_gpu_layers >= 20 && rec.n_gpu_layers <= 52,
            "got {}",
            rec.n_gpu_layers
        );
        assert_eq!(rec.kv_cache_type, "q8_0");
    }

    #[test]
    fn recommends_metal_and_full_gpu_offload_for_apple_silicon() {
        assert_eq!(
            serde_json::to_string(&GpuVendor::Apple).unwrap(),
            "\"apple\""
        );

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
            select_recommended_backend(std::slice::from_ref(&apple_gpu), Some(&apple_gpu), false),
            "metal"
        );

        let rec = recommend_for_model(Some(&apple_gpu), ram_total_mb, 11, Some(5), 4_600, 7.0);
        assert_eq!(rec.fit_status, "full_gpu");
        assert_eq!(rec.n_gpu_layers, 999);
        assert!(rec.flash_attn);
        assert_eq!(rec.threads, 5);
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

    fn cache_test_mutex() -> &'static tokio::sync::Mutex<()> {
        static TEST_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
        TEST_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
    }

    fn write_fake_cuda_pack(paths: &AppPaths) {
        let cuda_dir = paths.cuda_dir();
        let manifest = cuda_pack::InstalledCudaManifest {
            pack_id: "test-pack".to_string(),
            cuda_version: "12.4".to_string(),
            llama_cpp_release: "b12867".to_string(),
            sha256_verified: "0".repeat(64),
            installed_at: "2026-01-01T00:00:00Z".to_string(),
        };
        std::fs::write(
            cuda_dir.join("manifest.json"),
            serde_json::to_string(&manifest).unwrap(),
        )
        .unwrap();
        std::fs::write(cuda_dir.join("cudart64_12.dll"), b"stub").unwrap();
        std::fs::write(cuda_dir.join("ggml-cuda.dll"), b"stub").unwrap();
    }

    #[tokio::test]
    async fn reuses_hardware_cache_within_ttl_and_refreshes_after_invalidation() {
        let _guard = cache_test_mutex().lock().await;
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        invalidate_hardware_cache();

        let initial = probe_hardware(&paths);
        assert!(!initial.cpu_name.is_empty());
        assert!(initial.cpu_cores_logical >= 1);
        assert!(initial.ram_total_mb > 0);
        assert!(!initial.cuda_pack_installed);

        // Simulate installing a complete CUDA pack on disk without invalidating cache
        write_fake_cuda_pack(&paths);

        // Within the 5-second TTL, cached live fields must be reused
        let cached = probe_hardware(&paths);
        assert!(!cached.cuda_pack_installed);

        // After explicit invalidation, live fields must refresh immediately
        invalidate_hardware_cache();
        let refreshed = probe_hardware(&paths);
        assert!(refreshed.cuda_pack_installed);

        // Zero TTL should also force a refresh without calling invalidate_hardware_cache
        std::fs::remove_file(paths.cuda_dir().join("manifest.json")).unwrap();
        let still_cached = probe_hardware(&paths);
        assert!(still_cached.cuda_pack_installed);

        let expired = build_hardware_profile(&paths, Duration::ZERO);
        assert!(!expired.cuda_pack_installed);
    }

    #[tokio::test]
    async fn probe_hardware_fresh_bypasses_and_updates_shared_cache() {
        let _guard = cache_test_mutex().lock().await;
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        invalidate_hardware_cache();

        assert!(!probe_hardware(&paths).cuda_pack_installed);
        write_fake_cuda_pack(&paths);
        // Cached view still sees stale false within TTL
        assert!(!probe_hardware(&paths).cuda_pack_installed);

        // `probe_hardware_fresh` invalidates and immediately probes fresh live state
        let fresh = probe_hardware_fresh(&paths);
        assert!(fresh.cuda_pack_installed);
        // Subsequent cached calls reuse the newly refreshed snapshot
        assert!(probe_hardware(&paths).cuda_pack_installed);
        assert!(inspect_cuda_pack_cached(&paths).installed);
    }

    #[tokio::test]
    async fn inspect_cuda_pack_cached_shares_live_cache_and_respects_invalidation() {
        let _guard = cache_test_mutex().lock().await;
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        invalidate_hardware_cache();

        // 1) probe_hardware populates cache -> inspect_cuda_pack_cached shares it without rescanning
        assert!(!probe_hardware(&paths).cuda_pack_installed);
        write_fake_cuda_pack(&paths);
        assert!(!inspect_cuda_pack_cached(&paths).installed);

        // 2) invalidate_hardware_cache clears both snapshot and cuda_status
        invalidate_hardware_cache();
        assert!(inspect_cuda_pack_cached(&paths).installed);

        // 3) inspect_cuda_pack_cached populates cuda_status -> probe_hardware reuses it without rescanning
        std::fs::remove_file(paths.cuda_dir().join("manifest.json")).unwrap();
        assert!(probe_hardware(&paths).cuda_pack_installed);

        // 4) probe_hardware_fresh refreshes both views immediately
        assert!(!probe_hardware_fresh(&paths).cuda_pack_installed);
        assert!(!inspect_cuda_pack_cached(&paths).installed);
    }

    #[tokio::test]
    async fn probe_hardware_async_and_fresh_async_return_ok_profiles() {
        let _guard = cache_test_mutex().lock().await;
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        invalidate_hardware_cache();

        let initial = probe_hardware_async(&paths).await.unwrap();
        assert!(initial.cpu_cores_logical >= 1);
        assert!(initial.ram_total_mb > 0);
        assert!(!initial.cuda_pack_installed);

        write_fake_cuda_pack(&paths);
        assert!(
            !probe_hardware_async(&paths)
                .await
                .unwrap()
                .cuda_pack_installed
        );

        let fresh = probe_hardware_fresh_async(&paths).await.unwrap();
        assert!(fresh.cuda_pack_installed);

        let cuda = inspect_cuda_pack_cached_async(&paths).await.unwrap();
        assert!(cuda.installed);
    }

    #[test]
    fn estimates_gqa_kv_cache_accurately_for_f16_q8_0_q4_0_and_q4_1() {
        // 7B GQA model: 28 layers, 4 KV heads, head_dim = 128
        let meta = GgufKvMetadata {
            context_length: Some(32_768),
            head_count: Some(28),
            head_count_kv: Some(4.0),
            key_length: Some(128),
            value_length: Some(128),
            embedding_length: Some(3_584),
        };

        assert!((kv_cache_bytes_per_element("q4_0") - (18.0 / 32.0)).abs() < 1e-9);
        assert!((kv_cache_bytes_per_element("q4_1") - (20.0 / 32.0)).abs() < 1e-9);

        let (kv_f16, exact_f16) = estimate_kv_cache_mb(7.0, Some(28), Some(&meta), 4_096, "f16");
        let (kv_q8, exact_q8) = estimate_kv_cache_mb(7.0, Some(28), Some(&meta), 4_096, "q8_0");
        let (kv_q4_0, exact_q4_0) = estimate_kv_cache_mb(7.0, Some(28), Some(&meta), 4_096, "q4_0");
        let (kv_q4_1, exact_q4_1) = estimate_kv_cache_mb(7.0, Some(28), Some(&meta), 4_096, "q4_1");

        assert!(exact_f16 && exact_q8 && exact_q4_0 && exact_q4_1);
        // Exact llama.cpp KV memory for 28 layers * 4 kv_heads * 256 (K+V) * 4096 tokens:
        // f16 = 224 MiB, q8_0 (34/32) = 119 MiB, q4_0 (18/32) = 63 MiB, q4_1 (20/32) = 70 MiB
        assert_eq!(kv_f16, 224);
        assert!(
            (112..=124).contains(&kv_q8),
            "expected ~112-119 MiB, got {kv_q8}"
        );
        assert_eq!(kv_q4_0, 63);
        assert_eq!(kv_q4_1, 70);

        // When key_length / value_length are absent, derive head_dim = embedding_length / head_count
        let derived_meta = GgufKvMetadata {
            context_length: Some(32_768),
            head_count: Some(28),
            head_count_kv: Some(4.0),
            key_length: None,
            value_length: None,
            embedding_length: Some(3_584),
        };
        let (kv_derived, exact_derived) =
            estimate_kv_cache_mb(7.0, Some(28), Some(&derived_meta), 4_096, "q8_0");
        assert!(exact_derived);
        assert_eq!(kv_derived, kv_q8);

        // Without GGUF attention metadata, fall back to parameter-based heuristic (7B * 70 = 490 MiB)
        let (kv_fallback, exact_fallback) = estimate_kv_cache_mb(7.0, None, None, 4_096, "q8_0");
        assert!(!exact_fallback);
        assert_eq!(kv_fallback, 490);
    }

    #[test]
    fn full_gpu_promotes_borderline_gqa_and_scales_vram_by_ctx_and_kv_type() {
        let gqa_7b = GgufKvMetadata {
            context_length: Some(32_768),
            head_count: Some(28),
            head_count_kv: Some(4.0),
            key_length: Some(128),
            value_length: Some(128),
            embedding_length: Some(3_584),
        };

        // Borderline GPU: usable_vram = min(8192 - 1250, 5750 - 640) = 5110 MiB.
        // 4600 MB model + 320 MB compute + 119 MB GQA KV = 5039 <= 5110 (full_gpu @ 4K),
        // whereas fallback 490 MB KV needs 5410 > 5110 (partial_offload).
        let borderline_gpu = GpuAdapterInfo {
            name: "NVIDIA RTX 4060 8GB".to_string(),
            vendor: GpuVendor::Nvidia,
            vram_total_mb: 8_192,
            vram_free_mb: Some(5_750),
            driver_version: Some("566.14".to_string()),
            cuda_capable: true,
            compute_capability: Some("8.9".to_string()),
            pci_vendor_id: Some(0x10DE),
            source: "nvml".to_string(),
        };
        let fallback_rec = recommend_for_model(Some(&borderline_gpu), 16_384, 8, None, 4_600, 7.0);
        assert_eq!(fallback_rec.fit_status, "partial_offload");

        let exact_rec = recommend_for_model_detailed(
            Some(&borderline_gpu),
            16_384,
            8,
            None,
            4_600,
            7.0,
            Some(28),
            false,
            Some(&gqa_7b),
            0,
        );
        assert_eq!(exact_rec.fit_status, "full_gpu");
        assert_eq!(exact_rec.ctx_size, 4_096);
        assert_eq!(exact_rec.kv_cache_type, "q8_0");
        assert_eq!(exact_rec.estimated_vram_mb, 4_600 + 320 + 119);

        // Slightly more free VRAM fits 8K q8_0 (4600 + 320 + 238 = 5158 <= 5260)
        let gpu_8k = GpuAdapterInfo {
            vram_free_mb: Some(5_900), // usable = 5260
            ..borderline_gpu.clone()
        };
        let rec_8k_q8 = recommend_for_model_detailed(
            Some(&gpu_8k),
            16_384,
            8,
            None,
            4_600,
            7.0,
            Some(28),
            false,
            Some(&gqa_7b),
            0,
        );
        assert_eq!(rec_8k_q8.fit_status, "full_gpu");
        assert_eq!(rec_8k_q8.ctx_size, 8_192);
        assert_eq!(rec_8k_q8.kv_cache_type, "q8_0");
        assert_eq!(rec_8k_q8.estimated_vram_mb, 4_600 + 320 + 238);

        // GPU with enough VRAM for 16K q8_0 (4600 + 320 + 476 = 5396) but NOT 16K f16 (4600 + 320 + 896 = 5816)
        let mid_gpu = GpuAdapterInfo {
            vram_free_mb: Some(6_200), // usable = 5560
            ..borderline_gpu.clone()
        };
        let rec_16k_q8 = recommend_for_model_detailed(
            Some(&mid_gpu),
            16_384,
            8,
            None,
            4_600,
            7.0,
            Some(28),
            false,
            Some(&gqa_7b),
            0,
        );
        assert_eq!(rec_16k_q8.fit_status, "full_gpu");
        assert_eq!(rec_16k_q8.ctx_size, 16_384);
        assert_eq!(rec_16k_q8.kv_cache_type, "q8_0");
        assert_eq!(rec_16k_q8.estimated_vram_mb, 4_600 + 320 + 476);

        // GPU with enough VRAM for 16K f16 (5816 <= 6942)
        let roomy_gpu = GpuAdapterInfo {
            vram_free_mb: Some(7_800), // usable = min(6942, 7160) = 6942
            ..borderline_gpu
        };
        let rec_16k_f16 = recommend_for_model_detailed(
            Some(&roomy_gpu),
            16_384,
            8,
            None,
            4_600,
            7.0,
            Some(28),
            false,
            Some(&gqa_7b),
            0,
        );
        assert_eq!(rec_16k_f16.fit_status, "full_gpu");
        assert_eq!(rec_16k_f16.ctx_size, 16_384);
        assert_eq!(rec_16k_f16.kv_cache_type, "f16");
        assert_eq!(rec_16k_f16.estimated_vram_mb, 4_600 + 320 + 896);
        assert!(rec_16k_f16.estimated_vram_mb > rec_16k_q8.estimated_vram_mb);
    }

    #[test]
    fn partial_offload_supports_dynamic_context_and_high_gpu_ratio_safely() {
        let gpu_10gb = GpuAdapterInfo {
            name: "NVIDIA RTX 3080 10GB".to_string(),
            vendor: GpuVendor::Nvidia,
            vram_total_mb: 10_240,
            vram_free_mb: Some(9_800), // usable = min(8990, 9160) = 8990
            driver_version: Some("566.14".to_string()),
            cuda_capable: true,
            compute_capability: Some("8.6".to_string()),
            pci_vendor_id: Some(0x10DE),
            source: "nvml".to_string(),
        };
        let gqa_14b = GgufKvMetadata {
            context_length: Some(32_768),
            head_count: Some(40),
            head_count_kv: Some(8.0),
            key_length: Some(128),
            value_length: Some(128),
            embedding_length: Some(5_120),
        };
        // 14B Q4_K_M (~8.8 GB, 48 layers) barely exceeds 8990 MiB usable VRAM -> partial_offload
        // with dynamic context > 4096 and GPU ratio > 0.82 when 32 GB RAM is available.
        let rec = recommend_for_model_detailed(
            Some(&gpu_10gb),
            32_768,
            8,
            None,
            8_800,
            14.0,
            Some(48),
            false,
            Some(&gqa_14b),
            0,
        );
        assert_eq!(rec.fit_status, "partial_offload");
        assert!(
            rec.ctx_size > 4_096,
            "expected ctx > 4096, got {}",
            rec.ctx_size
        );
        let offload_ratio = rec.n_gpu_layers as f64 / 48.0;
        assert!(
            offload_ratio > 0.82 && rec.n_gpu_layers < 48,
            "expected ratio > 0.82 and < 1.0, got {} ({}/48)",
            offload_ratio,
            rec.n_gpu_layers
        );

        // Must clamp to GGUF context_length ceiling
        let short_ctx_meta = GgufKvMetadata {
            context_length: Some(4_096),
            ..gqa_14b
        };
        let rec_clamped = recommend_for_model_detailed(
            Some(&gpu_10gb),
            32_768,
            8,
            None,
            8_800,
            14.0,
            Some(48),
            false,
            Some(&short_ctx_meta),
            0,
        );
        assert_eq!(rec_clamped.ctx_size, 4_096);

        // 27B hybrid SSM model on 16 GB GPU + 32 GB RAM must preserve safe partial offload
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
        let hybrid_27b_meta = GgufKvMetadata {
            context_length: Some(131_072),
            head_count: Some(32),
            head_count_kv: Some(4.0),
            key_length: Some(128),
            value_length: Some(128),
            embedding_length: Some(4_096),
        };
        let rec_27b = recommend_for_model_detailed(
            Some(&gpu_16gb),
            32_768,
            8,
            None,
            16_900,
            27.0,
            Some(64),
            true,
            Some(&hybrid_27b_meta),
            0,
        );
        assert_eq!(rec_27b.fit_status, "partial_offload");
        assert!(
            rec_27b.n_gpu_layers >= 20 && rec_27b.n_gpu_layers <= 52,
            "got {}",
            rec_27b.n_gpu_layers
        );
        assert!(rec_27b.ctx_size > 4_096, "got {}", rec_27b.ctx_size);
        assert_eq!(rec_27b.kv_cache_type, "q8_0");

        // Tight system RAM (8 GB) with a 24B model must not expand partial_offload context above 4096
        let rec_tight_ram = recommend_for_model_detailed(
            Some(&gpu_10gb),
            8_192,
            8,
            None,
            14_500,
            24.0,
            Some(40),
            false,
            Some(&gqa_14b),
            0,
        );
        assert_eq!(rec_tight_ram.fit_status, "partial_offload");
        assert!(
            rec_tight_ram.ctx_size <= 4_096,
            "got {}",
            rec_tight_ram.ctx_size
        );
    }

    #[test]
    fn apple_silicon_partial_offload_counts_total_unified_memory_without_double_counting() {
        // 24 GB Apple Silicon Mac: usable_ram_mb = 24576 - 4915 = 19661 MiB,
        // Metal wired budget = 18432 MiB (usable_vram = 17182 MiB).
        let ram_total_mb = 24_576;
        let apple_24gb = GpuAdapterInfo {
            name: "Apple M3 Pro 24GB".to_string(),
            vendor: GpuVendor::Apple,
            vram_total_mb: (ram_total_mb * 3) / 4,
            vram_free_mb: None,
            driver_version: None,
            cuda_capable: false,
            compute_capability: None,
            pci_vendor_id: None,
            source: "metal".to_string(),
        };
        let gqa_32b = GgufKvMetadata {
            context_length: Some(32_768),
            head_count: Some(40),
            head_count_kv: Some(8.0),
            key_length: Some(128),
            value_length: Some(128),
            embedding_length: Some(5_120),
        };
        // 22 GB model + 16K KV (~23.5+ GB total unified memory) exceeds usable_ram_mb (19661 MiB):
        // must NOT pass the 16K or 8K tier checks and must step down from 4K to 2K.
        let rec = recommend_for_model_detailed(
            Some(&apple_24gb),
            ram_total_mb,
            12,
            Some(6),
            22_528,
            32.0,
            Some(64),
            false,
            Some(&gqa_32b),
            0,
        );
        assert_eq!(rec.fit_status, "partial_offload");
        assert_eq!(rec.threads, 6);
        assert!(
            rec.ctx_size <= 2_048,
            "24 GB Apple Silicon must not allow 16K/8K/4K for a 22 GB model in unified memory, got ctx_size={}",
            rec.ctx_size
        );
    }

    fn sample_hardware_profile(
        primary_gpu: Option<GpuAdapterInfo>,
        ram_total_mb: u64,
        cpu_cores_physical: usize,
        cpu_cores_logical: usize,
        cpu_cores_performance: Option<usize>,
        recommended_backend: &str,
    ) -> HardwareProfile {
        let rec = recommend_for_model(
            primary_gpu.as_ref(),
            ram_total_mb,
            cpu_cores_physical,
            cpu_cores_performance,
            4_600,
            7.0,
        );
        HardwareProfile {
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            cpu_name: "Test CPU".to_string(),
            cpu_cores_physical,
            cpu_cores_logical,
            cpu_cores_performance,
            ram_total_mb,
            ram_available_mb: ram_total_mb / 2,
            gpus: primary_gpu.iter().cloned().collect(),
            primary_gpu,
            recommended_backend: recommended_backend.to_string(),
            nvidia_detected: recommended_backend == "cuda",
            cuda_pack_installed: recommended_backend == "cuda",
            cuda_pack_dir: String::new(),
            default_recommendation: rec,
        }
    }

    #[test]
    fn derives_performance_tuning_for_capable_gpu_low_vram_cpu_oom_hybrid_and_small_ctx() {
        let rtx_4070 = GpuAdapterInfo {
            name: "NVIDIA GeForce RTX 4070".to_string(),
            vendor: GpuVendor::Nvidia,
            vram_total_mb: 12_288,
            vram_free_mb: Some(11_000),
            driver_version: Some("566.14".to_string()),
            cuda_capable: true,
            compute_capability: Some("8.9".to_string()),
            pci_vendor_id: Some(0x10DE),
            source: "nvml".to_string(),
        };
        let gpu_hw = sample_hardware_profile(Some(rtx_4070), 32_768, 8, 16, None, "cuda");
        let gpu_tuning = derive_sidecar_performance_tuning(&gpu_hw, "cuda", 8192, false, false);
        assert_eq!(gpu_tuning.threads_batch, 8);
        assert_eq!(gpu_tuning.batch_size, 2048);
        assert_eq!(gpu_tuning.ubatch_size, 512);
        assert_eq!(gpu_tuning.parallel_slots, 2);
        assert_eq!(gpu_tuning.cache_reuse_tokens, 256);

        // Hybrid SSM/DeltaNet models (has_recurrent_state = true) must stay at 1 slot
        // so llama-server does not double per-slot recurrent state (`rs cache`) VRAM
        let hybrid_tuning = derive_sidecar_performance_tuning(&gpu_hw, "cuda", 8192, false, true);
        assert_eq!(hybrid_tuning.batch_size, 2048);
        assert_eq!(hybrid_tuning.ubatch_size, 512);
        assert_eq!(hybrid_tuning.parallel_slots, 1);

        // Small context (< 2048) must stay at 1 slot even on a capable GPU
        let ctx_1024_tuning =
            derive_sidecar_performance_tuning(&gpu_hw, "cuda", 1024, false, false);
        assert_eq!(ctx_1024_tuning.batch_size, 1024);
        assert_eq!(ctx_1024_tuning.ubatch_size, 512);
        assert_eq!(ctx_1024_tuning.parallel_slots, 1);

        // OOM recovery must step down batch, ubatch, and parallel slots conservatively
        let oom_tuning = derive_sidecar_performance_tuning(&gpu_hw, "cuda", 4096, true, false);
        assert_eq!(oom_tuning.batch_size, 512);
        assert_eq!(oom_tuning.ubatch_size, 256);
        assert_eq!(oom_tuning.parallel_slots, 1);
        assert_eq!(oom_tuning.cache_reuse_tokens, 256);

        // Low-VRAM 4 GB GPU stays at 1 slot and 256 ubatch
        let gtx_1650 = GpuAdapterInfo {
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
        let low_vram_hw = sample_hardware_profile(Some(gtx_1650), 16_384, 6, 12, None, "vulkan");
        let low_vram_tuning =
            derive_sidecar_performance_tuning(&low_vram_hw, "vulkan", 4096, false, false);
        assert_eq!(low_vram_tuning.threads_batch, 6);
        assert_eq!(low_vram_tuning.batch_size, 1024);
        assert_eq!(low_vram_tuning.ubatch_size, 256);
        assert_eq!(low_vram_tuning.parallel_slots, 1);

        // CPU-only host steps down ubatch and keeps parallel_slots = 1
        let cpu_hw = sample_hardware_profile(None, 8_192, 4, 8, None, "cpu");
        let cpu_tuning = derive_sidecar_performance_tuning(&cpu_hw, "cpu", 2048, false, false);
        assert_eq!(cpu_tuning.threads_batch, 4);
        assert_eq!(cpu_tuning.batch_size, 512);
        assert_eq!(cpu_tuning.ubatch_size, 256);
        assert_eq!(cpu_tuning.parallel_slots, 1);

        // Clamps batch/ubatch to small ctx_size and forces 1 slot
        let small_ctx_tuning =
            derive_sidecar_performance_tuning(&gpu_hw, "cuda", 512, false, false);
        assert_eq!(small_ctx_tuning.batch_size, 512);
        assert_eq!(small_ctx_tuning.ubatch_size, 512);
        assert_eq!(small_ctx_tuning.parallel_slots, 1);
    }

    #[test]
    fn caps_threads_to_apple_silicon_p_cores_and_validates_probe_outputs() {
        // Probe parser & validator guards
        assert_eq!(parse_performance_core_count("4\n", 8), Some(4));
        assert_eq!(parse_performance_core_count("0\n", 8), None);
        assert_eq!(parse_performance_core_count("12\n", 8), None);
        assert_eq!(parse_performance_core_count("not-a-number", 8), None);
        assert_eq!(effective_compute_cores(8, Some(4)), 4);
        assert_eq!(effective_compute_cores(8, Some(0)), 8);
        assert_eq!(effective_compute_cores(8, Some(16)), 8);
        assert_eq!(effective_compute_cores(8, None), 8);
        assert_eq!(effective_compute_cores(0, None), 1);

        // 8-core M1/M2/M3 (4P+4E): decode threads == 4, threads_batch == 4
        let apple_m2 = GpuAdapterInfo {
            name: "Apple M2".to_string(),
            vendor: GpuVendor::Apple,
            vram_total_mb: 12_288,
            vram_free_mb: None,
            driver_version: None,
            cuda_capable: false,
            compute_capability: None,
            pci_vendor_id: None,
            source: "metal".to_string(),
        };
        let m2_hw = sample_hardware_profile(Some(apple_m2.clone()), 16_384, 8, 8, Some(4), "metal");
        assert_eq!(m2_hw.default_recommendation.threads, 4);
        let m2_tuning = derive_sidecar_performance_tuning(&m2_hw, "metal", 8192, false, false);
        assert_eq!(m2_tuning.threads_batch, 4);

        // 10-core M4 (4P+6E): decode threads == 4, threads_batch == 4
        let m4_hw =
            sample_hardware_profile(Some(apple_m2.clone()), 16_384, 10, 10, Some(4), "metal");
        assert_eq!(m4_hw.default_recommendation.threads, 4);
        let m4_tuning = derive_sidecar_performance_tuning(&m4_hw, "metal", 8192, false, false);
        assert_eq!(m4_tuning.threads_batch, 4);

        // 12-core M2 Pro (8P+4E): decode threads == 8, threads_batch == 8
        let m2_pro_hw =
            sample_hardware_profile(Some(apple_m2.clone()), 32_768, 12, 12, Some(8), "metal");
        assert_eq!(m2_pro_hw.default_recommendation.threads, 8);
        let m2_pro_tuning =
            derive_sidecar_performance_tuning(&m2_pro_hw, "metal", 8192, false, false);
        assert_eq!(m2_pro_tuning.threads_batch, 8);

        // 1P-core virtualized environment never produces 0 threads
        let one_p_hw = sample_hardware_profile(None, 8_192, 2, 2, Some(1), "cpu");
        assert_eq!(one_p_hw.default_recommendation.threads, 1);
        let one_p_tuning = derive_sidecar_performance_tuning(&one_p_hw, "cpu", 2048, false, false);
        assert_eq!(one_p_tuning.threads_batch, 1);

        // 16C/32T x86 host: decode threads == 15, threads_batch == 16 (no SMT oversubscription)
        let x86_16c_hw = sample_hardware_profile(None, 32_768, 16, 32, None, "cpu");
        assert_eq!(x86_16c_hw.default_recommendation.threads, 15);
        let x86_16c_tuning =
            derive_sidecar_performance_tuning(&x86_16c_hw, "cpu", 4096, false, false);
        assert_eq!(x86_16c_tuning.threads_batch, 16);
    }

    #[test]
    fn deserializes_legacy_hardware_profile_without_performance_cores() {
        let legacy_json = r#"{
            "os": "linux",
            "arch": "x86_64",
            "cpuName": "AMD Ryzen 7",
            "cpuCoresPhysical": 8,
            "cpuCoresLogical": 16,
            "ramTotalMb": 32768,
            "ramAvailableMb": 16384,
            "gpus": [],
            "primaryGpu": null,
            "recommendedBackend": "cpu",
            "nvidiaDetected": false,
            "cudaPackInstalled": false,
            "cudaPackDir": "",
            "defaultRecommendation": {
                "recommendedQuant": "Q4_K_M",
                "nGpuLayers": 0,
                "ctxSize": 4096,
                "flashAttn": false,
                "kvCacheType": "q8_0",
                "threads": 7,
                "estimatedVramMb": 0,
                "fitStatus": "cpu_only",
                "summaryFa": ""
            }
        }"#;
        let parsed: HardwareProfile = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.cpu_cores_performance, None);
        assert_eq!(
            effective_compute_cores(parsed.cpu_cores_physical, parsed.cpu_cores_performance),
            8
        );
    }

    #[test]
    fn mmproj_overhead_reduces_ngl_or_ctx_and_keeps_text_only_unchanged() {
        let gqa_7b = GgufKvMetadata {
            context_length: Some(32_768),
            head_count: Some(28),
            head_count_kv: Some(4.0),
            key_length: Some(128),
            value_length: Some(128),
            embedding_length: Some(3_584),
        };
        let gpu_8gb = GpuAdapterInfo {
            name: "NVIDIA RTX 4060 8GB".to_string(),
            vendor: GpuVendor::Nvidia,
            vram_total_mb: 8_192,
            vram_free_mb: Some(7_400), // usable = min(6942, 6760) = 6760 MiB
            driver_version: Some("566.14".to_string()),
            cuda_capable: true,
            compute_capability: Some("8.9".to_string()),
            pci_vendor_id: Some(0x10DE),
            source: "nvml".to_string(),
        };

        // Text-only (mmproj_size_mb == 0): 4600 + 320 + 896 = 5816 <= 6760 => full_gpu @ 16K f16
        let text_only = recommend_for_model_detailed(
            Some(&gpu_8gb),
            16_384,
            8,
            None,
            4_600,
            7.0,
            Some(28),
            false,
            Some(&gqa_7b),
            0,
        );
        assert_eq!(text_only.fit_status, "full_gpu");
        assert_eq!(text_only.n_gpu_layers, 999);
        assert_eq!(text_only.ctx_size, 16_384);
        assert_eq!(text_only.kv_cache_type, "f16");
        assert_eq!(text_only.estimated_vram_mb, 4_600 + 320 + 896);

        // Moderate mmproj (800 MiB + 512 MiB scratchpad = 1312 MiB):
        // base_vram = 4600 + 320 + 1312 = 6232; 16K q8 (476) => 6708 <= 6760, 16K f16 (896) => 7128 > 6760
        // With 1000 MiB mmproj (+ 512 = 1512 MiB): base_vram = 6432; 8K q8 (238) => 6670 <= 6760 -> steps down ctx_size to 8K
        let mmproj_ctx_stepdown = recommend_for_model_detailed(
            Some(&gpu_8gb),
            16_384,
            8,
            None,
            4_600,
            7.0,
            Some(28),
            false,
            Some(&gqa_7b),
            1_000,
        );
        assert_eq!(mmproj_ctx_stepdown.fit_status, "full_gpu");
        assert!(
            mmproj_ctx_stepdown.ctx_size < text_only.ctx_size,
            "expected mmproj to reduce ctx_size from {}, got {}",
            text_only.ctx_size,
            mmproj_ctx_stepdown.ctx_size
        );

        // Larger mmproj (1500 MiB + 512 MiB scratchpad = 2012 MiB):
        // 4600 + 320 + 2012 + 119 = 7051 > 6760 => drops from full_gpu to partial_offload
        let mmproj_partial = recommend_for_model_detailed(
            Some(&gpu_8gb),
            16_384,
            8,
            None,
            4_600,
            7.0,
            Some(28),
            false,
            Some(&gqa_7b),
            1_500,
        );
        assert_eq!(mmproj_partial.fit_status, "partial_offload");
        assert!(mmproj_partial.n_gpu_layers < 28);
    }

    #[test]
    fn fractional_head_count_kv_scales_kv_cache_linearly_without_ceiling_inflation() {
        let make_meta = |kv_heads: f64| GgufKvMetadata {
            context_length: Some(131_072),
            head_count: Some(32),
            head_count_kv: Some(kv_heads),
            key_length: Some(128),
            value_length: Some(128),
            embedding_length: Some(4_096),
        };

        let (kv_1, exact_1) =
            estimate_kv_cache_mb(27.0, Some(64), Some(&make_meta(1.0)), 8_192, "f16");
        let (kv_half, exact_half) =
            estimate_kv_cache_mb(27.0, Some(64), Some(&make_meta(0.5)), 8_192, "f16");
        let (kv_quarter, exact_quarter) =
            estimate_kv_cache_mb(27.0, Some(64), Some(&make_meta(0.25)), 8_192, "f16");

        assert!(exact_1 && exact_half && exact_quarter);
        // 64 layers * 1.0 kv_head * 256 (K+V) * 2 bytes * 8192 tokens / 1_048_576 = 256 MiB
        assert_eq!(kv_1, 256);
        assert_eq!(kv_half, 128);
        assert_eq!(kv_quarter, 64);
    }

    #[test]
    fn apple_silicon_build_hardware_profile_sets_live_vram_free_and_scales_tuning() {
        let ram_total_mb = 16_384;
        let metal_limit_mb = (ram_total_mb * 3) / 4; // 12_288 MiB
        let apple_gpu = GpuAdapterInfo {
            name: "Apple M3 Pro".to_string(),
            vendor: GpuVendor::Apple,
            vram_total_mb: metal_limit_mb,
            vram_free_mb: None,
            driver_version: None,
            cuda_capable: false,
            compute_capability: None,
            pci_vendor_id: None,
            source: "metal".to_string(),
        };
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let no_cuda = cuda_pack::inspect_cuda_pack(&paths);

        // 1. High available RAM (14 GB > 12 GB Metal working-set limit) clamps vram_free_mb to vram_total_mb
        let roomy_hw = build_hardware_profile_from_parts(
            "Apple M3 Pro".to_string(),
            11,
            11,
            Some(5),
            ram_total_mb,
            14_000,
            vec![apple_gpu.clone()],
            no_cuda.clone(),
        );
        assert_eq!(
            roomy_hw.primary_gpu.as_ref().unwrap().vram_free_mb,
            Some(metal_limit_mb)
        );
        assert_eq!(roomy_hw.gpus[0].vram_free_mb, Some(metal_limit_mb));
        let roomy_tuning =
            derive_sidecar_performance_tuning(&roomy_hw, "metal", 8_192, false, false);
        assert_eq!(roomy_tuning.batch_size, 2048);
        assert_eq!(roomy_tuning.ubatch_size, 512);
        assert_eq!(roomy_tuning.parallel_slots, 2);

        // 2. Low available RAM (4.5 GB < 12 GB Metal limit) clamps vram_free_mb to 4500 MiB,
        //    downgrading offload recommendation and scaling down batch size + parallel slots.
        let tight_hw = build_hardware_profile_from_parts(
            "Apple M3 Pro".to_string(),
            11,
            11,
            Some(5),
            ram_total_mb,
            4_500,
            vec![apple_gpu],
            no_cuda,
        );
        assert_eq!(
            tight_hw.primary_gpu.as_ref().unwrap().vram_free_mb,
            Some(4_500)
        );
        assert_eq!(
            tight_hw.default_recommendation.fit_status,
            "partial_offload"
        );
        let tight_tuning =
            derive_sidecar_performance_tuning(&tight_hw, "metal", 8_192, false, false);
        assert_eq!(tight_tuning.batch_size, 1024);
        assert_eq!(tight_tuning.ubatch_size, 256);
        assert_eq!(tight_tuning.parallel_slots, 1);
    }

    #[test]
    fn parses_macos_vm_stat_available_memory_for_arm64_16kb_and_x64_4kb_without_compressor_bug() {
        // Real macOS arm64 (Apple Silicon, 16 KiB pages) with heavy compressor usage:
        // (15000 - 2000 + 310000 + 25000) * 16384 / 1_048_576 = 348_000 / 64 = 5437 MiB.
        // Note: sysinfo 0.33.1 would wrongly subtract 240_000 compressor pages (~3750 MiB).
        let vm_stat_arm64 = "\
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                                15000.
Pages active:                             320000.
Pages inactive:                           310000.
Pages speculative:                          2000.
Pages throttled:                               0.
Pages wired down:                         140000.
Pages purgeable:                           25000.
\"Translation faults\":                   18423109.
Pages occupied by compressor:             240000.
";
        assert_eq!(parse_macos_vm_stat_available_mb(vm_stat_arm64), Some(5_437));

        // Real macOS x86_64 (Intel, 4 KiB pages):
        // (180000 - 10000 + 820000 + 90000) * 4096 / 1_048_576 = 1_080_000 / 256 = 4218 MiB.
        let vm_stat_x64 = "\
Mach Virtual Memory Statistics: (page size of 4096 bytes)
Pages free:                               180000.
Pages active:                             950000.
Pages inactive:                           820000.
Pages speculative:                         10000.
Pages wired down:                         450000.
Pages purgeable:                           90000.
Pages occupied by compressor:             600000.
";
        assert_eq!(parse_macos_vm_stat_available_mb(vm_stat_x64), Some(4_218));

        // Speculative > free clamps safely at 0 without underflow.
        let vm_stat_spec_clamp = "\
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                                  100.
Pages inactive:                            64000.
Pages speculative:                           500.
Pages purgeable:                               0.
";
        assert_eq!(
            parse_macos_vm_stat_available_mb(vm_stat_spec_clamp),
            Some(1_000)
        );

        // Missing header, zero page size, or missing required counters return None (triggers fallback).
        assert_eq!(parse_macos_vm_stat_available_mb(""), None);
        assert_eq!(
            parse_macos_vm_stat_available_mb(
                "Mach Virtual Memory Statistics: (page size of 0 bytes)\nPages free: 100.\nPages inactive: 100.\n"
            ),
            None
        );
        assert_eq!(
            parse_macos_vm_stat_available_mb(
                "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free: 100.\n"
            ),
            None
        );
    }
}
