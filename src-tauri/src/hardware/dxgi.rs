use super::{GpuAdapterInfo, GpuVendor};

/// Enumerates physical GPU adapters via Windows DXGI (`CreateDXGIFactory1`).
/// Skips software WARP adapters so VRAM budgets reflect actual hardware GPUs.
#[cfg(windows)]
pub fn probe_dxgi_gpus() -> Vec<GpuAdapterInfo> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };

    let mut adapters = Vec::new();
    let factory: IDXGIFactory1 = match unsafe { CreateDXGIFactory1() } {
        Ok(f) => f,
        Err(_) => return adapters,
    };

    let mut index = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(index) } {
        index += 1;
        if let Ok(desc) = unsafe { adapter.GetDesc1() } {
            // Skip Microsoft Basic Render Driver / software adapters
            if (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0 {
                continue;
            }

            let nul_pos = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..nul_pos])
                .trim()
                .to_string();

            let vendor = GpuVendor::from_pci_vendor_id(desc.VendorId);
            let vram_total_mb = (desc.DedicatedVideoMemory as u64) / (1024 * 1024);

            adapters.push(GpuAdapterInfo {
                name,
                vendor,
                vram_total_mb,
                vram_free_mb: None,
                driver_version: None,
                cuda_capable: matches!(vendor, GpuVendor::Nvidia),
                compute_capability: None,
                pci_vendor_id: Some(desc.VendorId),
                source: "dxgi".to_string(),
            });
        }
    }

    adapters
}

/// Non-Windows fallback GPU enumeration via Linux `/sys/class/drm` for dev/CI environments.
#[cfg(not(windows))]
pub fn probe_dxgi_gpus() -> Vec<GpuAdapterInfo> {
    let mut adapters = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return adapters;
    };

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let device_dir = entry.path().join("device");
        let vendor_hex = std::fs::read_to_string(device_dir.join("vendor"))
            .ok()
            .and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok());
        let Some(vendor_id) = vendor_hex else {
            continue;
        };

        let vendor = GpuVendor::from_pci_vendor_id(vendor_id);
        let vram_total_mb = std::fs::read_to_string(device_dir.join("mem_info_vram_total"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|b| b / (1024 * 1024))
            .unwrap_or(0);

        let gpu_label = match vendor {
            GpuVendor::Nvidia => format!("NVIDIA GPU ({name})"),
            GpuVendor::Amd => format!("AMD Radeon GPU ({name})"),
            GpuVendor::Intel => format!("Intel Graphics ({name})"),
            GpuVendor::Apple => format!("Apple GPU ({name})"),
            GpuVendor::Unknown => format!("GPU Adapter ({name})"),
        };

        adapters.push(GpuAdapterInfo {
            name: gpu_label,
            vendor,
            vram_total_mb,
            vram_free_mb: None,
            driver_version: None,
            cuda_capable: matches!(vendor, GpuVendor::Nvidia),
            compute_capability: None,
            pci_vendor_id: Some(vendor_id),
            source: "sysfs".to_string(),
        });
    }

    adapters
}
