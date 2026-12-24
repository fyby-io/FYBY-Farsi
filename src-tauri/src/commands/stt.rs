use std::path::PathBuf;

use tauri::{ipc::Channel, State};

use crate::error::AppError;
use crate::models::downloader::{
    download_file_resumable_with_options, DownloadOptions, DownloadProgressEvent,
};
use crate::paths::remove_file_with_retry;
use crate::state::AppState;
use crate::stt::{
    decode_stt_wav_base64, inspect_stt_runtime, whisper_model_catalog, SttModelSpec,
    SttRuntimeStatus, SttTranscriptionResult,
};
#[cfg(target_os = "windows")]
use crate::stt::{extract_whisper_zip_to_dir, WHISPER_WIN_X64_ZIP_URL};

#[tauri::command]
pub async fn get_stt_status(
    state: State<'_, AppState>,
    binary_override: Option<String>,
) -> Result<SttRuntimeStatus, AppError> {
    let paths = state.paths.clone();
    let override_path = binary_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    tokio::task::spawn_blocking(move || inspect_stt_runtime(&paths, override_path.as_deref()))
        .await
        .map_err(|e| AppError::Io(format!("STT status task failed: {e}")))
}

#[tauri::command]
pub async fn install_whisper_engine(
    state: State<'_, AppState>,
    on_progress: Channel<DownloadProgressEvent>,
) -> Result<SttRuntimeStatus, AppError> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (state, on_progress);
        Err(AppError::InvalidInput(
            "در macOS، لطفاً با دستور `brew install whisper-cpp` نصب کنید یا مسیر فایل `whisper-cli` را در تنظیمات مشخص نمایید."
                .into(),
        ))
    }

    #[cfg(target_os = "windows")]
    {
        let download_id = "whisper-engine-win-x64";
        let target_dir = state.paths.whisper_dir();
        let zip_dest = target_dir.join("whisper-bin-x64.zip");
        let http = &state.http;
        let stt_worker = &state.stt_worker;

        state
            .run_managed_download(download_id, |cancel| {
                let zip_dest = zip_dest.clone();
                let target_dir = target_dir.clone();
                async move {
                    download_file_resumable_with_options(
                        http,
                        download_id,
                        WHISPER_WIN_X64_ZIP_URL,
                        &zip_dest,
                        DownloadOptions::default(),
                        cancel,
                        |ev| {
                            let _ = on_progress.send(ev);
                        },
                    )
                    .await?;

                    // Stop any warm whisper-server holding DLL/EXE handles in `backends/whisper/`
                    // before extracting the new archive on Windows (non-terminal so future
                    // transcriptions can respawn cleanly).
                    stt_worker.evict_all().await;

                    let zip_clone = zip_dest.clone();
                    let dir_clone = target_dir.clone();
                    tokio::task::spawn_blocking(move || {
                        extract_whisper_zip_to_dir(&zip_clone, &dir_clone)
                    })
                    .await
                    .map_err(|e| AppError::Io(format!("Extract task failed: {e}")))??;
                    let _ = std::fs::remove_file(&zip_dest);
                    Ok(())
                }
            })
            .await?;

        Ok(inspect_stt_runtime(&state.paths, None))
    }
}

#[tauri::command]
pub async fn download_stt_model(
    state: State<'_, AppState>,
    model_id: String,
    hf_token: Option<String>,
    hf_mirror: Option<String>,
    on_progress: Channel<DownloadProgressEvent>,
) -> Result<SttModelSpec, AppError> {
    let catalog = whisper_model_catalog(&state.paths);
    let spec = catalog
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| AppError::InvalidInput(format!("مدل گفتار به متن ناشناخته: {model_id}")))?;

    let dest = state.paths.stt_models_dir().join(&spec.filename);
    let download_id = format!("stt-model-{}", spec.id);
    let http = &state.http;
    state
        .run_managed_download(download_id.clone(), |cancel| {
            let download_id = &download_id;
            let download_url = &spec.download_url;
            let dest = &dest;
            let opts = DownloadOptions {
                expected_size_bytes: Some(spec.approx_size_bytes),
                hf_token: hf_token.filter(|s| !s.trim().is_empty()),
                hf_mirror: hf_mirror.filter(|s| !s.trim().is_empty()),
                ..Default::default()
            };
            async move {
                download_file_resumable_with_options(
                    http,
                    download_id,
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

    let updated = whisper_model_catalog(&state.paths)
        .into_iter()
        .find(|m| m.id == model_id)
        .unwrap_or(spec);
    Ok(updated)
}

#[tauri::command]
pub async fn remove_stt_model(
    state: State<'_, AppState>,
    model_id: String,
) -> Result<(), AppError> {
    let catalog = whisper_model_catalog(&state.paths);
    let spec = catalog
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| AppError::InvalidInput(format!("مدل گفتار به متن ناشناخته: {model_id}")))?;

    // Stop any warm whisper-server holding this model so file handles are released cleanly.
    state.stt_worker.evict_model(&model_id).await;

    let path = state.paths.stt_models_dir().join(&spec.filename);
    if path.is_file() {
        remove_file_with_retry(&path).await?;
    }
    let part = state
        .paths
        .stt_models_dir()
        .join(format!("{}.part", spec.filename));
    let meta = state
        .paths
        .stt_models_dir()
        .join(format!("{}.part.meta", spec.filename));
    let _ = tokio::fs::remove_file(part).await;
    let _ = tokio::fs::remove_file(meta).await;
    Ok(())
}

#[tauri::command]
pub async fn transcribe_audio_wav(
    state: State<'_, AppState>,
    wav_base64: String,
    model_id: Option<String>,
    language: Option<String>,
    binary_override: Option<String>,
) -> Result<SttTranscriptionResult, AppError> {
    let override_path = binary_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);

    let catalog = whisper_model_catalog(&state.paths);
    let chosen = if let Some(ref wanted) = model_id {
        catalog.into_iter().find(|m| &m.id == wanted && m.installed)
    } else {
        catalog.into_iter().find(|m| m.installed)
    }
    .ok_or_else(|| {
        AppError::InvalidInput(
            "هیچ مدل گفتار به متن (Whisper) نصب نشده است. ابتدا یک مدل فارسی را در پنجره گفتار دانلود کنید."
                .into(),
        )
    })?;

    let model_path = PathBuf::from(chosen.file_path.as_deref().unwrap_or_default());
    if !model_path.is_file() {
        return Err(AppError::Io("فایل مدل Whisper روی دیسک یافت نشد.".into()));
    }

    let wav_bytes = decode_stt_wav_base64(&wav_base64)?;
    let lang = language
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "fa".to_string());

    state
        .stt_worker
        .transcribe(
            &chosen.id,
            &model_path,
            &wav_bytes,
            &lang,
            override_path.as_deref(),
        )
        .await
}
