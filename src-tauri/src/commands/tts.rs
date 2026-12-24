use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;
use tauri::{ipc::Channel, State};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::error::AppError;
use crate::models::downloader::{lock_download_slot, DownloadProgressEvent};
use crate::normalization::tts_preprocess::{
    preprocess_for_tts, split_persian_sentences, TtsPreprocessOptions,
};
use crate::state::AppState;
use crate::tts::downloader::{delete_voice_pack_async, download_voice_pack_with_options};
use crate::tts::{TtsAudioChunkEvent, TtsRuntimeStatus, TtsVoiceSpec};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeakTextRequest {
    pub text: String,
    pub voice_id: String,
    pub speed: Option<f32>,
    pub announce_code_blocks: Option<bool>,
    pub binary_override: Option<String>,
}

#[tauri::command]
pub async fn get_tts_status(
    state: State<'_, AppState>,
    binary_override: Option<String>,
) -> Result<TtsRuntimeStatus, AppError> {
    let tts_worker = Arc::clone(&state.tts_worker);
    let override_path = binary_override
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    tokio::task::spawn_blocking(move || tts_worker.runtime_status(override_path.as_deref()))
        .await
        .map_err(|e| AppError::Io(format!("TTS status task failed: {e}")))
}

#[tauri::command]
pub async fn download_tts_voice(
    state: State<'_, AppState>,
    voice_id: String,
    on_progress: Channel<DownloadProgressEvent>,
    hf_token: Option<String>,
    hf_mirror: Option<String>,
) -> Result<TtsVoiceSpec, AppError> {
    let dl_id = format!("tts-{voice_id}");
    // Evict any warm worker / cached sample_rate for this voice before overwriting files on disk
    // and again after a successful download so re-downloaded metadata is reloaded cleanly.
    state.tts_worker.evict_voice(&voice_id).await;
    let http = &state.http;
    let paths = &state.paths;
    let voice_id_for_dl = voice_id.clone();
    let result = state
        .run_managed_download(dl_id, |cancel| async move {
            download_voice_pack_with_options(
                http,
                paths,
                &voice_id_for_dl,
                hf_token,
                hf_mirror,
                cancel,
                |ev| {
                    let _ = on_progress.send(ev);
                },
            )
            .await
        })
        .await;
    if result.is_ok() {
        state.tts_worker.evict_voice(&voice_id).await;
    }
    result
}

#[tauri::command]
pub async fn remove_tts_voice(
    state: State<'_, AppState>,
    voice_id: String,
) -> Result<(), AppError> {
    // Cancel any active voice download for this voice first
    let dl_id = format!("tts-{voice_id}");
    {
        let active = state.active_downloads.lock().await;
        if let Some((_, tok)) = active.get(&dl_id) {
            tok.cancel();
        }
    }

    // Cancel all active TTS playback sessions so `piper.exe` releases ONNX voice handles on Windows
    {
        let mut active_tts = state.active_tts.lock().await;
        for (_, tok) in active_tts.drain() {
            tok.cancel();
        }
    }

    // Evict any warm Piper worker holding this voice pack before deleting files on disk
    state.tts_worker.evict_voice(&voice_id).await;

    let _slot_guard = lock_download_slot(&dl_id).await;
    delete_voice_pack_async(&state.paths, &voice_id).await
}

/// Preprocesses Markdown Persian text, splits on Farsi sentence boundaries,
/// synthesizes each sentence sequentially on CPU via Piper/Sherpa-ONNX, and
/// streams WAV chunks over a Tauri `Channel` so WebAudio playback begins in <1s.
#[tauri::command]
pub async fn speak_text_stream(
    state: State<'_, AppState>,
    request: SpeakTextRequest,
    on_audio: Channel<TtsAudioChunkEvent>,
) -> Result<String, AppError> {
    let opts = TtsPreprocessOptions {
        announce_code_blocks: request.announce_code_blocks.unwrap_or(true),
        expand_numbers: true,
    };
    let cleaned = preprocess_for_tts(&request.text, &opts);
    let sentences = split_persian_sentences(&cleaned);
    if sentences.is_empty() {
        return Err(AppError::InvalidInput(
            "متن قابل خوانش برای تبدیل به گفتار وجود ندارد.".into(),
        ));
    }

    // Cancel previous active TTS sessions so playback never overlaps
    {
        let mut active = state.active_tts.lock().await;
        for (_, tok) in active.drain() {
            tok.cancel();
        }
    }

    let session_id = Uuid::new_v4().to_string();
    let cancel = CancellationToken::new();
    {
        let mut active = state.active_tts.lock().await;
        active.insert(session_id.clone(), cancel.clone());
    }

    let binary_override = request
        .binary_override
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);

    // Verify binary & voice exist upfront so UI gets an immediate Farsi error if missing
    if state
        .tts_worker
        .resolve_binary(binary_override.as_deref())
        .is_none()
    {
        let mut active = state.active_tts.lock().await;
        active.remove(&session_id);
        let bin_name = if cfg!(windows) { "piper.exe" } else { "piper" };
        return Err(AppError::TtsBinaryNotFound(bin_name.to_string()));
    }
    if crate::tts::resolve_voice_files(&state.paths, &request.voice_id).is_none() {
        let mut active = state.active_tts.lock().await;
        active.remove(&session_id);
        return Err(AppError::TtsVoiceNotInstalled(request.voice_id));
    }

    let tts_worker = Arc::clone(&state.tts_worker);
    let active_tts = Arc::clone(&state.active_tts);
    let sid = session_id.clone();
    let voice_id = request.voice_id;
    let speed = request.speed.unwrap_or(1.0);
    let total = sentences.len();

    tokio::spawn(async move {
        for (idx, sentence) in sentences.into_iter().enumerate() {
            if cancel.is_cancelled() {
                break;
            }
            match tts_worker
                .synthesize_sentence(
                    &sentence,
                    &voice_id,
                    speed,
                    binary_override.as_deref(),
                    cancel.clone(),
                )
                .await
            {
                Ok(audio) => {
                    let is_final = idx + 1 == total;
                    let ev = TtsAudioChunkEvent::from_audio(
                        sid.clone(),
                        idx,
                        Some(total),
                        sentence,
                        &audio,
                        is_final,
                    );
                    if on_audio.send(ev).is_err() {
                        break;
                    }
                }
                Err(AppError::Cancelled) => break,
                Err(err) => {
                    tracing::warn!("Piper TTS synthesis error on sentence {idx}: {err}");
                    let payload = err.to_payload();
                    let ev = TtsAudioChunkEvent::from_error(
                        sid.clone(),
                        idx,
                        Some(total),
                        sentence,
                        payload.message_fa,
                    );
                    let _ = on_audio.send(ev);
                    break;
                }
            }
        }
        let mut active = active_tts.lock().await;
        active.remove(&sid);
    });

    Ok(session_id)
}

#[tauri::command]
pub async fn stop_tts(
    state: State<'_, AppState>,
    session_id: Option<String>,
) -> Result<(), AppError> {
    let mut active = state.active_tts.lock().await;
    if let Some(sid) = session_id {
        if let Some(tok) = active.remove(&sid) {
            tok.cancel();
        }
    } else {
        for (_, tok) in active.drain() {
            tok.cancel();
        }
    }
    Ok(())
}
