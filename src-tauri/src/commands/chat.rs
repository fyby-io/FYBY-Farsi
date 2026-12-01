use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tauri::{ipc::Channel, State};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::db::{
    atomic_write_bytes, Conversation, Database, Message, MessageAttachment, ModelProfile, SearchHit,
};
use crate::error::{AppError, ErrorPayload};
use crate::models::{
    default_system_prompt_for_locale, ensure_fyby_identity_in_system_prompt,
    is_stock_default_system_prompt,
};
use crate::normalization::tts_preprocess::{
    preprocess_for_tts, strip_thinking_blocks, SentenceChunker, TtsPreprocessOptions,
};
use crate::paths::AppPaths;
use crate::providers::llama_cpp::LlamaCppProvider;
use crate::providers::openai_compat::{RemoteHttpProvider, RemoteProviderConfig};
use crate::providers::{
    ChatCompletionRequest, ChatImagePart, ChatMessagePayload, InferenceProvider,
};
use crate::state::AppState;
use crate::tts::piper::PiperOnnxProvider;
use crate::tts::{TtsAudioChunkEvent, TtsProvider};

const STREAM_CHECKPOINT_INTERVAL: Duration = Duration::from_secs(3);
const MAX_CHAT_IMAGE_BYTES: usize = 12 * 1024 * 1024;
const MAX_CHAT_IMAGES_PER_MESSAGE: usize = 4;
const VISION_TOKENS_PER_IMAGE: usize = 512;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachmentInput {
    pub file_name: String,
    pub mime_type: String,
    pub base64_data: String,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageRequest {
    pub conversation_id: String,
    pub content: String,
    #[serde(default)]
    pub images: Vec<ImageAttachmentInput>,
    /// Optional parent message ID (used for branching / regenerating from a specific turn).
    pub parent_id: Option<String>,
    /// When true, inserts the new user message as a root-level sibling (`parent_id = NULL`)
    /// rather than appending to the current branch leaf.
    #[serde(default)]
    pub branch_from_root: bool,
    /// If true, skips inserting a new user message and regenerates a sibling assistant reply
    /// under `parent_id`.
    #[serde(default)]
    pub regenerate: bool,
    pub model_profile_id: Option<String>,
    pub remote_provider: Option<RemoteProviderConfig>,
    pub auto_speak: bool,
    pub tts_voice_id: Option<String>,
    pub tts_speed: Option<f32>,
    #[serde(default)]
    pub piper_binary_override: Option<String>,
    #[serde(default)]
    pub default_system_prompt: Option<String>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub top_p: Option<f32>,
    #[serde(default)]
    pub repeat_penalty: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub enable_mcp_tools: bool,
    #[serde(default)]
    pub allowed_mcp_server_ids: Option<Vec<String>>,
    #[serde(default)]
    pub web_search: bool,
    #[serde(default)]
    pub web_search_config: Option<crate::websearch::WebSearchConfig>,
    #[serde(default)]
    pub locale: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ChatStreamEvent {
    Started {
        conversation_id: String,
        user_message: Option<Message>,
        assistant_message: Message,
    },
    Delta {
        conversation_id: String,
        message_id: String,
        text: String,
    },
    TtsAudio {
        conversation_id: String,
        chunk: TtsAudioChunkEvent,
    },
    ContextTrimmed {
        conversation_id: String,
        dropped_messages: usize,
        estimated_tokens: usize,
        ctx_limit: usize,
    },
    ToolApprovalRequired {
        conversation_id: String,
        call_id: String,
        server_id: String,
        server_name: String,
        tool_name: String,
        arguments_json: String,
    },
    ToolCallResult {
        conversation_id: String,
        call_id: String,
        server_name: String,
        tool_name: String,
        approved: bool,
        is_error: bool,
        output: String,
    },
    Completed {
        conversation_id: String,
        message: Message,
        cancelled: bool,
    },
    Error {
        conversation_id: String,
        message_id: Option<String>,
        partial_content: Option<String>,
        error: ErrorPayload,
    },
}

#[tauri::command]
pub fn list_conversations(
    state: State<'_, AppState>,
    include_archived: Option<bool>,
) -> Result<Vec<Conversation>, AppError> {
    state.db.list_conversations(include_archived.unwrap_or(false))
}

#[tauri::command]
pub fn create_conversation(
    state: State<'_, AppState>,
    title: Option<String>,
    model_profile_id: Option<String>,
    system_prompt_override: Option<String>,
) -> Result<Conversation, AppError> {
    state
        .db
        .create_conversation(title, model_profile_id, system_prompt_override)
}

#[tauri::command]
pub fn rename_conversation(
    state: State<'_, AppState>,
    conversation_id: String,
    title: String,
) -> Result<(), AppError> {
    state.db.rename_conversation(&conversation_id, &title)
}

#[tauri::command]
pub fn pin_conversation(
    state: State<'_, AppState>,
    conversation_id: String,
    pinned: bool,
) -> Result<(), AppError> {
    state.db.set_conversation_pinned(&conversation_id, pinned)
}

#[tauri::command]
pub fn archive_conversation(
    state: State<'_, AppState>,
    conversation_id: String,
    archived: bool,
) -> Result<(), AppError> {
    state
        .db
        .set_conversation_archived(&conversation_id, archived)
}

#[tauri::command]
pub fn update_conversation_settings(
    state: State<'_, AppState>,
    conversation_id: String,
    system_prompt_override: Option<String>,
    model_profile_id: Option<String>,
) -> Result<Conversation, AppError> {
    state.db.update_conversation_settings(
        &conversation_id,
        system_prompt_override,
        model_profile_id,
    )
}

fn remove_attachment_files(paths: &AppPaths, file_paths: &[String]) {
    let base = paths.attachments_dir();
    for raw in file_paths {
        let p = PathBuf::from(raw);
        if p.starts_with(&base) && p.is_file() {
            let _ = std::fs::remove_file(&p);
        }
    }
}

fn extension_for_image_mime(mime: &str) -> Result<&'static str, AppError> {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => Ok("png"),
        "image/jpeg" | "image/jpg" => Ok("jpg"),
        "image/webp" => Ok("webp"),
        "image/gif" => Ok("gif"),
        other => Err(AppError::InvalidInput(format!(
            "فرمت تصویر پشتیبانی نمی‌شود ({other}). فرمت‌های مجاز: PNG، JPEG، WebP و GIF."
        ))),
    }
}

pub fn decode_image_attachment(
    input: &ImageAttachmentInput,
) -> Result<(String, &'static str, Vec<u8>, String), AppError> {
    let raw_b64 = input.base64_data.trim();
    let (inferred_mime, pure_b64) = if let Some(rest) = raw_b64.strip_prefix("data:") {
        if let Some((meta, payload)) = rest.split_once(',') {
            let mime = meta.split(';').next().unwrap_or(&input.mime_type).trim();
            (mime.to_ascii_lowercase(), payload.trim())
        } else {
            (input.mime_type.trim().to_ascii_lowercase(), raw_b64)
        }
    } else {
        (input.mime_type.trim().to_ascii_lowercase(), raw_b64)
    };

    let normalized_mime = if inferred_mime == "image/jpg" {
        "image/jpeg".to_string()
    } else {
        inferred_mime
    };
    let ext = extension_for_image_mime(&normalized_mime)?;

    let cleaned_b64: String = pure_b64
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if cleaned_b64.is_empty() {
        return Err(AppError::InvalidInput("داده تصویر خالی است.".into()));
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(&cleaned_b64)
        .map_err(|_| AppError::InvalidInput("کدگذاری Base64 تصویر نامعتبر است.".into()))?;
    if decoded.is_empty() || decoded.len() > MAX_CHAT_IMAGE_BYTES {
        return Err(AppError::InvalidInput(format!(
            "حجم تصویر «{}» باید کمتر از ۱۲ مگابایت باشد.",
            input.file_name
        )));
    }
    Ok((normalized_mime, ext, decoded, cleaned_b64))
}

fn persist_message_images(
    paths: &AppPaths,
    db: &Database,
    message_id: &str,
    inputs: &[ImageAttachmentInput],
) -> Result<Vec<MessageAttachment>, AppError> {
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    if inputs.len() > MAX_CHAT_IMAGES_PER_MESSAGE {
        return Err(AppError::InvalidInput(format!(
            "حداکثر {MAX_CHAT_IMAGES_PER_MESSAGE} تصویر می‌توان در هر پیام پیوست کرد."
        )));
    }

    let dir = paths.attachments_dir();
    std::fs::create_dir_all(&dir)?;

    let now = Utc::now().to_rfc3339();
    let mut records = Vec::with_capacity(inputs.len());
    for inp in inputs {
        let (mime_type, ext, bytes, pure_b64) = decode_image_attachment(inp)?;
        let att_id = Uuid::new_v4().to_string();
        let dest = dir.join(format!("att-{att_id}.{ext}"));
        atomic_write_bytes(&dest, &bytes)?;

        let safe_name = inp.file_name.trim();
        let file_name = if safe_name.is_empty() {
            format!("image.{ext}")
        } else {
            safe_name.to_string()
        };

        records.push(MessageAttachment {
            id: att_id,
            message_id: message_id.to_string(),
            kind: "image".to_string(),
            mime_type: mime_type.clone(),
            file_name,
            file_path: dest.to_string_lossy().to_string(),
            size_bytes: bytes.len() as u64,
            width: inp.width,
            height: inp.height,
            data_url: Some(format!("data:{mime_type};base64,{pure_b64}")),
            created_at: now.clone(),
        });
    }

    db.insert_message_attachments(&records)?;
    Ok(records)
}

fn load_message_image_parts(paths: &AppPaths, attachments: &[MessageAttachment]) -> Vec<ChatImagePart> {
    let base = paths.attachments_dir();
    let mut parts = Vec::new();
    for att in attachments {
        if att.kind != "image" {
            continue;
        }
        let path = PathBuf::from(&att.file_path);
        if !path.starts_with(&base) || !path.is_file() {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&path) {
            if !bytes.is_empty() && bytes.len() <= MAX_CHAT_IMAGE_BYTES {
                parts.push(ChatImagePart {
                    mime_type: att.mime_type.clone(),
                    base64_data: base64::engine::general_purpose::STANDARD.encode(&bytes),
                });
            }
        }
    }
    parts
}

#[tauri::command]
pub fn delete_conversation(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<(), AppError> {
    let att_paths = state
        .db
        .list_attachment_paths_for_conversation(&conversation_id)
        .unwrap_or_default();
    state.db.delete_conversation(&conversation_id)?;
    remove_attachment_files(&state.paths, &att_paths);
    Ok(())
}

#[tauri::command]
pub fn clear_conversation_messages(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<(), AppError> {
    let att_paths = state
        .db
        .list_attachment_paths_for_conversation(&conversation_id)
        .unwrap_or_default();
    state.db.clear_conversation_messages(&conversation_id)?;
    remove_attachment_files(&state.paths, &att_paths);
    Ok(())
}

/// Writes a conversation's active branch to a clean UTF-8 Markdown document with
/// title, timestamps, optional system prompt override, and User/Assistant turns.
pub fn export_conversation_to_markdown(
    db: &Database,
    conversation_id: &str,
    output_path: &Path,
) -> Result<String, AppError> {
    let conv = db
        .get_conversation(conversation_id)?
        .ok_or_else(|| AppError::InvalidInput("گفت‌وگو یافت نشد.".into()))?;
    let messages = db.get_active_branch_messages(conversation_id)?;

    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let mut md = String::with_capacity(512 + messages.len() * 256);
    md.push_str(&format!("# {}\n\n", conv.title.trim()));
    md.push_str(&format!("- **تاریخ ایجاد / Created:** `{}`\n", conv.created_at));
    md.push_str(&format!(
        "- **آخرین به‌روزرسانی / Updated:** `{}`\n",
        conv.updated_at
    ));
    md.push_str(&format!(
        "- **تعداد پیام‌ها / Messages:** {}\n",
        messages.len()
    ));

    if let Some(sys) = conv
        .system_prompt_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        md.push_str("\n> **دستورالعمل سیستمی / System Prompt:**\n");
        for line in sys.lines() {
            md.push_str("> ");
            md.push_str(line);
            md.push('\n');
        }
    }

    for msg in &messages {
        md.push_str("\n---\n\n");
        let role_label = match msg.role.as_str() {
            "user" => "کاربر (User)",
            "assistant" => "دستیار (Assistant)",
            "system" => "سیستم (System)",
            other => other,
        };
        let mut meta_parts = Vec::new();
        if let Some(model) = msg.model_id.as_deref().filter(|m| !m.trim().is_empty()) {
            meta_parts.push(format!("`{model}`"));
        }
        meta_parts.push(format!("`{}`", msg.created_at));
        if msg.starred {
            meta_parts.push("★".to_string());
        }
        md.push_str(&format!("### {role_label} · {}\n\n", meta_parts.join(" · ")));
        md.push_str(&msg.content);
        if !msg.content.ends_with('\n') {
            md.push('\n');
        }
    }

    atomic_write_bytes(output_path, md.as_bytes())?;
    Ok(output_path.to_string_lossy().to_string())
}

#[tauri::command]
pub async fn export_conversation_markdown(
    state: State<'_, AppState>,
    conversation_id: String,
    output_path: String,
) -> Result<String, AppError> {
    let trimmed = output_path.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("مسیر فایل خروجی معتبر نیست.".into()));
    }
    let db = Arc::clone(&state.db);
    tokio::task::spawn_blocking(move || {
        export_conversation_to_markdown(&db, &conversation_id, Path::new(&trimmed))
    })
    .await
    .map_err(|e| AppError::Io(format!("Markdown export task failed: {e}")))?
}

#[tauri::command]
pub fn get_conversation_messages(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<Vec<Message>, AppError> {
    state.db.get_active_branch_messages(&conversation_id)
}

#[tauri::command]
pub fn switch_message_branch(
    state: State<'_, AppState>,
    conversation_id: String,
    target_message_id: String,
) -> Result<Vec<Message>, AppError> {
    state.db.switch_branch(&conversation_id, &target_message_id)
}

#[tauri::command]
pub fn toggle_star_message(
    state: State<'_, AppState>,
    message_id: String,
    starred: bool,
) -> Result<(), AppError> {
    state.db.toggle_star_message(&message_id, starred)
}

#[tauri::command]
pub fn edit_message_content(
    state: State<'_, AppState>,
    message_id: String,
    content: String,
) -> Result<Message, AppError> {
    state
        .db
        .update_message_content(&message_id, &content, true, None, None)
}

#[tauri::command]
pub fn delete_message(state: State<'_, AppState>, message_id: String) -> Result<(), AppError> {
    let att_paths = state
        .db
        .list_attachment_paths_for_message(&message_id)
        .unwrap_or_default();
    state.db.delete_message(&message_id)?;
    remove_attachment_files(&state.paths, &att_paths);
    Ok(())
}

#[tauri::command]
pub async fn read_message_attachment_data_url(
    state: State<'_, AppState>,
    attachment_id: String,
) -> Result<String, AppError> {
    let att = state
        .db
        .get_message_attachment(&attachment_id)?
        .ok_or_else(|| AppError::InvalidInput("پیوست مورد نظر یافت نشد.".into()))?;
    let path = PathBuf::from(&att.file_path);
    let base = state.paths.attachments_dir();
    if !path.starts_with(&base) || !path.is_file() {
        return Err(AppError::Io("فایل تصویر پیوست روی دیسک یافت نشد.".into()));
    }
    let bytes = tokio::fs::read(&path).await?;
    Ok(format!(
        "data:{};base64,{}",
        att.mime_type,
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    ))
}

#[tauri::command]
pub async fn search_messages(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<SearchHit>, AppError> {
    let db = Arc::clone(&state.db);
    let max_hits = limit.unwrap_or(30);
    tokio::task::spawn_blocking(move || db.search_messages(&query, max_hits))
        .await
        .map_err(|e| AppError::Database(format!("Search task failed: {e}")))?
}

#[tauri::command]
pub async fn cancel_generation(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<bool, AppError> {
    let active = state.active_generations.lock().await;
    if let Some((_, token)) = active.get(&conversation_id) {
        token.cancel();
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
pub async fn active_generation_ids(state: State<'_, AppState>) -> Result<Vec<String>, AppError> {
    let active = state.active_generations.lock().await;
    Ok(active.keys().cloned().collect())
}

/// Estimates BPE token count accurately for mixed Persian/Arabic (~1.9 chars/token)
/// and Latin/code (~3.6 chars/token) text.
pub fn estimate_persian_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let mut persian_chars = 0usize;
    let mut other_chars = 0usize;
    for ch in text.chars() {
        if ('\u{0600}'..='\u{06FF}').contains(&ch)
            || ('\u{0750}'..='\u{077F}').contains(&ch)
            || ('\u{FB50}'..='\u{FDFF}').contains(&ch)
            || ('\u{FE70}'..='\u{FEFF}').contains(&ch)
        {
            persian_chars += 1;
        } else {
            other_chars += 1;
        }
    }
    let p_tok = (persian_chars * 10 + 18) / 19;
    let o_tok = (other_chars * 10 + 35) / 36;
    (p_tok + o_tok).max(1)
}

/// Sliding-window context trimmer: always preserves the leading `system` prompt
/// and the latest user turn while dropping oldest middle history turns whenever
/// estimated prompt tokens exceed `ctx_limit - response_reserve`.
pub fn trim_messages_to_budget(
    messages: Vec<ChatMessagePayload>,
    ctx_limit: usize,
    max_tokens: Option<u32>,
) -> (Vec<ChatMessagePayload>, usize, usize) {
    let calc_total = |list: &[ChatMessagePayload]| -> usize {
        list.iter()
            .map(|m| {
                estimate_persian_tokens(&m.content)
                    + m.images.len().saturating_mul(VISION_TOKENS_PER_IMAGE)
                    + 4
            })
            .sum()
    };

    if messages.len() <= 2 || ctx_limit == 0 {
        let est = calc_total(&messages);
        return (messages, 0, est);
    }

    let reserve = max_tokens
        .filter(|&v| v > 0)
        .map(|v| (v as usize).min(ctx_limit / 2))
        .unwrap_or_else(|| (ctx_limit / 4).clamp(256, 1024));
    let budget = ctx_limit.saturating_sub(reserve).max(512);

    let mut current = messages;
    let mut dropped = 0usize;
    let mut est = calc_total(&current);

    let first_is_system = current
        .first()
        .is_some_and(|m| m.role == "system");
    let drop_idx = if first_is_system { 1 } else { 0 };

    // Always keep the system prompt (if present) and the final user turn
    while est > budget && current.len() > drop_idx + 1 {
        current.remove(drop_idx);
        dropped += 1;
        est = calc_total(&current);
    }

    (current, dropped, est)
}

/// Resolves effective system prompt and sampling parameters with documented precedence:
/// - System prompt: conversation `system_prompt_override` > customized model profile prompt
///   (ignoring stock/legacy defaults pre-filled on catalog profiles) >
///   request `default_system_prompt` > locale-matched FYBY default;
///   always wrapped with `ensure_fyby_identity_in_system_prompt` so every model (local curated,
///   local imported, Custom Assistant, or remote provider) carries the FYBY identity & dedication
///   in the active language (`fa` or `en`).
/// - Sampling params: request override > model profile > sensible defaults (temp 0.7, top_p 0.9, repeat_penalty 1.1, max_tokens None)
pub fn resolve_generation_params(
    conv: &Conversation,
    profile: Option<&ModelProfile>,
    request: &SendMessageRequest,
) -> (String, f32, f32, f32, Option<u32>) {
    let locale = request.locale.as_deref().unwrap_or("fa");
    let custom_profile_prompt = profile
        .map(|p| p.system_prompt.trim())
        .filter(|s| !is_stock_default_system_prompt(s))
        .map(String::from);

    let base_prompt = conv
        .system_prompt_override
        .clone()
        .filter(|s| !is_stock_default_system_prompt(s))
        .or(custom_profile_prompt)
        .or_else(|| {
            request
                .default_system_prompt
                .clone()
                .filter(|s| !is_stock_default_system_prompt(s))
        })
        .unwrap_or_else(|| default_system_prompt_for_locale(locale).to_string());

    let system_prompt = ensure_fyby_identity_in_system_prompt(&base_prompt, locale);

    let temperature = request
        .temperature
        .or_else(|| profile.map(|p| p.temperature))
        .unwrap_or(0.7);
    let top_p = request
        .top_p
        .or_else(|| profile.map(|p| p.top_p))
        .unwrap_or(0.9);
    let repeat_penalty = request
        .repeat_penalty
        .or_else(|| profile.map(|p| p.repeat_penalty))
        .unwrap_or(1.1);
    let max_tokens = request.max_tokens.filter(|&v| v > 0);

    (system_prompt, temperature, top_p, repeat_penalty, max_tokens)
}

/// Backend-owned streaming chat generation.
/// Streams SSE tokens from `InferenceProvider` into Rust first, checkpoints partial
/// output periodically in SQLite, cleans up empty placeholders on pre-token errors,
/// forwards deltas to the UI over a Tauri `Channel`, and optionally feeds completed
/// Farsi sentences (with `<think>` stripped) to the local CPU TTS worker queue.
#[tauri::command]
pub async fn send_message_stream(
    state: State<'_, AppState>,
    request: SendMessageRequest,
    on_event: Channel<ChatStreamEvent>,
) -> Result<String, AppError> {
    let conv = state
        .db
        .get_conversation(&request.conversation_id)?
        .ok_or_else(|| AppError::InvalidInput("گفت‌وگو یافت نشد.".into()))?;

    // Fail fast BEFORE mutating SQLite if local mode is selected without a running sidecar
    // or if vision images are sent to a local text-only model without an active mmproj projector!
    let (local_ctx_size, local_mmproj_active) = if request.remote_provider.is_none() {
        let (_, _, active_cfg) = state.sidecar.active_endpoint().await?;
        let mmproj_active = active_cfg.mmproj_path.is_some();
        if !request.images.is_empty() && !mmproj_active {
            return Err(AppError::InvalidInput(
                "مدل محلی فعال فاقد فایل بینایی (mmproj) است. در «مدل‌ها و سخت‌افزار» فایل mmproj مدل را تنظیم کنید یا از سرور راه دور با پشتیبانی تصویر استفاده نمایید."
                    .into(),
            ));
        }
        (Some(active_cfg.ctx_size as usize), mmproj_active)
    } else {
        (None, true)
    };

    // Validate incoming image payloads upfront before mutating SQLite
    if !request.regenerate && request.images.len() > MAX_CHAT_IMAGES_PER_MESSAGE {
        return Err(AppError::InvalidInput(format!(
            "حداکثر {MAX_CHAT_IMAGES_PER_MESSAGE} تصویر می‌توان در هر پیام پیوست کرد."
        )));
    }
    if !request.regenerate {
        for img in &request.images {
            let _ = decode_image_attachment(img)?;
        }
    }

    // Cancel any existing generation in this exact conversation first
    {
        let active = state.active_generations.lock().await;
        if let Some((_, prev)) = active.get(&request.conversation_id) {
            prev.cancel();
        }
    }

    // Load model profile parameters if available
    let profile = match request
        .model_profile_id
        .as_deref()
        .or(conv.model_profile_id.as_deref())
    {
        Some(pid) => state.db.get_model_profile(pid)?,
        None => None,
    };

    let existing_branch = state.db.get_active_branch_messages(&request.conversation_id)?;
    let last_existing_id = existing_branch.last().map(|m| m.id.clone());

    let (user_message, assistant_parent_id) = if request.regenerate {
        let parent = request
            .parent_id
            .clone()
            .or_else(|| {
                existing_branch
                    .iter()
                    .rev()
                    .find(|m| m.role == "user")
                    .map(|m| m.id.clone())
            });
        (None, parent)
    } else {
        let content_trimmed = request.content.trim();
        if content_trimmed.is_empty() && request.images.is_empty() {
            return Err(AppError::InvalidInput("متن پیام نمی‌تواند خالی باشد.".into()));
        }
        let parent_for_user = if request.branch_from_root || request.parent_id.as_deref() == Some("") {
            None
        } else {
            request.parent_id.clone().or(last_existing_id)
        };
        let mut user_msg = state.db.insert_message(
            &request.conversation_id,
            parent_for_user.as_deref(),
            "user",
            content_trimmed,
            None,
            0,
            0.0,
        )?;
        if !request.images.is_empty() {
            let persisted = persist_message_images(
                &state.paths,
                &state.db,
                &user_msg.id,
                &request.images,
            )?;
            user_msg.attachments = persisted;
        }

        // Auto-title conversation on first user turn
        if existing_branch.is_empty()
            && (conv.title == "گفت‌وگوی جدید" || conv.title == "New Chat")
        {
            let title_seed = if !content_trimmed.is_empty() {
                content_trimmed.to_string()
            } else {
                request
                    .images
                    .first()
                    .map(|img| format!("تحلیل تصویر · {}", img.file_name))
                    .unwrap_or_else(|| "تحلیل تصویر".to_string())
            };
            let short_title: String = title_seed.chars().take(48).collect();
            let title = if title_seed.chars().count() > 48 {
                format!("{short_title}…")
            } else {
                short_title
            };
            let _ = state.db.rename_conversation(&request.conversation_id, &title);
        }

        let parent_id = user_msg.id.clone();
        (Some(user_msg), Some(parent_id))
    };

    // Build conversation context from active branch up to `assistant_parent_id`,
    // stripping historical `<think>`/`<thought>` blocks and skipping empty assistant shells.
    let branch_for_prompt = state.db.get_active_branch_messages(&request.conversation_id)?;
    let mut raw_prompt_messages = Vec::new();
    let include_images = request.remote_provider.is_some() || local_mmproj_active;

    let (mut system_prompt, temperature, top_p, repeat_penalty, max_tokens) =
        resolve_generation_params(&conv, profile.as_ref(), &request);

    let ctx_limit = local_ctx_size
        .or_else(|| profile.as_ref().map(|p| p.ctx_size as usize))
        .unwrap_or(16384);

    // Zero-Embedding Local Knowledge Base grounding (direct full read for small collections,
    // Persian FTS5 BM25 + neighbor expansion for large collections, outline fallback for broad queries)
    let user_turns: Vec<&str> = branch_for_prompt
        .iter()
        .filter(|m| m.role == "user" && !m.content.trim().is_empty())
        .map(|m| m.content.as_str())
        .collect();
    let active_query = user_turns.last().copied().unwrap_or("");
    let prev_user_hint = if user_turns.len() >= 2 {
        Some(user_turns[user_turns.len() - 2])
    } else {
        None
    };

    let mut knowledge_citations = Vec::new();
    if let Some(ref collection_id) = conv.knowledge_collection_id {
        if let Ok(Some(grounding)) = crate::knowledge::build_knowledge_grounding(
            &state.db,
            collection_id,
            active_query,
            prev_user_hint,
            ctx_limit,
        ) {
            system_prompt.push_str(&grounding.prompt_block);
            knowledge_citations = grounding.citations;
        }
    }

    // Optional Privacy-First Web Search (strictly OFF by default; runs ONLY when toggled ON)
    if request.web_search && !active_query.trim().is_empty() {
        let ws_cfg = request.web_search_config.clone().unwrap_or_default();
        match crate::websearch::run_privacy_web_search(&state.http, active_query, &ws_cfg).await {
            Ok(items) if !items.is_empty() => {
                let (web_block, web_cites) = crate::websearch::build_web_search_grounding(&items);
                system_prompt.push_str(&web_block);
                knowledge_citations.extend(web_cites);
            }
            Ok(_) => {}
            Err(err) => {
                tracing::warn!("Opt-in privacy web search failed (continuing offline): {err}");
            }
        }
    }

    // Optional Model Context Protocol (MCP) connected tool discovery injection
    let mut active_mcp_tools = Vec::new();
    if request.enable_mcp_tools {
        let all_tools = state.mcp.list_all_connected_tools().await;
        active_mcp_tools = if let Some(ref allowed) = request.allowed_mcp_server_ids {
            if allowed.is_empty() {
                all_tools
            } else {
                all_tools
                    .into_iter()
                    .filter(|t| allowed.contains(&t.server_id))
                    .collect()
            }
        } else {
            all_tools
        };
        if !active_mcp_tools.is_empty() {
            system_prompt.push_str(&crate::mcp::build_mcp_tools_system_block(&active_mcp_tools));
        }
    }
    let mcp_tools_active = !active_mcp_tools.is_empty();

    raw_prompt_messages.push(ChatMessagePayload {
        role: "system".to_string(),
        content: system_prompt,
        images: Vec::new(),
    });

    for msg in &branch_for_prompt {
        let cleaned = if msg.role == "assistant" {
            strip_thinking_blocks(&msg.content)
        } else {
            msg.content.clone()
        };
        let images = if include_images && !msg.attachments.is_empty() {
            load_message_image_parts(&state.paths, &msg.attachments)
        } else {
            Vec::new()
        };
        if !cleaned.trim().is_empty() || !images.is_empty() {
            raw_prompt_messages.push(ChatMessagePayload {
                role: msg.role.clone(),
                content: cleaned,
                images,
            });
        }
        if assistant_parent_id.as_deref() == Some(msg.id.as_str()) {
            break;
        }
    }

    let (prompt_messages, dropped_messages, estimated_tokens) =
        trim_messages_to_budget(raw_prompt_messages, ctx_limit, max_tokens);

    if dropped_messages > 0 {
        let _ = on_event.send(ChatStreamEvent::ContextTrimmed {
            conversation_id: request.conversation_id.clone(),
            dropped_messages,
            estimated_tokens,
            ctx_limit,
        });
    }

    let model_name = request
        .remote_provider
        .as_ref()
        .map(|r| r.default_model.clone())
        .or_else(|| profile.as_ref().map(|p| p.name.clone()))
        .unwrap_or_else(|| "local-model".to_string());

    let mut assistant_msg = state.db.insert_message(
        &request.conversation_id,
        assistant_parent_id.as_deref(),
        "assistant",
        "",
        Some(&model_name),
        0,
        0.0,
    )?;
    if !knowledge_citations.is_empty() {
        let _ = state
            .db
            .set_message_citations(&assistant_msg.id, &knowledge_citations);
        assistant_msg.citations = knowledge_citations;
    }

    let assistant_msg_id = assistant_msg.id.clone();
    let initial_assistant_msg = assistant_msg.clone();
    let _ = on_event.send(ChatStreamEvent::Started {
        conversation_id: request.conversation_id.clone(),
        user_message,
        assistant_message: assistant_msg,
    });

    let cancel = CancellationToken::new();
    {
        let mut active = state.active_generations.lock().await;
        active.insert(
            request.conversation_id.clone(),
            (assistant_msg_id.clone(), cancel.clone()),
        );
    }

    let provider: Arc<dyn InferenceProvider> = if let Some(remote_cfg) = request.remote_provider {
        Arc::new(RemoteHttpProvider::with_clients(
            remote_cfg,
            state.http.clone(),
            state.local_http.clone(),
        ))
    } else {
        Arc::new(LlamaCppProvider::new(
            Arc::clone(&state.sidecar),
            state.local_http.clone(),
        ))
    };

    let completion_req = ChatCompletionRequest {
        model: model_name,
        messages: prompt_messages,
        temperature,
        top_p,
        repeat_penalty,
        max_tokens,
    };

    let db = Arc::clone(&state.db);
    let active_gens = Arc::clone(&state.active_generations);
    let mcp = Arc::clone(&state.mcp);
    let pending_approvals = Arc::clone(&state.pending_tool_approvals);
    let paths = state.paths.clone();
    let conv_id = request.conversation_id.clone();
    let msg_id = assistant_msg_id.clone();
    let auto_speak = request.auto_speak;
    let tts_voice = request
        .tts_voice_id
        .unwrap_or_else(|| "fa_IR-mana-medium".to_string());
    let tts_speed = request.tts_speed.unwrap_or(1.0);
    let piper_binary_override = request
        .piper_binary_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    // Spawn backend-owned generation task (survives view switches & UI re-renders)
    tokio::spawn(async move {
        // Optional background CPU TTS worker for low-latency Auto-Speak Voice Mode
        let tts_tx = if auto_speak {
            let (tx, mut rx) = mpsc::unbounded_channel::<(usize, String)>();
            let tts_cancel = cancel.clone();
            let tts_chan = on_event.clone();
            let tts_conv_id = conv_id.clone();
            let session_id = msg_id.clone();
            let tts_provider = PiperOnnxProvider::new(
                paths.clone(),
                piper_binary_override.map(std::path::PathBuf::from),
            );

            tokio::spawn(async move {
                while let Some((idx, raw_sentence)) = rx.recv().await {
                    if tts_cancel.is_cancelled() {
                        break;
                    }
                    let cleaned =
                        preprocess_for_tts(&raw_sentence, &TtsPreprocessOptions::default());
                    if cleaned.trim().is_empty() {
                        continue;
                    }
                    if let Ok(audio) = tts_provider
                        .synthesize_sentence(&cleaned, &tts_voice, tts_speed, tts_cancel.clone())
                        .await
                    {
                        let ev = TtsAudioChunkEvent::from_audio(
                            session_id.clone(),
                            idx,
                            None,
                            cleaned,
                            &audio,
                            false,
                        );
                        let _ = tts_chan.send(ChatStreamEvent::TtsAudio {
                            conversation_id: tts_conv_id.clone(),
                            chunk: ev,
                        });
                    }
                }
            });
            Some(tx)
        } else {
            None
        };

        let accumulated = Arc::new(std::sync::Mutex::new(String::new()));
        let chunker = Arc::new(std::sync::Mutex::new((SentenceChunker::new(), 0usize)));
        let checkpoint_state = Arc::new(std::sync::Mutex::new((
            Instant::now(),
            0usize,
            None::<tokio::task::JoinHandle<()>>,
        )));

        let mut running_req = completion_req;
        let mut total_tokens_sum: usize = 0;
        let mut stream_result: Result<crate::providers::CompletionStats, AppError> =
            Ok(crate::providers::CompletionStats {
                total_tokens: 0,
                tokens_per_sec: 0.0,
                finish_reason: None,
                cancelled: false,
            });

        let max_turns = if mcp_tools_active { 4 } else { 1 };
        for turn in 0..max_turns {
            let turn_buf = Arc::new(std::sync::Mutex::new(String::new()));
            let turn_buf_clone = Arc::clone(&turn_buf);
            let acc_clone = Arc::clone(&accumulated);
            let chunker_clone = Arc::clone(&chunker);
            let chan_clone = on_event.clone();
            let conv_clone = conv_id.clone();
            let msg_clone = msg_id.clone();
            let tts_tx_clone = tts_tx.clone();
            let checkpoint_clone = Arc::clone(&checkpoint_state);
            let db_checkpoint = Arc::clone(&db);
            let msg_checkpoint_id = msg_id.clone();

            let turn_res = provider
                .stream_chat(
                    running_req.clone(),
                    cancel.clone(),
                    Box::new(move |delta| {
                        if !delta.text.is_empty() {
                            if let Ok(mut tb) = turn_buf_clone.lock() {
                                tb.push_str(&delta.text);
                            }
                            let snapshot_opt = if let Ok(mut buf) = acc_clone.lock() {
                                buf.push_str(&delta.text);
                                let mut cp_snapshot = None;
                                if let Ok(mut cp) = checkpoint_clone.lock() {
                                    let prev_finished =
                                        cp.2.as_ref().is_none_or(|h| h.is_finished());
                                    if prev_finished
                                        && cp.0.elapsed() >= STREAM_CHECKPOINT_INTERVAL
                                        && buf.len() > cp.1
                                    {
                                        cp.0 = Instant::now();
                                        cp.1 = buf.len();
                                        cp_snapshot = Some(buf.clone());
                                    }
                                }
                                cp_snapshot
                            } else {
                                None
                            };

                            if let Some(snapshot) = snapshot_opt {
                                let db_ref = Arc::clone(&db_checkpoint);
                                let mid = msg_checkpoint_id.clone();
                                let handle = tokio::task::spawn_blocking(move || {
                                    let _ = db_ref.update_message_content(
                                        &mid, &snapshot, false, None, None,
                                    );
                                });
                                if let Ok(mut cp) = checkpoint_clone.lock() {
                                    cp.2 = Some(handle);
                                }
                            }

                            let _ = chan_clone.send(ChatStreamEvent::Delta {
                                conversation_id: conv_clone.clone(),
                                message_id: msg_clone.clone(),
                                text: delta.text.clone(),
                            });

                            if let Some(ref tx) = tts_tx_clone {
                                if let Ok(mut guard) = chunker_clone.lock() {
                                    let sentences = guard.0.push_text(&delta.text);
                                    for sentence in sentences {
                                        let idx = guard.1;
                                        guard.1 += 1;
                                        let _ = tx.send((idx, sentence));
                                    }
                                }
                            }
                        }
                    }),
                )
                .await;

            match turn_res {
                Ok(mut stats) => {
                    total_tokens_sum += stats.total_tokens;
                    stats.total_tokens = total_tokens_sum;

                    let turn_text = turn_buf.lock().map(|s| s.clone()).unwrap_or_default();
                    let can_invoke_tool = mcp_tools_active && !stats.cancelled && turn + 1 < max_turns;
                    let maybe_tool = if can_invoke_tool {
                        crate::mcp::extract_first_tool_call(&turn_text)
                    } else {
                        None
                    };

                    if let Some(parsed_call) = maybe_tool {
                        if let Some((server_cfg, tool_spec)) =
                            mcp.resolve_tool_by_qualified_name(&parsed_call.qualified_name).await
                        {
                            let call_id = Uuid::new_v4().to_string();
                            let args_json = serde_json::to_string_pretty(&parsed_call.arguments)
                                .unwrap_or_else(|_| "{}".to_string());

                            let approved = if server_cfg.auto_approve_read_only
                                && tool_spec.read_only_hint
                            {
                                true
                            } else {
                                let (tx, rx) = tokio::sync::oneshot::channel::<bool>();
                                {
                                    let mut guard = pending_approvals.lock().await;
                                    guard.insert(call_id.clone(), tx);
                                }
                                let _ = on_event.send(ChatStreamEvent::ToolApprovalRequired {
                                    conversation_id: conv_id.clone(),
                                    call_id: call_id.clone(),
                                    server_id: server_cfg.id.clone(),
                                    server_name: server_cfg.name.clone(),
                                    tool_name: tool_spec.name.clone(),
                                    arguments_json: args_json.clone(),
                                });

                                let decision = tokio::select! {
                                    res = rx => res.unwrap_or(false),
                                    _ = cancel.cancelled() => false,
                                    _ = tokio::time::sleep(Duration::from_secs(120)) => false,
                                };
                                pending_approvals.lock().await.remove(&call_id);
                                decision
                            };

                            if cancel.is_cancelled() {
                                stats.cancelled = true;
                                stream_result = Ok(stats);
                                break;
                            }

                            let (is_error, output_text) = if approved {
                                match mcp
                                    .call_tool(
                                        &server_cfg.id,
                                        &tool_spec.name,
                                        parsed_call.arguments.clone(),
                                    )
                                    .await
                                {
                                    Ok(res) => (res.is_error, res.content_text),
                                    Err(e) => (true, e.to_string()),
                                }
                            } else {
                                (
                                    true,
                                    "کاربر اجازه اجرای این ابزار را نداد (User denied tool execution)."
                                        .to_string(),
                                )
                            };

                            let _ = on_event.send(ChatStreamEvent::ToolCallResult {
                                conversation_id: conv_id.clone(),
                                call_id,
                                server_name: server_cfg.name.clone(),
                                tool_name: tool_spec.name.clone(),
                                approved,
                                is_error,
                                output: output_text.clone(),
                            });

                            // Feed tool observation back into follow-up LLM turn
                            running_req.messages.push(ChatMessagePayload {
                                role: "assistant".to_string(),
                                content: turn_text,
                                images: Vec::new(),
                            });
                            let truncated_obs: String = output_text.chars().take(6000).collect();
                            running_req.messages.push(ChatMessagePayload {
                                role: "user".to_string(),
                                content: format!(
                                    "<tool_result name=\"{}\" error=\"{}\">\n{}\n</tool_result>\nNow answer the user concisely based on this tool result.",
                                    tool_spec.qualified_name, is_error, truncated_obs
                                ),
                                images: Vec::new(),
                            });

                            if let Ok(mut buf) = accumulated.lock() {
                                buf.push_str("\n\n");
                            }
                            let _ = on_event.send(ChatStreamEvent::Delta {
                                conversation_id: conv_id.clone(),
                                message_id: msg_id.clone(),
                                text: "\n\n".to_string(),
                            });
                            stream_result = Ok(stats);
                            continue;
                        }
                    }

                    stream_result = Ok(stats);
                    break;
                }
                Err(err) => {
                    stream_result = Err(err);
                    break;
                }
            }
        }

        // Wait for any in-flight periodic SQLite checkpoint to finish before finalizing/deleting
        let pending_cp = checkpoint_state
            .lock()
            .ok()
            .and_then(|mut cp| cp.2.take());
        if let Some(handle) = pending_cp {
            let _ = handle.await;
        }

        // Flush final sentence to TTS worker if stream completed cleanly
        if let (Ok(stats), Some(ref tx)) = (&stream_result, &tts_tx) {
            if !stats.cancelled {
                if let Ok(mut guard) = chunker.lock() {
                    if let Some(tail) = guard.0.flush() {
                        let idx = guard.1;
                        let _ = tx.send((idx, tail));
                    }
                }
            }
        }
        drop(tts_tx);

        let final_content = accumulated
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default();

        match stream_result {
            Ok(stats) => {
                if final_content.trim().is_empty() && stats.cancelled {
                    // Remove empty pre-token placeholder so it never poisons future turns
                    let _ = db.delete_message(&msg_id);
                    let _ = on_event.send(ChatStreamEvent::Completed {
                        conversation_id: conv_id.clone(),
                        message: initial_assistant_msg,
                        cancelled: true,
                    });
                } else {
                    match db.update_message_content(
                        &msg_id,
                        &final_content,
                        false,
                        Some(stats.total_tokens as i64),
                        Some(stats.tokens_per_sec),
                    ) {
                        Ok(saved) => {
                            let _ = on_event.send(ChatStreamEvent::Completed {
                                conversation_id: conv_id.clone(),
                                message: saved,
                                cancelled: stats.cancelled,
                            });
                        }
                        Err(db_err) => {
                            let _ = on_event.send(ChatStreamEvent::Error {
                                conversation_id: conv_id.clone(),
                                message_id: Some(msg_id.clone()),
                                partial_content: (!final_content.trim().is_empty())
                                    .then_some(final_content),
                                error: db_err.to_payload(),
                            });
                        }
                    }
                }
            }
            Err(err) => {
                if !final_content.trim().is_empty() {
                    // Persist partial output and return it in Error event so UI never discards it
                    let _ = db.update_message_content(&msg_id, &final_content, false, None, None);
                    let _ = on_event.send(ChatStreamEvent::Error {
                        conversation_id: conv_id.clone(),
                        message_id: Some(msg_id.clone()),
                        partial_content: Some(final_content),
                        error: err.to_payload(),
                    });
                } else {
                    // Delete empty assistant placeholder shell & restore active_leaf_id
                    let _ = db.delete_message(&msg_id);
                    let _ = on_event.send(ChatStreamEvent::Error {
                        conversation_id: conv_id.clone(),
                        message_id: Some(msg_id.clone()),
                        partial_content: None,
                        error: err.to_payload(),
                    });
                }
            }
        }

        // Only remove active_generations entry if it still belongs to THIS message_id
        let mut active = active_gens.lock().await;
        if active
            .get(&conv_id)
            .is_some_and(|(stored_id, _)| stored_id == &msg_id)
        {
            active.remove(&conv_id);
        }
    });

    Ok(assistant_msg_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_conversation(system_prompt_override: Option<String>) -> Conversation {
        Conversation {
            id: "c1".into(),
            title: "تست".into(),
            model_profile_id: None,
            system_prompt_override,
            active_leaf_id: None,
            knowledge_collection_id: None,
            pinned: false,
            archived: false,
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            message_count: 0,
            starred_count: 0,
        }
    }

    fn sample_profile(system_prompt: &str) -> ModelProfile {
        ModelProfile {
            id: "p1".into(),
            name: "qwen2.5".into(),
            display_name_fa: "کوئن".into(),
            file_path: "model.gguf".into(),
            catalog_id: None,
            size_bytes: 0,
            quantization: "Q4_K_M".into(),
            architecture: "gguf".into(),
            params_b: 7.0,
            system_prompt: system_prompt.into(),
            chat_template: None,
            temperature: 0.55,
            top_p: 0.85,
            repeat_penalty: 1.15,
            ctx_size: 4096,
            n_gpu_layers: 32,
            flash_attn: true,
            kv_cache_type: "q8_0".into(),
            mmproj_path: None,
            lora_path: None,
            lora_scale: 1.0,
            is_custom: false,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    fn sample_request() -> SendMessageRequest {
        SendMessageRequest {
            conversation_id: "c1".into(),
            content: "سلام".into(),
            images: Vec::new(),
            parent_id: None,
            branch_from_root: false,
            regenerate: false,
            model_profile_id: None,
            remote_provider: None,
            auto_speak: false,
            tts_voice_id: None,
            tts_speed: None,
            piper_binary_override: None,
            default_system_prompt: None,
            temperature: None,
            top_p: None,
            repeat_penalty: None,
            max_tokens: None,
            enable_mcp_tools: false,
            allowed_mcp_server_ids: None,
            web_search: false,
            web_search_config: None,
            locale: Some("fa".into()),
        }
    }

    #[test]
    fn resolve_generation_params_follows_documented_precedence() {
        use crate::models::{
            DEFAULT_ENGLISH_SYSTEM_PROMPT, DEFAULT_FARSI_SYSTEM_PROMPT, FYBY_INTRO_EN,
            FYBY_PREAMBLE_EN, FYBY_PREAMBLE_FA, LEGACY_DEFAULT_FARSI_SYSTEM_PROMPT,
        };

        let profile = sample_profile("پرامپت پروفایل سفارشی");
        let mut req = sample_request();
        req.default_system_prompt = Some("پرامپت پیش‌فرض کاربر".into());

        // 1. Conversation override wins over profile and request default, and includes FA FYBY preamble
        let conv_override = sample_conversation(Some("پرامپت اختصاصی چت".into()));
        let (sys, temp, top_p, rep, max_tok) =
            resolve_generation_params(&conv_override, Some(&profile), &req);
        assert!(sys.starts_with(FYBY_PREAMBLE_FA));
        assert!(sys.ends_with("پرامپت اختصاصی چت"));
        assert!((temp - 0.55).abs() < 1e-6);
        assert!((top_p - 0.85).abs() < 1e-6);
        assert!((rep - 1.15).abs() < 1e-6);
        assert_eq!(max_tok, None);

        // 2. Custom profile wins over request default when conversation override is empty
        let conv_empty = sample_conversation(Some("   ".into()));
        let (sys, _, _, _, _) = resolve_generation_params(&conv_empty, Some(&profile), &req);
        assert!(sys.starts_with(FYBY_PREAMBLE_FA));
        assert!(sys.ends_with("پرامپت پروفایل سفارشی"));

        // 3. Stock catalog profile (both current and legacy) yields to user's global default!
        let catalog_profile = sample_profile(DEFAULT_FARSI_SYSTEM_PROMPT);
        let (sys, _, _, _, _) =
            resolve_generation_params(&conv_empty, Some(&catalog_profile), &req);
        assert!(sys.starts_with(FYBY_PREAMBLE_FA));
        assert!(sys.ends_with("پرامپت پیش‌فرض کاربر"));

        let legacy_profile = sample_profile(LEGACY_DEFAULT_FARSI_SYSTEM_PROMPT);
        let (sys, _, _, _, _) =
            resolve_generation_params(&conv_empty, Some(&legacy_profile), &req);
        assert!(sys.starts_with(FYBY_PREAMBLE_FA));
        assert!(sys.ends_with("پرامپت پیش‌فرض کاربر"));

        // 4. Request default wins over DEFAULT_FARSI_SYSTEM_PROMPT when profile prompt is empty
        let empty_profile = sample_profile("");
        let (sys, _, _, _, _) =
            resolve_generation_params(&conv_empty, Some(&empty_profile), &req);
        assert!(sys.starts_with(FYBY_PREAMBLE_FA));
        assert!(sys.ends_with("پرامپت پیش‌فرض کاربر"));

        // 5. Fallback to DEFAULT_FARSI_SYSTEM_PROMPT + request sampling overrides beat profile
        req.default_system_prompt = None;
        req.temperature = Some(0.25);
        req.top_p = Some(0.95);
        req.repeat_penalty = Some(1.25);
        req.max_tokens = Some(1024);
        let (sys, temp, top_p, rep, max_tok) =
            resolve_generation_params(&conv_empty, Some(&empty_profile), &req);
        assert_eq!(sys, DEFAULT_FARSI_SYSTEM_PROMPT);
        assert!(sys.contains("شهاب محی"));
        assert!((temp - 0.25).abs() < 1e-6);
        assert!((top_p - 0.95).abs() < 1e-6);
        assert!((rep - 1.25).abs() < 1e-6);
        assert_eq!(max_tok, Some(1024));

        // 6. English locale injects clean English FYBY preamble, concise intro, dedication & app awareness
        req.locale = Some("en".into());
        let (sys_en_default, _, _, _, _) =
            resolve_generation_params(&conv_empty, Some(&catalog_profile), &req);
        assert_eq!(sys_en_default, DEFAULT_ENGLISH_SYSTEM_PROMPT);
        assert!(sys_en_default.contains(FYBY_INTRO_EN));

        let conv_en_custom = sample_conversation(Some("Be concise.".into()));
        let (sys_en_custom, _, _, _, _) =
            resolve_generation_params(&conv_en_custom, Some(&catalog_profile), &req);
        assert!(sys_en_custom.starts_with(FYBY_PREAMBLE_EN));
        assert!(sys_en_custom.ends_with("Be concise."));

        // 7. max_tokens = Some(0) treated as unlimited (None)
        req.max_tokens = Some(0);
        let (_, _, _, _, max_tok) = resolve_generation_params(&conv_empty, None, &req);
        assert_eq!(max_tok, None);
    }

    #[test]
    fn sliding_window_trimmer_preserves_system_and_latest_user_turn() {
        let long_persian = "سلام دنیا این یک پیام طولانی فارسی است. ".repeat(40);
        let msgs = vec![
            ChatMessagePayload { role: "system".into(), content: "تو فای بای هستی.".into(), images: Vec::new() },
            ChatMessagePayload { role: "user".into(), content: long_persian.clone(), images: Vec::new() },
            ChatMessagePayload { role: "assistant".into(), content: long_persian.clone(), images: Vec::new() },
            ChatMessagePayload { role: "user".into(), content: "سوال نهایی کاربر".into(), images: Vec::new() },
        ];
        let (trimmed, dropped, est) = trim_messages_to_budget(msgs, 1024, Some(256));
        assert!(dropped >= 1, "expected older turns to be trimmed");
        assert_eq!(trimmed.first().unwrap().role, "system");
        assert_eq!(trimmed.last().unwrap().content, "سوال نهایی کاربر");
        assert!(est <= 768);
    }

    #[test]
    fn decodes_persists_and_budgets_vision_image_attachments() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db.create_conversation(Some("بینایی".into()), None, None).unwrap();
        let msg = db
            .insert_message(&conv.id, None, "user", "این عکس چیست؟", None, 4, 0.0)
            .unwrap();

        let tiny_png_b64 = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\ntest");
        let input = ImageAttachmentInput {
            file_name: "sample.png".into(),
            mime_type: "image/png".into(),
            base64_data: format!("data:image/png;base64,{tiny_png_b64}"),
            width: Some(640),
            height: Some(480),
        };

        let persisted = persist_message_images(&paths, &db, &msg.id, &[input]).unwrap();
        assert_eq!(persisted.len(), 1);
        assert!(persisted[0].data_url.as_deref().unwrap().starts_with("data:image/png;base64,"));

        let branch = db.get_active_branch_messages(&conv.id).unwrap();
        assert_eq!(branch[0].attachments.len(), 1);
        assert_eq!(branch[0].attachments[0].file_name, "sample.png");
        assert_eq!(branch[0].attachments[0].width, Some(640));

        let loaded_parts = load_message_image_parts(&paths, &branch[0].attachments);
        assert_eq!(loaded_parts.len(), 1);
        assert_eq!(loaded_parts[0].mime_type, "image/png");

        // Rejects unsupported MIME types cleanly
        let bad = ImageAttachmentInput {
            file_name: "bad.exe".into(),
            mime_type: "application/octet-stream".into(),
            base64_data: tiny_png_b64,
            width: None,
            height: None,
        };
        assert!(decode_image_attachment(&bad).is_err());

        // Vision token budget includes VISION_TOKENS_PER_IMAGE
        let (_, _, est) = trim_messages_to_budget(
            vec![ChatMessagePayload {
                role: "user".into(),
                content: "hi".into(),
                images: loaded_parts,
            }],
            4096,
            None,
        );
        assert!(est >= VISION_TOKENS_PER_IMAGE);
    }

    #[test]
    fn chat_stream_event_serializes_fields_in_camel_case() {
        let ev = ChatStreamEvent::ContextTrimmed {
            conversation_id: "c1".into(),
            dropped_messages: 3,
            estimated_tokens: 3000,
            ctx_limit: 4096,
        };
        let val = serde_json::to_value(ev).unwrap();
        assert_eq!(val["type"], "contextTrimmed");
        assert_eq!(val["conversationId"], "c1");
        assert_eq!(val["droppedMessages"], 3);
        assert_eq!(val["estimatedTokens"], 3000);
        assert_eq!(val["ctxLimit"], 4096);

        let err_ev = ChatStreamEvent::Error {
            conversation_id: "c1".into(),
            message_id: Some("m1".into()),
            partial_content: Some("متن ناقص".into()),
            error: AppError::StreamTimeout.to_payload(),
        };
        let err_val = serde_json::to_value(err_ev).unwrap();
        assert_eq!(err_val["type"], "error");
        assert_eq!(err_val["conversationId"], "c1");
        assert_eq!(err_val["messageId"], "m1");
        assert_eq!(err_val["partialContent"], "متن ناقص");
        assert_eq!(err_val["error"]["code"], "STREAM_TIMEOUT");
    }
}
