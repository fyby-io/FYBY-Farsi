use std::ffi::{c_char, c_int, c_uint, c_void, CStr};

use libloading::Library;

use super::{GpuAdapterInfo, GpuVendor};

const NVML_SUCCESS: c_int = 0;

#[repr(C)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

type NvmlDevice = *mut c_void;
type FnInit = unsafe extern "C" fn() -> c_int;
type FnShutdown = unsafe extern "C" fn() -> c_int;
type FnDeviceGetCount = unsafe extern "C" fn(*mut c_uint) -> c_int;
type FnDeviceGetHandleByIndex = unsafe extern "C" fn(c_uint, *mut NvmlDevice) -> c_int;
type FnDeviceGetName = unsafe extern "C" fn(NvmlDevice, *mut c_char, c_uint) -> c_int;
type FnDeviceGetMemoryInfo = unsafe extern "C" fn(NvmlDevice, *mut NvmlMemory) -> c_int;
type FnSystemGetDriverVersion = unsafe extern "C" fn(*mut c_char, c_uint) -> c_int;
type FnDeviceGetComputeCap =
    unsafe extern "C" fn(NvmlDevice, *mut c_int, *mut c_int) -> c_int;

/// Dynamically loads `nvml.dll` (Windows) or `libnvidia-ml.so.1` (Linux) at runtime
/// with zero CUDA Toolkit dependency. Returns an empty Vec if no NVIDIA driver is installed.
pub fn probe_nvml_gpus() -> Vec<GpuAdapterInfo> {
    let candidates: &[&str] = if cfg!(windows) {
        &[
            "nvml.dll",
            r"C:\Windows\System32\nvml.dll",
            r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll",
        ]
    } else {
        &["libnvidia-ml.so.1", "libnvidia-ml.so"]
    };

    let lib = candidates
        .iter()
        .find_map(|path| unsafe { Library::new(path) }.ok());

    let Some(lib) = lib else {
        return Vec::new();
    };

    unsafe { probe_with_library(&lib) }
}

unsafe fn probe_with_library(lib: &Library) -> Vec<GpuAdapterInfo> {
    let mut gpus = Vec::new();

    let Ok(init) = lib.get::<FnInit>(b"nvmlInit_v2\0").or_else(|_| lib.get::<FnInit>(b"nvmlInit\0")) else {
        return gpus;
    };
    let shutdown = lib.get::<FnShutdown>(b"nvmlShutdown\0").ok();

    if init() != NVML_SUCCESS {
        return gpus;
    }

    let driver_version = lib
        .get::<FnSystemGetDriverVersion>(b"nvmlSystemGetDriverVersion\0")
        .ok()
        .and_then(|f| {
            let mut buf = [0u8; 80];
            if f(buf.as_mut_ptr() as *mut c_char, buf.len() as c_uint) == NVML_SUCCESS {
                CStr::from_ptr(buf.as_ptr() as *const c_char)
                    .to_str()
                    .ok()
                    .map(|s| s.trim().to_string())
            } else {
                None
            }
        });

    let get_count = lib
        .get::<FnDeviceGetCount>(b"nvmlDeviceGetCount_v2\0")
        .or_else(|_| lib.get::<FnDeviceGetCount>(b"nvmlDeviceGetCount\0"))
        .ok();
    let get_handle = lib
        .get::<FnDeviceGetHandleByIndex>(b"nvmlDeviceGetHandleByIndex_v2\0")
        .or_else(|_| lib.get::<FnDeviceGetHandleByIndex>(b"nvmlDeviceGetHandleByIndex\0"))
        .ok();
    let get_name = lib.get::<FnDeviceGetName>(b"nvmlDeviceGetName\0").ok();
    let get_mem = lib
        .get::<FnDeviceGetMemoryInfo>(b"nvmlDeviceGetMemoryInfo\0")
        .ok();
    let get_cc = lib
        .get::<FnDeviceGetComputeCap>(b"nvmlDeviceGetCudaComputeCapability\0")
        .ok();

    if let (Some(get_count), Some(get_handle)) = (get_count, get_handle) {
        let mut count: c_uint = 0;
        if get_count(&mut count) == NVML_SUCCESS {
            for i in 0..count {
                let mut dev: NvmlDevice = std::ptr::null_mut();
                if get_handle(i, &mut dev) != NVML_SUCCESS || dev.is_null() {
                    continue;
                }

                let name = get_name
                    .as_ref()
                    .and_then(|f| {
                        let mut buf = [0u8; 96];
                        if f(dev, buf.as_mut_ptr() as *mut c_char, buf.len() as c_uint)
                            == NVML_SUCCESS
                        {
                            CStr::from_ptr(buf.as_ptr() as *const c_char)
                                .to_str()
                                .ok()
                                .map(|s| s.trim().to_string())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| format!("NVIDIA GPU #{i}"));

                let (vram_total_mb, vram_free_mb) = get_mem
                    .as_ref()
                    .map(|f| {
                        let mut mem = NvmlMemory {
                            total: 0,
                            free: 0,
                            used: 0,
                        };
                        if f(dev, &mut mem) == NVML_SUCCESS {
                            (
                                mem.total / (1024 * 1024),
                                Some(mem.free / (1024 * 1024)),
                            )
                        } else {
                            (0, None)
                        }
                    })
                    .unwrap_or((0, None));

                let compute_capability = get_cc.as_ref().and_then(|f| {
                    let (mut major, mut minor) = (0, 0);
                    if f(dev, &mut major, &mut minor) == NVML_SUCCESS {
                        Some(format!("{major}.{minor}"))
                    } else {
                        None
                    }
                });

                gpus.push(GpuAdapterInfo {
                    name,
                    vendor: GpuVendor::Nvidia,
                    vram_total_mb,
                    vram_free_mb,
                    driver_version: driver_version.clone(),
                    cuda_capable: true,
                    compute_capability,
                    pci_vendor_id: Some(0x10DE),
                    source: "nvml".to_string(),
                });
            }
        }
    }

    if let Some(shutdown) = shutdown {
        let _ = shutdown();
    }

    gpus
}
