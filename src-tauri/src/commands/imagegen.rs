use std::path::{Path, PathBuf};

use base64::Engine;
use chrono::Utc;
use serde::Serialize;
use tauri::{ipc::Channel, State};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::db::{atomic_write_bytes, GeneratedImageRecord};
use crate::error::AppError;
use crate::hardware::probe_hardware;
use crate::imagegen::{
    download_image_model_pack, install_image_engine_pack, recommended_engine_pack,
    remove_image_model_pack, run_sd_cli_generation, runtime_status, GenerateImageRequest,
    ImageGenProgressEvent, ImageGenRuntimeStatus, ImageModelSpec,
};
use crate::models::downloader::{lock_download_slot, DownloadProgressEvent};
use crate::paths::remove_file_with_retry;
use crate::providers::llama_cpp::LlamaCppProvider;
use crate::providers::openai_compat::{RemoteHttpProvider, RemoteProviderConfig};
use crate::providers::{ChatCompletionRequest, ChatMessagePayload, InferenceProvider};
use crate::state::AppState;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedImageResult {
    pub record: GeneratedImageRecord,
    pub data_url: String,
    pub unloaded_llm_for_vram: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnhancePromptResult {
    pub enhanced_prompt: String,
    pub provider_label: String,
}

#[tauri::command]
pub fn get_image_gen_status(
    state: State<'_, AppState>,
    binary_override: Option<String>,
) -> ImageGenRuntimeStatus {
    let hw = probe_hardware(&state.paths);
    let override_path = binary_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    runtime_status(&state.paths, &hw, override_path.as_deref())
}

#[tauri::command]
pub async fn install_image_engine(
    state: State<'_, AppState>,
    on_progress: Channel<DownloadProgressEvent>,
) -> Result<ImageGenRuntimeStatus, AppError> {
    let hw = probe_hardware(&state.paths);
    let pack = recommended_engine_pack(&hw).ok_or_else(|| {
        AppError::ImageBinaryNotFound(
            "بسته آماده خودکار برای این سیستم‌عامل موجود نیست؛ لطفاً مسیر sd-cli را دستی مشخص کنید."
                .to_string(),
        )
    })?;

    let dl_id = "image-engine-pack".to_string();
    let cancel = CancellationToken::new();
    {
        let mut active = state.active_downloads.lock().await;
        if let Some(prev) = active.insert(dl_id.clone(), cancel.clone()) {
            prev.cancel();
        }
    }

    let _slot_guard = lock_download_slot(&dl_id).await;
    if cancel.is_cancelled() {
        return Err(AppError::Cancelled);
    }

    let res = install_image_engine_pack(&state.http, &state.paths, &pack, cancel.clone(), |ev| {
        let _ = on_progress.send(ev);
    })
    .await;

    {
        let mut active = state.active_downloads.lock().await;
        if active
            .get(&dl_id)
            .is_some_and(|tok| tok.is_cancelled() == cancel.is_cancelled())
        {
            active.remove(&dl_id);
        }
    }

    res?;
    Ok(runtime_status(&state.paths, &hw, None))
}

#[tauri::command]
pub async fn download_image_model(
    state: State<'_, AppState>,
    model_id: String,
    on_progress: Channel<DownloadProgressEvent>,
    hf_token: Option<String>,
    hf_mirror: Option<String>,
) -> Result<ImageModelSpec, AppError> {
    let hw = probe_hardware(&state.paths);
    let dl_id = format!("img-{model_id}");
    let cancel = CancellationToken::new();
    {
        let mut active = state.active_downloads.lock().await;
        if let Some(prev) = active.insert(dl_id.clone(), cancel.clone()) {
            prev.cancel();
        }
    }

    let _slot_guard = lock_download_slot(&dl_id).await;
    if cancel.is_cancelled() {
        return Err(AppError::Cancelled);
    }

    let res = download_image_model_pack(
        &state.http,
        &state.paths,
        &hw,
        &model_id,
        hf_token,
        hf_mirror,
        cancel.clone(),
        |ev| {
            let _ = on_progress.send(ev);
        },
    )
    .await;

    {
        let mut active = state.active_downloads.lock().await;
        if active
            .get(&dl_id)
            .is_some_and(|tok| tok.is_cancelled() == cancel.is_cancelled())
        {
            active.remove(&dl_id);
        }
    }

    res
}

#[tauri::command]
pub async fn remove_image_model(
    state: State<'_, AppState>,
    model_id: String,
) -> Result<(), AppError> {
    let dl_id = format!("img-{model_id}");
    {
        let active = state.active_downloads.lock().await;
        if let Some(tok) = active.get(&dl_id) {
            tok.cancel();
        }
    }

    // Cancel any running image generations so Windows releases model handles cleanly
    {
        let mut active_imgs = state.active_image_generations.lock().await;
        for (_, tok) in active_imgs.drain() {
            tok.cancel();
        }
    }

    let _slot_guard = lock_download_slot(&dl_id).await;
    let hw = probe_hardware(&state.paths);
    remove_image_model_pack(&state.paths, &hw, &model_id, true).await
}

/// Generates an image offline via `stable-diffusion.cpp` (`sd-cli`), optionally handing off
/// VRAM from `llama-server`, streaming real-time step progress, persisting metadata in SQLite,
/// and returning both the persisted gallery record and an inline PNG data URL.
#[tauri::command]
pub async fn generate_image(
    state: State<'_, AppState>,
    request: GenerateImageRequest,
    on_progress: Channel<ImageGenProgressEvent>,
) -> Result<GeneratedImageResult, AppError> {
    let raw_prompt = request.prompt.trim();
    if raw_prompt.is_empty() {
        return Err(AppError::InvalidInput(
            "لطفاً توصیف تصویر (پرامپت) را وارد کنید.".to_string(),
        ));
    }

    let effective_prompt = request
        .enhanced_prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(raw_prompt)
        .to_string();

    let job_id = Uuid::new_v4().to_string();
    let cancel = CancellationToken::new();

    // Serialize active image jobs so two concurrent diffusion runs never OOM the GPU
    {
        let mut active = state.active_image_generations.lock().await;
        for (_, prev) in active.drain() {
            prev.cancel();
        }
        active.insert(job_id.clone(), cancel.clone());
    }

    let hw = probe_hardware(&state.paths);

    // Optional Smart VRAM Handoff: gracefully pause local llama-server if running so GPU doesn't OOM
    let mut unloaded_llm_for_vram = false;
    if request.auto_unload_llm.unwrap_or(false) {
        let sidecar_status = state.sidecar.status().await;
        if sidecar_status.running {
            let _ = on_progress.send(ImageGenProgressEvent {
                job_id: job_id.clone(),
                stage: "unloading_llm".to_string(),
                current_step: 0,
                total_steps: request.steps.clamp(1, 50),
                percent: 2.0,
                message_fa: "در حال آزادسازی VRAM از مدل گفت‌وگو برای اجرای روان تولید تصویر…"
                    .to_string(),
                message_en: "Releasing chat LLM VRAM before running image generation…".to_string(),
                unloaded_llm_for_vram: true,
            });
            if state.sidecar.stop().await.is_ok() {
                unloaded_llm_for_vram = true;
            }
        }
    }

    let exec_res = run_sd_cli_generation(
        &state.paths,
        &hw,
        &job_id,
        &request,
        &effective_prompt,
        unloaded_llm_for_vram,
        cancel.clone(),
        |ev| {
            let _ = on_progress.send(ev);
        },
    )
    .await;

    {
        let mut active = state.active_image_generations.lock().await;
        if active
            .get(&job_id)
            .is_some_and(|tok| tok.is_cancelled() == cancel.is_cancelled())
        {
            active.remove(&job_id);
        }
    }

    let output = exec_res?;
    let png_bytes = tokio::fs::read(&output.output_path).await?;
    let data_url = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png_bytes)
    );

    let record = GeneratedImageRecord {
        id: job_id,
        prompt: raw_prompt.to_string(),
        enhanced_prompt: request
            .enhanced_prompt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        negative_prompt: request
            .negative_prompt
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_string(),
        style_preset: request
            .style_preset
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("none")
            .to_string(),
        model_id: request.model_id,
        width: output.width,
        height: output.height,
        steps: output.steps,
        cfg_scale: output.cfg_scale,
        seed: output.resolved_seed,
        generation_ms: output.generation_ms,
        file_path: output.output_path.to_string_lossy().to_string(),
        file_size_bytes: output.file_size_bytes,
        created_at: Utc::now().to_rfc3339(),
    };

    state.db.insert_generated_image(&record)?;

    Ok(GeneratedImageResult {
        record,
        data_url,
        unloaded_llm_for_vram,
    })
}

#[tauri::command]
pub async fn cancel_image_generation(
    state: State<'_, AppState>,
    job_id: Option<String>,
) -> Result<bool, AppError> {
    let mut active = state.active_image_generations.lock().await;
    if let Some(id) = job_id.filter(|s| !s.trim().is_empty()) {
        if let Some(tok) = active.remove(&id) {
            tok.cancel();
            return Ok(true);
        }
        return Ok(false);
    }
    let cancelled_any = !active.is_empty();
    for (_, tok) in active.drain() {
        tok.cancel();
    }
    Ok(cancelled_any)
}

#[tauri::command]
pub fn list_generated_images(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<GeneratedImageRecord>, AppError> {
    state.db.list_generated_images(limit.unwrap_or(100))
}

#[tauri::command]
pub async fn read_generated_image_data_url(
    state: State<'_, AppState>,
    image_id: String,
) -> Result<String, AppError> {
    let record = state
        .db
        .get_generated_image(&image_id)?
        .ok_or_else(|| AppError::InvalidInput("تصویر مورد نظر یافت نشد.".to_string()))?;

    let path = PathBuf::from(&record.file_path);
    let images_dir = state.paths.images_dir();
    if !path.starts_with(&images_dir) || !path.is_file() {
        return Err(AppError::Io(
            "فایل تصویر روی دیسک یافت نشد یا جابه‌جا شده است.".to_string(),
        ));
    }

    let bytes = tokio::fs::read(&path).await?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    ))
}

#[tauri::command]
pub async fn delete_generated_image(
    state: State<'_, AppState>,
    image_id: String,
) -> Result<(), AppError> {
    if let Some(record) = state.db.delete_generated_image(&image_id)? {
        let path = PathBuf::from(&record.file_path);
        let images_dir = state.paths.images_dir();
        if path.starts_with(&images_dir) && path.is_file() {
            let _ = remove_file_with_retry(&path).await;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn export_generated_image(
    state: State<'_, AppState>,
    image_id: String,
    output_path: String,
) -> Result<String, AppError> {
    let trimmed = output_path.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "مسیر ذخیره تصویر معتبر نیست.".to_string(),
        ));
    }
    let record = state
        .db
        .get_generated_image(&image_id)?
        .ok_or_else(|| AppError::InvalidInput("تصویر مورد نظر یافت نشد.".to_string()))?;

    let src = PathBuf::from(&record.file_path);
    if !src.is_file() {
        return Err(AppError::Io("فایل اصلی تصویر روی دیسک یافت نشد.".to_string()));
    }
    let bytes = tokio::fs::read(&src).await?;
    let dest = PathBuf::from(trimmed);
    tokio::task::spawn_blocking(move || atomic_write_bytes(Path::new(&dest), &bytes))
        .await
        .map_err(|e| AppError::Io(format!("Export failed: {e}")))??;
    Ok(trimmed.to_string())
}

/// Uses FYBY's active local `llama-server` (or configured remote provider) to translate
/// and expand a short Persian or English concept into a vivid visual prompt optimized for
/// Z-Image-Turbo (detailed natural phrasing, lighting, lens/composition, zero tag-spam).
#[tauri::command]
pub async fn enhance_image_prompt(
    state: State<'_, AppState>,
    prompt: String,
    style_hint: Option<String>,
    remote_provider: Option<RemoteProviderConfig>,
) -> Result<EnhancePromptResult, AppError> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "متن پرامپت برای بهبود خالی است.".to_string(),
        ));
    }

    let style_note = style_hint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("\nPreferred visual direction: {s}"))
        .unwrap_or_default();

    let system_prompt = "You are an expert visual prompt director for Z-Image-Turbo (an S3-DiT diffusion model). \
Translate and expand the user's Persian or English idea into ONE single vivid, cohesive English image prompt (45-90 words). \
Focus on concrete subject details, atmosphere, lighting, composition, materials, and color palette. \
Do not use bullet points, quotation marks, markdown, explanations, or quality buzzword spam like 'masterpiece, 8k, trending on artstation'. \
Output ONLY the final prompt text.";

    let user_msg = format!("User concept: {trimmed}{style_note}");

    let (provider, model_name, label): (Box<dyn InferenceProvider>, String, String) =
        if let Some(cfg) = remote_provider {
            let model = cfg.default_model.clone();
            let lbl = cfg.label.clone();
            (
                Box::new(RemoteHttpProvider::with_clients(
                    cfg,
                    state.http.clone(),
                    state.local_http.clone(),
                )),
                model,
                lbl,
            )
        } else {
            let sidecar_status = state.sidecar.status().await;
            if !sidecar_status.running || !sidecar_status.ready {
                return Err(AppError::SidecarNotRunning);
            }
            let model = sidecar_status
                .model_name
                .unwrap_or_else(|| "local-model".to_string());
            (
                Box::new(LlamaCppProvider::new(
                    std::sync::Arc::clone(&state.sidecar),
                    state.local_http.clone(),
                )),
                model.clone(),
                model,
            )
        };

    let req = ChatCompletionRequest {
        model: model_name,
        messages: vec![
            ChatMessagePayload {
                role: "system".to_string(),
                content: system_prompt.to_string(),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "user".to_string(),
                content: user_msg,
                images: Vec::new(),
            },
        ],
        temperature: 0.65,
        top_p: 0.9,
        repeat_penalty: 1.08,
        max_tokens: Some(220),
    };

    let collected = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let collected_cb = std::sync::Arc::clone(&collected);
    let cancel = CancellationToken::new();
    let _stats = provider
        .stream_chat(
            req,
            cancel,
            Box::new(move |delta| {
                if let Ok(mut buf) = collected_cb.lock() {
                    buf.push_str(&delta.text);
                }
            }),
        )
        .await?;

    let raw_output = collected
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();

    // Strip any <think>...</think> reasoning wrapper emitted by thinking models
    let cleaned = strip_think_blocks(&raw_output)
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim()
        .to_string();

    if cleaned.is_empty() {
        return Err(AppError::Provider(
            "مدل متن بهبودیافته‌ای برنگرداند.".to_string(),
        ));
    }

    Ok(EnhancePromptResult {
        enhanced_prompt: cleaned,
        provider_label: label,
    })
}

fn strip_think_blocks(input: &str) -> String {
    let mut out = input.to_string();
    while let Some(start) = out.find("<think>") {
        if let Some(end_rel) = out[start..].find("</think>") {
            let end = start + end_rel + "</think>".len();
            out.replace_range(start..end, "");
        } else {
            out.truncate(start);
            break;
        }
    }
    out
}
