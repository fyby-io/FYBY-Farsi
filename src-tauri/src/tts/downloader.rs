use std::time::Duration;

use reqwest::Client;
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::models::downloader::{
    download_file_resumable_with_options, DownloadOptions, DownloadProgressEvent,
};
use crate::paths::{is_transient_windows_lock, AppPaths};

use super::{persian_voice_catalog, TtsVoiceSpec};

/// Downloads a Persian Piper/Sherpa-ONNX voice pack (`.onnx` + `.onnx.json`)
/// into `%LOCALAPPDATA%\FYBY\tts\<voice_id>\` with resume support.
pub async fn download_voice_pack<F>(
    client: &Client,
    paths: &AppPaths,
    voice_id: &str,
    cancel: CancellationToken,
    on_progress: F,
) -> Result<TtsVoiceSpec, AppError>
where
    F: FnMut(DownloadProgressEvent) + Send,
{
    download_voice_pack_with_options(client, paths, voice_id, None, None, cancel, on_progress).await
}

/// Downloads a Persian Piper/Sherpa-ONNX voice pack with optional HuggingFace token & mirror.
pub async fn download_voice_pack_with_options<F>(
    client: &Client,
    paths: &AppPaths,
    voice_id: &str,
    hf_token: Option<String>,
    hf_mirror: Option<String>,
    cancel: CancellationToken,
    mut on_progress: F,
) -> Result<TtsVoiceSpec, AppError>
where
    F: FnMut(DownloadProgressEvent) + Send,
{
    let spec = persian_voice_catalog(paths)
        .into_iter()
        .find(|v| v.id == voice_id)
        .ok_or_else(|| AppError::InvalidInput(format!("صدای فارسی ناشناخته: {voice_id}")))?;

    let voice_dir = paths.tts_dir().join(&spec.id);
    tokio::fs::create_dir_all(&voice_dir).await?;

    let cfg_path = voice_dir.join(&spec.config_filename);
    let onnx_path = voice_dir.join(&spec.onnx_filename);

    // Download small config JSON first
    download_file_resumable_with_options(
        client,
        &format!("tts-cfg-{}", spec.id),
        &spec.config_url,
        &cfg_path,
        DownloadOptions {
            expected_sha256: None,
            expected_size_bytes: None,
            hf_token: hf_token.clone(),
            hf_mirror: hf_mirror.clone(),
        },
        cancel.clone(),
        |_| {},
    )
    .await?;

    // Download ONNX voice weights with progress events & disk/checksum/resume hardening
    download_file_resumable_with_options(
        client,
        &format!("tts-{}", spec.id),
        &spec.onnx_url,
        &onnx_path,
        DownloadOptions {
            expected_sha256: spec.onnx_sha256.clone(),
            expected_size_bytes: Some(spec.approx_size_mb.saturating_mul(1024 * 1024)),
            hf_token,
            hf_mirror,
        },
        cancel,
        |ev| on_progress(ev),
    )
    .await?;

    persian_voice_catalog(paths)
        .into_iter()
        .find(|v| v.id == voice_id)
        .ok_or_else(|| AppError::TtsVoiceNotInstalled(voice_id.to_string()))
}

pub fn delete_voice_pack(paths: &AppPaths, voice_id: &str) -> Result<(), AppError> {
    let dir = paths.tts_dir().join(voice_id);
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    Ok(())
}

/// Removes a voice pack directory with short retry backoff for transient Windows handle locks
/// right after cancelling an active `piper.exe` synthesis process.
pub async fn delete_voice_pack_async(paths: &AppPaths, voice_id: &str) -> Result<(), AppError> {
    let dir = paths.tts_dir().join(voice_id);
    if !dir.exists() {
        return Ok(());
    }
    let delays_ms = [150u64, 300, 500, 800];
    for (idx, delay) in delays_ms.iter().enumerate() {
        match tokio::fs::remove_dir_all(&dir).await {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) if idx + 1 < delays_ms.len() && is_transient_windows_lock(&err) => {
                tokio::time::sleep(Duration::from_millis(*delay)).await;
            }
            Err(err) => return Err(err.into()),
        }
    }
    tokio::fs::remove_dir_all(&dir).await?;
    Ok(())
}
