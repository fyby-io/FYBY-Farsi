use std::path::{Path, PathBuf};

use base64::Engine;
use chrono::Utc;
use serde::Serialize;
use tauri::{ipc::Channel, State};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::db::{atomic_write_bytes, GeneratedImageRecord};
use crate::error::AppError;
use crate::hardware::{
    invalidate_hardware_cache, probe_hardware_async, probe_hardware_fresh_async,
};
use crate::imagegen::{
    download_image_model_pack, install_image_engine_pack, recommended_engine_pack,
    remove_image_model_pack, run_sd_cli_generation, runtime_status, GenerateImageRequest,
    ImageGenProgressEvent, ImageGenRuntimeStatus, ImageModelSpec, ImageServerError,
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
pub async fn get_image_gen_status(
    state: State<'_, AppState>,
    binary_override: Option<String>,
) -> Result<ImageGenRuntimeStatus, AppError> {
    let hw = probe_hardware_async(&state.paths).await?;
    let paths = state.paths.clone();
    let override_path = binary_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    tokio::task::spawn_blocking(move || runtime_status(&paths, &hw, override_path.as_deref()))
        .await
        .map_err(|e| AppError::Io(format!("Image generation status task failed: {e}")))
}

#[tauri::command]
pub async fn install_image_engine(
    state: State<'_, AppState>,
    on_progress: Channel<DownloadProgressEvent>,
) -> Result<ImageGenRuntimeStatus, AppError> {
    let hw = probe_hardware_async(&state.paths).await?;
    let pack = recommended_engine_pack(&hw).ok_or_else(|| {
        AppError::ImageBinaryNotFound(
            "بسته آماده خودکار برای این سیستم‌عامل موجود نیست؛ لطفاً مسیر sd-cli را دستی مشخص کنید."
                .to_string(),
        )
    })?;

    // Stop any running sd-server so Windows releases executable/DLL handles before extraction
    let _ = state.image_sidecar.stop().await;

    let http = &state.http;
    let paths = &state.paths;
    state
        .run_managed_download("image-engine-pack", |cancel| {
            let pack = &pack;
            async move {
                install_image_engine_pack(http, paths, pack, cancel, |ev| {
                    let _ = on_progress.send(ev);
                })
                .await
            }
        })
        .await?;
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || runtime_status(&paths, &hw, None))
        .await
        .map_err(|e| AppError::Io(format!("Failed to inspect image engine status: {e}")))
}

#[tauri::command]
pub async fn download_image_model(
    state: State<'_, AppState>,
    model_id: String,
    on_progress: Channel<DownloadProgressEvent>,
    hf_token: Option<String>,
    hf_mirror: Option<String>,
) -> Result<ImageModelSpec, AppError> {
    let hw = probe_hardware_async(&state.paths).await?;
    let dl_id = format!("img-{model_id}");
    let http = &state.http;
    let paths = &state.paths;
    state
        .run_managed_download(dl_id, |cancel| async move {
            download_image_model_pack(
                http,
                paths,
                &hw,
                &model_id,
                hf_token,
                hf_mirror,
                cancel,
                |ev| {
                    let _ = on_progress.send(ev);
                },
            )
            .await
        })
        .await
}

#[tauri::command]
pub async fn remove_image_model(
    state: State<'_, AppState>,
    model_id: String,
) -> Result<(), AppError> {
    let dl_id = format!("img-{model_id}");
    {
        let active = state.active_downloads.lock().await;
        if let Some((_, tok)) = active.get(&dl_id) {
            tok.cancel();
        }
    }

    // Cancel any running image generations and stop warm sd-server so Windows releases model handles cleanly
    {
        let mut active_imgs = state.active_image_generations.lock().await;
        for (_, tok) in active_imgs.drain() {
            tok.cancel();
        }
    }
    let _ = state.image_sidecar.stop().await;

    let _slot_guard = lock_download_slot(&dl_id).await;
    let hw = probe_hardware_async(&state.paths).await?;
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

    // Probe hardware BEFORE registering `active_image_generations` so a probe failure
    // can never leak a phantom active job entry or cancel an unrelated running job.
    let mut hw = probe_hardware_async(&state.paths).await?;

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

    // Optional Smart VRAM Handoff: gracefully pause local llama-server (capturing its launch config
    // so it can be restored after idle eviction or when chat inference resumes).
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
            if state
                .sidecar
                .pause_for_vram_handoff()
                .await
                .ok()
                .flatten()
                .is_some()
            {
                unloaded_llm_for_vram = true;
                if let Ok(fresh_hw) = probe_hardware_fresh_async(&state.paths).await {
                    hw = fresh_hw;
                }
            }
        }
    }

    let has_binary_override = request
        .binary_override
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());

    let exec_res = if !has_binary_override && state.image_sidecar.resolve_server_binary().is_some()
    {
        match state
            .image_sidecar
            .generate(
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
            .await
        {
            Ok(out) => Ok(out),
            Err(ImageServerError::StartupFailed(reason)) => {
                tracing::warn!(
                    "sd-server startup failed ({reason}); falling back transparently to sd-cli"
                );
                let res = run_sd_cli_generation(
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
                if unloaded_llm_for_vram {
                    state.image_sidecar.schedule_idle_eviction().await;
                }
                res
            }
            Err(ImageServerError::Fatal(err)) => {
                if state.image_sidecar.is_running().await || unloaded_llm_for_vram {
                    state.image_sidecar.schedule_idle_eviction().await;
                }
                Err(err)
            }
        }
    } else {
        let res = run_sd_cli_generation(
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
        if unloaded_llm_for_vram {
            state.image_sidecar.schedule_idle_eviction().await;
        }
        res
    };
    invalidate_hardware_cache();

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
    let prompt_owned = raw_prompt.to_string();
    let enhanced_prompt = request
        .enhanced_prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let negative_prompt = request
        .negative_prompt
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let style_preset = request
        .style_preset
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("none")
        .to_string();
    let model_id = request.model_id;

    let (record, data_url) = state
        .db
        .run_blocking(move |db| {
            let png_bytes = std::fs::read(&output.output_path)?;
            let data_url = format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&png_bytes)
            );

            let record = GeneratedImageRecord {
                id: job_id,
                prompt: prompt_owned,
                enhanced_prompt,
                negative_prompt,
                style_preset,
                model_id,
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

            db.insert_generated_image(&record)?;
            Ok((record, data_url))
        })
        .await?;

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
pub async fn list_generated_images(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<GeneratedImageRecord>, AppError> {
    let max = limit.unwrap_or(100);
    state
        .db
        .run_blocking(move |db| db.list_generated_images(max))
        .await
}

fn read_image_as_data_url(path: &Path, images_dir: &Path) -> Result<String, AppError> {
    if !path.starts_with(images_dir) || !path.is_file() {
        return Err(AppError::Io(
            "فایل تصویر روی دیسک یافت نشد یا جابه‌جا شده است.".to_string(),
        ));
    }

    let bytes = std::fs::read(path)?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    ))
}

#[tauri::command]
pub async fn read_generated_image_data_url(
    state: State<'_, AppState>,
    image_id: String,
) -> Result<String, AppError> {
    let images_dir = state.paths.images_dir();
    state
        .db
        .run_blocking(move |db| {
            let record = db
                .get_generated_image(&image_id)?
                .ok_or_else(|| AppError::InvalidInput("تصویر مورد نظر یافت نشد.".to_string()))?;

            let path = PathBuf::from(&record.file_path);
            read_image_as_data_url(&path, &images_dir)
        })
        .await
}

#[tauri::command]
pub async fn delete_generated_image(
    state: State<'_, AppState>,
    image_id: String,
) -> Result<(), AppError> {
    let images_dir = state.paths.images_dir();
    let path_to_remove = state
        .db
        .run_blocking(move |db| {
            if let Some(record) = db.delete_generated_image(&image_id)? {
                let path = PathBuf::from(&record.file_path);
                if path.starts_with(&images_dir) && path.is_file() {
                    return Ok(Some(path));
                }
            }
            Ok(None)
        })
        .await?;

    if let Some(path) = path_to_remove {
        let _ = remove_file_with_retry(&path).await;
    }
    Ok(())
}

#[tauri::command]
pub async fn export_generated_image(
    state: State<'_, AppState>,
    image_id: String,
    output_path: String,
) -> Result<String, AppError> {
    let trimmed = output_path.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "مسیر ذخیره تصویر معتبر نیست.".to_string(),
        ));
    }
    state
        .db
        .run_blocking(move |db| {
            let record = db
                .get_generated_image(&image_id)?
                .ok_or_else(|| AppError::InvalidInput("تصویر مورد نظر یافت نشد.".to_string()))?;

            let src = PathBuf::from(&record.file_path);
            if !src.is_file() {
                return Err(AppError::Io(
                    "فایل اصلی تصویر روی دیسک یافت نشد.".to_string(),
                ));
            }
            let bytes = std::fs::read(&src)?;
            let dest = PathBuf::from(&trimmed);
            atomic_write_bytes(Path::new(&dest), &bytes)?;
            Ok(trimmed)
        })
        .await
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
            let mut sidecar_status = state.sidecar.status().await;
            if !sidecar_status.running
                && state
                    .sidecar
                    .restore_paused_if_needed()
                    .await
                    .unwrap_or(false)
            {
                sidecar_status = state.sidecar.status().await;
            }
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

    let raw_output = collected.lock().map(|s| s.clone()).unwrap_or_default();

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_image_as_data_url_encodes_valid_file_inside_images_dir() {
        let dir = std::env::temp_dir().join(format!("fyby-img-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sample.png");
        let payload = b"\x89PNG\r\n\x1a\nhello";
        std::fs::write(&file, payload).unwrap();

        let result = read_image_as_data_url(&file, &dir).unwrap();
        assert_eq!(
            result,
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(payload)
            )
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_image_as_data_url_rejects_outside_dir_and_missing_file() {
        let dir = std::env::temp_dir().join(format!("fyby-img-test-{}", Uuid::new_v4()));
        let outside = std::env::temp_dir().join(format!("fyby-outside-{}.png", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&outside, b"png").unwrap();

        let err_outside = read_image_as_data_url(&outside, &dir).unwrap_err();
        assert!(matches!(
            err_outside,
            AppError::Io(ref msg) if msg == "فایل تصویر روی دیسک یافت نشد یا جابه‌جا شده است."
        ));

        let missing = dir.join("missing.png");
        let err_missing = read_image_as_data_url(&missing, &dir).unwrap_err();
        assert!(matches!(
            err_missing,
            AppError::Io(ref msg) if msg == "فایل تصویر روی دیسک یافت نشد یا جابه‌جا شده است."
        ));

        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
