use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sysinfo::Disks;
use tauri::State;

use crate::db::{Database, FullBackupExportResult, FullBackupImportResult};
use crate::error::AppError;
use crate::paths::AppPaths;
use crate::providers::openai_compat::{RemoteHttpProvider, RemoteProviderConfig};
use crate::providers::{ProviderHealth, ProviderModelInfo};
use crate::state::AppState;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageStats {
    pub data_dir: String,
    pub db_bytes: u64,
    pub models_bytes: u64,
    pub loras_bytes: u64,
    pub tts_bytes: u64,
    pub image_models_bytes: u64,
    pub images_bytes: u64,
    pub exports_bytes: u64,
    pub total_bytes: u64,
    pub free_disk_bytes: u64,
    pub partial_download_bytes: u64,
    pub conversation_count: usize,
    pub message_count: usize,
    pub starred_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveBackgroundWork {
    pub active_generations: usize,
    pub active_downloads: usize,
    pub active_tts: usize,
    pub active_image_generations: usize,
    pub generation_ids: Vec<String>,
    pub download_ids: Vec<String>,
}

/// Fast iterative recursive directory byte counter that never follows symlinks.
fn dir_size_no_symlinks(root: &Path) -> u64 {
    let Ok(root_meta) = std::fs::symlink_metadata(root) else {
        return 0;
    };
    if root_meta.file_type().is_symlink() {
        return 0;
    }
    if root_meta.is_file() {
        return root_meta.len();
    }
    if !root_meta.is_dir() {
        return 0;
    }

    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn db_files_size(db_path: &Path) -> u64 {
    let base = db_path.to_string_lossy();
    let candidates = [
        db_path.to_path_buf(),
        PathBuf::from(format!("{base}-wal")),
        PathBuf::from(format!("{base}-shm")),
    ];
    let mut total = 0u64;
    for path in candidates {
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            if !meta.file_type().is_symlink() && meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn partial_downloads_size(paths: &AppPaths) -> u64 {
    let dirs = [
        paths.models_dir(),
        paths.image_models_dir(),
        paths.tts_dir(),
        paths.stt_models_dir(),
        paths.cuda_dir(),
        paths.sd_dir(),
        paths.whisper_dir(),
    ];
    let mut total = 0u64;
    for dir in dirs {
        let mut stack = vec![dir];
        while let Some(cur) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&cur) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_dir() {
                    stack.push(path);
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if !(name.ends_with(".part") || name.ends_with(".part.meta")) {
                    continue;
                }
                if meta.is_file() {
                    total = total.saturating_add(meta.len());
                }
            }
        }
    }
    total
}

fn free_disk_bytes_for_path(target: &Path) -> u64 {
    let canonical = std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    let target_str = canonical.to_string_lossy().to_ascii_lowercase();
    let stripped_target = target_str
        .strip_prefix(r"\\?\")
        .unwrap_or(&target_str)
        .to_string();

    let disks = Disks::new_with_refreshed_list();
    let mut best_match: Option<(usize, u64)> = None;
    for disk in disks.list() {
        let mount = disk.mount_point().to_string_lossy().to_ascii_lowercase();
        let norm_mount = mount.strip_prefix(r"\\?\").unwrap_or(&mount);
        if stripped_target.starts_with(norm_mount) {
            let len = norm_mount.len();
            if best_match.is_none_or(|(best_len, _)| len > best_len) {
                best_match = Some((len, disk.available_space()));
            }
        }
    }
    best_match.map(|(_, free)| free).unwrap_or(0)
}

pub fn compute_storage_stats(paths: &AppPaths, db: &Database) -> Result<StorageStats, AppError> {
    let db_bytes = db_files_size(&paths.db_path());
    let models_bytes = dir_size_no_symlinks(&paths.models_dir());
    let loras_bytes = dir_size_no_symlinks(&paths.loras_dir());
    let tts_bytes = dir_size_no_symlinks(&paths.tts_dir())
        .saturating_add(dir_size_no_symlinks(&paths.stt_models_dir()));
    let image_models_bytes = dir_size_no_symlinks(&paths.image_models_dir());
    let images_bytes = dir_size_no_symlinks(&paths.images_dir())
        .saturating_add(dir_size_no_symlinks(&paths.attachments_dir()));
    let exports_bytes = dir_size_no_symlinks(&paths.exports_dir());
    let total_bytes = dir_size_no_symlinks(&paths.root);
    let free_disk_bytes = free_disk_bytes_for_path(&paths.root);
    let partial_download_bytes = partial_downloads_size(paths);
    let (conversation_count, message_count, starred_count) = db.get_db_counts()?;

    Ok(StorageStats {
        data_dir: paths.root.to_string_lossy().to_string(),
        db_bytes,
        models_bytes,
        loras_bytes,
        tts_bytes,
        image_models_bytes,
        images_bytes,
        exports_bytes,
        total_bytes,
        free_disk_bytes,
        partial_download_bytes,
        conversation_count,
        message_count,
        starred_count,
    })
}

pub fn resolve_whitelisted_data_dir(
    paths: &AppPaths,
    subdir: Option<&str>,
) -> Result<PathBuf, AppError> {
    let Some(raw) = subdir.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(paths.root.clone());
    };
    match raw {
        "models" => Ok(paths.models_dir()),
        "loras" => Ok(paths.loras_dir()),
        "tts" => Ok(paths.tts_dir()),
        "images" => Ok(paths.images_dir()),
        "attachments" => Ok(paths.attachments_dir()),
        "image-models" => Ok(paths.image_models_dir()),
        "sd" => Ok(paths.sd_dir()),
        "whisper" => Ok(paths.whisper_dir()),
        "stt-models" => Ok(paths.stt_models_dir()),
        "exports" => Ok(paths.exports_dir()),
        "bin" => Ok(paths.bin_dir()),
        "backends" => Ok(paths.backends_dir()),
        other => Err(AppError::InvalidInput(format!(
            "زیرپوشه غیرمجاز است: {other}"
        ))),
    }
}

#[tauri::command]
pub fn get_all_settings(state: State<'_, AppState>) -> Result<Map<String, Value>, AppError> {
    state.db.get_all_settings()
}

#[tauri::command]
pub fn set_setting(state: State<'_, AppState>, key: String, value: Value) -> Result<(), AppError> {
    state.db.set_setting(&key, &value)
}

#[tauri::command]
pub fn reset_all_settings(state: State<'_, AppState>) -> Result<(), AppError> {
    state.db.reset_all_settings()
}

#[tauri::command]
pub fn get_app_data_dir(state: State<'_, AppState>) -> String {
    state.paths.root.to_string_lossy().to_string()
}

#[tauri::command]
pub async fn get_storage_stats(state: State<'_, AppState>) -> Result<StorageStats, AppError> {
    let paths = state.paths.clone();
    let db = Arc::clone(&state.db);
    tokio::task::spawn_blocking(move || compute_storage_stats(&paths, &db))
        .await
        .map_err(|e| AppError::Io(format!("Failed to compute storage stats: {e}")))?
}

#[tauri::command]
pub fn open_data_dir(
    state: State<'_, AppState>,
    subdir: Option<String>,
) -> Result<String, AppError> {
    let target = resolve_whitelisted_data_dir(&state.paths, subdir.as_deref())?;
    std::fs::create_dir_all(&target)?;

    #[cfg(target_os = "windows")]
    {
        Command::new("explorer").arg(&target).spawn()?;
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(&target).spawn()?;
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(&target).spawn()?;
    }

    Ok(target.to_string_lossy().to_string())
}

#[tauri::command]
pub async fn backup_database(
    state: State<'_, AppState>,
    output_path: String,
) -> Result<String, AppError> {
    let trimmed = output_path.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("مسیر ذخیره فایل پشتیبان معتبر نیست.".into()));
    }
    let db = Arc::clone(&state.db);
    tokio::task::spawn_blocking(move || db.backup_to_file(Path::new(&trimmed)))
        .await
        .map_err(|e| AppError::Io(format!("Database backup task failed: {e}")))?
}

#[tauri::command]
pub async fn export_full_backup_json(
    state: State<'_, AppState>,
    output_path: String,
) -> Result<FullBackupExportResult, AppError> {
    let trimmed = output_path.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("مسیر فایل پشتیبان JSON معتبر نیست.".into()));
    }
    let db = Arc::clone(&state.db);
    tokio::task::spawn_blocking(move || db.export_full_backup_json(Path::new(&trimmed)))
        .await
        .map_err(|e| AppError::Io(format!("Full backup export task failed: {e}")))?
}

#[tauri::command]
pub async fn import_full_backup_json(
    state: State<'_, AppState>,
    input_path: String,
) -> Result<FullBackupImportResult, AppError> {
    let trimmed = input_path.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("مسیر فایل پشتیبان JSON معتبر نیست.".into()));
    }
    let db = Arc::clone(&state.db);
    tokio::task::spawn_blocking(move || db.import_full_backup_json(Path::new(&trimmed)))
        .await
        .map_err(|e| AppError::Io(format!("Full backup import task failed: {e}")))?
}

#[tauri::command]
pub async fn get_active_background_work(
    state: State<'_, AppState>,
) -> Result<ActiveBackgroundWork, AppError> {
    let gens = state.active_generations.lock().await;
    let dls = state.active_downloads.lock().await;
    let tts = state.active_tts.lock().await;
    let imgs = state.active_image_generations.lock().await;

    let generation_ids: Vec<String> = gens.keys().cloned().collect();
    let download_ids: Vec<String> = dls.keys().cloned().collect();

    Ok(ActiveBackgroundWork {
        active_generations: generation_ids.len(),
        active_downloads: download_ids.len(),
        active_tts: tts.len(),
        active_image_generations: imgs.len(),
        generation_ids,
        download_ids,
    })
}

#[tauri::command]
pub async fn test_remote_provider(
    state: State<'_, AppState>,
    config: RemoteProviderConfig,
) -> Result<(ProviderHealth, Vec<ProviderModelInfo>), AppError> {
    let provider =
        RemoteHttpProvider::with_clients(config, state.http.clone(), state.local_http.clone());
    provider.probe_and_list_models().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelisted_data_dir_accepts_known_subdirs_and_rejects_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();

        assert_eq!(resolve_whitelisted_data_dir(&paths, None).unwrap(), paths.root);
        assert_eq!(
            resolve_whitelisted_data_dir(&paths, Some("")).unwrap(),
            paths.root
        );
        assert_eq!(
            resolve_whitelisted_data_dir(&paths, Some("models")).unwrap(),
            paths.models_dir()
        );
        assert_eq!(
            resolve_whitelisted_data_dir(&paths, Some("loras")).unwrap(),
            paths.loras_dir()
        );
        assert_eq!(
            resolve_whitelisted_data_dir(&paths, Some("tts")).unwrap(),
            paths.tts_dir()
        );
        assert_eq!(
            resolve_whitelisted_data_dir(&paths, Some("exports")).unwrap(),
            paths.exports_dir()
        );
        assert_eq!(
            resolve_whitelisted_data_dir(&paths, Some("bin")).unwrap(),
            paths.bin_dir()
        );
        assert_eq!(
            resolve_whitelisted_data_dir(&paths, Some("backends")).unwrap(),
            paths.backends_dir()
        );

        assert!(resolve_whitelisted_data_dir(&paths, Some("../secret")).is_err());
        assert!(resolve_whitelisted_data_dir(&paths, Some("C:\\Windows")).is_err());
        assert!(resolve_whitelisted_data_dir(&paths, Some("unknown")).is_err());
    }

    #[test]
    fn compute_storage_stats_aggregates_sizes_and_counts() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();

        let conv = db.create_conversation(Some("آمار".into()), None, None).unwrap();
        let m1 = db
            .insert_message(&conv.id, None, "user", "سلام", None, 2, 0.0)
            .unwrap();
        let m2 = db
            .insert_message(&conv.id, Some(&m1.id), "assistant", "درود", None, 3, 20.0)
            .unwrap();
        db.toggle_star_message(&m2.id, true).unwrap();

        std::fs::write(paths.models_dir().join("m.gguf"), vec![0u8; 1024]).unwrap();
        std::fs::write(paths.models_dir().join("incomplete.gguf.part"), vec![0u8; 300]).unwrap();
        std::fs::write(paths.loras_dir().join("l.gguf"), vec![0u8; 256]).unwrap();
        std::fs::write(paths.tts_dir().join("v.onnx"), vec![0u8; 512]).unwrap();
        std::fs::write(paths.stt_models_dir().join("w.bin"), vec![0u8; 64]).unwrap();
        std::fs::write(paths.exports_dir().join("chat.md"), vec![0u8; 128]).unwrap();

        let stats = compute_storage_stats(&paths, &db).unwrap();
        assert_eq!(stats.models_bytes, 1324);
        assert_eq!(stats.partial_download_bytes, 300);
        assert!(stats.free_disk_bytes > 0);
        assert_eq!(stats.loras_bytes, 256);
        assert_eq!(stats.tts_bytes, 576);
        assert_eq!(stats.exports_bytes, 128);
        assert!(stats.db_bytes > 0);
        assert!(stats.total_bytes >= stats.db_bytes + 1324 + 256 + 576 + 128);
        assert_eq!(stats.conversation_count, 1);
        assert_eq!(stats.message_count, 2);
        assert_eq!(stats.starred_count, 1);
    }
}
