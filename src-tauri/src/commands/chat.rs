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
use crate::state::{AppState, TrimAnchor, TrimAnchorStore};
use crate::tts::TtsAudioChunkEvent;

const STREAM_CHECKPOINT_INTERVAL: Duration = Duration::from_secs(3);
const MAX_CHAT_IMAGE_BYTES: usize = 12 * 1024 * 1024;
const MAX_CHAT_IMAGES_PER_MESSAGE: usize = 4;
const VISION_TOKENS_PER_IMAGE: usize = 512;
/// Hysteresis low-water mark percentage of the trimmable history budget when compacting.
/// Evicting trimmable history down to 70% creates 30% headroom so subsequent turns reuse the
/// exact KV-cache prefix without trimming again until the high-water budget overflows, while
/// preserving recent history that fits alongside large KB grounding or vision prompts.
const TRIM_HYSTERESIS_LOW_WATER_PCT: usize = 70;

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

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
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
    state
        .db
        .list_conversations(include_archived.unwrap_or(false))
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
    let conv = state.db.update_conversation_settings(
        &conversation_id,
        system_prompt_override,
        model_profile_id,
    )?;
    state.trim_anchors.invalidate(&conversation_id);
    Ok(conv)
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

    let cleaned_b64: String = pure_b64.chars().filter(|c| !c.is_whitespace()).collect();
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

#[derive(Debug, Clone)]
struct DecodedImage {
    mime_type: String,
    ext: &'static str,
    bytes: Vec<u8>,
    pure_b64: String,
    file_name: String,
    width: Option<u32>,
    height: Option<u32>,
}

fn decode_image_attachments(
    inputs: &[ImageAttachmentInput],
) -> Result<Vec<DecodedImage>, AppError> {
    if inputs.len() > MAX_CHAT_IMAGES_PER_MESSAGE {
        return Err(AppError::InvalidInput(format!(
            "حداکثر {MAX_CHAT_IMAGES_PER_MESSAGE} تصویر می‌توان در هر پیام پیوست کرد."
        )));
    }
    let mut decoded = Vec::with_capacity(inputs.len());
    for inp in inputs {
        let (mime_type, ext, bytes, pure_b64) = decode_image_attachment(inp)?;
        decoded.push(DecodedImage {
            mime_type,
            ext,
            bytes,
            pure_b64,
            file_name: inp.file_name.clone(),
            width: inp.width,
            height: inp.height,
        });
    }
    Ok(decoded)
}

fn persist_message_images(
    paths: &AppPaths,
    db: &Database,
    message_id: &str,
    decoded_images: &[DecodedImage],
) -> Result<Vec<MessageAttachment>, AppError> {
    if decoded_images.is_empty() {
        return Ok(Vec::new());
    }
    if decoded_images.len() > MAX_CHAT_IMAGES_PER_MESSAGE {
        return Err(AppError::InvalidInput(format!(
            "حداکثر {MAX_CHAT_IMAGES_PER_MESSAGE} تصویر می‌توان در هر پیام پیوست کرد."
        )));
    }

    let dir = paths.attachments_dir();
    std::fs::create_dir_all(&dir)?;

    let now = Utc::now().to_rfc3339();
    let mut records = Vec::with_capacity(decoded_images.len());
    for img in decoded_images {
        let att_id = Uuid::new_v4().to_string();
        let dest = dir.join(format!("att-{att_id}.{}", img.ext));
        atomic_write_bytes(&dest, &img.bytes)?;

        let safe_name = img.file_name.trim();
        let file_name = if safe_name.is_empty() {
            format!("image.{}", img.ext)
        } else {
            safe_name.to_string()
        };

        records.push(MessageAttachment {
            id: att_id,
            message_id: message_id.to_string(),
            kind: "image".to_string(),
            mime_type: img.mime_type.clone(),
            file_name,
            file_path: dest.to_string_lossy().to_string(),
            size_bytes: img.bytes.len() as u64,
            width: img.width,
            height: img.height,
            data_url: Some(format!("data:{};base64,{}", img.mime_type, img.pure_b64)),
            created_at: now.clone(),
        });
    }

    db.insert_message_attachments(&records)?;
    Ok(records)
}

fn is_eligible_image_attachment(base: &Path, att: &MessageAttachment) -> bool {
    if att.kind != "image" {
        return false;
    }
    let path = Path::new(&att.file_path);
    path.starts_with(base)
        && std::fs::metadata(path)
            .is_ok_and(|m| m.is_file() && m.len() > 0 && m.len() <= MAX_CHAT_IMAGE_BYTES as u64)
}

fn count_eligible_message_images(paths: &AppPaths, attachments: &[MessageAttachment]) -> usize {
    let base = paths.attachments_dir();
    attachments
        .iter()
        .filter(|att| is_eligible_image_attachment(&base, att))
        .count()
}

fn load_message_image_parts(
    paths: &AppPaths,
    attachments: &[MessageAttachment],
) -> Vec<ChatImagePart> {
    let base = paths.attachments_dir();
    let mut parts = Vec::new();
    for att in attachments {
        if !is_eligible_image_attachment(&base, att) {
            continue;
        }
        let path = Path::new(&att.file_path);
        if let Ok(bytes) = std::fs::read(path) {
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
    state.trim_anchors.invalidate(&conversation_id);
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
    state.trim_anchors.invalidate(&conversation_id);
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
    md.push_str(&format!(
        "- **تاریخ ایجاد / Created:** `{}`\n",
        conv.created_at
    ));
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
        md.push_str(&format!(
            "### {role_label} · {}\n\n",
            meta_parts.join(" · ")
        ));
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
    let msgs = state
        .db
        .switch_branch(&conversation_id, &target_message_id)?;
    state.trim_anchors.invalidate(&conversation_id);
    Ok(msgs)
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
    let msg = state
        .db
        .update_message_content(&message_id, &content, true, None, None)?;
    state.trim_anchors.invalidate(&msg.conversation_id);
    Ok(msg)
}

#[tauri::command]
pub fn delete_message(state: State<'_, AppState>, message_id: String) -> Result<(), AppError> {
    let conv_id = state
        .db
        .get_message_conversation_id(&message_id)
        .ok()
        .flatten();
    let att_paths = state
        .db
        .list_attachment_paths_for_message(&message_id)
        .unwrap_or_default();
    state.db.delete_message(&message_id)?;
    if let Some(cid) = conv_id {
        state.trim_anchors.invalidate(&cid);
    }
    remove_attachment_files(&state.paths, &att_paths);
    Ok(())
}

#[tauri::command]
pub async fn read_message_attachment_data_url(
    state: State<'_, AppState>,
    attachment_id: String,
) -> Result<String, AppError> {
    let base = state.paths.attachments_dir();
    state
        .db
        .run_blocking(move |db| {
            let att = db
                .get_message_attachment(&attachment_id)?
                .ok_or_else(|| AppError::InvalidInput("پیوست مورد نظر یافت نشد.".into()))?;
            let path = PathBuf::from(&att.file_path);
            if !path.starts_with(&base) || !path.is_file() {
                return Err(AppError::Io("فایل تصویر پیوست روی دیسک یافت نشد.".into()));
            }
            let bytes = std::fs::read(&path)?;
            Ok(format!(
                "data:{};base64,{}",
                att.mime_type,
                base64::engine::general_purpose::STANDARD.encode(&bytes)
            ))
        })
        .await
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
    let p_tok = (persian_chars * 10).div_ceil(19);
    let o_tok = (other_chars * 10).div_ceil(36);
    (p_tok + o_tok).max(1)
}

#[inline]
fn estimate_turn_tokens(content: &str, image_count: usize) -> usize {
    estimate_persian_tokens(content) + image_count.saturating_mul(VISION_TOKENS_PER_IMAGE) + 4
}

#[cfg(test)]
#[inline]
fn estimate_message_tokens(msg: &ChatMessagePayload) -> usize {
    estimate_turn_tokens(&msg.content, msg.images.len())
}

/// Deterministic 64-bit FNV-1a hash of the resolved system prompt so any change
/// (override, profile, grounding, web search, or MCP tools) invalidates the trim anchor.
pub fn hash_system_prompt(prompt: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in prompt.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Output of `trim_items_with_hysteresis` / `trim_messages_with_hysteresis`.
#[derive(Debug, Clone)]
pub struct HysteresisTrimResult<T = ChatMessagePayload> {
    pub messages: Vec<T>,
    pub dropped_messages: usize,
    pub estimated_tokens: usize,
    /// Index in the original input slice of the first kept post-system item
    /// whenever at least one post-system item was excluded.
    pub first_kept_post_system_idx: Option<usize>,
}

fn trim_items_with_hysteresis<T, FRole, FContent, FImageCount>(
    items: Vec<T>,
    ctx_limit: usize,
    max_tokens: Option<u32>,
    pinned_start_idx: Option<usize>,
    role_of: FRole,
    content_of: FContent,
    image_count_of: FImageCount,
) -> HysteresisTrimResult<T>
where
    FRole: Fn(&T) -> &str,
    FContent: Fn(&T) -> &str,
    FImageCount: Fn(&T) -> usize,
{
    let item_tokens: Vec<usize> = items
        .iter()
        .map(|m| estimate_turn_tokens(content_of(m), image_count_of(m)))
        .collect();

    if items.len() <= 2 || ctx_limit == 0 {
        let est: usize = item_tokens.iter().sum();
        return HysteresisTrimResult {
            messages: items,
            dropped_messages: 0,
            estimated_tokens: est,
            first_kept_post_system_idx: None,
        };
    }

    let reserve = max_tokens
        .filter(|&v| v > 0)
        .map(|v| (v as usize).min(ctx_limit / 2))
        .unwrap_or_else(|| (ctx_limit / 4).clamp(256, 1024));
    let budget = ctx_limit.saturating_sub(reserve).max(512);

    let first_is_system = items.first().is_some_and(|m| role_of(m) == "system");
    let drop_idx = if first_is_system { 1 } else { 0 };
    let last_idx = items.len() - 1;

    let mut start_idx = pinned_start_idx
        .map(|idx| idx.clamp(drop_idx, last_idx))
        .unwrap_or(drop_idx);

    let system_tokens = if first_is_system { item_tokens[0] } else { 0 };
    // Compute hysteresis over the *trimmable* history budget (excluding fixed system prompt
    // and latest user turn) so large KB grounding or vision prompts never wipe fitting history.
    let fixed = system_tokens + item_tokens[last_idx];
    let low_water = fixed
        + (budget
            .saturating_sub(fixed)
            .saturating_mul(TRIM_HYSTERESIS_LOW_WATER_PCT)
            / 100);
    let mut est: usize = system_tokens + item_tokens[start_idx..].iter().sum::<usize>();

    // Only trigger compaction when exceeding the high-water budget; then evict in chunks
    // down to the low-water threshold while preserving complete (user, assistant) pairs.
    if est > budget {
        while est > low_water && start_idx < last_idx {
            if role_of(&items[start_idx]) == "user"
                && start_idx + 1 < last_idx
                && role_of(&items[start_idx + 1]) == "assistant"
            {
                est = est.saturating_sub(item_tokens[start_idx] + item_tokens[start_idx + 1]);
                start_idx += 2;
            } else {
                est = est.saturating_sub(item_tokens[start_idx]);
                start_idx += 1;
            }
        }
    }

    let dropped_messages = start_idx - drop_idx;
    if dropped_messages == 0 {
        return HysteresisTrimResult {
            messages: items,
            dropped_messages: 0,
            estimated_tokens: est,
            first_kept_post_system_idx: None,
        };
    }

    let mut kept =
        Vec::with_capacity((if first_is_system { 1 } else { 0 }) + (items.len() - start_idx));
    for (idx, item) in items.into_iter().enumerate() {
        if (first_is_system && idx == 0) || idx >= start_idx {
            kept.push(item);
        }
    }

    HysteresisTrimResult {
        messages: kept,
        dropped_messages,
        estimated_tokens: est,
        first_kept_post_system_idx: Some(start_idx),
    }
}

/// O(N) hysteresis chunk context trimmer:
/// - Precomputes per-message token counts in a single pass.
/// - Reuses `pinned_start_idx` when provided so consecutive turns preserve the exact
///   post-system KV-cache prefix until total tokens exceed the high-water budget.
/// - When exceeding the high-water budget, evicts oldest post-system turns down to the
///   trimmable-history low-water target (70% of trimmable budget), preferring complete
///   `(user, assistant)` pairs.
/// - Always preserves the leading `system` prompt (if present) and the latest user turn.
pub fn trim_messages_with_hysteresis(
    messages: Vec<ChatMessagePayload>,
    ctx_limit: usize,
    max_tokens: Option<u32>,
    pinned_start_idx: Option<usize>,
) -> HysteresisTrimResult {
    trim_items_with_hysteresis(
        messages,
        ctx_limit,
        max_tokens,
        pinned_start_idx,
        |m| m.role.as_str(),
        |m| m.content.as_str(),
        |m| m.images.len(),
    )
}

/// Sliding-window context trimmer: always preserves the leading `system` prompt
/// and the latest user turn while dropping oldest middle history turns in O(N) time
/// whenever estimated prompt tokens exceed `ctx_limit - response_reserve`.
pub fn trim_messages_to_budget(
    messages: Vec<ChatMessagePayload>,
    ctx_limit: usize,
    max_tokens: Option<u32>,
) -> (Vec<ChatMessagePayload>, usize, usize) {
    let res = trim_messages_with_hysteresis(messages, ctx_limit, max_tokens, None);
    (res.messages, res.dropped_messages, res.estimated_tokens)
}

/// Validates any stored trim anchor for `conversation_id` against the current turn's
/// branch leaf, system prompt hash, context budget, active model, and vision image state.
/// Returns the pinned start index in `raw_prompt_message_ids` if still valid, or invalidates
/// stale state and returns `None`.
#[allow(clippy::too_many_arguments)]
pub fn resolve_pinned_trim_start(
    store: &TrimAnchorStore,
    conversation_id: &str,
    is_branch_or_regen: bool,
    last_existing_id: Option<&str>,
    system_prompt_hash: u64,
    ctx_limit: usize,
    max_tokens: Option<u32>,
    model_name: &str,
    include_images: bool,
    raw_prompt_message_ids: &[Option<String>],
) -> Option<usize> {
    if is_branch_or_regen {
        store.invalidate(conversation_id);
        return None;
    }

    let anchor = store.get(conversation_id)?;
    let leaf_matches = last_existing_id == Some(anchor.branch_leaf_id.as_str());
    let config_matches = anchor.system_prompt_hash == system_prompt_hash
        && anchor.ctx_limit == ctx_limit
        && anchor.max_tokens == max_tokens
        && anchor.model_name == model_name
        && anchor.include_images == include_images;

    if !leaf_matches || !config_matches {
        store.invalidate(conversation_id);
        return None;
    }

    if let Some(pos) = raw_prompt_message_ids
        .iter()
        .position(|id| id.as_deref() == Some(anchor.anchor_message_id.as_str()))
    {
        Some(pos)
    } else {
        store.invalidate(conversation_id);
        None
    }
}

/// Persists (or clears) the conversation's trim anchor after a turn is trimmed and
/// the new assistant placeholder leaf has been created.
#[allow(clippy::too_many_arguments)]
pub fn record_trim_anchor_after_turn(
    store: &TrimAnchorStore,
    conversation_id: &str,
    first_kept_post_system_idx: Option<usize>,
    raw_prompt_message_ids: &[Option<String>],
    new_branch_leaf_id: &str,
    system_prompt_hash: u64,
    ctx_limit: usize,
    max_tokens: Option<u32>,
    model_name: &str,
    include_images: bool,
) {
    if let Some(anchor_idx) = first_kept_post_system_idx {
        if let Some(Some(anchor_msg_id)) = raw_prompt_message_ids.get(anchor_idx) {
            store.set(
                conversation_id.to_string(),
                TrimAnchor {
                    anchor_message_id: anchor_msg_id.clone(),
                    branch_leaf_id: new_branch_leaf_id.to_string(),
                    system_prompt_hash,
                    ctx_limit,
                    max_tokens,
                    model_name: model_name.to_string(),
                    include_images,
                },
            );
            return;
        }
    }
    store.invalidate(conversation_id);
}

fn build_branch_for_prompt_with_fallback<F>(
    mut existing_branch: Vec<Message>,
    parent_for_user: Option<&str>,
    new_user_message: Option<&Message>,
    fallback_reload: F,
) -> Result<Vec<Message>, AppError>
where
    F: FnOnce() -> Result<Vec<Message>, AppError>,
{
    let Some(user_msg) = new_user_message else {
        return Ok(existing_branch);
    };

    match parent_for_user {
        None => Ok(vec![user_msg.clone()]),
        Some(parent_id) => {
            if let Some(pos) = existing_branch.iter().position(|m| m.id == parent_id) {
                existing_branch.truncate(pos + 1);
                existing_branch.push(user_msg.clone());
                Ok(existing_branch)
            } else {
                fallback_reload()
            }
        }
    }
}

fn build_branch_for_prompt(
    db: &Database,
    conversation_id: &str,
    existing_branch: Vec<Message>,
    parent_for_user: Option<&str>,
    new_user_message: Option<&Message>,
) -> Result<Vec<Message>, AppError> {
    build_branch_for_prompt_with_fallback(
        existing_branch,
        parent_for_user,
        new_user_message,
        || db.get_active_branch_messages(conversation_id),
    )
}

enum PromptImageSource<'a> {
    None,
    InMemory(&'a [DecodedImage]),
    Attachments(&'a [MessageAttachment]),
}

struct PromptTurnCandidate<'a> {
    role: String,
    content: String,
    eligible_image_count: usize,
    image_source: PromptImageSource<'a>,
}

#[allow(clippy::too_many_arguments)]
fn build_prompt_messages_with_hysteresis_and_loader<F, P>(
    paths: &AppPaths,
    system_prompt: String,
    branch_for_prompt: &[Message],
    assistant_parent_id: Option<&str>,
    include_images: bool,
    newly_sent_user_images: Option<(&str, &[DecodedImage])>,
    ctx_limit: usize,
    max_tokens: Option<u32>,
    resolve_pinned: P,
    mut load_images: F,
) -> (
    Vec<ChatMessagePayload>,
    usize,
    usize,
    Option<usize>,
    Vec<Option<String>>,
)
where
    F: FnMut(&AppPaths, &[MessageAttachment]) -> Vec<ChatImagePart>,
    P: FnOnce(&[Option<String>]) -> Option<usize>,
{
    let mut candidates = Vec::with_capacity(branch_for_prompt.len() + 1);
    let mut raw_prompt_message_ids: Vec<Option<String>> =
        Vec::with_capacity(branch_for_prompt.len() + 1);
    candidates.push(PromptTurnCandidate {
        role: "system".to_string(),
        content: system_prompt,
        eligible_image_count: 0,
        image_source: PromptImageSource::None,
    });
    raw_prompt_message_ids.push(None);

    for msg in branch_for_prompt {
        let cleaned = if msg.role == "assistant" {
            strip_thinking_blocks(&msg.content)
        } else {
            msg.content.clone()
        };

        let (eligible_image_count, image_source) = if include_images {
            if let Some((new_user_id, decoded)) = newly_sent_user_images {
                if msg.id == new_user_id && !decoded.is_empty() {
                    (decoded.len(), PromptImageSource::InMemory(decoded))
                } else if !msg.attachments.is_empty() {
                    (
                        count_eligible_message_images(paths, &msg.attachments),
                        PromptImageSource::Attachments(&msg.attachments),
                    )
                } else {
                    (0, PromptImageSource::None)
                }
            } else if !msg.attachments.is_empty() {
                (
                    count_eligible_message_images(paths, &msg.attachments),
                    PromptImageSource::Attachments(&msg.attachments),
                )
            } else {
                (0, PromptImageSource::None)
            }
        } else {
            (0, PromptImageSource::None)
        };

        if !cleaned.trim().is_empty() || eligible_image_count > 0 {
            candidates.push(PromptTurnCandidate {
                role: msg.role.clone(),
                content: cleaned,
                eligible_image_count,
                image_source,
            });
            raw_prompt_message_ids.push(Some(msg.id.clone()));
        }

        if assistant_parent_id == Some(msg.id.as_str()) {
            break;
        }
    }

    let pinned_start_idx = resolve_pinned(&raw_prompt_message_ids);
    let trim_result = trim_items_with_hysteresis(
        candidates,
        ctx_limit,
        max_tokens,
        pinned_start_idx,
        |c| c.role.as_str(),
        |c| c.content.as_str(),
        |c| c.eligible_image_count,
    );
    let surviving = trim_result.messages;
    let dropped_messages = trim_result.dropped_messages;
    let estimated_tokens = trim_result.estimated_tokens;
    let first_kept_post_system_idx = trim_result.first_kept_post_system_idx;

    let mut prompt_messages = Vec::with_capacity(surviving.len());
    for turn in surviving {
        let images = match turn.image_source {
            PromptImageSource::None => Vec::new(),
            PromptImageSource::InMemory(decoded) => decoded
                .iter()
                .map(|img| ChatImagePart {
                    mime_type: img.mime_type.clone(),
                    base64_data: img.pure_b64.clone(),
                })
                .collect(),
            PromptImageSource::Attachments(atts) if turn.eligible_image_count > 0 => {
                load_images(paths, atts)
            }
            PromptImageSource::Attachments(_) => Vec::new(),
        };

        if turn.role != "system" && turn.content.trim().is_empty() && images.is_empty() {
            continue;
        }

        prompt_messages.push(ChatMessagePayload {
            role: turn.role,
            content: turn.content,
            images,
        });
    }

    (
        prompt_messages,
        dropped_messages,
        estimated_tokens,
        first_kept_post_system_idx,
        raw_prompt_message_ids,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn build_prompt_messages_with_loader<F>(
    paths: &AppPaths,
    system_prompt: String,
    branch_for_prompt: &[Message],
    assistant_parent_id: Option<&str>,
    include_images: bool,
    newly_sent_user_images: Option<(&str, &[DecodedImage])>,
    ctx_limit: usize,
    max_tokens: Option<u32>,
    load_images: F,
) -> (Vec<ChatMessagePayload>, usize, usize)
where
    F: FnMut(&AppPaths, &[MessageAttachment]) -> Vec<ChatImagePart>,
{
    let (messages, dropped, estimated, _, _) = build_prompt_messages_with_hysteresis_and_loader(
        paths,
        system_prompt,
        branch_for_prompt,
        assistant_parent_id,
        include_images,
        newly_sent_user_images,
        ctx_limit,
        max_tokens,
        |_| None,
        load_images,
    );
    (messages, dropped, estimated)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn build_prompt_messages(
    paths: &AppPaths,
    system_prompt: String,
    branch_for_prompt: &[Message],
    assistant_parent_id: Option<&str>,
    include_images: bool,
    newly_sent_user_images: Option<(&str, &[DecodedImage])>,
    ctx_limit: usize,
    max_tokens: Option<u32>,
) -> (Vec<ChatMessagePayload>, usize, usize) {
    build_prompt_messages_with_loader(
        paths,
        system_prompt,
        branch_for_prompt,
        assistant_parent_id,
        include_images,
        newly_sent_user_images,
        ctx_limit,
        max_tokens,
        load_message_image_parts,
    )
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

    (
        system_prompt,
        temperature,
        top_p,
        repeat_penalty,
        max_tokens,
    )
}

/// Backend-owned streaming chat generation.
/// Streams SSE tokens from `InferenceProvider` into Rust first, checkpoints partial
/// output periodically in SQLite, cleans up empty placeholders on pre-token errors,
/// forwards deltas to the UI over a Tauri `Channel`, and optionally feeds completed
/// Farsi sentences (with `<think>` stripped) to the local CPU TTS worker queue.
#[tauri::command]
pub async fn send_message_stream(
    state: State<'_, AppState>,
    mut request: SendMessageRequest,
    on_event: Channel<ChatStreamEvent>,
) -> Result<String, AppError> {
    let conv_id_lookup = request.conversation_id.clone();
    let conv = state
        .db
        .run_blocking(move |db| {
            db.get_conversation(&conv_id_lookup)?
                .ok_or_else(|| AppError::InvalidInput("گفت‌وگو یافت نشد.".into()))
        })
        .await?;

    // Fail fast BEFORE mutating SQLite if local mode is selected without a running sidecar
    // or if vision images are sent to a local text-only model without an active mmproj projector!
    let (local_ctx_size, local_mmproj_active, local_active_model_key) = if request
        .remote_provider
        .is_none()
    {
        let (_, _, active_cfg) = state.sidecar.active_endpoint().await?;
        let mmproj_active = active_cfg.mmproj_path.is_some();
        if !request.images.is_empty() && !mmproj_active {
            return Err(AppError::InvalidInput(
                    "مدل محلی فعال فاقد فایل بینایی (mmproj) است. در «مدل‌ها و سخت‌افزار» فایل mmproj مدل را تنظیم کنید یا از سرور راه دور با پشتیبانی تصویر استفاده نمایید."
                        .into(),
                ));
        }
        let model_key = format!("{}::{}", active_cfg.model_profile_id, active_cfg.model_path);
        (
            Some(active_cfg.ctx_size as usize),
            mmproj_active,
            Some(model_key),
        )
    } else {
        (None, true, None)
    };

    // Validate and decode incoming image payloads once upfront off the async runtime
    // before mutating SQLite.
    let decoded_images = if !request.regenerate && !request.images.is_empty() {
        let raw_images = std::mem::take(&mut request.images);
        tokio::task::spawn_blocking(move || decode_image_attachments(&raw_images))
            .await
            .map_err(|e| AppError::Io(format!("Image decoding task failed: {e}")))??
    } else {
        Vec::new()
    };

    // Cancel any existing generation in this exact conversation first
    {
        let active = state.active_generations.lock().await;
        if let Some((_, prev)) = active.get(&request.conversation_id) {
            prev.cancel();
        }
    }

    let is_branch_or_regen =
        request.regenerate || request.branch_from_root || request.parent_id.is_some();
    if is_branch_or_regen {
        state.trim_anchors.invalidate(&request.conversation_id);
    }

    // Batch pre-stream SQLite queries, image attachment persistence, branch assembly, and
    // local knowledge grounding into a single blocking task since no `.await` occurs between them.
    let pre_stream_paths = state.paths.clone();
    let pre_stream_req = request.clone();
    let pre_stream_conv = conv.clone();
    let (
        profile,
        last_existing_id,
        user_message,
        assistant_parent_id,
        branch_for_prompt,
        decoded_images,
        mut system_prompt,
        temperature,
        top_p,
        repeat_penalty,
        max_tokens,
        ctx_limit,
        active_query,
        mut knowledge_citations,
    ) =
        state
            .db
            .run_blocking(move |db| {
                // Load model profile parameters if available
                let profile = match pre_stream_req
                    .model_profile_id
                    .as_deref()
                    .or(pre_stream_conv.model_profile_id.as_deref())
                {
                    Some(pid) => db.get_model_profile(pid)?,
                    None => None,
                };

                let existing_branch =
                    db.get_active_branch_messages(&pre_stream_req.conversation_id)?;
                let last_existing_id = existing_branch.last().map(|m| m.id.clone());

                let (user_message, parent_for_user, assistant_parent_id) =
                    if pre_stream_req.regenerate {
                        let parent = pre_stream_req.parent_id.clone().or_else(|| {
                            existing_branch
                                .iter()
                                .rev()
                                .find(|m| m.role == "user")
                                .map(|m| m.id.clone())
                        });
                        (None, None, parent)
                    } else {
                        let content_trimmed = pre_stream_req.content.trim();
                        if content_trimmed.is_empty() && decoded_images.is_empty() {
                            return Err(AppError::InvalidInput(
                                "متن پیام نمی‌تواند خالی باشد.".into(),
                            ));
                        }
                        let parent_for_user = if pre_stream_req.branch_from_root
                            || pre_stream_req.parent_id.as_deref() == Some("")
                        {
                            None
                        } else {
                            pre_stream_req
                                .parent_id
                                .clone()
                                .or_else(|| last_existing_id.clone())
                        };
                        let mut user_msg = db.insert_message(
                            &pre_stream_req.conversation_id,
                            parent_for_user.as_deref(),
                            "user",
                            content_trimmed,
                            None,
                            0,
                            0.0,
                        )?;
                        if !decoded_images.is_empty() {
                            let persisted = persist_message_images(
                                &pre_stream_paths,
                                db,
                                &user_msg.id,
                                &decoded_images,
                            )?;
                            user_msg.attachments = persisted;
                        }

                        // Auto-title conversation on first user turn
                        if existing_branch.is_empty()
                            && (pre_stream_conv.title == "گفت‌وگوی جدید"
                                || pre_stream_conv.title == "New Chat")
                        {
                            let title_seed = if !content_trimmed.is_empty() {
                                content_trimmed.to_string()
                            } else {
                                decoded_images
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
                            let _ = db.rename_conversation(&pre_stream_req.conversation_id, &title);
                        }

                        let parent_id = user_msg.id.clone();
                        (Some(user_msg), parent_for_user, Some(parent_id))
                    };

                // Reuse the in-memory active branch up to `assistant_parent_id` instead of re-querying SQLite,
                // falling back to a DB reload only if `parent_for_user` targets an inactive sibling branch.
                let branch_for_prompt = build_branch_for_prompt(
                    db,
                    &pre_stream_req.conversation_id,
                    existing_branch,
                    parent_for_user.as_deref(),
                    user_message.as_ref(),
                )?;

                let (mut system_prompt, temperature, top_p, repeat_penalty, max_tokens) =
                    resolve_generation_params(&pre_stream_conv, profile.as_ref(), &pre_stream_req);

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
                let active_query = user_turns.last().copied().unwrap_or("").to_string();
                let prev_user_hint = if user_turns.len() >= 2 {
                    Some(user_turns[user_turns.len() - 2])
                } else {
                    None
                };

                let mut knowledge_citations = Vec::new();
                let ephemeral_col_id = db
                    .get_ephemeral_collection_for_conversation(&pre_stream_req.conversation_id)
                    .ok()
                    .flatten()
                    .map(|c| c.id);
                let has_both_sources = pre_stream_conv.knowledge_collection_id.is_some()
                    && ephemeral_col_id.as_deref().is_some_and(|eid| {
                        pre_stream_conv.knowledge_collection_id.as_deref() != Some(eid)
                    });
                let total_kb_budget = crate::knowledge::inline_knowledge_token_budget(ctx_limit);
                let per_source_budget = if has_both_sources {
                    (total_kb_budget / 2).max(400)
                } else {
                    total_kb_budget
                };

                if let Some(ref collection_id) = pre_stream_conv.knowledge_collection_id {
                    if let Ok(Some(grounding)) =
                        crate::knowledge::build_knowledge_grounding_with_budget(
                            db,
                            collection_id,
                            &active_query,
                            prev_user_hint,
                            per_source_budget,
                        )
                    {
                        system_prompt.push_str(&grounding.prompt_block);
                        knowledge_citations.extend(grounding.citations);
                    }
                }
                if let Some(ref eph_id) = ephemeral_col_id {
                    if pre_stream_conv.knowledge_collection_id.as_deref() != Some(eph_id.as_str()) {
                        if let Ok(Some(grounding)) =
                            crate::knowledge::build_knowledge_grounding_with_budget(
                                db,
                                eph_id,
                                &active_query,
                                prev_user_hint,
                                per_source_budget,
                            )
                        {
                            system_prompt.push_str(&grounding.prompt_block);
                            knowledge_citations.extend(grounding.citations);
                        }
                    }
                }

                Ok((
                    profile,
                    last_existing_id,
                    user_message,
                    assistant_parent_id,
                    branch_for_prompt,
                    decoded_images,
                    system_prompt,
                    temperature,
                    top_p,
                    repeat_penalty,
                    max_tokens,
                    ctx_limit,
                    active_query,
                    knowledge_citations,
                ))
            })
            .await?;

    let include_images = request.remote_provider.is_some() || local_mmproj_active;
    // Optional Privacy-First Web Search (strictly OFF by default; runs ONLY when toggled ON)
    if request.web_search && !active_query.trim().is_empty() {
        let ws_cfg = request.web_search_config.clone().unwrap_or_default();
        match crate::websearch::run_privacy_web_search(&state.http, &active_query, &ws_cfg).await {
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

    let model_name = request
        .remote_provider
        .as_ref()
        .map(|r| r.default_model.clone())
        .or_else(|| profile.as_ref().map(|p| p.name.clone()))
        .unwrap_or_else(|| "local-model".to_string());
    let anchor_model_name = request
        .remote_provider
        .as_ref()
        .map(|r| r.default_model.clone())
        .or(local_active_model_key)
        .unwrap_or_else(|| model_name.clone());

    // Batch lazy post-trim image loading, hysteresis context trimming, trim-anchor tracking,
    // and assistant placeholder creation into a single blocking task.
    let prompt_paths = state.paths.clone();
    let prompt_conv_id = request.conversation_id.clone();
    let prompt_model_name = model_name.clone();
    let trim_anchors = Arc::clone(&state.trim_anchors);
    let new_user_msg_id = user_message.as_ref().map(|m| m.id.clone());
    let (prompt_messages, dropped_messages, estimated_tokens, assistant_msg) = state
        .db
        .run_blocking(move |db| {
            let system_prompt_hash = hash_system_prompt(&system_prompt);
            let newly_sent_user_images = new_user_msg_id
                .as_deref()
                .filter(|_| !decoded_images.is_empty())
                .map(|id| (id, decoded_images.as_slice()));

            let (
                prompt_messages,
                dropped_messages,
                estimated_tokens,
                first_kept_post_system_idx,
                raw_prompt_message_ids,
            ) = build_prompt_messages_with_hysteresis_and_loader(
                &prompt_paths,
                system_prompt,
                &branch_for_prompt,
                assistant_parent_id.as_deref(),
                include_images,
                newly_sent_user_images,
                ctx_limit,
                max_tokens,
                |raw_ids| {
                    resolve_pinned_trim_start(
                        &trim_anchors,
                        &prompt_conv_id,
                        is_branch_or_regen,
                        last_existing_id.as_deref(),
                        system_prompt_hash,
                        ctx_limit,
                        max_tokens,
                        &anchor_model_name,
                        include_images,
                        raw_ids,
                    )
                },
                load_message_image_parts,
            );

            let mut assistant_msg = db.insert_message(
                &prompt_conv_id,
                assistant_parent_id.as_deref(),
                "assistant",
                "",
                Some(&prompt_model_name),
                0,
                0.0,
            )?;
            record_trim_anchor_after_turn(
                &trim_anchors,
                &prompt_conv_id,
                first_kept_post_system_idx,
                &raw_prompt_message_ids,
                &assistant_msg.id,
                system_prompt_hash,
                ctx_limit,
                max_tokens,
                &anchor_model_name,
                include_images,
            );
            if !knowledge_citations.is_empty() {
                let _ = db.set_message_citations(&assistant_msg.id, &knowledge_citations);
                assistant_msg.citations = knowledge_citations;
            }

            Ok((
                prompt_messages,
                dropped_messages,
                estimated_tokens,
                assistant_msg,
            ))
        })
        .await?;

    if dropped_messages > 0 {
        let _ = on_event.send(ChatStreamEvent::ContextTrimmed {
            conversation_id: request.conversation_id.clone(),
            dropped_messages,
            estimated_tokens,
            ctx_limit,
        });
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
    let tts_worker = Arc::clone(&state.tts_worker);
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
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);

    // Spawn backend-owned generation task (survives view switches & UI re-renders)
    tokio::spawn(async move {
        // Optional background CPU TTS worker for low-latency Auto-Speak Voice Mode
        let tts_tx = if auto_speak {
            let (tx, mut rx) = mpsc::unbounded_channel::<(usize, String)>();
            let tts_cancel = cancel.clone();
            let tts_chan = on_event.clone();
            let tts_conv_id = conv_id.clone();
            let session_id = msg_id.clone();
            let worker = Arc::clone(&tts_worker);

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
                    if let Ok(audio) = worker
                        .synthesize_sentence(
                            &cleaned,
                            &tts_voice,
                            tts_speed,
                            piper_binary_override.as_deref(),
                            tts_cancel.clone(),
                        )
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
                ttft_ms: None,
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
                                    let _ = db_ref.checkpoint_message_content(&mid, &snapshot);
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
                    let can_invoke_tool =
                        mcp_tools_active && !stats.cancelled && turn + 1 < max_turns;
                    let maybe_tool = if can_invoke_tool {
                        crate::mcp::extract_first_tool_call(&turn_text)
                    } else {
                        None
                    };

                    if let Some(parsed_call) = maybe_tool {
                        if let Some((server_cfg, tool_spec)) = mcp
                            .resolve_tool_by_qualified_name(&parsed_call.qualified_name)
                            .await
                        {
                            let call_id = Uuid::new_v4().to_string();
                            let args_json = serde_json::to_string_pretty(&parsed_call.arguments)
                                .unwrap_or_else(|_| "{}".to_string());

                            let approved =
                                if server_cfg.auto_approve_read_only && tool_spec.read_only_hint {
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
        let pending_cp = checkpoint_state.lock().ok().and_then(|mut cp| cp.2.take());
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

        let final_content = accumulated.lock().map(|s| s.clone()).unwrap_or_default();

        match stream_result {
            Ok(stats) => {
                if final_content.trim().is_empty() && stats.cancelled {
                    // Remove empty pre-token placeholder so it never poisons future turns
                    let mid = msg_id.clone();
                    let _ = db.run_blocking(move |db| db.delete_message(&mid)).await;
                    let _ = on_event.send(ChatStreamEvent::Completed {
                        conversation_id: conv_id.clone(),
                        message: initial_assistant_msg,
                        cancelled: true,
                    });
                } else {
                    let mid = msg_id.clone();
                    let content_to_save = final_content.clone();
                    let total_tokens = stats.total_tokens as i64;
                    let tokens_per_sec = stats.tokens_per_sec;
                    match db
                        .run_blocking(move |db| {
                            db.update_message_content(
                                &mid,
                                &content_to_save,
                                false,
                                Some(total_tokens),
                                Some(tokens_per_sec),
                            )
                        })
                        .await
                    {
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
                    let mid = msg_id.clone();
                    let content_to_save = final_content.clone();
                    let _ = db
                        .run_blocking(move |db| {
                            db.update_message_content(&mid, &content_to_save, false, None, None)
                        })
                        .await;
                    let _ = on_event.send(ChatStreamEvent::Error {
                        conversation_id: conv_id.clone(),
                        message_id: Some(msg_id.clone()),
                        partial_content: Some(final_content),
                        error: err.to_payload(),
                    });
                } else {
                    // Delete empty assistant placeholder shell & restore active_leaf_id
                    let mid = msg_id.clone();
                    let _ = db.run_blocking(move |db| db.delete_message(&mid)).await;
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
        let (sys, _, _, _, _) = resolve_generation_params(&conv_empty, Some(&legacy_profile), &req);
        assert!(sys.starts_with(FYBY_PREAMBLE_FA));
        assert!(sys.ends_with("پرامپت پیش‌فرض کاربر"));

        // 4. Request default wins over DEFAULT_FARSI_SYSTEM_PROMPT when profile prompt is empty
        let empty_profile = sample_profile("");
        let (sys, _, _, _, _) = resolve_generation_params(&conv_empty, Some(&empty_profile), &req);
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
            ChatMessagePayload {
                role: "system".into(),
                content: "تو فای بای هستی.".into(),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "user".into(),
                content: long_persian.clone(),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "assistant".into(),
                content: long_persian.clone(),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "user".into(),
                content: "سوال نهایی کاربر".into(),
                images: Vec::new(),
            },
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
        let conv = db
            .create_conversation(Some("بینایی".into()), None, None)
            .unwrap();
        let msg = db
            .insert_message(&conv.id, None, "user", "این عکس چیست؟", None, 4, 0.0)
            .unwrap();

        let tiny_png_b64 =
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\ntest");
        let input = ImageAttachmentInput {
            file_name: "sample.png".into(),
            mime_type: "image/png".into(),
            base64_data: format!("data:image/png;base64,{tiny_png_b64}"),
            width: Some(640),
            height: Some(480),
        };

        let decoded = decode_image_attachments(&[input]).unwrap();
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].mime_type, "image/png");
        assert_eq!(decoded[0].ext, "png");
        assert_eq!(decoded[0].pure_b64, tiny_png_b64);

        let persisted = persist_message_images(&paths, &db, &msg.id, &decoded).unwrap();
        assert_eq!(persisted.len(), 1);
        assert!(persisted[0]
            .data_url
            .as_deref()
            .unwrap()
            .starts_with("data:image/png;base64,"));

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
        assert!(decode_image_attachments(&[bad]).is_err());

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
    fn branch_reuse_handles_append_truncate_root_regenerate_and_inactive_sibling_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db
            .create_conversation(Some("شاخه‌ها".into()), None, None)
            .unwrap();

        let u1 = db
            .insert_message(&conv.id, None, "user", "سوال اول", None, 2, 0.0)
            .unwrap();
        let a1 = db
            .insert_message(
                &conv.id,
                Some(&u1.id),
                "assistant",
                "پاسخ اول",
                None,
                2,
                0.0,
            )
            .unwrap();

        // 1. Append onto active leaf: zero fallback DB queries
        let existing = db.get_active_branch_messages(&conv.id).unwrap();
        let u2 = db
            .insert_message(&conv.id, Some(&a1.id), "user", "سوال دوم", None, 2, 0.0)
            .unwrap();
        let mut fallback_calls = 0usize;
        let reused_append =
            build_branch_for_prompt_with_fallback(existing, Some(&a1.id), Some(&u2), || {
                fallback_calls += 1;
                db.get_active_branch_messages(&conv.id)
            })
            .unwrap();
        assert_eq!(fallback_calls, 0);
        let db_branch = db.get_active_branch_messages(&conv.id).unwrap();
        let ids = |list: &[Message]| list.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&reused_append), ids(&db_branch));

        // 2. Regenerate: keeps existing_branch unchanged with zero fallback DB queries
        let existing_for_regen = db.get_active_branch_messages(&conv.id).unwrap();
        let mut regen_fallback_calls = 0usize;
        let reused_regen =
            build_branch_for_prompt_with_fallback(existing_for_regen.clone(), None, None, || {
                regen_fallback_calls += 1;
                db.get_active_branch_messages(&conv.id)
            })
            .unwrap();
        assert_eq!(regen_fallback_calls, 0);
        assert_eq!(ids(&reused_regen), ids(&existing_for_regen));

        // 3. Branch from earlier message in active branch: truncates & appends with zero fallback queries
        let u2_alt = db
            .insert_message(&conv.id, Some(&u1.id), "user", "سوال جایگزین", None, 2, 0.0)
            .unwrap();
        let mut truncate_fallback_calls = 0usize;
        let reused_truncate = build_branch_for_prompt_with_fallback(
            existing_for_regen,
            Some(&u1.id),
            Some(&u2_alt),
            || {
                truncate_fallback_calls += 1;
                db.get_active_branch_messages(&conv.id)
            },
        )
        .unwrap();
        assert_eq!(truncate_fallback_calls, 0);
        assert_eq!(
            ids(&reused_truncate),
            vec![u1.id.clone(), u2_alt.id.clone()]
        );
        assert_eq!(
            ids(&reused_truncate),
            ids(&db.get_active_branch_messages(&conv.id).unwrap())
        );

        // 4. Branch from root: single-element vector with zero fallback queries
        let existing_before_root = db.get_active_branch_messages(&conv.id).unwrap();
        let root_sibling = db
            .insert_message(&conv.id, None, "user", "شاخه ریشه جدید", None, 2, 0.0)
            .unwrap();
        let mut root_fallback_calls = 0usize;
        let reused_root = build_branch_for_prompt_with_fallback(
            existing_before_root,
            None,
            Some(&root_sibling),
            || {
                root_fallback_calls += 1;
                db.get_active_branch_messages(&conv.id)
            },
        )
        .unwrap();
        assert_eq!(root_fallback_calls, 0);
        assert_eq!(ids(&reused_root), vec![root_sibling.id.clone()]);
        assert_eq!(
            ids(&reused_root),
            ids(&db.get_active_branch_messages(&conv.id).unwrap())
        );

        // 5. Parent on an inactive sibling branch (not in existing_branch): falls back to SQLite reload
        let existing_on_root = db.get_active_branch_messages(&conv.id).unwrap();
        let child_of_inactive = db
            .insert_message(
                &conv.id,
                Some(&a1.id),
                "user",
                "ادامه شاخه غیرفعال",
                None,
                2,
                0.0,
            )
            .unwrap();
        let mut inactive_fallback_calls = 0usize;
        let reloaded = build_branch_for_prompt_with_fallback(
            existing_on_root,
            Some(&a1.id),
            Some(&child_of_inactive),
            || {
                inactive_fallback_calls += 1;
                db.get_active_branch_messages(&conv.id)
            },
        )
        .unwrap();
        assert_eq!(inactive_fallback_calls, 1);
        assert_eq!(
            ids(&reloaded),
            vec![u1.id.clone(), a1.id.clone(), child_of_inactive.id.clone()]
        );
    }

    #[test]
    fn lazy_image_loading_skips_trimmed_turns_reuses_new_turn_and_drops_failed_image_only_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db
            .create_conversation(Some("بینایی چندنوبتی".into()), None, None)
            .unwrap();

        let make_input = |name: &str, payload: &[u8]| ImageAttachmentInput {
            file_name: name.into(),
            mime_type: "image/png".into(),
            base64_data: base64::engine::general_purpose::STANDARD.encode(payload),
            width: Some(128),
            height: Some(128),
        };

        // Build 4 historical multimodal turns; the oldest turns will be trimmed under a tight ctx_limit
        let mut parent_id: Option<String> = None;
        let mut all_msgs = Vec::new();
        for i in 0..4 {
            let mut u = db
                .insert_message(
                    &conv.id,
                    parent_id.as_deref(),
                    "user",
                    &format!("توضیح تصویر شماره {i}"),
                    None,
                    4,
                    0.0,
                )
                .unwrap();
            let decoded = decode_image_attachments(&[make_input(
                &format!("hist_{i}.png"),
                format!("img-{i}").as_bytes(),
            )])
            .unwrap();
            u.attachments = persist_message_images(&paths, &db, &u.id, &decoded).unwrap();
            parent_id = Some(u.id.clone());
            all_msgs.push(u);

            let a = db
                .insert_message(
                    &conv.id,
                    parent_id.as_deref(),
                    "assistant",
                    &format!("پاسخ شماره {i}"),
                    None,
                    4,
                    0.0,
                )
                .unwrap();
            parent_id = Some(a.id.clone());
            all_msgs.push(a);
        }

        // Newly sent user turn with an image
        let new_input = make_input("latest.png", b"latest-image-bytes");
        let new_decoded = decode_image_attachments(&[new_input]).unwrap();
        let mut new_user = db
            .insert_message(
                &conv.id,
                parent_id.as_deref(),
                "user",
                "تصویر جدید را بررسی کن",
                None,
                4,
                0.0,
            )
            .unwrap();
        new_user.attachments =
            persist_message_images(&paths, &db, &new_user.id, &new_decoded).unwrap();

        // Remove the newly written file from disk to prove in-memory base64 reuse avoids disk reads
        std::fs::remove_file(&new_user.attachments[0].file_path).unwrap();

        let existing_branch = all_msgs;
        let mut fallback_queries = 0usize;
        let branch_for_prompt = build_branch_for_prompt_with_fallback(
            existing_branch,
            parent_id.as_deref(),
            Some(&new_user),
            || {
                fallback_queries += 1;
                db.get_active_branch_messages(&conv.id)
            },
        )
        .unwrap();
        assert_eq!(
            fallback_queries, 0,
            "expected single branch read without fallback"
        );

        // ctx_limit = 1600, max_tokens = Some(256) => budget = 1344 tokens.
        // Each image costs 512 tokens, so at most 2 image turns (1 surviving historical + 1 new) fit.
        let mut disk_read_calls = 0usize;
        let (lazy_msgs, lazy_dropped, lazy_est) = build_prompt_messages_with_loader(
            &paths,
            "سیستم".to_string(),
            &branch_for_prompt,
            Some(&new_user.id),
            true,
            Some((&new_user.id, &new_decoded)),
            1600,
            Some(256),
            |p, atts| {
                disk_read_calls += 1;
                load_message_image_parts(p, atts)
            },
        );

        // Old eager path would have called load_message_image_parts 5 times (4 historical + 1 new).
        // Lazy path skips all trimmed turns AND reuses in-memory base64 for the new turn!
        assert_eq!(
            disk_read_calls, 1,
            "only the 1 surviving historical image turn should hit disk"
        );
        assert!(
            lazy_dropped >= 5,
            "expected older turns to be trimmed (got {lazy_dropped})"
        );
        assert_eq!(lazy_msgs.first().unwrap().role, "system");
        assert_eq!(lazy_msgs.last().unwrap().content, "تصویر جدید را بررسی کن");
        assert_eq!(lazy_msgs.last().unwrap().images.len(), 1);
        assert_eq!(
            lazy_msgs.last().unwrap().images[0].base64_data,
            new_decoded[0].pure_b64
        );

        // Verify exact parity with eager trim_messages_to_budget on the same branch
        let mut eager_raw = vec![ChatMessagePayload {
            role: "system".to_string(),
            content: "سیستم".to_string(),
            images: Vec::new(),
        }];
        for msg in &branch_for_prompt {
            let images = if msg.id == new_user.id {
                vec![ChatImagePart {
                    mime_type: new_decoded[0].mime_type.clone(),
                    base64_data: new_decoded[0].pure_b64.clone(),
                }]
            } else {
                load_message_image_parts(&paths, &msg.attachments)
            };
            eager_raw.push(ChatMessagePayload {
                role: msg.role.clone(),
                content: msg.content.clone(),
                images,
            });
        }
        let (eager_msgs, eager_dropped, eager_est) =
            trim_messages_to_budget(eager_raw, 1600, Some(256));
        assert_eq!(lazy_dropped, eager_dropped);
        assert_eq!(lazy_est, eager_est);
        assert_eq!(lazy_msgs.len(), eager_msgs.len());
        for (l, e) in lazy_msgs.iter().zip(eager_msgs.iter()) {
            assert_eq!(l.role, e.role);
            assert_eq!(l.content, e.content);
            assert_eq!(l.images.len(), e.images.len());
        }

        // Edge case: an image-only surviving turn whose file on disk is empty must be ignored
        // during metadata budgeting (0 phantom vision tokens) AND dropped before sending.
        let conv2 = db
            .create_conversation(Some("خالی".into()), None, None)
            .unwrap();
        let mut img_only = db
            .insert_message(&conv2.id, None, "user", "", None, 0, 0.0)
            .unwrap();
        let d2 = decode_image_attachments(&[make_input("empty_later.png", b"valid")]).unwrap();
        img_only.attachments = persist_message_images(&paths, &db, &img_only.id, &d2).unwrap();
        // Overwrite with 0 bytes so metadata size check rejects it before consuming 512 vision tokens
        std::fs::write(&img_only.attachments[0].file_path, b"").unwrap();
        let follow_up = db
            .insert_message(&conv2.id, Some(&img_only.id), "user", "ادامه", None, 2, 0.0)
            .unwrap();

        let (prompt_after_drop, _, est_after_drop) = build_prompt_messages(
            &paths,
            "سیستم".to_string(),
            &[img_only, follow_up],
            None,
            true,
            None,
            4096,
            None,
        );
        assert_eq!(prompt_after_drop.len(), 2);
        assert_eq!(prompt_after_drop[0].role, "system");
        assert_eq!(prompt_after_drop[1].content, "ادامه");
        assert!(
            est_after_drop < VISION_TOKENS_PER_IMAGE,
            "0-byte attachment must not consume phantom vision tokens (got {est_after_drop})"
        );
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

    #[test]
    fn hysteresis_trimmer_preserves_post_system_prefix_across_turns_until_high_water() {
        let store = TrimAnchorStore::new();
        let conv_id = "conv-hysteresis";
        let sys_prompt = "تو فای بای هستی.";
        let sys_hash = hash_system_prompt(sys_prompt);
        let ctx_limit = 1024;
        let max_tokens = Some(256); // budget = 768
        let model = "qwen2.5";

        // Each message ~100 tokens (~344 ASCII chars -> 96 + 4 = 100)
        let make_msg = |role: &str, tag: &str| ChatMessagePayload {
            role: role.into(),
            content: format!("{tag}: {}", "abcd ".repeat(68)),
            images: Vec::new(),
        };

        // Turn 1: 4 historical pairs + new user turn = 9 post-system messages (~913 tokens > 768 budget)
        let mut history: Vec<(String, ChatMessagePayload)> = vec![
            ("u1".into(), make_msg("user", "u1")),
            ("a1".into(), make_msg("assistant", "a1")),
            ("u2".into(), make_msg("user", "u2")),
            ("a2".into(), make_msg("assistant", "a2")),
            ("u3".into(), make_msg("user", "u3")),
            ("a3".into(), make_msg("assistant", "a3")),
            ("u4".into(), make_msg("user", "u4")),
            ("a4".into(), make_msg("assistant", "a4")),
            ("u5".into(), make_msg("user", "u5")),
        ];

        let build_raw = |hist: &[(String, ChatMessagePayload)]| {
            let mut msgs = vec![ChatMessagePayload {
                role: "system".into(),
                content: sys_prompt.into(),
                images: Vec::new(),
            }];
            let mut ids = vec![None];
            for (id, payload) in hist {
                msgs.push(payload.clone());
                ids.push(Some(id.clone()));
            }
            (msgs, ids)
        };

        // Initial compaction on Turn 1 (a4 was previous leaf)
        let (raw1, ids1) = build_raw(&history);
        let fixed1 =
            estimate_message_tokens(&raw1[0]) + estimate_message_tokens(raw1.last().unwrap());
        let expected_low_water1 =
            fixed1 + (768usize.saturating_sub(fixed1) * TRIM_HYSTERESIS_LOW_WATER_PCT) / 100;
        let pinned1 = resolve_pinned_trim_start(
            &store,
            conv_id,
            false,
            Some("a4"),
            sys_hash,
            ctx_limit,
            max_tokens,
            model,
            false,
            &ids1,
        );
        assert_eq!(pinned1, None);

        let res1 = trim_messages_with_hysteresis(raw1, ctx_limit, max_tokens, pinned1);
        assert!(
            res1.dropped_messages >= 4,
            "expected chunk eviction down to low-water"
        );
        assert_eq!(
            res1.dropped_messages % 2,
            0,
            "expected complete (user, assistant) pair eviction"
        );
        assert!(res1.estimated_tokens <= expected_low_water1);
        assert_eq!(res1.messages[0].role, "system");
        assert_eq!(res1.messages[1].role, "user");
        let first_kept_content_t1 = res1.messages[1].content.clone();
        let prefix_t1: Vec<String> = res1.messages.iter().map(|m| m.content.clone()).collect();

        record_trim_anchor_after_turn(
            &store,
            conv_id,
            res1.first_kept_post_system_idx,
            &ids1,
            "a5",
            sys_hash,
            ctx_limit,
            max_tokens,
            model,
            false,
        );

        // Turn 2: append assistant reply a5 + short user follow-up u6 (stays within budget headroom)
        history.push((
            "a5".into(),
            ChatMessagePayload {
                role: "assistant".into(),
                content: "پاسخ کوتاه ۵".into(),
                images: Vec::new(),
            },
        ));
        history.push((
            "u6".into(),
            ChatMessagePayload {
                role: "user".into(),
                content: "سوال کوتاه ۶".into(),
                images: Vec::new(),
            },
        ));

        let (raw2, ids2) = build_raw(&history);
        let pinned2 = resolve_pinned_trim_start(
            &store,
            conv_id,
            false,
            Some("a5"),
            sys_hash,
            ctx_limit,
            max_tokens,
            model,
            false,
            &ids2,
        );
        assert!(
            pinned2.is_some(),
            "expected stored anchor to be reused on Turn 2"
        );

        let res2 = trim_messages_with_hysteresis(raw2, ctx_limit, max_tokens, pinned2);
        assert_eq!(res2.dropped_messages, res1.dropped_messages);
        assert_eq!(res2.messages[1].content, first_kept_content_t1);
        let prefix_t2: Vec<String> = res2.messages[..prefix_t1.len()]
            .iter()
            .map(|m| m.content.clone())
            .collect();
        assert_eq!(
            prefix_t2, prefix_t1,
            "consecutive turn inside hysteresis headroom must keep exact post-system KV prefix"
        );

        record_trim_anchor_after_turn(
            &store,
            conv_id,
            res2.first_kept_post_system_idx,
            &ids2,
            "a6",
            sys_hash,
            ctx_limit,
            max_tokens,
            model,
            false,
        );

        // Turn 3: append large turns that push past the high-water budget again -> triggers next chunk trim
        history.push(("a6".into(), make_msg("assistant", "a6")));
        history.push(("u7".into(), make_msg("user", "u7")));
        history.push(("a7".into(), make_msg("assistant", "a7")));
        history.push(("u8".into(), make_msg("user", "u8")));

        let (raw3, ids3) = build_raw(&history);
        let fixed3 =
            estimate_message_tokens(&raw3[0]) + estimate_message_tokens(raw3.last().unwrap());
        let expected_low_water3 =
            fixed3 + (768usize.saturating_sub(fixed3) * TRIM_HYSTERESIS_LOW_WATER_PCT) / 100;
        let pinned3 = resolve_pinned_trim_start(
            &store,
            conv_id,
            false,
            Some("a6"),
            sys_hash,
            ctx_limit,
            max_tokens,
            model,
            false,
            &ids3,
        );
        assert_eq!(pinned3, pinned2);

        let res3 = trim_messages_with_hysteresis(raw3, ctx_limit, max_tokens, pinned3);
        assert!(
            res3.dropped_messages > res2.dropped_messages,
            "exceeding high-water budget should advance trim boundary in a new chunk"
        );
        assert!(res3.estimated_tokens <= expected_low_water3);
        assert_eq!(res3.messages[0].role, "system");
        assert!(res3.messages.last().unwrap().content.starts_with("u8:"));
    }

    #[test]
    fn hysteresis_low_water_retains_recent_history_under_large_kb_and_vision_prompts() {
        // ctx_limit = 4096, max_tokens = None -> reserve = 1024, budget = 3072.
        // Large KB grounding system prompt (~2000 tokens) + latest user (~100 tokens) -> fixed ~2100.
        // Old total-budget low_water (3072 * 70% = 2150) would wipe 100% of history!
        // Trimmable-budget low_water = fixed + (3072 - fixed) * 70% (~2780) MUST retain recent turns.
        let large_kb_system = "مستندات پایگاه دانش برای پاسخ دقیق به کاربر. ".repeat(85);
        let sys_tok = estimate_turn_tokens(&large_kb_system, 0);
        assert!(
            (1800..=2300).contains(&sys_tok),
            "expected ~2000-token KB system prompt, got {sys_tok}"
        );

        let make_turn = |role: &str, idx: usize| ChatMessagePayload {
            role: role.into(),
            content: format!("turn-{idx}: {}", "word ".repeat(65)), // ~95 tokens
            images: Vec::new(),
        };

        let mut msgs = vec![ChatMessagePayload {
            role: "system".into(),
            content: large_kb_system,
            images: Vec::new(),
        }];
        // Add 6 historical pairs (~1200 tokens total -> total ~3300 > 3072 budget)
        for i in 1..=6 {
            msgs.push(make_turn("user", i));
            msgs.push(make_turn("assistant", i));
        }
        msgs.push(make_turn("user", 7));

        let res = trim_messages_with_hysteresis(msgs, 4096, None, None);
        assert!(
            res.dropped_messages >= 2,
            "must trim oldest turns to fit budget"
        );
        assert!(res.estimated_tokens <= 3072, "must fit inside budget");
        assert!(
            res.messages.len() >= 6,
            "must retain recent history turns under large KB system prompt instead of wiping all history (kept {} messages)",
            res.messages.len()
        );
        assert_eq!(res.messages[0].role, "system");
        assert!(res.messages.last().unwrap().content.starts_with("turn-7:"));

        // Same invariant when latest user turn carries 4 vision images (4 * 512 = 2048 tokens)
        let mut vision_msgs = vec![ChatMessagePayload {
            role: "system".into(),
            content: "تو فای بای هستی.".into(),
            images: Vec::new(),
        }];
        for i in 1..=6 {
            vision_msgs.push(make_turn("user", i));
            vision_msgs.push(make_turn("assistant", i));
        }
        vision_msgs.push(ChatMessagePayload {
            role: "user".into(),
            content: "این ۴ تصویر را مقایسه کن.".into(),
            images: (0..4)
                .map(|_| ChatImagePart {
                    mime_type: "image/png".into(),
                    base64_data: "AA==".into(),
                })
                .collect(),
        });

        let vision_res = trim_messages_with_hysteresis(vision_msgs, 4096, None, None);
        assert!(vision_res.dropped_messages >= 2);
        assert!(vision_res.estimated_tokens <= 3072);
        assert!(
            vision_res.messages.len() >= 6,
            "must retain fitting history turns alongside 4-image latest turn (kept {} messages)",
            vision_res.messages.len()
        );
        assert_eq!(vision_res.messages.last().unwrap().images.len(), 4);
    }

    #[test]
    fn trim_anchor_resets_on_edit_branch_switch_regen_model_mmproj_or_config_change() {
        let store = TrimAnchorStore::with_capacity(2);
        let conv_id = "conv-reset";
        let sys_hash = hash_system_prompt("system v1");
        let model = "qwen2.5-7b";
        let ids = vec![
            None,
            Some("u1".into()),
            Some("a1".into()),
            Some("u2".into()),
        ];

        record_trim_anchor_after_turn(
            &store,
            conv_id,
            Some(3),
            &ids,
            "a2",
            sys_hash,
            4096,
            Some(512),
            model,
            false,
        );
        assert!(store.get(conv_id).is_some());

        // 1. Branch switch / different leaf invalidates anchor
        let switched = resolve_pinned_trim_start(
            &store,
            conv_id,
            false,
            Some("a2-other-branch"),
            sys_hash,
            4096,
            Some(512),
            model,
            false,
            &ids,
        );
        assert_eq!(switched, None);
        assert!(store.get(conv_id).is_none());

        // Re-seed and test explicit invalidation (as called by edit_message_content / switch_message_branch)
        record_trim_anchor_after_turn(
            &store,
            conv_id,
            Some(3),
            &ids,
            "a2",
            sys_hash,
            4096,
            Some(512),
            model,
            false,
        );
        store.invalidate(conv_id);
        assert!(store.get(conv_id).is_none());

        // 2. Regenerate or branch_from_root resets anchor
        record_trim_anchor_after_turn(
            &store,
            conv_id,
            Some(3),
            &ids,
            "a2",
            sys_hash,
            4096,
            Some(512),
            model,
            false,
        );
        assert_eq!(
            resolve_pinned_trim_start(
                &store,
                conv_id,
                true,
                Some("a2"),
                sys_hash,
                4096,
                Some(512),
                model,
                false,
                &ids,
            ),
            None
        );
        assert!(store.get(conv_id).is_none());

        // 3. System prompt change resets anchor
        record_trim_anchor_after_turn(
            &store,
            conv_id,
            Some(3),
            &ids,
            "a2",
            sys_hash,
            4096,
            Some(512),
            model,
            false,
        );
        assert_eq!(
            resolve_pinned_trim_start(
                &store,
                conv_id,
                false,
                Some("a2"),
                hash_system_prompt("system v2"),
                4096,
                Some(512),
                model,
                false,
                &ids,
            ),
            None
        );

        // 4. Context limit change resets anchor
        record_trim_anchor_after_turn(
            &store,
            conv_id,
            Some(3),
            &ids,
            "a2",
            sys_hash,
            4096,
            Some(512),
            model,
            false,
        );
        assert_eq!(
            resolve_pinned_trim_start(
                &store,
                conv_id,
                false,
                Some("a2"),
                sys_hash,
                8192,
                Some(512),
                model,
                false,
                &ids,
            ),
            None
        );

        // 5. Switching model at the SAME ctx_limit resets anchor (cold KV cache)
        record_trim_anchor_after_turn(
            &store,
            conv_id,
            Some(3),
            &ids,
            "a2",
            sys_hash,
            4096,
            Some(512),
            model,
            false,
        );
        assert_eq!(
            resolve_pinned_trim_start(
                &store,
                conv_id,
                false,
                Some("a2"),
                sys_hash,
                4096,
                Some(512),
                "gemma-3-12b",
                false,
                &ids,
            ),
            None
        );
        assert!(store.get(conv_id).is_none());

        // 6. Toggling vision/mmproj (`include_images`) at the SAME model & ctx_limit resets anchor
        record_trim_anchor_after_turn(
            &store,
            conv_id,
            Some(3),
            &ids,
            "a2",
            sys_hash,
            4096,
            Some(512),
            model,
            true,
        );
        assert_eq!(
            resolve_pinned_trim_start(
                &store,
                conv_id,
                false,
                Some("a2"),
                sys_hash,
                4096,
                Some(512),
                model,
                false,
                &ids,
            ),
            None
        );
        assert!(store.get(conv_id).is_none());

        // 7. Bounded capacity evicts oldest conversation anchor
        record_trim_anchor_after_turn(
            &store,
            "c1",
            Some(3),
            &ids,
            "a2",
            sys_hash,
            4096,
            None,
            model,
            false,
        );
        record_trim_anchor_after_turn(
            &store,
            "c2",
            Some(3),
            &ids,
            "a2",
            sys_hash,
            4096,
            None,
            model,
            false,
        );
        record_trim_anchor_after_turn(
            &store,
            "c3",
            Some(3),
            &ids,
            "a2",
            sys_hash,
            4096,
            None,
            model,
            false,
        );
        assert_eq!(store.len(), 2);
        assert!(store.get("c1").is_none());
        assert!(store.get("c2").is_some());
        assert!(store.get("c3").is_some());
    }

    #[test]
    fn trim_messages_to_budget_single_pass_never_drops_system_or_oversized_latest_user_turn() {
        let huge_latest_user =
            "این یک پیام بسیار طولانی کاربر است که حتی از حد پایین بودجه بیشتر است. ".repeat(60);
        let msgs = vec![
            ChatMessagePayload {
                role: "system".into(),
                content: "تو فای بای هستی.".into(),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "user".into(),
                content: "پیام اول".into(),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "assistant".into(),
                content: "پاسخ اول".into(),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "user".into(),
                content: huge_latest_user.clone(),
                images: Vec::new(),
            },
        ];

        let (trimmed, dropped, est) = trim_messages_to_budget(msgs, 1024, Some(256));
        assert_eq!(dropped, 2, "should drop the older (user, assistant) pair");
        assert_eq!(trimmed.len(), 2);
        assert_eq!(trimmed[0].role, "system");
        assert_eq!(trimmed[1].content, huge_latest_user);
        let expected_est =
            estimate_message_tokens(&trimmed[0]) + estimate_message_tokens(&trimmed[1]);
        assert_eq!(est, expected_est);
    }
}
