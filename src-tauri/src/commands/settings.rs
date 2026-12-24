use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sysinfo::Disks;
use tauri::State;

use crate::db::{Database, FullBackupExportResult, FullBackupImportResult, RemoteProviderProfile};
use crate::error::AppError;
use crate::paths::AppPaths;
use crate::providers::openai_compat::{RemoteApiFormat, RemoteHttpProvider, RemoteProviderConfig};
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum StorageBucket {
    Other,
    Models,
    Loras,
    Tts,
    ImageModels,
    Images,
    Exports,
    Backends,
}

#[derive(Default)]
struct SinglePassTotals {
    db_bytes: u64,
    models_bytes: u64,
    loras_bytes: u64,
    tts_bytes: u64,
    image_models_bytes: u64,
    images_bytes: u64,
    exports_bytes: u64,
    total_bytes: u64,
    partial_download_bytes: u64,
}

/// Single-pass iterative traversal of `paths.root` that accumulates per-subdirectory byte counts,
/// `db_bytes` (`fyby.db`, `-wal`, `-shm`), `total_bytes`, and `partial_download_bytes` while
/// skipping symlinks so every entry is visited at most once.
fn scan_storage_single_pass(root: &Path) -> SinglePassTotals {
    let mut totals = SinglePassTotals::default();
    let Ok(root_meta) = std::fs::symlink_metadata(root) else {
        return totals;
    };
    if root_meta.file_type().is_symlink() {
        return totals;
    }
    if root_meta.is_file() {
        totals.total_bytes = root_meta.len();
        return totals;
    }
    if !root_meta.is_dir() {
        return totals;
    }

    let mut stack = vec![(root.to_path_buf(), StorageBucket::Other, false, true)];
    while let Some((dir, bucket, track_partial, is_root)) = stack.pop() {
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
            let file_name = entry.file_name();
            if meta.is_dir() {
                let (child_bucket, child_track_partial) = if is_root {
                    match file_name.to_str() {
                        Some("models") => (StorageBucket::Models, true),
                        Some("loras") => (StorageBucket::Loras, false),
                        Some("tts") | Some("stt-models") => (StorageBucket::Tts, true),
                        Some("image-models") => (StorageBucket::ImageModels, true),
                        Some("images") | Some("attachments") => (StorageBucket::Images, false),
                        Some("exports") => (StorageBucket::Exports, false),
                        Some("backends") => (StorageBucket::Backends, false),
                        _ => (StorageBucket::Other, false),
                    }
                } else if bucket == StorageBucket::Backends {
                    match file_name.to_str() {
                        Some("cuda") | Some("sd") | Some("whisper") => (StorageBucket::Other, true),
                        _ => (StorageBucket::Other, false),
                    }
                } else {
                    (bucket, track_partial)
                };
                stack.push((path, child_bucket, child_track_partial, false));
            } else if meta.is_file() {
                let len = meta.len();
                totals.total_bytes = totals.total_bytes.saturating_add(len);
                match bucket {
                    StorageBucket::Models => {
                        totals.models_bytes = totals.models_bytes.saturating_add(len);
                    }
                    StorageBucket::Loras => {
                        totals.loras_bytes = totals.loras_bytes.saturating_add(len);
                    }
                    StorageBucket::Tts => {
                        totals.tts_bytes = totals.tts_bytes.saturating_add(len);
                    }
                    StorageBucket::ImageModels => {
                        totals.image_models_bytes = totals.image_models_bytes.saturating_add(len);
                    }
                    StorageBucket::Images => {
                        totals.images_bytes = totals.images_bytes.saturating_add(len);
                    }
                    StorageBucket::Exports => {
                        totals.exports_bytes = totals.exports_bytes.saturating_add(len);
                    }
                    StorageBucket::Other | StorageBucket::Backends => {}
                }
                if is_root
                    && matches!(
                        file_name.to_str(),
                        Some("fyby.db") | Some("fyby.db-wal") | Some("fyby.db-shm")
                    )
                {
                    totals.db_bytes = totals.db_bytes.saturating_add(len);
                }
                if track_partial {
                    let lower = file_name.to_string_lossy().to_ascii_lowercase();
                    if lower.ends_with(".part") || lower.ends_with(".part.meta") {
                        totals.partial_download_bytes =
                            totals.partial_download_bytes.saturating_add(len);
                    }
                }
            }
        }
    }
    totals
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
    let totals = scan_storage_single_pass(&paths.root);
    let free_disk_bytes = free_disk_bytes_for_path(&paths.root);
    let (conversation_count, message_count, starred_count) = db.get_db_counts()?;

    Ok(StorageStats {
        data_dir: paths.root.to_string_lossy().to_string(),
        db_bytes: totals.db_bytes,
        models_bytes: totals.models_bytes,
        loras_bytes: totals.loras_bytes,
        tts_bytes: totals.tts_bytes,
        image_models_bytes: totals.image_models_bytes,
        images_bytes: totals.images_bytes,
        exports_bytes: totals.exports_bytes,
        total_bytes: totals.total_bytes,
        free_disk_bytes,
        partial_download_bytes: totals.partial_download_bytes,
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
pub async fn get_all_settings(state: State<'_, AppState>) -> Result<Map<String, Value>, AppError> {
    state.db.run_blocking(|db| db.get_all_settings()).await
}

#[tauri::command]
pub async fn set_setting(
    state: State<'_, AppState>,
    key: String,
    value: Value,
) -> Result<(), AppError> {
    state
        .db
        .run_blocking(move |db| db.set_setting(&key, &value))
        .await
}

#[tauri::command]
pub async fn reset_all_settings(state: State<'_, AppState>) -> Result<(), AppError> {
    state.db.run_blocking(|db| db.reset_all_settings()).await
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
pub async fn open_data_dir(
    state: State<'_, AppState>,
    subdir: Option<String>,
) -> Result<String, AppError> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || {
        let target = resolve_whitelisted_data_dir(&paths, subdir.as_deref())?;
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
    })
    .await
    .map_err(|e| AppError::Io(format!("Open data directory task failed: {e}")))?
}

#[tauri::command]
pub async fn backup_database(
    state: State<'_, AppState>,
    output_path: String,
) -> Result<String, AppError> {
    let trimmed = output_path.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "مسیر ذخیره فایل پشتیبان معتبر نیست.".into(),
        ));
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
        return Err(AppError::InvalidInput(
            "مسیر فایل پشتیبان JSON معتبر نیست.".into(),
        ));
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
        return Err(AppError::InvalidInput(
            "مسیر فایل پشتیبان JSON معتبر نیست.".into(),
        ));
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

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveRemoteProviderRequest {
    pub id: Option<String>,
    pub label: String,
    pub preset_id: Option<String>,
    pub base_url: String,
    pub api_key: Option<String>,
    #[serde(default)]
    pub default_model: String,
    pub format: RemoteApiFormat,
}

impl std::fmt::Debug for SaveRemoteProviderRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SaveRemoteProviderRequest")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("preset_id", &self.preset_id)
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("default_model", &self.default_model)
            .field("format", &self.format)
            .finish()
    }
}

#[tauri::command]
pub async fn list_remote_providers(
    state: State<'_, AppState>,
) -> Result<Vec<RemoteProviderProfile>, AppError> {
    state.db.run_blocking(|db| db.list_remote_providers()).await
}

#[tauri::command]
pub async fn save_remote_provider(
    state: State<'_, AppState>,
    request: SaveRemoteProviderRequest,
) -> Result<RemoteProviderProfile, AppError> {
    let now = chrono::Utc::now().to_rfc3339();
    let id = request
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("remote-{}", uuid::Uuid::new_v4()));
    let label = {
        let trimmed = request.label.trim();
        if trimmed.is_empty() {
            "Custom Provider".to_string()
        } else {
            trimmed.to_string()
        }
    };
    let preset_id = request
        .preset_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let api_key = request
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let profile = RemoteProviderProfile {
        id,
        label,
        preset_id,
        base_url: request.base_url.trim().to_string(),
        api_key,
        default_model: request.default_model.trim().to_string(),
        format: request.format,
        created_at: now.clone(),
        updated_at: now,
    };
    state
        .db
        .run_blocking(move |db| db.upsert_remote_provider(&profile))
        .await
}

#[tauri::command]
pub async fn delete_remote_provider(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), AppError> {
    let trimmed = id.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "شناسه پروفایل ارائه‌دهنده نمی‌تواند خالی باشد.".into(),
        ));
    }
    state
        .db
        .run_blocking(move |db| {
            db.delete_remote_provider(&trimmed)?;
            Ok(())
        })
        .await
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

        assert_eq!(
            resolve_whitelisted_data_dir(&paths, None).unwrap(),
            paths.root
        );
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

        let conv = db
            .create_conversation(Some("آمار".into()), None, None)
            .unwrap();
        let m1 = db
            .insert_message(&conv.id, None, "user", "سلام", None, 2, 0.0)
            .unwrap();
        let m2 = db
            .insert_message(&conv.id, Some(&m1.id), "assistant", "درود", None, 3, 20.0)
            .unwrap();
        db.toggle_star_message(&m2.id, true).unwrap();

        std::fs::write(paths.models_dir().join("m.gguf"), vec![0u8; 1024]).unwrap();
        std::fs::write(
            paths.models_dir().join("incomplete.gguf.part"),
            vec![0u8; 300],
        )
        .unwrap();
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

    #[test]
    fn save_remote_provider_request_debug_redacts_api_key() {
        let req = SaveRemoteProviderRequest {
            id: Some("remote-openai".into()),
            label: "OpenAI".into(),
            preset_id: Some("openai".into()),
            base_url: "https://api.openai.com".into(),
            api_key: Some("sk-never-log-this-key".into()),
            default_model: "gpt-4o".into(),
            format: RemoteApiFormat::OpenAiCompatible,
        };
        let rendered = format!("{req:?}");
        assert!(rendered.contains("[REDACTED]"));
        assert!(!rendered.contains("sk-never-log-this-key"));
    }

    #[test]
    fn single_pass_storage_stats_matches_multi_walk_and_skips_symlinks() {
        fn legacy_dir_size(root: &Path) -> u64 {
            let Ok(root_meta) = std::fs::symlink_metadata(root) else {
                return 0;
            };
            if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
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

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        db.create_conversation(Some("تست".into()), None, None)
            .unwrap();

        std::fs::write(paths.root.join("notes.txt"), vec![3u8; 50]).unwrap();

        std::fs::create_dir_all(paths.models_dir().join("nested")).unwrap();
        std::fs::write(paths.models_dir().join("a.gguf"), vec![0u8; 1000]).unwrap();
        std::fs::write(
            paths.models_dir().join("nested/b.gguf.part"),
            vec![0u8; 250],
        )
        .unwrap();
        std::fs::write(
            paths.models_dir().join("nested/b.gguf.part.meta"),
            vec![0u8; 40],
        )
        .unwrap();

        // .part under loras/ should NOT be counted in partial_download_bytes (not in the 7 partial dirs)
        std::fs::write(paths.loras_dir().join("ignored.part"), vec![0u8; 90]).unwrap();

        std::fs::write(paths.tts_dir().join("mana.onnx"), vec![0u8; 500]).unwrap();
        std::fs::write(paths.tts_dir().join("mana.onnx.PART"), vec![0u8; 70]).unwrap();
        std::fs::write(paths.stt_models_dir().join("whisper.bin"), vec![0u8; 300]).unwrap();
        std::fs::write(paths.stt_models_dir().join("dl.part"), vec![0u8; 30]).unwrap();

        std::fs::write(paths.image_models_dir().join("sd.gguf"), vec![0u8; 800]).unwrap();
        std::fs::write(
            paths.image_models_dir().join("sd.gguf.part.meta"),
            vec![0u8; 20],
        )
        .unwrap();

        std::fs::write(paths.images_dir().join("img.png"), vec![0u8; 600]).unwrap();
        std::fs::write(paths.attachments_dir().join("att.png"), vec![0u8; 150]).unwrap();
        std::fs::write(paths.exports_dir().join("out.md"), vec![0u8; 110]).unwrap();

        std::fs::write(paths.cuda_dir().join("cuda.zip.part"), vec![0u8; 120]).unwrap();
        std::fs::write(paths.sd_dir().join("sd.zip.part"), vec![0u8; 80]).unwrap();
        std::fs::write(paths.whisper_dir().join("w.zip.part"), vec![0u8; 60]).unwrap();
        std::fs::write(paths.bin_dir().join("llama-server"), vec![0u8; 700]).unwrap();

        #[cfg(unix)]
        let _outside = {
            let outside = tempfile::tempdir().unwrap();
            let outside_file = outside.path().join("huge.bin");
            std::fs::write(&outside_file, vec![9u8; 50_000]).unwrap();
            std::os::unix::fs::symlink(&outside_file, paths.models_dir().join("link.gguf"))
                .unwrap();
            std::os::unix::fs::symlink(outside.path(), paths.models_dir().join("link_dir"))
                .unwrap();
            outside
        };

        let stats = compute_storage_stats(&paths, &db).unwrap();

        let expected_db_bytes = ["fyby.db", "fyby.db-wal", "fyby.db-shm"]
            .iter()
            .filter_map(|name| std::fs::symlink_metadata(paths.root.join(name)).ok())
            .filter(|m| !m.file_type().is_symlink() && m.is_file())
            .map(|m| m.len())
            .sum::<u64>();

        assert_eq!(stats.db_bytes, expected_db_bytes);
        assert_eq!(stats.models_bytes, legacy_dir_size(&paths.models_dir()));
        assert_eq!(stats.models_bytes, 1000 + 250 + 40);
        assert_eq!(stats.loras_bytes, 90);
        assert_eq!(stats.tts_bytes, 500 + 70 + 300 + 30);
        assert_eq!(stats.image_models_bytes, 800 + 20);
        assert_eq!(stats.images_bytes, 600 + 150);
        assert_eq!(stats.exports_bytes, 110);
        assert_eq!(
            stats.partial_download_bytes,
            250 + 40 + 70 + 30 + 20 + 120 + 80 + 60
        );
        assert_eq!(stats.total_bytes, legacy_dir_size(&paths.root));
        assert_eq!(stats.conversation_count, 1);

        let wal_tmp = tempfile::tempdir().unwrap();
        std::fs::write(wal_tmp.path().join("fyby.db"), vec![0u8; 1000]).unwrap();
        std::fs::write(wal_tmp.path().join("fyby.db-wal"), vec![0u8; 400]).unwrap();
        std::fs::write(wal_tmp.path().join("fyby.db-shm"), vec![0u8; 100]).unwrap();
        let wal_totals = scan_storage_single_pass(wal_tmp.path());
        assert_eq!(wal_totals.db_bytes, 1500);
        assert_eq!(wal_totals.total_bytes, 1500);
    }
}
