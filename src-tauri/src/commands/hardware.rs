use tauri::{ipc::Channel, State};

use crate::error::AppError;
use crate::hardware::cuda_pack::{
    default_cuda_pack_spec, install_cuda_pack, uninstall_cuda_pack_async, CudaDownloadProgress,
    CudaPackSpec, CudaPackStatus,
};
use crate::hardware::{
    inspect_cuda_pack_cached_async, invalidate_hardware_cache, probe_hardware_async,
    probe_hardware_fresh_async, recommend_for_model, HardwareProfile, ModelLaunchRecommendation,
};
use crate::models::downloader::lock_download_slot;
use crate::state::AppState;

#[tauri::command]
pub async fn probe_system_hardware(
    state: State<'_, AppState>,
) -> Result<HardwareProfile, AppError> {
    probe_hardware_fresh_async(&state.paths).await
}

#[tauri::command]
pub async fn recommend_model_launch(
    state: State<'_, AppState>,
    model_size_mb: u64,
    params_b: f32,
) -> Result<ModelLaunchRecommendation, AppError> {
    let hw = probe_hardware_async(&state.paths).await?;
    Ok(recommend_for_model(
        hw.primary_gpu.as_ref(),
        hw.ram_total_mb,
        hw.cpu_cores_physical,
        hw.cpu_cores_performance,
        model_size_mb,
        params_b,
    ))
}

#[tauri::command]
pub async fn get_cuda_pack_status(state: State<'_, AppState>) -> Result<CudaPackStatus, AppError> {
    inspect_cuda_pack_cached_async(&state.paths).await
}

#[tauri::command]
pub async fn download_cuda_pack(
    state: State<'_, AppState>,
    spec: Option<CudaPackSpec>,
    on_progress: Channel<CudaDownloadProgress>,
) -> Result<CudaPackStatus, AppError> {
    let http = &state.http;
    let paths = &state.paths;
    let result = state
        .run_managed_download("cuda-runtime-pack", |cancel| async move {
            let chosen_spec = spec.unwrap_or_else(default_cuda_pack_spec);
            install_cuda_pack(http, paths, chosen_spec, cancel, |progress| {
                let _ = on_progress.send(progress);
            })
            .await
        })
        .await;
    invalidate_hardware_cache();
    result
}

#[tauri::command]
pub async fn remove_cuda_pack(state: State<'_, AppState>) -> Result<CudaPackStatus, AppError> {
    // Cancel any active CUDA pack download first
    let download_id = "cuda-runtime-pack";
    {
        let active = state.active_downloads.lock().await;
        if let Some((_, tok)) = active.get(download_id) {
            tok.cancel();
        }
    }

    // Stop active sidecar BEFORE deleting DLLs so Windows releases loaded CUDA DLL handles
    state.sidecar.stop().await?;

    let _slot_guard = lock_download_slot(download_id).await;
    let result = uninstall_cuda_pack_async(&state.paths).await;
    invalidate_hardware_cache();
    result
}
