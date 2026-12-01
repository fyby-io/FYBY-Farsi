use std::path::PathBuf;

use chrono::Utc;
use serde::Deserialize;
use tauri::{ipc::Channel, State};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::db::export::{export_curated_jsonl, ExportDatasetRequest, ExportDatasetResult};
use crate::db::ModelProfile;
use crate::error::AppError;
use crate::hardware::{
    compute_smart_oom_fallback, probe_hardware, recommend_for_model_detailed,
};
use crate::models::downloader::{
    cleanup_partial_downloads_on_disk, download_file_resumable_with_options, lock_download_slot,
    scan_partial_downloads, CleanupPartialDownloadsResult, DownloadOptions, DownloadProgressEvent,
    PartialDownloadInfo,
};
use crate::models::{
    build_profile_from_catalog, curated_farsi_catalog, detect_gguf_shard_info, inspect_gguf_file,
    CatalogModel, GgufInspection, DEFAULT_FARSI_SYSTEM_PROMPT,
};
use crate::paths::remove_file_with_retry;
use crate::sidecar::{compute_conservative_cache_ram_mb, SidecarLaunchConfig, SidecarStatus};
use crate::state::AppState;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportCustomModelRequest {
    pub file_path: String,
    pub display_name_fa: Option<String>,
    pub name: Option<String>,
    pub params_b: Option<f32>,
    pub system_prompt: Option<String>,
    pub chat_template: Option<String>,
    pub lora_path: Option<String>,
    pub lora_scale: Option<f32>,
    pub mmproj_path: Option<String>,
    pub ctx_size: Option<u32>,
    pub n_gpu_layers: Option<u32>,
    pub flash_attn: Option<bool>,
    pub kv_cache_type: Option<String>,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub repeat_penalty: Option<f32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadModelRequest {
    pub profile_id: String,
    pub backend_override: Option<String>,
    pub n_gpu_layers_override: Option<u32>,
    pub ctx_size_override: Option<u32>,
    pub kv_cache_type_override: Option<String>,
    pub enable_embeddings: Option<bool>,
    pub binary_override: Option<String>,
    #[serde(default)]
    pub no_mmap: Option<bool>,
    #[serde(default)]
    pub gpu_device_index: Option<usize>,
}

#[tauri::command]
pub fn get_model_catalog() -> Vec<CatalogModel> {
    curated_farsi_catalog()
}

#[tauri::command]
pub fn list_model_profiles(state: State<'_, AppState>) -> Result<Vec<ModelProfile>, AppError> {
    state.db.list_model_profiles()
}

#[tauri::command]
pub fn inspect_local_gguf(file_path: String) -> Result<GgufInspection, AppError> {
    inspect_gguf_file(std::path::Path::new(&file_path))
}

#[tauri::command]
pub fn import_custom_model(
    state: State<'_, AppState>,
    request: ImportCustomModelRequest,
) -> Result<ModelProfile, AppError> {
    let path = PathBuf::from(&request.file_path);
    let gguf = inspect_gguf_file(&path)?;

    if let Some(ref lora) = request.lora_path {
        if !lora.trim().is_empty() {
            inspect_gguf_file(std::path::Path::new(lora))?;
        }
    }
    if let Some(ref mmproj) = request.mmproj_path {
        if !mmproj.trim().is_empty() {
            inspect_gguf_file(std::path::Path::new(mmproj))?;
        }
    }

    let hw = probe_hardware(&state.paths);
    let size_mb = gguf.size_bytes / (1024 * 1024);
    let params_b = request
        .params_b
        .unwrap_or_else(|| ((size_mb as f32) / 620.0).clamp(1.0, 72.0));
    let rec = recommend_for_model_detailed(
        hw.primary_gpu.as_ref(),
        hw.ram_total_mb,
        hw.cpu_cores_physical,
        size_mb,
        params_b,
        gguf.block_count,
        gguf.has_recurrent_state,
    );
    let max_model_ctx = gguf.context_length.filter(|&c| c >= 512);
    let recommended_ctx = max_model_ctx
        .map(|limit| rec.ctx_size.min(limit))
        .unwrap_or(rec.ctx_size);

    let file_stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Custom-GGUF")
        .to_string();
    let now = Utc::now().to_rfc3339();

    let profile = ModelProfile {
        id: Uuid::new_v4().to_string(),
        name: request
            .name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| file_stem.clone()),
        display_name_fa: request
            .display_name_fa
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(file_stem),
        file_path: request.file_path,
        catalog_id: None,
        size_bytes: gguf.size_bytes as i64,
        quantization: gguf.inferred_quant,
        architecture: gguf
            .architecture
            .unwrap_or_else(|| "custom-gguf".to_string()),
        params_b,
        system_prompt: request
            .system_prompt
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_FARSI_SYSTEM_PROMPT.to_string()),
        chat_template: request.chat_template.filter(|s| !s.trim().is_empty()),
        temperature: request.temperature.unwrap_or(0.7),
        top_p: request.top_p.unwrap_or(0.9),
        repeat_penalty: request.repeat_penalty.unwrap_or(1.1),
        ctx_size: request
            .ctx_size
            .map(|c| c.max(512))
            .unwrap_or(recommended_ctx),
        n_gpu_layers: request.n_gpu_layers.unwrap_or(rec.n_gpu_layers),
        flash_attn: request.flash_attn.unwrap_or(rec.flash_attn),
        kv_cache_type: request
            .kv_cache_type
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(rec.kv_cache_type),
        mmproj_path: request.mmproj_path.filter(|s| !s.trim().is_empty()),
        lora_path: request.lora_path.filter(|s| !s.trim().is_empty()),
        lora_scale: request.lora_scale.unwrap_or(1.0),
        is_custom: true,
        created_at: now.clone(),
        updated_at: now,
    };

    state.db.upsert_model_profile(&profile)
}

#[tauri::command]
pub fn save_model_profile(
    state: State<'_, AppState>,
    profile: ModelProfile,
) -> Result<ModelProfile, AppError> {
    if let Some(ref lora) = profile.lora_path {
        if !lora.trim().is_empty() {
            inspect_gguf_file(std::path::Path::new(lora))?;
        }
    }
    if let Some(ref mmproj) = profile.mmproj_path {
        if !mmproj.trim().is_empty() {
            inspect_gguf_file(std::path::Path::new(mmproj))?;
        }
    }
    state.db.upsert_model_profile(&profile)
}

#[tauri::command]
pub async fn delete_model_profile(
    state: State<'_, AppState>,
    profile_id: String,
    delete_file: Option<bool>,
) -> Result<(), AppError> {
    // Stop sidecar BEFORE deleting a loaded profile so Windows releases its mmap GGUF handle
    let status = state.sidecar.status().await;
    if status.running && status.model_profile_id.as_deref() == Some(profile_id.as_str()) {
        state.sidecar.stop().await?;
    }

    if delete_file.unwrap_or(false) {
        if let Some(profile) = state.db.get_model_profile(&profile_id)? {
            let p = PathBuf::from(&profile.file_path);
            let models_dir = state.paths.models_dir();
            if p.starts_with(&models_dir) {
                if let Some(shard_info) = detect_gguf_shard_info(&p) {
                    let dir = p.parent().unwrap_or(models_dir.as_path());
                    for companion in shard_info.companion_paths(dir) {
                        if companion.starts_with(&models_dir) && companion.is_file() {
                            remove_file_with_retry(&companion).await?;
                        }
                    }
                } else if p.is_file() {
                    remove_file_with_retry(&p).await?;
                }
            }
        }
    }

    state.db.delete_model_profile(&profile_id)
}

#[tauri::command]
pub async fn download_catalog_model(
    state: State<'_, AppState>,
    catalog_id: String,
    on_progress: Channel<DownloadProgressEvent>,
    hf_token: Option<String>,
    hf_mirror: Option<String>,
) -> Result<ModelProfile, AppError> {
    let entry = curated_farsi_catalog()
        .into_iter()
        .find(|m| m.id == catalog_id)
        .ok_or_else(|| AppError::ModelNotFound(catalog_id.clone()))?;

    let dest = state.paths.models_dir().join(&entry.filename);
    let cancel = CancellationToken::new();
    {
        let mut active = state.active_downloads.lock().await;
        if let Some(prev) = active.insert(catalog_id.clone(), cancel.clone()) {
            prev.cancel();
        }
    }

    // Serialize reopening `.part` so a previously cancelled download closes its Windows handle first
    let _slot_guard = lock_download_slot(&catalog_id).await;
    if cancel.is_cancelled() {
        return Err(AppError::Cancelled);
    }

    let dl_res = download_file_resumable_with_options(
        &state.http,
        &catalog_id,
        &entry.download_url,
        &dest,
        DownloadOptions {
            expected_sha256: entry.sha256.clone(),
            expected_size_bytes: Some(entry.size_bytes),
            hf_token,
            hf_mirror,
        },
        cancel.clone(),
        |ev| {
            let _ = on_progress.send(ev);
        },
    )
    .await;

    {
        let mut active = state.active_downloads.lock().await;
        if active
            .get(&catalog_id)
            .is_some_and(|tok| tok.is_cancelled() == cancel.is_cancelled())
        {
            active.remove(&catalog_id);
        }
    }

    let saved_path = dl_res?;
    let gguf = inspect_gguf_file(&saved_path)?;

    let hw = probe_hardware(&state.paths);
    let size_mb = gguf.size_bytes / (1024 * 1024);
    let rec = recommend_for_model_detailed(
        hw.primary_gpu.as_ref(),
        hw.ram_total_mb,
        hw.cpu_cores_physical,
        size_mb,
        entry.params_b,
        gguf.block_count,
        gguf.has_recurrent_state,
    );

    let mut profile = build_profile_from_catalog(&entry, &saved_path);
    profile.n_gpu_layers = rec.n_gpu_layers;
    profile.ctx_size = gguf
        .context_length
        .filter(|&c| c >= 512)
        .map(|limit| rec.ctx_size.min(limit))
        .unwrap_or(rec.ctx_size);
    profile.flash_attn = rec.flash_attn;
    profile.kv_cache_type = rec.kv_cache_type;
    if let Some(arch) = gguf.architecture {
        profile.architecture = arch;
    }

    state.db.upsert_model_profile(&profile)
}

#[tauri::command]
pub async fn cancel_download(
    state: State<'_, AppState>,
    download_id: String,
) -> Result<bool, AppError> {
    let active = state.active_downloads.lock().await;
    if let Some(token) = active.get(&download_id) {
        token.cancel();
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
pub async fn list_partial_downloads(
    state: State<'_, AppState>,
) -> Result<Vec<PartialDownloadInfo>, AppError> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || scan_partial_downloads(&paths))
        .await
        .map_err(|e| AppError::Io(format!("Failed to scan partial downloads: {e}")))
}

#[tauri::command]
pub async fn cleanup_partial_downloads(
    state: State<'_, AppState>,
    filename: Option<String>,
) -> Result<CleanupPartialDownloadsResult, AppError> {
    if filename
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        let active = state.active_downloads.lock().await;
        for tok in active.values() {
            tok.cancel();
        }
    }
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || {
        cleanup_partial_downloads_on_disk(&paths, filename.as_deref())
    })
    .await
    .map_err(|e| AppError::Io(format!("Failed to clean partial downloads: {e}")))?
}

#[tauri::command]
pub async fn load_local_model(
    state: State<'_, AppState>,
    request: LoadModelRequest,
) -> Result<SidecarStatus, AppError> {
    let profile = state
        .db
        .get_model_profile(&request.profile_id)?
        .ok_or_else(|| AppError::ModelNotFound(request.profile_id.clone()))?;

    // Pre-flight GGUF validation: catches missing files, corrupted headers, and missing split-GGUF shards
    // while reading real architecture / layer count (`block_count`) / hybrid SSM (`rs cache`) metadata.
    let model_path = PathBuf::from(&profile.file_path);
    if !model_path.is_file() {
        return Err(AppError::ModelNotFound(profile.file_path.clone()));
    }
    let gguf = inspect_gguf_file(&model_path)?;

    let hw = probe_hardware(&state.paths);
    let effective_ngl = request
        .n_gpu_layers_override
        .unwrap_or(profile.n_gpu_layers);
    let backend = if effective_ngl == 0 {
        "cpu".to_string()
    } else {
        request
            .backend_override
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(hw.recommended_backend)
    };

    let raw_ctx = request.ctx_size_override.unwrap_or(profile.ctx_size).max(512);
    let effective_ctx = gguf
        .context_length
        .filter(|&c| c >= 512)
        .map(|limit| raw_ctx.min(limit))
        .unwrap_or(raw_ctx);

    let has_mmproj = profile
        .mmproj_path
        .as_deref()
        .is_some_and(|p| !p.trim().is_empty());
    // Auto-fit VRAM whenever full/auto GPU offload (`ngl >= 999`) is requested on a GPU backend;
    // keep extra VRAM margin (1536 MiB) for vision projectors or hybrid SSM/DeltaNet (`rs cache`) models.
    let auto_fit = backend != "cpu" && effective_ngl >= 999;
    let fit_target_mb = if auto_fit {
        Some(if has_mmproj || gguf.has_recurrent_state {
            1536
        } else {
            1024
        })
    } else {
        None
    };

    let launch_cfg = SidecarLaunchConfig {
        model_profile_id: profile.id.clone(),
        model_name: profile.display_name_fa.clone(),
        model_path: profile.file_path.clone(),
        ctx_size: effective_ctx,
        n_gpu_layers: effective_ngl,
        threads: hw.default_recommendation.threads,
        flash_attn: profile.flash_attn,
        kv_cache_type: request
            .kv_cache_type_override
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(profile.kv_cache_type.clone()),
        lora_path: profile.lora_path.clone(),
        lora_scale: Some(profile.lora_scale),
        mmproj_path: profile.mmproj_path.clone(),
        chat_template: profile.chat_template.clone(),
        backend,
        enable_embeddings: request.enable_embeddings.unwrap_or(false),
        binary_override: request.binary_override,
        no_mmap: request.no_mmap.unwrap_or(false),
        gpu_device_index: request.gpu_device_index,
        cache_ram_mb: Some(compute_conservative_cache_ram_mb(hw.ram_total_mb)),
        auto_fit,
        fit_target_mb,
        fit_auto_ctx: false,
        model_block_count: gguf.block_count,
    };

    state.sidecar.start(launch_cfg).await
}

/// 1-click VRAM OOM recovery: inspects actual GGUF layer count, lowers `-ngl` cleanly,
/// tightens `ctx_size`, enables `q8_0` KV cache compression, preserves user's `backend_override`
/// & `binary_override`, persists updated profile settings, and restarts the sidecar.
#[tauri::command]
pub async fn recover_from_vram_oom(
    state: State<'_, AppState>,
    profile_id: String,
    override_ngl: Option<u32>,
    override_ctx: Option<u32>,
    backend_override: Option<String>,
    binary_override: Option<String>,
) -> Result<SidecarStatus, AppError> {
    let mut profile = state
        .db
        .get_model_profile(&profile_id)?
        .ok_or_else(|| AppError::ModelNotFound(profile_id.clone()))?;

    let gguf = inspect_gguf_file(std::path::Path::new(&profile.file_path)).ok();
    let block_count = gguf.as_ref().and_then(|g| g.block_count);

    let (fallback_ngl, fallback_ctx, fallback_kv) =
        compute_smart_oom_fallback(profile.n_gpu_layers, profile.ctx_size, block_count);
    profile.n_gpu_layers = override_ngl.unwrap_or(fallback_ngl);
    profile.ctx_size = override_ctx.unwrap_or(fallback_ctx).max(512);
    profile.kv_cache_type = if profile.n_gpu_layers == 0 {
        "f16".to_string()
    } else {
        fallback_kv
    };
    profile.flash_attn = profile.n_gpu_layers > 0;

    let saved = state.db.upsert_model_profile(&profile)?;
    let hw = probe_hardware(&state.paths);
    let backend = if saved.n_gpu_layers == 0 {
        "cpu".to_string()
    } else {
        backend_override
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(hw.recommended_backend)
    };

    let launch_cfg = SidecarLaunchConfig {
        model_profile_id: saved.id.clone(),
        model_name: saved.display_name_fa.clone(),
        model_path: saved.file_path.clone(),
        ctx_size: saved.ctx_size,
        n_gpu_layers: saved.n_gpu_layers,
        threads: hw.default_recommendation.threads,
        flash_attn: saved.n_gpu_layers > 0,
        kv_cache_type: saved.kv_cache_type.clone(),
        lora_path: saved.lora_path.clone(),
        lora_scale: Some(saved.lora_scale),
        mmproj_path: saved.mmproj_path.clone(),
        chat_template: saved.chat_template.clone(),
        backend,
        enable_embeddings: false,
        binary_override,
        no_mmap: false,
        gpu_device_index: None,
        cache_ram_mb: Some(compute_conservative_cache_ram_mb(hw.ram_total_mb)),
        auto_fit: false,
        fit_target_mb: None,
        fit_auto_ctx: false,
        model_block_count: block_count,
    };

    state.sidecar.start(launch_cfg).await
}

#[tauri::command]
pub async fn stop_local_model(state: State<'_, AppState>) -> Result<SidecarStatus, AppError> {
    state.sidecar.stop().await?;
    Ok(state.sidecar.status().await)
}

#[tauri::command]
pub async fn get_sidecar_status(
    state: State<'_, AppState>,
    binary_override: Option<String>,
) -> Result<SidecarStatus, AppError> {
    Ok(state
        .sidecar
        .status_with_override(binary_override.as_deref())
        .await)
}

#[tauri::command]
pub fn export_finetune_dataset(
    state: State<'_, AppState>,
    request: ExportDatasetRequest,
) -> Result<ExportDatasetResult, AppError> {
    export_curated_jsonl(&state.db, &request)
}

#[tauri::command]
pub fn default_export_path(state: State<'_, AppState>, format: String) -> String {
    let ts = Utc::now().format("%Y%m%d_%H%M%S");
    state
        .paths
        .exports_dir()
        .join(format!("fyby_sft_{format}_{ts}.jsonl"))
        .to_string_lossy()
        .to_string()
}
