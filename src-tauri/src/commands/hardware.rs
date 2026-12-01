use tauri::{ipc::Channel, State};
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::hardware::cuda_pack::{
    default_cuda_pack_spec, inspect_cuda_pack, install_cuda_pack, uninstall_cuda_pack_async,
    CudaDownloadProgress, CudaPackSpec, CudaPackStatus,
};
use crate::hardware::{
    probe_hardware, recommend_for_model, HardwareProfile, ModelLaunchRecommendation,
};
use crate::models::downloader::lock_download_slot;
use crate::state::AppState;

#[tauri::command]
pub fn probe_system_hardware(state: State<'_, AppState>) -> HardwareProfile {
    probe_hardware(&state.paths)
}

#[tauri::command]
pub fn recommend_model_launch(
    state: State<'_, AppState>,
    model_size_mb: u64,
    params_b: f32,
) -> ModelLaunchRecommendation {
    let hw = probe_hardware(&state.paths);
    recommend_for_model(
        hw.primary_gpu.as_ref(),
        hw.ram_total_mb,
        hw.cpu_cores_physical,
        model_size_mb,
        params_b,
    )
}

#[tauri::command]
pub fn get_cuda_pack_status(state: State<'_, AppState>) -> CudaPackStatus {
    inspect_cuda_pack(&state.paths)
}

#[tauri::command]
pub async fn download_cuda_pack(
    state: State<'_, AppState>,
    spec: Option<CudaPackSpec>,
    on_progress: Channel<CudaDownloadProgress>,
) -> Result<CudaPackStatus, AppError> {
    let download_id = "cuda-runtime-pack".to_string();
    let cancel = CancellationToken::new();
    {
        let mut active = state.active_downloads.lock().await;
        if let Some(prev) = active.insert(download_id.clone(), cancel.clone()) {
            prev.cancel();
        }
    }

    let _slot_guard = lock_download_slot(&download_id).await;
    if cancel.is_cancelled() {
        return Err(AppError::Cancelled);
    }

    let chosen_spec = spec.unwrap_or_else(default_cuda_pack_spec);
    let result = install_cuda_pack(
        &state.http,
        &state.paths,
        chosen_spec,
        cancel.clone(),
        |progress| {
            let _ = on_progress.send(progress);
        },
    )
    .await;

    let mut active = state.active_downloads.lock().await;
    if active
        .get(&download_id)
        .is_some_and(|tok| tok.is_cancelled() == cancel.is_cancelled())
    {
        active.remove(&download_id);
    }
    result
}

#[tauri::command]
pub async fn remove_cuda_pack(state: State<'_, AppState>) -> Result<CudaPackStatus, AppError> {
    // Cancel any active CUDA pack download first
    let download_id = "cuda-runtime-pack";
    {
        let active = state.active_downloads.lock().await;
        if let Some(tok) = active.get(download_id) {
            tok.cancel();
        }
    }

    // Stop active sidecar BEFORE deleting DLLs so Windows releases loaded CUDA DLL handles
    state.sidecar.stop().await?;

    let _slot_guard = lock_download_slot(download_id).await;
    uninstall_cuda_pack_async(&state.paths).await
}
