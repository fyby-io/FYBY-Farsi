use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use serde::Deserialize;
use tauri::{ipc::Channel, State};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::db::export::{export_curated_jsonl, ExportDatasetRequest, ExportDatasetResult};
use crate::db::ModelProfile;
use crate::error::AppError;
use crate::hardware::cuda_pack::compute_file_sha256;
use crate::hardware::{
    compute_smart_oom_fallback, derive_sidecar_performance_tuning,
    estimate_mmproj_vram_overhead_mb, probe_hardware, probe_hardware_fresh,
    recommend_for_model_detailed, GgufKvMetadata, HardwareProfile, ModelLaunchRecommendation,
};
use crate::models::downloader::{
    cleanup_partial_downloads_on_disk, download_file_resumable_with_options, ensure_disk_space,
    scan_partial_downloads, CleanupPartialDownloadsResult, DownloadOptions, DownloadProgressEvent,
    PartialDownloadInfo,
};
use crate::models::huggingface::{
    build_hf_resolve_url, estimate_params_b_from_name, inspect_hf_gguf_repo, is_mmproj_filename,
    parse_hf_repo_id, repo_storage_subdir_name, sanitize_download_filename, search_hf_gguf_models,
    validate_repo_rfilename, HfGgufShardSpec, HfModelSummary, HfRepoInspection, HfSearchOptions,
};
use crate::models::{
    build_profile_from_catalog, curated_farsi_catalog, detect_gguf_shard_info, inspect_gguf_file,
    CatalogModel, GgufInspection, DEFAULT_FARSI_SYSTEM_PROMPT,
};
use crate::paths::{remove_file_with_retry, AppPaths};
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
pub async fn list_model_profiles(
    state: State<'_, AppState>,
) -> Result<Vec<ModelProfile>, AppError> {
    state.db.run_blocking(|db| db.list_model_profiles()).await
}

#[tauri::command]
pub async fn inspect_local_gguf(file_path: String) -> Result<GgufInspection, AppError> {
    tokio::task::spawn_blocking(move || inspect_gguf_file(Path::new(&file_path)))
        .await
        .map_err(|e| AppError::Io(format!("GGUF inspection task failed: {e}")))?
}

fn compute_gguf_hardware_fit(
    paths: &AppPaths,
    gguf: &GgufInspection,
    params_b: f32,
    mmproj_size_mb: u64,
) -> ModelLaunchRecommendation {
    let hw = probe_hardware(paths);
    let size_mb = gguf.size_bytes / (1024 * 1024);
    let kv_meta = GgufKvMetadata {
        context_length: gguf.context_length,
        head_count: gguf.attention_head_count,
        head_count_kv: gguf.attention_head_count_kv,
        key_length: gguf.attention_key_length,
        value_length: gguf.attention_value_length,
        embedding_length: gguf.embedding_length,
    };
    let mut rec = recommend_for_model_detailed(
        hw.primary_gpu.as_ref(),
        hw.ram_total_mb,
        hw.cpu_cores_physical,
        hw.cpu_cores_performance,
        size_mb,
        params_b,
        gguf.block_count,
        gguf.has_recurrent_state,
        Some(&kv_meta),
        mmproj_size_mb,
    );
    if let Some(limit) = gguf.context_length.filter(|&c| c >= 512) {
        rec.ctx_size = rec.ctx_size.min(limit);
    }
    rec
}

#[tauri::command]
pub async fn import_custom_model(
    state: State<'_, AppState>,
    request: ImportCustomModelRequest,
) -> Result<ModelProfile, AppError> {
    let db = Arc::clone(&state.db);
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || {
        let path = PathBuf::from(&request.file_path);
        let gguf = inspect_gguf_file(&path)?;

        if let Some(ref lora) = request.lora_path {
            if !lora.trim().is_empty() {
                inspect_gguf_file(Path::new(lora))?;
            }
        }
        let mmproj_size_mb = if let Some(ref mmproj) = request.mmproj_path {
            if !mmproj.trim().is_empty() {
                let mmproj_gguf = inspect_gguf_file(Path::new(mmproj))?;
                mmproj_gguf.size_bytes.div_ceil(1024 * 1024)
            } else {
                0
            }
        } else {
            0
        };

        let size_mb = gguf.size_bytes / (1024 * 1024);
        let params_b = request
            .params_b
            .unwrap_or_else(|| ((size_mb as f32) / 620.0).clamp(1.0, 72.0));
        let rec = compute_gguf_hardware_fit(&paths, &gguf, params_b, mmproj_size_mb);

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
            ctx_size: request.ctx_size.map(|c| c.max(512)).unwrap_or(rec.ctx_size),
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

        db.upsert_model_profile(&profile)
    })
    .await
    .map_err(|e| AppError::Io(format!("Import custom model task failed: {e}")))?
}

#[tauri::command]
pub async fn save_model_profile(
    state: State<'_, AppState>,
    profile: ModelProfile,
) -> Result<ModelProfile, AppError> {
    let db = Arc::clone(&state.db);
    tokio::task::spawn_blocking(move || {
        if let Some(ref lora) = profile.lora_path {
            if !lora.trim().is_empty() {
                inspect_gguf_file(Path::new(lora))?;
            }
        }
        if let Some(ref mmproj) = profile.mmproj_path {
            if !mmproj.trim().is_empty() {
                inspect_gguf_file(Path::new(mmproj))?;
            }
        }
        db.upsert_model_profile(&profile)
    })
    .await
    .map_err(|e| AppError::Io(format!("Save model profile task failed: {e}")))?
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
        let pid = profile_id.clone();
        let models_dir = state.paths.models_dir();
        let paths_to_remove = state
            .db
            .run_blocking(move |db| {
                let mut to_remove = Vec::new();
                if let Some(profile) = db.get_model_profile(&pid)? {
                    let p = PathBuf::from(&profile.file_path);
                    if p.starts_with(&models_dir) {
                        if let Some(shard_info) = detect_gguf_shard_info(&p) {
                            let dir = p.parent().unwrap_or(models_dir.as_path());
                            for companion in shard_info.companion_paths(dir) {
                                if companion.starts_with(&models_dir) && companion.is_file() {
                                    to_remove.push(companion);
                                }
                            }
                        } else if p.is_file() {
                            to_remove.push(p);
                        }
                    }
                }
                Ok(to_remove)
            })
            .await?;

        for path in paths_to_remove {
            remove_file_with_retry(&path).await?;
        }
    }

    state
        .db
        .run_blocking(move |db| db.delete_model_profile(&profile_id))
        .await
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
    let http = &state.http;
    let saved_path = state
        .run_managed_download(catalog_id.clone(), |cancel| {
            let catalog_id = &catalog_id;
            let download_url = &entry.download_url;
            let dest = &dest;
            let opts = DownloadOptions {
                expected_sha256: entry.sha256.clone(),
                expected_size_bytes: Some(entry.size_bytes),
                hf_token,
                hf_mirror,
            };
            async move {
                download_file_resumable_with_options(
                    http,
                    catalog_id,
                    download_url,
                    dest,
                    opts,
                    cancel,
                    |ev| {
                        let _ = on_progress.send(ev);
                    },
                )
                .await
            }
        })
        .await?;
    let paths = state.paths.clone();
    state
        .db
        .run_blocking(move |db| {
            let gguf = inspect_gguf_file(&saved_path)?;

            let rec = compute_gguf_hardware_fit(&paths, &gguf, entry.params_b, 0);

            let mut profile = build_profile_from_catalog(&entry, &saved_path);
            profile.n_gpu_layers = rec.n_gpu_layers;
            profile.ctx_size = rec.ctx_size;
            profile.flash_attn = rec.flash_attn;
            profile.kv_cache_type = rec.kv_cache_type;
            if let Some(arch) = gguf.architecture {
                profile.architecture = arch;
            }

            db.upsert_model_profile(&profile)
        })
        .await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadHfModelRequest {
    pub download_id: String,
    pub repo_id: String,
    pub rfilename: String,
    pub display_name: Option<String>,
    pub size_bytes: Option<u64>,
    pub sha256: Option<String>,
    #[serde(default)]
    pub shards: Vec<HfGgufShardSpec>,
    pub mmproj_rfilename: Option<String>,
    pub mmproj_size_bytes: Option<u64>,
    pub mmproj_sha256: Option<String>,
}

#[derive(Debug, Clone)]
struct PlannedHfFile {
    safe_filename: String,
    url: String,
    dest_path: PathBuf,
    expected_size_bytes: Option<u64>,
    expected_sha256: Option<String>,
}

fn plan_hf_download_files(
    models_dir: &Path,
    repo_id: &str,
    request: &DownloadHfModelRequest,
) -> Result<(Vec<PlannedHfFile>, Option<usize>), AppError> {
    let repo_slug = repo_storage_subdir_name(repo_id)?;
    let hf_root = models_dir.join("hf");
    let repo_dir = hf_root.join(&repo_slug);
    if repo_dir.parent() != Some(hf_root.as_path()) || !repo_dir.starts_with(models_dir) {
        return Err(AppError::InvalidInput(format!(
            "Unsafe repository storage path for {repo_id}"
        )));
    }

    let mut planned: Vec<PlannedHfFile> = Vec::new();

    if !request.shards.is_empty() {
        type NormalizedShard<'a> = (
            Option<usize>,
            Option<usize>,
            String,
            String,
            &'a HfGgufShardSpec,
        );
        let mut normalized_shards: Vec<NormalizedShard<'_>> =
            Vec::with_capacity(request.shards.len());
        for shard in &request.shards {
            let rfilename = validate_repo_rfilename(&shard.rfilename)?;
            let safe_filename = sanitize_download_filename(&rfilename)?;
            let shard_info = detect_gguf_shard_info(Path::new(&safe_filename));
            normalized_shards.push((
                shard_info.as_ref().map(|s| s.shard_index),
                shard_info.as_ref().map(|s| s.total_shards),
                rfilename,
                safe_filename,
                shard,
            ));
        }

        if normalized_shards.len() > 1 {
            normalized_shards.sort_by(|a, b| {
                a.0.unwrap_or(usize::MAX)
                    .cmp(&b.0.unwrap_or(usize::MAX))
                    .then_with(|| a.2.cmp(&b.2))
            });
            if let Some(expected_total) = normalized_shards.iter().find_map(|s| s.1) {
                let complete = expected_total > 0
                    && normalized_shards.len() == expected_total
                    && normalized_shards
                        .iter()
                        .enumerate()
                        .all(|(pos, s)| s.0 == Some(pos + 1) && s.1 == Some(expected_total));
                if !complete {
                    return Err(AppError::InvalidInput(format!(
                        "Incomplete or invalid split-GGUF shard list (expected {expected_total} shards)."
                    )));
                }
            }
        }

        for (_, _, rfilename, safe_filename, shard) in normalized_shards {
            let dest_path = repo_dir.join(&safe_filename);
            if dest_path.parent() != Some(repo_dir.as_path()) {
                return Err(AppError::InvalidInput(format!(
                    "Unsafe destination path for shard: {safe_filename}"
                )));
            }
            let url = build_hf_resolve_url(repo_id, &rfilename)?;
            planned.push(PlannedHfFile {
                safe_filename,
                url,
                dest_path,
                expected_size_bytes: if shard.size_bytes > 0 {
                    Some(shard.size_bytes)
                } else {
                    None
                },
                expected_sha256: shard.sha256.clone(),
            });
        }
    } else {
        let rfilename = validate_repo_rfilename(&request.rfilename)?;
        let safe_filename = sanitize_download_filename(&rfilename)?;
        let dest_path = repo_dir.join(&safe_filename);
        if dest_path.parent() != Some(repo_dir.as_path()) {
            return Err(AppError::InvalidInput(format!(
                "Unsafe destination path: {safe_filename}"
            )));
        }
        let url = build_hf_resolve_url(repo_id, &rfilename)?;
        planned.push(PlannedHfFile {
            safe_filename,
            url,
            dest_path,
            expected_size_bytes: request.size_bytes.filter(|&s| s > 0),
            expected_sha256: request.sha256.clone(),
        });
    }

    if planned.is_empty() || is_mmproj_filename(&planned[0].safe_filename) {
        return Err(AppError::InvalidInput(
            "فایل پروژکتور بینایی (mmproj) به‌تنهایی یک مدل قابل اجرا نیست؛ آن را از منوی پیوست همراه یک فایل کوانتیزه‌سازی GGUF دانلود کنید. (Vision mmproj files cannot be installed as standalone runnable LLM profiles.)".into(),
        ));
    }

    let mut mmproj_index: Option<usize> = None;
    if let Some(ref raw_mmproj) = request.mmproj_rfilename {
        if !raw_mmproj.trim().is_empty() {
            let rfilename = validate_repo_rfilename(raw_mmproj)?;
            let safe_filename = sanitize_download_filename(&rfilename)?;
            let dest_path = repo_dir.join(&safe_filename);
            if dest_path.parent() != Some(repo_dir.as_path()) {
                return Err(AppError::InvalidInput(format!(
                    "Unsafe mmproj destination path: {safe_filename}"
                )));
            }
            let url = build_hf_resolve_url(repo_id, &rfilename)?;
            mmproj_index = Some(planned.len());
            planned.push(PlannedHfFile {
                safe_filename,
                url,
                dest_path,
                expected_size_bytes: request.mmproj_size_bytes.filter(|&s| s > 0),
                expected_sha256: request.mmproj_sha256.clone(),
            });
        }
    }

    let mut seen_dests = HashSet::with_capacity(planned.len());
    for item in &planned {
        if !seen_dests.insert(item.dest_path.clone()) {
            return Err(AppError::InvalidInput(format!(
                "Duplicate destination file in download request: {}",
                item.safe_filename
            )));
        }
    }

    Ok((planned, mmproj_index))
}

async fn is_existing_hf_file_verified(item: &PlannedHfFile) -> bool {
    let Some(expected_sz) = item.expected_size_bytes.filter(|&s| s > 0) else {
        return false;
    };
    let Ok(meta) = tokio::fs::metadata(&item.dest_path).await else {
        return false;
    };
    if !meta.is_file() || meta.len() != expected_sz {
        return false;
    }
    if let Some(expected_sha) = item
        .expected_sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let path_clone = item.dest_path.clone();
        let expected_lower = expected_sha.to_ascii_lowercase();
        let computed = tokio::task::spawn_blocking(move || compute_file_sha256(&path_clone))
            .await
            .ok()
            .and_then(Result::ok);
        matches!(computed, Some(actual) if actual.eq_ignore_ascii_case(&expected_lower))
    } else {
        true
    }
}

async fn execute_hf_files_download<F>(
    client: &reqwest::Client,
    download_id: &str,
    files: &[PlannedHfFile],
    hf_token: Option<String>,
    hf_mirror: Option<String>,
    cancel: CancellationToken,
    mut on_progress: F,
) -> Result<Vec<PathBuf>, AppError>
where
    F: FnMut(DownloadProgressEvent) + Send,
{
    let total_files = files.len();
    let total_known = files.iter().all(|f| f.expected_size_bytes.is_some());
    let combined_total_bytes: Option<u64> = if total_known {
        Some(
            files
                .iter()
                .filter_map(|f| f.expected_size_bytes)
                .fold(0u64, |acc, s| acc.saturating_add(s)),
        )
    } else {
        None
    };

    // Pre-verify any already-present shards in multi-file transfers (checking BOTH byte size
    // and SHA-256 when provided) so corrupted shards are re-downloaded rather than skipped.
    let mut already_verified = vec![false; total_files];
    if total_files > 1 {
        for (idx, item) in files.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(AppError::Cancelled);
            }
            already_verified[idx] = is_existing_hf_file_verified(item).await;
        }
    }

    // Pre-flight disk space check for COMBINED remaining bytes across all shards + mmproj
    // before transferring the first byte.
    let mut combined_remaining_bytes: u64 = 0;
    for (idx, item) in files.iter().enumerate() {
        if already_verified[idx] {
            continue;
        }
        if let Some(expected_sz) = item.expected_size_bytes {
            let part_path = PathBuf::from(format!("{}.part", item.dest_path.display()));
            let existing_part_len = tokio::fs::metadata(&part_path)
                .await
                .map(|m| m.len())
                .unwrap_or(0);
            combined_remaining_bytes = combined_remaining_bytes
                .saturating_add(expected_sz.saturating_sub(existing_part_len));
        }
    }
    if combined_remaining_bytes > 0 {
        if let Some(first) = files.first() {
            ensure_disk_space(&first.dest_path, combined_remaining_bytes)?;
        }
    }

    let mut completed_bytes: u64 = 0;
    let mut saved_paths = Vec::with_capacity(files.len());
    let mut emitted_completed = false;

    for (idx, item) in files.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        if already_verified[idx] {
            let sz = item.expected_size_bytes.unwrap_or(0);
            completed_bytes = completed_bytes.saturating_add(sz);
            saved_paths.push(item.dest_path.clone());
            continue;
        }

        let is_last = idx + 1 == total_files;
        let base_offset = completed_bytes;
        let saved = download_file_resumable_with_options(
            client,
            download_id,
            &item.url,
            &item.dest_path,
            DownloadOptions {
                expected_sha256: item.expected_sha256.clone(),
                expected_size_bytes: item.expected_size_bytes,
                hf_token: hf_token.clone(),
                hf_mirror: hf_mirror.clone(),
            },
            cancel.clone(),
            |mut ev| {
                if total_files > 1 {
                    let agg_downloaded = base_offset.saturating_add(ev.downloaded_bytes);
                    let agg_total = combined_total_bytes
                        .or_else(|| ev.total_bytes.map(|t| base_offset.saturating_add(t)));
                    ev.downloaded_bytes = agg_downloaded;
                    ev.total_bytes = agg_total;
                    ev.percent = agg_total
                        .filter(|&t| t > 0)
                        .map(|t| ((agg_downloaded as f64 / t as f64) * 100.0).min(100.0))
                        .unwrap_or(ev.percent);
                    if ev.stage == "completed" && !is_last {
                        ev.stage = "downloading".to_string();
                    }
                    if let Some(t) = agg_total {
                        if ev.speed_bytes_per_sec > 1.0 && t > agg_downloaded {
                            ev.eta_seconds =
                                Some(((t - agg_downloaded) as f64 / ev.speed_bytes_per_sec) as u64);
                        }
                    }
                }
                if ev.stage == "completed" {
                    emitted_completed = true;
                }
                on_progress(ev);
            },
        )
        .await?;

        let actual_size = tokio::fs::metadata(&saved)
            .await
            .map(|m| m.len())
            .ok()
            .or(item.expected_size_bytes)
            .unwrap_or(0);
        completed_bytes = completed_bytes.saturating_add(actual_size);
        saved_paths.push(saved);
    }

    if !emitted_completed {
        if let Some(first) = files.first() {
            on_progress(DownloadProgressEvent {
                download_id: download_id.to_string(),
                filename: first.safe_filename.clone(),
                stage: "completed".to_string(),
                downloaded_bytes: completed_bytes,
                total_bytes: combined_total_bytes.or(Some(completed_bytes)),
                percent: 100.0,
                speed_bytes_per_sec: 0.0,
                eta_seconds: Some(0),
            });
        }
    }

    Ok(saved_paths)
}

#[tauri::command]
pub async fn search_hf_models(
    state: State<'_, AppState>,
    query: Option<String>,
    sort: Option<String>,
    limit: Option<usize>,
    hf_token: Option<String>,
    hf_mirror: Option<String>,
) -> Result<Vec<HfModelSummary>, AppError> {
    search_hf_gguf_models(
        &state.http,
        &HfSearchOptions {
            query,
            sort,
            limit,
            hf_token,
            hf_mirror,
        },
    )
    .await
}

#[tauri::command]
pub async fn inspect_hf_repo(
    state: State<'_, AppState>,
    repo_input: String,
    hf_token: Option<String>,
    hf_mirror: Option<String>,
) -> Result<HfRepoInspection, AppError> {
    inspect_hf_gguf_repo(
        &state.http,
        &repo_input,
        hf_token.as_deref(),
        hf_mirror.as_deref(),
    )
    .await
}

#[tauri::command]
pub async fn download_hf_model(
    state: State<'_, AppState>,
    request: DownloadHfModelRequest,
    on_progress: Channel<DownloadProgressEvent>,
    hf_token: Option<String>,
    hf_mirror: Option<String>,
) -> Result<ModelProfile, AppError> {
    let repo_id = parse_hf_repo_id(&request.repo_id, hf_mirror.as_deref()).ok_or_else(|| {
        AppError::InvalidInput(format!(
            "Invalid HuggingFace repository ID: {}",
            request.repo_id
        ))
    })?;
    let download_id = request.download_id.trim().to_string();
    if download_id.is_empty() {
        return Err(AppError::InvalidInput(
            "downloadId must not be empty".into(),
        ));
    }

    let models_dir = state.paths.models_dir();
    let (planned, mmproj_index) = plan_hf_download_files(&models_dir, &repo_id, &request)?;
    let primary_safe_name = planned[0].safe_filename.clone();

    let http = &state.http;
    let saved_paths = state
        .run_managed_download(download_id.clone(), |cancel| {
            let download_id = &download_id;
            let planned = &planned;
            async move {
                execute_hf_files_download(
                    http,
                    download_id,
                    planned,
                    hf_token,
                    hf_mirror,
                    cancel,
                    |ev| {
                        let _ = on_progress.send(ev);
                    },
                )
                .await
            }
        })
        .await?;

    let primary_path = saved_paths
        .first()
        .cloned()
        .ok_or_else(|| AppError::DownloadFailed("No model file was downloaded".into()))?;

    let paths = state.paths.clone();
    let display_name_opt = request.display_name.clone();
    state
        .db
        .run_blocking(move |db| {
            // Inspect downloaded primary GGUF (validates header + all companion split shards)
            let gguf = inspect_gguf_file(&primary_path)?;

            let (mmproj_path, mmproj_size_mb) = if let Some(idx) = mmproj_index {
                let p = &saved_paths[idx];
                let mmproj_gguf = inspect_gguf_file(p)?;
                (
                    Some(p.to_string_lossy().to_string()),
                    mmproj_gguf.size_bytes.div_ceil(1024 * 1024),
                )
            } else {
                (None, 0)
            };

            let params_b =
                estimate_params_b_from_name(&repo_id, &primary_safe_name, gguf.size_bytes);
            let rec = compute_gguf_hardware_fit(&paths, &gguf, params_b, mmproj_size_mb);

            let repo_short_name = repo_id
                .split('/')
                .nth(1)
                .unwrap_or(&repo_id)
                .trim_end_matches("-GGUF")
                .trim_end_matches("-gguf")
                .to_string();
            let display_label = display_name_opt
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| format!("{repo_short_name} ({})", gguf.inferred_quant));
            let now = Utc::now().to_rfc3339();

            let profile = ModelProfile {
                id: Uuid::new_v4().to_string(),
                name: display_label.clone(),
                display_name_fa: display_label,
                file_path: primary_path.to_string_lossy().to_string(),
                catalog_id: None,
                size_bytes: gguf.size_bytes as i64,
                quantization: gguf.inferred_quant,
                architecture: gguf.architecture.unwrap_or(repo_short_name),
                params_b,
                system_prompt: DEFAULT_FARSI_SYSTEM_PROMPT.to_string(),
                chat_template: None,
                temperature: 0.7,
                top_p: 0.9,
                repeat_penalty: 1.1,
                ctx_size: rec.ctx_size,
                n_gpu_layers: rec.n_gpu_layers,
                flash_attn: rec.flash_attn,
                kv_cache_type: rec.kv_cache_type,
                mmproj_path,
                lora_path: None,
                lora_scale: 1.0,
                is_custom: false,
                created_at: now.clone(),
                updated_at: now,
            };

            db.upsert_model_profile(&profile)
        })
        .await
}

#[tauri::command]
pub async fn cancel_download(
    state: State<'_, AppState>,
    download_id: String,
) -> Result<bool, AppError> {
    let active = state.active_downloads.lock().await;
    if let Some((_, token)) = active.get(&download_id) {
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
    if filename.as_deref().map(str::trim).unwrap_or("").is_empty() {
        let active = state.active_downloads.lock().await;
        for (_, tok) in active.values() {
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
    let paths = state.paths.clone();
    let launch_cfg = state
        .db
        .run_blocking(move |db| {
            let profile = db
                .get_model_profile(&request.profile_id)?
                .ok_or_else(|| AppError::ModelNotFound(request.profile_id.clone()))?;

            // Pre-flight GGUF validation: catches missing files, corrupted headers, and missing split-GGUF shards
            // while reading real architecture / layer count (`block_count`) / hybrid SSM (`rs cache`) metadata.
            let model_path = PathBuf::from(&profile.file_path);
            if !model_path.is_file() {
                return Err(AppError::ModelNotFound(profile.file_path.clone()));
            }
            let gguf = inspect_gguf_file(&model_path)?;
            let mmproj_size_mb = resolve_mmproj_size_mb(profile.mmproj_path.as_deref());
            let hw = probe_hardware(&paths);
            Ok(build_load_launch_config_with_note(
                &profile,
                &request,
                &gguf,
                &hw,
                mmproj_size_mb,
            ))
        })
        .await?;

    let (launch_cfg, initial_note) = launch_cfg;
    state
        .sidecar
        .start_with_adjustment_note(launch_cfg, initial_note)
        .await
}

fn resolve_mmproj_size_mb(mmproj_path: Option<&str>) -> u64 {
    mmproj_path
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| m.len().div_ceil(1024 * 1024))
        .unwrap_or(0)
}

#[cfg(test)]
fn build_load_launch_config(
    profile: &ModelProfile,
    request: &LoadModelRequest,
    gguf: &GgufInspection,
    hw: &HardwareProfile,
    mmproj_size_mb: u64,
) -> SidecarLaunchConfig {
    build_load_launch_config_with_note(profile, request, gguf, hw, mmproj_size_mb).0
}

fn build_load_launch_config_with_note(
    profile: &ModelProfile,
    request: &LoadModelRequest,
    gguf: &GgufInspection,
    hw: &HardwareProfile,
    mmproj_size_mb: u64,
) -> (SidecarLaunchConfig, Option<(String, String)>) {
    let has_mmproj = profile
        .mmproj_path
        .as_deref()
        .is_some_and(|p| !p.trim().is_empty());

    let mut effective_ngl = request
        .n_gpu_layers_override
        .unwrap_or(profile.n_gpu_layers);
    let mut backend = if effective_ngl == 0 {
        "cpu".to_string()
    } else {
        request
            .backend_override
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| hw.recommended_backend.clone())
    };
    let mut mmproj_adjustment_note: Option<(String, String)> = None;

    // For partial-offload multimodal launches (which skip `--fit`), cap `-ngl` using the
    // mmproj-aware VRAM estimator so projector weights and vision scratchpad fit safely,
    // and surface a bilingual adjustment note whenever the profile's layers are clamped.
    if backend != "cpu"
        && has_mmproj
        && mmproj_size_mb > 0
        && request.n_gpu_layers_override.is_none()
        && effective_ngl > 0
        && effective_ngl < 999
    {
        let original_ngl = effective_ngl;
        let size_mb = gguf.size_bytes / (1024 * 1024);
        let kv_meta = GgufKvMetadata {
            context_length: gguf.context_length,
            head_count: gguf.attention_head_count,
            head_count_kv: gguf.attention_head_count_kv,
            key_length: gguf.attention_key_length,
            value_length: gguf.attention_value_length,
            embedding_length: gguf.embedding_length,
        };
        let rec = recommend_for_model_detailed(
            hw.primary_gpu.as_ref(),
            hw.ram_total_mb,
            hw.cpu_cores_physical,
            hw.cpu_cores_performance,
            size_mb,
            profile.params_b,
            gguf.block_count,
            gguf.has_recurrent_state,
            Some(&kv_meta),
            mmproj_size_mb,
        );
        effective_ngl = effective_ngl.min(rec.n_gpu_layers);
        if effective_ngl == 0 {
            backend = "cpu".to_string();
            mmproj_adjustment_note = Some((
                format!(
                    "به دلیل نیاز حافظه گرافیکی پروژکتور بینایی (mmproj، حدود {mmproj_size_mb} مگابایت)، لایه‌های GPU به صورت خودکار از {original_ngl} به ۰ کاهش یافت و مدل روی پردازنده (CPU) بارگذاری شد."
                ),
                format!(
                    "Vision projector (mmproj, ~{mmproj_size_mb} MiB) exceeded available GPU VRAM, so FYBY automatically reduced GPU layers from {original_ngl} to 0 and loaded the model on CPU."
                ),
            ));
        } else if effective_ngl < original_ngl {
            mmproj_adjustment_note = Some((
                format!(
                    "برای جا شدن پروژکتور بینایی (mmproj، حدود {mmproj_size_mb} مگابایت) در حافظه گرافیکی، لایه‌های GPU به صورت خودکار از {original_ngl} به {effective_ngl} کاهش یافت."
                ),
                format!(
                    "To reserve VRAM for the vision projector (mmproj, ~{mmproj_size_mb} MiB), FYBY automatically reduced GPU layers from {original_ngl} to {effective_ngl}."
                ),
            ));
        }
    }

    let raw_ctx = request
        .ctx_size_override
        .unwrap_or(profile.ctx_size)
        .max(512);
    let effective_ctx = gguf
        .context_length
        .filter(|&c| c >= 512)
        .map(|limit| raw_ctx.min(limit))
        .unwrap_or(raw_ctx);

    // Auto-fit VRAM whenever full/auto GPU offload (`ngl >= 999`) is requested on a GPU backend;
    // reserve extra VRAM margin for vision projectors (`mmproj` weights + scratchpad) or hybrid SSM/DeltaNet (`rs cache`) models.
    let auto_fit = backend != "cpu" && effective_ngl >= 999;
    let fit_target_mb = if auto_fit {
        let base_target: u64 = if gguf.has_recurrent_state { 1536 } else { 1024 };
        let target = if has_mmproj {
            if mmproj_size_mb > 0 {
                base_target
                    .saturating_add(estimate_mmproj_vram_overhead_mb(mmproj_size_mb))
                    .clamp(1536, 4096)
            } else {
                base_target.max(1536)
            }
        } else {
            base_target
        };
        Some(target as u32)
    } else {
        None
    };

    let tuning = derive_sidecar_performance_tuning(
        hw,
        &backend,
        effective_ctx,
        false,
        gguf.has_recurrent_state,
    );

    (
        SidecarLaunchConfig {
            model_profile_id: profile.id.clone(),
            model_name: profile.display_name_fa.clone(),
            model_path: profile.file_path.clone(),
            ctx_size: effective_ctx,
            n_gpu_layers: effective_ngl,
            threads: hw.default_recommendation.threads,
            flash_attn: profile.flash_attn,
            kv_cache_type: request
                .kv_cache_type_override
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| profile.kv_cache_type.clone()),
            lora_path: profile.lora_path.clone(),
            lora_scale: Some(profile.lora_scale),
            mmproj_path: profile.mmproj_path.clone(),
            chat_template: profile.chat_template.clone(),
            backend,
            enable_embeddings: request.enable_embeddings.unwrap_or(false),
            binary_override: request.binary_override.clone(),
            no_mmap: request.no_mmap.unwrap_or(false),
            gpu_device_index: request.gpu_device_index,
            resolved_device_id: None,
            backend_device_index: None,
            cache_ram_mb: Some(compute_conservative_cache_ram_mb(hw.ram_total_mb)),
            auto_fit,
            fit_target_mb,
            fit_auto_ctx: false,
            model_block_count: gguf.block_count,
            threads_batch: Some(tuning.threads_batch),
            batch_size: Some(tuning.batch_size),
            ubatch_size: Some(tuning.ubatch_size),
            parallel_slots: Some(tuning.parallel_slots),
            cache_reuse_tokens: Some(tuning.cache_reuse_tokens),
        },
        mmproj_adjustment_note,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_oom_recovery_launch_config(
    saved: &ModelProfile,
    hw: &HardwareProfile,
    backend_override: Option<String>,
    binary_override: Option<String>,
    no_mmap: Option<bool>,
    gpu_device_index: Option<usize>,
    block_count: Option<u32>,
    has_recurrent_state: bool,
) -> SidecarLaunchConfig {
    let backend = if saved.n_gpu_layers == 0 {
        "cpu".to_string()
    } else {
        backend_override
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| hw.recommended_backend.clone())
    };
    let tuning =
        derive_sidecar_performance_tuning(hw, &backend, saved.ctx_size, true, has_recurrent_state);

    SidecarLaunchConfig {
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
        no_mmap: no_mmap.unwrap_or(false),
        gpu_device_index,
        resolved_device_id: None,
        backend_device_index: None,
        cache_ram_mb: Some(compute_conservative_cache_ram_mb(hw.ram_total_mb)),
        auto_fit: false,
        fit_target_mb: None,
        fit_auto_ctx: false,
        model_block_count: block_count,
        threads_batch: Some(tuning.threads_batch),
        batch_size: Some(tuning.batch_size),
        ubatch_size: Some(tuning.ubatch_size),
        parallel_slots: Some(tuning.parallel_slots),
        cache_reuse_tokens: Some(tuning.cache_reuse_tokens),
    }
}

/// 1-click VRAM OOM recovery: inspects actual GGUF layer count, lowers `-ngl` cleanly,
/// tightens `ctx_size`, enables `q8_0` KV cache compression, preserves user's `backend_override`,
/// `binary_override`, `no_mmap`, & `gpu_device_index`, persists updated profile settings, and
/// restarts the sidecar.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn recover_from_vram_oom(
    state: State<'_, AppState>,
    profile_id: String,
    override_ngl: Option<u32>,
    override_ctx: Option<u32>,
    backend_override: Option<String>,
    binary_override: Option<String>,
    no_mmap: Option<bool>,
    gpu_device_index: Option<usize>,
) -> Result<SidecarStatus, AppError> {
    let paths = state.paths.clone();
    let launch_cfg = state
        .db
        .run_blocking(move |db| {
            let mut profile = db
                .get_model_profile(&profile_id)?
                .ok_or_else(|| AppError::ModelNotFound(profile_id.clone()))?;

            let gguf = inspect_gguf_file(std::path::Path::new(&profile.file_path)).ok();
            let block_count = gguf.as_ref().and_then(|g| g.block_count);
            let has_recurrent_state = gguf.as_ref().is_some_and(|g| g.has_recurrent_state);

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

            let saved = db.upsert_model_profile(&profile)?;
            let hw = probe_hardware_fresh(&paths);
            Ok(build_oom_recovery_launch_config(
                &saved,
                &hw,
                backend_override,
                binary_override,
                no_mmap,
                gpu_device_index,
                block_count,
                has_recurrent_state,
            ))
        })
        .await?;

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
pub async fn export_finetune_dataset(
    state: State<'_, AppState>,
    request: ExportDatasetRequest,
) -> Result<ExportDatasetResult, AppError> {
    let db = Arc::clone(&state.db);
    tokio::task::spawn_blocking(move || export_curated_jsonl(&db, &request))
        .await
        .map_err(|e| AppError::Io(format!("Finetune dataset export task failed: {e}")))?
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::{recommend_for_model, GpuAdapterInfo, GpuVendor};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn sample_profile() -> ModelProfile {
        ModelProfile {
            id: "prof-1".into(),
            name: "Qwen2.5-7B".into(),
            display_name_fa: "کوئن ۷B".into(),
            file_path: "/tmp/model.gguf".into(),
            catalog_id: None,
            size_bytes: 4_800_000_000,
            quantization: "Q4_K_M".into(),
            architecture: "qwen2".into(),
            params_b: 7.0,
            system_prompt: String::new(),
            chat_template: None,
            temperature: 0.7,
            top_p: 0.9,
            repeat_penalty: 1.1,
            ctx_size: 8192,
            n_gpu_layers: 999,
            flash_attn: true,
            kv_cache_type: "q8_0".into(),
            mmproj_path: None,
            lora_path: None,
            lora_scale: 1.0,
            is_custom: false,
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    fn sample_gguf() -> GgufInspection {
        GgufInspection {
            valid: true,
            version: 3,
            tensor_count: 290,
            kv_count: 24,
            size_bytes: 4_800_000_000,
            inferred_quant: "Q4_K_M".into(),
            architecture: Some("qwen2".into()),
            block_count: Some(28),
            context_length: Some(32768),
            has_recurrent_state: false,
            attention_head_count: Some(28),
            attention_head_count_kv: Some(4.0),
            attention_key_length: Some(128),
            attention_value_length: Some(128),
            embedding_length: Some(3_584),
        }
    }

    fn sample_hw_with_perf(
        gpu: Option<GpuAdapterInfo>,
        ram_mb: u64,
        phys: usize,
        log: usize,
        perf: Option<usize>,
        backend: &str,
    ) -> HardwareProfile {
        let rec = recommend_for_model(gpu.as_ref(), ram_mb, phys, perf, 4_600, 7.0);
        HardwareProfile {
            os: "linux".into(),
            arch: "x86_64".into(),
            cpu_name: "CPU".into(),
            cpu_cores_physical: phys,
            cpu_cores_logical: log,
            cpu_cores_performance: perf,
            ram_total_mb: ram_mb,
            ram_available_mb: ram_mb / 2,
            gpus: gpu.iter().cloned().collect(),
            primary_gpu: gpu,
            recommended_backend: backend.into(),
            nvidia_detected: backend == "cuda",
            cuda_pack_installed: backend == "cuda",
            cuda_pack_dir: String::new(),
            default_recommendation: rec,
        }
    }

    fn sample_hw(
        gpu: Option<GpuAdapterInfo>,
        ram_mb: u64,
        phys: usize,
        log: usize,
        backend: &str,
    ) -> HardwareProfile {
        sample_hw_with_perf(gpu, ram_mb, phys, log, None, backend)
    }

    #[test]
    fn load_and_oom_recovery_derive_safe_batch_and_slot_defaults() {
        let profile = sample_profile();
        let gguf = sample_gguf();
        let request = LoadModelRequest {
            profile_id: profile.id.clone(),
            backend_override: None,
            n_gpu_layers_override: None,
            ctx_size_override: None,
            kv_cache_type_override: None,
            enable_embeddings: None,
            binary_override: None,
            no_mmap: None,
            gpu_device_index: None,
        };

        let gpu = GpuAdapterInfo {
            name: "NVIDIA RTX 4070".into(),
            vendor: GpuVendor::Nvidia,
            vram_total_mb: 12_288,
            vram_free_mb: Some(11_000),
            driver_version: Some("566.14".into()),
            cuda_capable: true,
            compute_capability: Some("8.9".into()),
            pci_vendor_id: Some(0x10DE),
            source: "nvml".into(),
        };
        let gpu_hw = sample_hw(Some(gpu), 32_768, 8, 16, "cuda");

        // Capable GPU normal load (8C/16T x86 caps threads_batch at physical cores = 8)
        let gpu_cfg = build_load_launch_config(&profile, &request, &gguf, &gpu_hw, 0);
        assert_eq!(gpu_cfg.backend, "cuda");
        assert_eq!(gpu_cfg.threads, 7);
        assert_eq!(gpu_cfg.threads_batch, Some(8));
        assert_eq!(gpu_cfg.batch_size, Some(2048));
        assert_eq!(gpu_cfg.ubatch_size, Some(512));
        assert_eq!(gpu_cfg.parallel_slots, Some(2));
        assert_eq!(gpu_cfg.cache_reuse_tokens, Some(256));

        // Apple Silicon 4P+4E host caps both decode threads and threads_batch at 4 P-cores
        let apple_gpu = GpuAdapterInfo {
            name: "Apple M2".into(),
            vendor: GpuVendor::Apple,
            vram_total_mb: 12_288,
            vram_free_mb: None,
            driver_version: None,
            cuda_capable: false,
            compute_capability: None,
            pci_vendor_id: None,
            source: "metal".into(),
        };
        let apple_hw = sample_hw_with_perf(Some(apple_gpu), 16_384, 8, 8, Some(4), "metal");
        let apple_cfg = build_load_launch_config(&profile, &request, &gguf, &apple_hw, 0);
        assert_eq!(apple_cfg.backend, "metal");
        assert_eq!(apple_cfg.threads, 4);
        assert_eq!(apple_cfg.threads_batch, Some(4));

        // Hybrid recurrent-state model forces parallel_slots = 1 even on capable GPU
        let mut hybrid_gguf = gguf.clone();
        hybrid_gguf.has_recurrent_state = true;
        let hybrid_cfg = build_load_launch_config(&profile, &request, &hybrid_gguf, &gpu_hw, 0);
        assert_eq!(hybrid_cfg.parallel_slots, Some(1));
        assert_eq!(hybrid_cfg.fit_target_mb, Some(1536));

        // Small effective_ctx (< 2048) forces parallel_slots = 1
        let mut small_ctx_req = request.clone();
        small_ctx_req.ctx_size_override = Some(1024);
        let small_ctx_cfg = build_load_launch_config(&profile, &small_ctx_req, &gguf, &gpu_hw, 0);
        assert_eq!(small_ctx_cfg.parallel_slots, Some(1));

        // CPU-only load (ngl == 0)
        let mut cpu_req = request.clone();
        cpu_req.n_gpu_layers_override = Some(0);
        let cpu_hw = sample_hw(None, 8_192, 4, 8, "cpu");
        let cpu_cfg = build_load_launch_config(&profile, &cpu_req, &gguf, &cpu_hw, 0);
        assert_eq!(cpu_cfg.backend, "cpu");
        assert_eq!(cpu_cfg.batch_size, Some(512));
        assert_eq!(cpu_cfg.ubatch_size, Some(256));
        assert_eq!(cpu_cfg.parallel_slots, Some(1));

        // OOM recovery steps down batch, ubatch, and parallel slots even on capable GPU
        let mut oom_profile = profile.clone();
        oom_profile.n_gpu_layers = 16;
        oom_profile.ctx_size = 4096;
        let oom_cfg = build_oom_recovery_launch_config(
            &oom_profile,
            &gpu_hw,
            None,
            None,
            None,
            None,
            Some(28),
            false,
        );
        assert_eq!(oom_cfg.batch_size, Some(512));
        assert_eq!(oom_cfg.ubatch_size, Some(256));
        assert_eq!(oom_cfg.parallel_slots, Some(1));
        assert_eq!(oom_cfg.cache_reuse_tokens, Some(256));
        assert!(!oom_cfg.no_mmap);
        assert_eq!(oom_cfg.gpu_device_index, None);

        // OOM recovery preserves explicit no_mmap and gpu_device_index settings
        let pinned_oom_cfg = build_oom_recovery_launch_config(
            &oom_profile,
            &gpu_hw,
            Some("vulkan".into()),
            Some("/custom/llama-server".into()),
            Some(true),
            Some(1),
            Some(28),
            false,
        );
        assert_eq!(pinned_oom_cfg.backend, "vulkan");
        assert_eq!(
            pinned_oom_cfg.binary_override.as_deref(),
            Some("/custom/llama-server")
        );
        assert!(pinned_oom_cfg.no_mmap);
        assert_eq!(pinned_oom_cfg.gpu_device_index, Some(1));
    }

    #[test]
    fn build_load_launch_config_applies_mmproj_headroom_for_full_and_partial_offload() {
        let mut profile = sample_profile();
        profile.mmproj_path = Some("/tmp/mmproj-F16.gguf".into());
        let gguf = sample_gguf();
        let request = LoadModelRequest {
            profile_id: profile.id.clone(),
            backend_override: None,
            n_gpu_layers_override: None,
            ctx_size_override: None,
            kv_cache_type_override: None,
            enable_embeddings: None,
            binary_override: None,
            no_mmap: None,
            gpu_device_index: None,
        };

        // 1. Full offload scales fit_target_mb with mmproj weights + vision scratchpad
        let gpu_12gb = GpuAdapterInfo {
            name: "NVIDIA RTX 4070".into(),
            vendor: GpuVendor::Nvidia,
            vram_total_mb: 12_288,
            vram_free_mb: Some(11_000),
            driver_version: Some("566.14".into()),
            cuda_capable: true,
            compute_capability: Some("8.9".into()),
            pci_vendor_id: Some(0x10DE),
            source: "nvml".into(),
        };
        let hw_12gb = sample_hw(Some(gpu_12gb), 32_768, 8, 16, "cuda");
        let full_cfg = build_load_launch_config(&profile, &request, &gguf, &hw_12gb, 900);
        assert!(full_cfg.auto_fit);
        assert_eq!(full_cfg.fit_target_mb, Some(1024 + 900 + 512));

        // 2. Partial offload accounts for mmproj memory in n_gpu_layers WITHOUT relying on --fit
        let gpu_6gb = GpuAdapterInfo {
            name: "NVIDIA RTX 3060 Laptop 6GB".into(),
            vendor: GpuVendor::Nvidia,
            vram_total_mb: 6_144,
            vram_free_mb: Some(5_400), // usable = min(4894, 4760) = 4760 MiB
            driver_version: Some("566.14".into()),
            cuda_capable: true,
            compute_capability: Some("8.6".into()),
            pci_vendor_id: Some(0x10DE),
            source: "nvml".into(),
        };
        let hw_6gb = sample_hw(Some(gpu_6gb), 16_384, 8, 16, "cuda");
        let mut partial_profile = profile.clone();
        partial_profile.n_gpu_layers = 24; // saved without mmproj accounting

        let text_only_partial = {
            let mut p = partial_profile.clone();
            p.mmproj_path = None;
            build_load_launch_config(&p, &request, &gguf, &hw_6gb, 0)
        };
        assert!(!text_only_partial.auto_fit);
        assert_eq!(text_only_partial.fit_target_mb, None);
        assert_eq!(text_only_partial.n_gpu_layers, 24);

        let (mmproj_partial, partial_note) =
            build_load_launch_config_with_note(&partial_profile, &request, &gguf, &hw_6gb, 1_200);
        assert!(!mmproj_partial.auto_fit);
        assert_eq!(mmproj_partial.fit_target_mb, None);
        assert!(
            mmproj_partial.n_gpu_layers < 24,
            "partial-offload multimodal launch must reduce n_gpu_layers for mmproj without --fit, got {}",
            mmproj_partial.n_gpu_layers
        );
        let (note_fa, note_en) =
            partial_note.expect("clamped mmproj partial-offload must emit bilingual note");
        assert!(note_fa.contains("mmproj") && note_en.contains("mmproj"));

        // 3. Tight GPU where mmproj forces CPU fallback emits a CPU-fallback bilingual note
        let gpu_2gb = GpuAdapterInfo {
            name: "NVIDIA MX450 2GB".into(),
            vendor: GpuVendor::Nvidia,
            vram_total_mb: 2_048,
            vram_free_mb: Some(1_800),
            driver_version: Some("566.14".into()),
            cuda_capable: true,
            compute_capability: Some("7.5".into()),
            pci_vendor_id: Some(0x10DE),
            source: "nvml".into(),
        };
        let hw_2gb = sample_hw(Some(gpu_2gb), 16_384, 8, 16, "cuda");
        let (mmproj_cpu, cpu_note) =
            build_load_launch_config_with_note(&partial_profile, &request, &gguf, &hw_2gb, 1_200);
        assert_eq!(mmproj_cpu.backend, "cpu");
        assert_eq!(mmproj_cpu.n_gpu_layers, 0);
        let (cpu_fa, cpu_en) = cpu_note.expect("mmproj CPU fallback must emit bilingual note");
        assert!(cpu_fa.contains("CPU") && cpu_en.contains("CPU"));
    }

    fn minimal_gguf_bytes(extra_len: usize) -> Vec<u8> {
        let mut buf = Vec::with_capacity(24 + extra_len);
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes());
        buf.extend_from_slice(&12u64.to_le_bytes());
        buf.extend_from_slice(&0u64.to_le_bytes());
        buf.extend(std::iter::repeat_n(0xABu8, extra_len));
        buf
    }

    #[tokio::test]
    async fn downloads_multi_shard_gguf_and_passes_inspect_gguf_file() {
        let shard1_bytes = minimal_gguf_bytes(128);
        let shard2_bytes = minimal_gguf_bytes(256);
        let s1 = shard1_bytes.clone();
        let s2 = shard2_bytes.clone();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let is_head = req.starts_with("HEAD ");
                let body = if req.contains("00001-of-00002") {
                    &s1
                } else {
                    &s2
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(header.as_bytes()).await;
                if !is_head {
                    let _ = sock.write_all(body).await;
                }
                let _ = sock.shutdown().await;
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let mirror = format!("http://{addr}");
        let f1 = "TestModel-Q4_K_M-00001-of-00002.gguf";
        let f2 = "TestModel-Q4_K_M-00002-of-00002.gguf";
        let planned = vec![
            PlannedHfFile {
                safe_filename: f1.to_string(),
                url: build_hf_resolve_url("bartowski/TestModel-GGUF", f1).unwrap(),
                dest_path: tmp.path().join(f1),
                expected_size_bytes: Some(shard1_bytes.len() as u64),
                expected_sha256: None,
            },
            PlannedHfFile {
                safe_filename: f2.to_string(),
                url: build_hf_resolve_url("bartowski/TestModel-GGUF", f2).unwrap(),
                dest_path: tmp.path().join(f2),
                expected_size_bytes: Some(shard2_bytes.len() as u64),
                expected_sha256: None,
            },
        ];

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let mut events = Vec::new();
        let saved = execute_hf_files_download(
            &client,
            "hf:bartowski/TestModel-GGUF:TestModel-Q4_K_M-00001-of-00002.gguf",
            &planned,
            Some("hf_tok".into()),
            Some(mirror),
            CancellationToken::new(),
            |ev| events.push(ev),
        )
        .await
        .unwrap();

        assert_eq!(saved.len(), 2);
        let inspection = inspect_gguf_file(&saved[0]).unwrap();
        assert!(inspection.valid);
        assert_eq!(inspection.inferred_quant, "Q4_K_M");
        assert_eq!(
            inspection.size_bytes,
            (shard1_bytes.len() + shard2_bytes.len()) as u64
        );
        assert!(events.iter().any(|e| e.stage == "completed"));
    }

    #[test]
    fn plan_hf_download_files_sorts_shards_scopes_by_repo_and_rejects_standalone_mmproj() {
        let tmp = tempfile::tempdir().unwrap();
        let models_dir = tmp.path();

        // 1. Out-of-order shards are sorted so shard 1 is always index 0, and paths are repo-scoped
        let req_a = DownloadHfModelRequest {
            download_id: "hf:orgA/RepoA:model-00001-of-00002.gguf".into(),
            repo_id: "orgA/RepoA".into(),
            rfilename: "model-00002-of-00002.gguf".into(),
            display_name: None,
            size_bytes: None,
            sha256: None,
            shards: vec![
                HfGgufShardSpec {
                    rfilename: "model-00002-of-00002.gguf".into(),
                    filename: "model-00002-of-00002.gguf".into(),
                    size_bytes: 100,
                    sha256: None,
                },
                HfGgufShardSpec {
                    rfilename: "model-00001-of-00002.gguf".into(),
                    filename: "model-00001-of-00002.gguf".into(),
                    size_bytes: 100,
                    sha256: None,
                },
            ],
            mmproj_rfilename: Some("mmproj-F16.gguf".into()),
            mmproj_size_bytes: Some(50),
            mmproj_sha256: None,
        };
        let (planned_a, mmproj_idx) =
            plan_hf_download_files(models_dir, "orgA/RepoA", &req_a).unwrap();
        assert_eq!(planned_a.len(), 3);
        assert_eq!(mmproj_idx, Some(2));
        assert_eq!(planned_a[0].safe_filename, "model-00001-of-00002.gguf");
        assert_eq!(planned_a[1].safe_filename, "model-00002-of-00002.gguf");
        assert_eq!(planned_a[2].safe_filename, "mmproj-F16.gguf");

        // 2. Same generic filenames from a different repo resolve to an isolated subdirectory
        let req_b = DownloadHfModelRequest {
            repo_id: "orgB/RepoB".into(),
            ..req_a.clone()
        };
        let (planned_b, _) = plan_hf_download_files(models_dir, "orgB/RepoB", &req_b).unwrap();
        assert_ne!(planned_a[0].dest_path, planned_b[0].dest_path);
        assert_ne!(planned_a[2].dest_path, planned_b[2].dest_path);

        // 3. Standalone mmproj download as primary LLM profile MUST be rejected
        let standalone_mmproj = DownloadHfModelRequest {
            download_id: "hf:orgA/RepoA:mmproj-F16.gguf".into(),
            repo_id: "orgA/RepoA".into(),
            rfilename: "mmproj-F16.gguf".into(),
            display_name: None,
            size_bytes: Some(500),
            sha256: None,
            shards: vec![],
            mmproj_rfilename: None,
            mmproj_size_bytes: None,
            mmproj_sha256: None,
        };
        assert!(matches!(
            plan_hf_download_files(models_dir, "orgA/RepoA", &standalone_mmproj),
            Err(AppError::InvalidInput(_))
        ));
    }

    #[tokio::test]
    async fn execute_hf_files_download_enforces_combined_disk_space_and_verifies_existing_shard_sha256(
    ) {
        use sha2::{Digest, Sha256};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let tmp = tempfile::tempdir().unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        // 1. Pre-flight combined disk space check rejects oversized multi-shard set before network
        let huge = u64::MAX / 8;
        let huge_planned = vec![
            PlannedHfFile {
                safe_filename: "Huge-00001-of-00002.gguf".into(),
                url: build_hf_resolve_url("org/Huge", "Huge-00001-of-00002.gguf").unwrap(),
                dest_path: tmp.path().join("Huge-00001-of-00002.gguf"),
                expected_size_bytes: Some(huge),
                expected_sha256: None,
            },
            PlannedHfFile {
                safe_filename: "Huge-00002-of-00002.gguf".into(),
                url: build_hf_resolve_url("org/Huge", "Huge-00002-of-00002.gguf").unwrap(),
                dest_path: tmp.path().join("Huge-00002-of-00002.gguf"),
                expected_size_bytes: Some(huge),
                expected_sha256: None,
            },
        ];
        let disk_err = execute_hf_files_download(
            &client,
            "hf:huge",
            &huge_planned,
            None,
            None,
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(disk_err, AppError::InsufficientDiskSpace { .. }));

        // 2. Existing shard with matching size but WRONG SHA-256 is re-downloaded;
        //    existing shard with matching size AND MATCHING SHA-256 is skipped cleanly.
        let good_shard1 = minimal_gguf_bytes(64);
        let good_shard2 = minimal_gguf_bytes(96);
        let sha1 = hex::encode(Sha256::digest(&good_shard1));
        let sha2 = hex::encode(Sha256::digest(&good_shard2));

        let mut corrupt_shard1 = vec![0xFFu8; good_shard1.len()];
        corrupt_shard1[0] = 0x00;
        let p1 = tmp.path().join("Verify-00001-of-00002.gguf");
        let p2 = tmp.path().join("Verify-00002-of-00002.gguf");
        std::fs::write(&p1, &corrupt_shard1).unwrap();
        std::fs::write(&p2, &good_shard2).unwrap();

        let shard1_hits = Arc::new(AtomicUsize::new(0));
        let shard2_hits = Arc::new(AtomicUsize::new(0));
        let s1_hits = Arc::clone(&shard1_hits);
        let s2_hits = Arc::clone(&shard2_hits);
        let s1_body = good_shard1.clone();
        let s2_body = good_shard2.clone();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.contains("00001-of-00002") {
                    s1_hits.fetch_add(1, Ordering::SeqCst);
                    &s1_body
                } else {
                    s2_hits.fetch_add(1, Ordering::SeqCst);
                    &s2_body
                };
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(header.as_bytes()).await;
                let _ = sock.write_all(body).await;
                let _ = sock.shutdown().await;
            }
        });

        let planned = vec![
            PlannedHfFile {
                safe_filename: "Verify-00001-of-00002.gguf".into(),
                url: build_hf_resolve_url("org/Verify", "Verify-00001-of-00002.gguf").unwrap(),
                dest_path: p1.clone(),
                expected_size_bytes: Some(good_shard1.len() as u64),
                expected_sha256: Some(sha1),
            },
            PlannedHfFile {
                safe_filename: "Verify-00002-of-00002.gguf".into(),
                url: build_hf_resolve_url("org/Verify", "Verify-00002-of-00002.gguf").unwrap(),
                dest_path: p2.clone(),
                expected_size_bytes: Some(good_shard2.len() as u64),
                expected_sha256: Some(sha2),
            },
        ];

        let saved = execute_hf_files_download(
            &client,
            "hf:verify",
            &planned,
            None,
            Some(format!("http://{addr}")),
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(saved.len(), 2);
        assert_eq!(std::fs::read(&p1).unwrap(), good_shard1);
        assert!(
            shard1_hits.load(Ordering::SeqCst) >= 1,
            "corrupt shard 1 must be re-downloaded"
        );
        assert_eq!(
            shard2_hits.load(Ordering::SeqCst),
            0,
            "verified shard 2 must be skipped"
        );
    }

    #[test]
    fn compute_gguf_hardware_fit_clamps_context_length_when_at_least_512() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();

        let make_gguf = |context_length: Option<u32>| GgufInspection {
            valid: true,
            version: 3,
            tensor_count: 100,
            kv_count: 20,
            size_bytes: 2 * 1024 * 1024 * 1024,
            inferred_quant: "Q4_K_M".into(),
            architecture: Some("qwen2".into()),
            block_count: Some(28),
            context_length,
            has_recurrent_state: false,
            attention_head_count: Some(28),
            attention_head_count_kv: Some(4.0),
            attention_key_length: Some(128),
            attention_value_length: Some(128),
            embedding_length: Some(3584),
        };

        let baseline = compute_gguf_hardware_fit(&paths, &make_gguf(None), 4.0, 0);
        assert!(
            baseline.ctx_size >= 2048,
            "expected baseline ctx_size >= 2048, got {}",
            baseline.ctx_size
        );

        let clamped_1024 = compute_gguf_hardware_fit(&paths, &make_gguf(Some(1024)), 4.0, 0);
        assert_eq!(clamped_1024.ctx_size, 1024);

        let clamped_512 = compute_gguf_hardware_fit(&paths, &make_gguf(Some(512)), 4.0, 0);
        assert_eq!(clamped_512.ctx_size, 512);

        let below_min_256 = compute_gguf_hardware_fit(&paths, &make_gguf(Some(256)), 4.0, 0);
        assert_eq!(below_min_256.ctx_size, baseline.ctx_size);

        let above_rec = compute_gguf_hardware_fit(&paths, &make_gguf(Some(131_072)), 4.0, 0);
        assert_eq!(above_rec.ctx_size, baseline.ctx_size);
    }
}
