use std::path::PathBuf;

use tauri::{ipc::Channel, State};
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::models::downloader::{
    download_file_resumable_with_options, lock_download_slot, DownloadOptions,
    DownloadProgressEvent,
};
use crate::state::AppState;
use crate::stt::{
    decode_stt_wav_base64, inspect_stt_runtime, run_whisper_transcription, whisper_binary_names,
    whisper_model_catalog, SttModelSpec, SttRuntimeStatus, SttTranscriptionResult,
};
#[cfg(target_os = "windows")]
use crate::stt::{extract_whisper_zip_to_dir, WHISPER_WIN_X64_ZIP_URL};

#[tauri::command]
pub fn get_stt_status(
    state: State<'_, AppState>,
    binary_override: Option<String>,
) -> Result<SttRuntimeStatus, AppError> {
    let override_path = binary_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    Ok(inspect_stt_runtime(&state.paths, override_path.as_deref()))
}

#[tauri::command]
pub async fn install_whisper_engine(
    state: State<'_, AppState>,
    on_progress: Channel<DownloadProgressEvent>,
) -> Result<SttRuntimeStatus, AppError> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (state, on_progress);
        return Err(AppError::InvalidInput(
            "در macOS، لطفاً با دستور `brew install whisper-cpp` نصب کنید یا مسیر فایل `whisper-cli` را در تنظیمات مشخص نمایید."
                .into(),
        ));
    }

    #[cfg(target_os = "windows")]
    {
        let download_id = "whisper-engine-win-x64".to_string();
        let cancel = CancellationToken::new();
        {
            let mut active = state.active_downloads.lock().await;
            if let Some(prev) = active.insert(download_id.clone(), cancel.clone()) {
                prev.cancel();
            }
        }

        let target_dir = state.paths.whisper_dir();
        let zip_dest = target_dir.join("whisper-bin-x64.zip");

        let res = download_file_resumable_with_options(
            &state.http,
            &download_id,
            WHISPER_WIN_X64_ZIP_URL,
            &zip_dest,
            DownloadOptions::default(),
            cancel,
            |ev| {
                let _ = on_progress.send(ev);
            },
        )
        .await;

        {
            let mut active = state.active_downloads.lock().await;
            active.remove(&download_id);
        }

        res?;

        let zip_clone = zip_dest.clone();
        let dir_clone = target_dir.clone();
        tokio::task::spawn_blocking(move || extract_whisper_zip_to_dir(&zip_clone, &dir_clone))
            .await
            .map_err(|e| AppError::Io(format!("Extract task failed: {e}")))??;
        let _ = std::fs::remove_file(&zip_dest);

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

    let opts = DownloadOptions {
        expected_size_bytes: Some(spec.approx_size_bytes),
        hf_token: hf_token.filter(|s| !s.trim().is_empty()),
        hf_mirror: hf_mirror.filter(|s| !s.trim().is_empty()),
        ..Default::default()
    };

    let res = download_file_resumable_with_options(
        &state.http,
        &download_id,
        &spec.download_url,
        &dest,
        opts,
        cancel.clone(),
        |ev| {
            let _ = on_progress.send(ev);
        },
    )
    .await;

    {
        let mut active = state.active_downloads.lock().await;
        if active
            .get(&download_id)
            .is_some_and(|tok| tok.is_cancelled() == cancel.is_cancelled())
        {
            active.remove(&download_id);
        }
    }

    res?;

    let updated = whisper_model_catalog(&state.paths)
        .into_iter()
        .find(|m| m.id == model_id)
        .unwrap_or(spec);
    Ok(updated)
}

#[tauri::command]
pub fn remove_stt_model(state: State<'_, AppState>, model_id: String) -> Result<(), AppError> {
    let catalog = whisper_model_catalog(&state.paths);
    let spec = catalog
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| AppError::InvalidInput(format!("مدل گفتار به متن ناشناخته: {model_id}")))?;

    let path = state.paths.stt_models_dir().join(&spec.filename);
    if path.is_file() {
        std::fs::remove_file(&path)?;
    }
    let part = state.paths.stt_models_dir().join(format!("{}.part", spec.filename));
    let meta = state
        .paths
        .stt_models_dir()
        .join(format!("{}.part.meta", spec.filename));
    let _ = std::fs::remove_file(part);
    let _ = std::fs::remove_file(meta);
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
    let bin = state
        .paths
        .find_whisper_binary(whisper_binary_names(), override_path.as_deref())
        .ok_or_else(|| {
            AppError::InvalidInput(
                "موتور whisper.cpp نصب نیست. در بخش «گفتار فارسی ← شنیدار (STT)» موتور را با یک کلیک نصب کنید."
                    .into(),
            )
        })?;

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

    run_whisper_transcription(&bin, &model_path, &chosen.id, &wav_bytes, &lang).await
}
