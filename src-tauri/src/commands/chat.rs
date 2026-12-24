use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use chrono::Utc;
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageFormat, ImageReader, Limits};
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
    build_on_demand_fyby_help_snippet, default_system_prompt_for_locale_and_ctx,
    ensure_fyby_identity_in_system_prompt_for_ctx, is_stock_default_system_prompt,
    should_use_compact_preamble,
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
use crate::state::{AppState, ImageBase64Cache, TrimAnchor, TrimAnchorStore};
use crate::tts::TtsAudioChunkEvent;

const STREAM_CHECKPOINT_INTERVAL: Duration = Duration::from_secs(3);
const MAX_CHAT_IMAGE_BYTES: usize = 12 * 1024 * 1024;
const MAX_CHAT_IMAGES_PER_MESSAGE: usize = 4;
pub const VISION_PATCH_SIZE: usize = 28;
pub const VISION_IMAGE_FRAMING_TOKENS: usize = 16;
pub const DEFAULT_VISION_TOKENS_PER_IMAGE: usize = 512;
pub const DEFAULT_MAX_IMAGE_DIMENSION: u32 = 1280;
pub const MIN_MAX_IMAGE_DIMENSION: u32 = 1024;
pub const HIGH_DETAIL_MAX_IMAGE_DIMENSION: u32 = 1600;
const MAX_DECODE_IMAGE_DIMENSION: u32 = 16_384;
const MAX_DECODE_IMAGE_ALLOC_BYTES: u64 = 128 * 1024 * 1024;
const OPAQUE_PNG_REENCODE_THRESHOLD_BYTES: usize = 1024 * 1024;
const NORMALIZED_JPEG_QUALITY: u8 = 88;
/// Hysteresis low-water mark percentage of the trimmable history budget when compacting.
/// Evicting trimmable history down to 70% creates 30% headroom so subsequent turns reuse the
/// exact KV-cache prefix without trimming again until the high-water budget overflows, while
/// preserving recent history that fits alongside large KB grounding or vision prompts.
const TRIM_HYSTERESIS_LOW_WATER_PCT: usize = 70;
const MAX_MCP_TOOL_RESULT_CHARS: usize = 6000;
const MCP_TOOL_RESULT_TRUNCATION_MARKER: &str = "\n...[truncated]";
const MIN_MCP_TOOL_RESULT_BODY_TOKENS: usize = 64;
const COMPACTED_PRIOR_TOOL_RESULT_TOKENS: usize = 96;
const TIGHT_COMPACTED_PRIOR_TOOL_RESULT_TOKENS: usize = 24;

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
    /// Optional requested max-edge pixel cap for uploaded vision images (default 1280, up to 1600
    /// for high-detail mode when the active context window permits it).
    #[serde(default)]
    pub max_image_dimension: Option<u32>,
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
pub async fn list_conversations(
    state: State<'_, AppState>,
    include_archived: Option<bool>,
) -> Result<Vec<Conversation>, AppError> {
    let include = include_archived.unwrap_or(false);
    state
        .db
        .run_blocking(move |db| db.list_conversations(include))
        .await
}

#[tauri::command]
pub async fn create_conversation(
    state: State<'_, AppState>,
    title: Option<String>,
    model_profile_id: Option<String>,
    system_prompt_override: Option<String>,
) -> Result<Conversation, AppError> {
    state
        .db
        .run_blocking(move |db| {
            db.create_conversation(title, model_profile_id, system_prompt_override)
        })
        .await
}

#[tauri::command]
pub async fn rename_conversation(
    state: State<'_, AppState>,
    conversation_id: String,
    title: String,
) -> Result<(), AppError> {
    state
        .db
        .run_blocking(move |db| db.rename_conversation(&conversation_id, &title))
        .await
}

#[tauri::command]
pub async fn pin_conversation(
    state: State<'_, AppState>,
    conversation_id: String,
    pinned: bool,
) -> Result<(), AppError> {
    state
        .db
        .run_blocking(move |db| db.set_conversation_pinned(&conversation_id, pinned))
        .await
}

#[tauri::command]
pub async fn archive_conversation(
    state: State<'_, AppState>,
    conversation_id: String,
    archived: bool,
) -> Result<(), AppError> {
    state
        .db
        .run_blocking(move |db| db.set_conversation_archived(&conversation_id, archived))
        .await
}

#[tauri::command]
pub async fn update_conversation_settings(
    state: State<'_, AppState>,
    conversation_id: String,
    system_prompt_override: Option<String>,
    model_profile_id: Option<String>,
) -> Result<Conversation, AppError> {
    let cid = conversation_id.clone();
    let conv = state
        .db
        .run_blocking(move |db| {
            db.update_conversation_settings(&cid, system_prompt_override, model_profile_id)
        })
        .await?;
    state.trim_anchors.invalidate(&conversation_id);
    Ok(conv)
}

fn remove_attachment_files(
    paths: &AppPaths,
    cache: Option<&ImageBase64Cache>,
    file_paths: &[String],
) {
    if let Some(c) = cache {
        c.remove_many(file_paths);
    }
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

/// Resolves the active max-edge pixel cap for backend image normalization.
/// Defaults to 1280px, never drops below 1024px, and allows up to 1600px for
/// high-detail requests when the active context window is at least 8K tokens.
pub fn resolve_max_image_dimension(requested: Option<u32>, ctx_limit: usize) -> u32 {
    let upper = if ctx_limit >= 8192 {
        HIGH_DETAIL_MAX_IMAGE_DIMENSION
    } else {
        DEFAULT_MAX_IMAGE_DIMENSION
    };
    requested
        .unwrap_or(DEFAULT_MAX_IMAGE_DIMENSION)
        .clamp(MIN_MAX_IMAGE_DIMENSION, upper)
}

/// Zero-copy alpha inspection across all alpha-capable `DynamicImage` color variants
/// so decoding large RGBA images never clones the full pixel buffer via `to_rgba8()`.
fn is_image_opaque(img: &DynamicImage) -> bool {
    if !img.color().has_alpha() {
        return true;
    }
    if let Some(rgba8) = img.as_rgba8() {
        rgba8.pixels().all(|p| p.0[3] == u8::MAX)
    } else if let Some(la8) = img.as_luma_alpha8() {
        la8.pixels().all(|p| p.0[1] == u8::MAX)
    } else if let Some(rgba16) = img.as_rgba16() {
        rgba16.pixels().all(|p| p.0[3] == u16::MAX)
    } else if let Some(la16) = img.as_luma_alpha16() {
        la16.pixels().all(|p| p.0[1] == u16::MAX)
    } else if let Some(rgba32f) = img.as_rgba32f() {
        rgba32f.pixels().all(|p| p.0[3] >= 1.0)
    } else {
        false
    }
}

fn encode_normalized_jpeg(img: &DynamicImage, quality: u8) -> Result<Vec<u8>, AppError> {
    let mut out = Vec::new();
    let rgb = img.to_rgb8();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    encoder
        .encode_image(&rgb)
        .map_err(|e| AppError::Io(format!("Failed to encode normalized JPEG: {e}")))?;
    Ok(out)
}

fn encode_normalized_png(img: &DynamicImage) -> Result<Vec<u8>, AppError> {
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|e| AppError::Io(format!("Failed to encode normalized PNG: {e}")))?;
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub mime_type: String,
    pub ext: &'static str,
    pub bytes: Vec<u8>,
    pub pure_b64: String,
    pub file_name: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub fn decode_image_attachment_with_cap(
    input: &ImageAttachmentInput,
    max_edge: u32,
) -> Result<DecodedImage, AppError> {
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
    let _ = extension_for_image_mime(&normalized_mime)?;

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

    let cap = max_edge.clamp(MIN_MAX_IMAGE_DIMENSION, HIGH_DETAIL_MAX_IMAGE_DIMENSION);
    let mut reader = ImageReader::new(Cursor::new(&decoded))
        .with_guessed_format()
        .map_err(|_| {
            AppError::InvalidInput(format!(
                "فایل تصویر «{}» خراب یا خواندنی نیست.",
                input.file_name
            ))
        })?;
    let (actual_mime, actual_ext) = match reader.format() {
        Some(ImageFormat::Png) => ("image/png".to_string(), "png"),
        Some(ImageFormat::Jpeg) => ("image/jpeg".to_string(), "jpg"),
        Some(ImageFormat::WebP) => ("image/webp".to_string(), "webp"),
        Some(ImageFormat::Gif) => ("image/gif".to_string(), "gif"),
        other => {
            return Err(AppError::InvalidInput(format!(
                "فرمت واقعی تصویر «{}» پشتیبانی نمی‌شود ({other:?}). فرمت‌های مجاز: PNG، JPEG، WebP و GIF.",
                input.file_name
            )));
        }
    };
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DECODE_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_DECODE_IMAGE_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_IMAGE_ALLOC_BYTES);
    reader.limits(limits);

    let mut decoder = reader.into_decoder().map_err(|_| {
        AppError::InvalidInput(format!(
            "تصویر «{}» نامعتبر یا خراب است یا ابعاد آن بیش از حد مجاز است.",
            input.file_name
        ))
    })?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|_| {
        AppError::InvalidInput(format!(
            "تصویر «{}» خراب است یا ابعاد آن بیش از حد مجاز (۱۶۳۸۴×۱۶۳۸۴) است.",
            input.file_name
        ))
    })?;

    let had_orientation_transform =
        actual_mime != "image/gif" && orientation != image::metadata::Orientation::NoTransforms;
    if had_orientation_transform {
        img.apply_orientation(orientation);
    }

    let (orig_w, orig_h) = img.dimensions();
    let needs_resize = actual_mime != "image/gif" && (orig_w > cap || orig_h > cap);
    let oversized_opaque_png = actual_mime == "image/png"
        && decoded.len() > OPAQUE_PNG_REENCODE_THRESHOLD_BYTES
        && is_image_opaque(&img);

    if needs_resize || oversized_opaque_png || had_orientation_transform {
        if needs_resize {
            img = img.resize(cap, cap, image::imageops::FilterType::Lanczos3);
        }
        let (norm_w, norm_h) = img.dimensions();
        let (out_mime, out_ext, out_bytes) = if oversized_opaque_png
            || actual_mime == "image/jpeg"
            || (actual_mime == "image/webp" && is_image_opaque(&img))
        {
            (
                "image/jpeg".to_string(),
                "jpg",
                encode_normalized_jpeg(&img, NORMALIZED_JPEG_QUALITY)?,
            )
        } else if actual_mime == "image/png" {
            let png_bytes = encode_normalized_png(&img)?;
            if png_bytes.len() > OPAQUE_PNG_REENCODE_THRESHOLD_BYTES && is_image_opaque(&img) {
                (
                    "image/jpeg".to_string(),
                    "jpg",
                    encode_normalized_jpeg(&img, NORMALIZED_JPEG_QUALITY)?,
                )
            } else {
                ("image/png".to_string(), "png", png_bytes)
            }
        } else {
            ("image/png".to_string(), "png", encode_normalized_png(&img)?)
        };

        let out_b64 = base64::engine::general_purpose::STANDARD.encode(&out_bytes);
        return Ok(DecodedImage {
            mime_type: out_mime,
            ext: out_ext,
            bytes: out_bytes,
            pure_b64: out_b64,
            file_name: input.file_name.clone(),
            width: Some(norm_w),
            height: Some(norm_h),
        });
    }

    Ok(DecodedImage {
        mime_type: actual_mime,
        ext: actual_ext,
        bytes: decoded,
        pure_b64: cleaned_b64,
        file_name: input.file_name.clone(),
        width: Some(orig_w),
        height: Some(orig_h),
    })
}

pub fn decode_image_attachment(input: &ImageAttachmentInput) -> Result<DecodedImage, AppError> {
    decode_image_attachment_with_cap(input, DEFAULT_MAX_IMAGE_DIMENSION)
}

fn decode_image_attachments_with_cap(
    inputs: &[ImageAttachmentInput],
    max_edge: u32,
) -> Result<Vec<DecodedImage>, AppError> {
    if inputs.len() > MAX_CHAT_IMAGES_PER_MESSAGE {
        return Err(AppError::InvalidInput(format!(
            "حداکثر {MAX_CHAT_IMAGES_PER_MESSAGE} تصویر می‌توان در هر پیام پیوست کرد."
        )));
    }
    let mut decoded = Vec::with_capacity(inputs.len());
    for inp in inputs {
        decoded.push(decode_image_attachment_with_cap(inp, max_edge)?);
    }
    Ok(decoded)
}

#[cfg(test)]
fn decode_image_attachments(
    inputs: &[ImageAttachmentInput],
) -> Result<Vec<DecodedImage>, AppError> {
    decode_image_attachments_with_cap(inputs, DEFAULT_MAX_IMAGE_DIMENSION)
}

fn persist_message_images_with_cache(
    paths: &AppPaths,
    db: &Database,
    message_id: &str,
    decoded_images: &[DecodedImage],
    cache: Option<&ImageBase64Cache>,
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
        let file_path = dest.to_string_lossy().to_string();

        if let Some(c) = cache {
            c.insert(
                file_path.clone(),
                img.mime_type.clone(),
                img.pure_b64.clone(),
            );
        }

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
            file_path,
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

#[cfg(test)]
fn persist_message_images(
    paths: &AppPaths,
    db: &Database,
    message_id: &str,
    decoded_images: &[DecodedImage],
) -> Result<Vec<MessageAttachment>, AppError> {
    persist_message_images_with_cache(paths, db, message_id, decoded_images, None)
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

fn collect_eligible_message_image_dimensions(
    paths: &AppPaths,
    attachments: &[MessageAttachment],
) -> Vec<(Option<u32>, Option<u32>)> {
    let base = paths.attachments_dir();
    attachments
        .iter()
        .filter(|att| is_eligible_image_attachment(&base, att))
        .map(|att| (att.width, att.height))
        .collect()
}

fn load_message_image_parts_with_cache(
    paths: &AppPaths,
    attachments: &[MessageAttachment],
    cache: Option<&ImageBase64Cache>,
) -> Vec<ChatImagePart> {
    let base = paths.attachments_dir();
    let mut parts = Vec::new();
    for att in attachments {
        if !is_eligible_image_attachment(&base, att) {
            if let Some(c) = cache {
                c.remove(&att.file_path);
            }
            continue;
        }
        if let Some(cached) = cache.and_then(|c| c.get(&att.file_path)) {
            parts.push(ChatImagePart {
                mime_type: cached.mime_type,
                base64_data: cached.base64_data,
                width: att.width,
                height: att.height,
            });
            continue;
        }
        let path = Path::new(&att.file_path);
        if let Ok(bytes) = std::fs::read(path) {
            if !bytes.is_empty() && bytes.len() <= MAX_CHAT_IMAGE_BYTES {
                let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
                if let Some(c) = cache {
                    c.insert(
                        att.file_path.clone(),
                        att.mime_type.clone(),
                        encoded.clone(),
                    );
                }
                parts.push(ChatImagePart {
                    mime_type: att.mime_type.clone(),
                    base64_data: encoded,
                    width: att.width,
                    height: att.height,
                });
            }
        }
    }
    parts
}

#[cfg(test)]
fn load_message_image_parts(
    paths: &AppPaths,
    attachments: &[MessageAttachment],
) -> Vec<ChatImagePart> {
    load_message_image_parts_with_cache(paths, attachments, None)
}

#[tauri::command]
pub async fn delete_conversation(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<(), AppError> {
    let db = Arc::clone(&state.db);
    let paths = state.paths.clone();
    let trim_anchors = Arc::clone(&state.trim_anchors);
    let image_cache = Arc::clone(&state.image_base64_cache);
    tokio::task::spawn_blocking(move || {
        let att_paths = db
            .list_attachment_paths_for_conversation(&conversation_id)
            .unwrap_or_default();
        db.delete_conversation(&conversation_id)?;
        trim_anchors.invalidate(&conversation_id);
        remove_attachment_files(&paths, Some(&image_cache), &att_paths);
        Ok(())
    })
    .await
    .map_err(|e| AppError::Database(format!("Delete conversation task failed: {e}")))?
}

#[tauri::command]
pub async fn clear_conversation_messages(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<(), AppError> {
    let db = Arc::clone(&state.db);
    let paths = state.paths.clone();
    let trim_anchors = Arc::clone(&state.trim_anchors);
    let image_cache = Arc::clone(&state.image_base64_cache);
    tokio::task::spawn_blocking(move || {
        let att_paths = db
            .list_attachment_paths_for_conversation(&conversation_id)
            .unwrap_or_default();
        db.clear_conversation_messages(&conversation_id)?;
        trim_anchors.invalidate(&conversation_id);
        remove_attachment_files(&paths, Some(&image_cache), &att_paths);
        Ok(())
    })
    .await
    .map_err(|e| AppError::Database(format!("Clear conversation messages task failed: {e}")))?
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
pub async fn get_conversation_messages(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<Vec<Message>, AppError> {
    state
        .db
        .run_blocking(move |db| db.get_active_branch_messages(&conversation_id))
        .await
}

#[tauri::command]
pub async fn switch_message_branch(
    state: State<'_, AppState>,
    conversation_id: String,
    target_message_id: String,
) -> Result<Vec<Message>, AppError> {
    let cid = conversation_id.clone();
    let msgs = state
        .db
        .run_blocking(move |db| db.switch_branch(&cid, &target_message_id))
        .await?;
    state.trim_anchors.invalidate(&conversation_id);
    Ok(msgs)
}

#[tauri::command]
pub async fn toggle_star_message(
    state: State<'_, AppState>,
    message_id: String,
    starred: bool,
) -> Result<(), AppError> {
    state
        .db
        .run_blocking(move |db| db.toggle_star_message(&message_id, starred))
        .await
}

#[tauri::command]
pub async fn edit_message_content(
    state: State<'_, AppState>,
    message_id: String,
    content: String,
) -> Result<Message, AppError> {
    let msg = state
        .db
        .run_blocking(move |db| db.update_message_content(&message_id, &content, true, None, None))
        .await?;
    state.trim_anchors.invalidate(&msg.conversation_id);
    Ok(msg)
}

#[tauri::command]
pub async fn delete_message(
    state: State<'_, AppState>,
    message_id: String,
) -> Result<(), AppError> {
    let db = Arc::clone(&state.db);
    let paths = state.paths.clone();
    let trim_anchors = Arc::clone(&state.trim_anchors);
    let image_cache = Arc::clone(&state.image_base64_cache);
    tokio::task::spawn_blocking(move || {
        let conv_id = db.get_message_conversation_id(&message_id).ok().flatten();
        let att_paths = db
            .list_attachment_paths_for_message(&message_id)
            .unwrap_or_default();
        db.delete_message(&message_id)?;
        if let Some(cid) = conv_id {
            trim_anchors.invalidate(&cid);
        }
        remove_attachment_files(&paths, Some(&image_cache), &att_paths);
        Ok(())
    })
    .await
    .map_err(|e| AppError::Database(format!("Delete message task failed: {e}")))?
}

#[tauri::command]
pub async fn read_message_attachment_data_url(
    state: State<'_, AppState>,
    attachment_id: String,
) -> Result<String, AppError> {
    let base = state.paths.attachments_dir();
    let image_cache = Arc::clone(&state.image_base64_cache);
    state
        .db
        .run_blocking(move |db| {
            let att = db
                .get_message_attachment(&attachment_id)?
                .ok_or_else(|| AppError::InvalidInput("پیوست مورد نظر یافت نشد.".into()))?;
            let path = PathBuf::from(&att.file_path);
            if !path.starts_with(&base) || !path.is_file() {
                image_cache.remove(&att.file_path);
                return Err(AppError::Io("فایل تصویر پیوست روی دیسک یافت نشد.".into()));
            }
            if let Some(cached) = image_cache.get(&att.file_path) {
                return Ok(format!(
                    "data:{};base64,{}",
                    cached.mime_type, cached.base64_data
                ));
            }
            let bytes = std::fs::read(&path)?;
            let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
            image_cache.insert(att.file_path, att.mime_type.clone(), encoded.clone());
            Ok(format!("data:{};base64,{}", att.mime_type, encoded))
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

#[inline]
fn is_persian_char(ch: char) -> bool {
    ('\u{0600}'..='\u{06FF}').contains(&ch)
        || ('\u{0750}'..='\u{077F}').contains(&ch)
        || ('\u{FB50}'..='\u{FDFF}').contains(&ch)
        || ('\u{FE70}'..='\u{FEFF}').contains(&ch)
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
        if is_persian_char(ch) {
            persian_chars += 1;
        } else {
            other_chars += 1;
        }
    }
    let p_tok = (persian_chars * 10).div_ceil(19);
    let o_tok = (other_chars * 10).div_ceil(36);
    (p_tok + o_tok).max(1)
}

/// Estimates vision token cost for a single image using a 28px patch grid
/// (`ceil(width / 28) * ceil(height / 28) + framing_overhead`), falling back
/// to a conservative default when dimensions are absent or zero.
#[inline]
pub fn estimate_vision_image_tokens(width: Option<u32>, height: Option<u32>) -> usize {
    match (width, height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => {
            let patches_w = (w as usize).div_ceil(VISION_PATCH_SIZE);
            let patches_h = (h as usize).div_ceil(VISION_PATCH_SIZE);
            patches_w
                .saturating_mul(patches_h)
                .saturating_add(VISION_IMAGE_FRAMING_TOKENS)
        }
        _ => DEFAULT_VISION_TOKENS_PER_IMAGE,
    }
}

#[inline]
pub fn estimate_turn_tokens(
    content: &str,
    image_dimensions: &[(Option<u32>, Option<u32>)],
) -> usize {
    let vision_tokens: usize = image_dimensions
        .iter()
        .map(|&(w, h)| estimate_vision_image_tokens(w, h))
        .fold(0usize, usize::saturating_add);
    estimate_persian_tokens(content)
        .saturating_add(vision_tokens)
        .saturating_add(4)
}

#[inline]
fn estimate_payload_message_tokens(msg: &ChatMessagePayload) -> usize {
    let dims: Vec<(Option<u32>, Option<u32>)> = msg
        .images
        .iter()
        .map(|img| (img.width, img.height))
        .collect();
    estimate_turn_tokens(&msg.content, &dims)
}

/// Pre-flight check ensuring that a token estimate fits inside `ctx_limit`.
pub fn validate_prompt_fits_context(
    estimated_tokens: usize,
    ctx_limit: usize,
) -> Result<(), AppError> {
    if ctx_limit > 0 && estimated_tokens >= ctx_limit {
        return Err(AppError::ContextLengthExceeded {
            prompt_tokens: estimated_tokens,
            ctx_limit,
        });
    }
    Ok(())
}

/// Pre-flight guard executed strictly *before* inserting a user message or persisting
/// image attachments into SQLite:
/// - Never hard-blocks remote providers (`is_remote == true`), which support 128K–1M contexts.
/// - For local models, rejects only when **text tokens alone** already meet or exceed `ctx_limit`,
///   avoiding false rejects on valid single `1280×1280` images on 2K/4K windows or Gemma 3's
///   fixed 256-token vision encoding (where `llama-server` enforces exact tokenizer/mmproj limits)
///   and preventing orphaned SQLite rows on failure.
pub fn validate_preflight_turn_before_persist(
    is_remote: bool,
    content_trimmed: &str,
    ctx_limit: usize,
) -> Result<(), AppError> {
    if is_remote {
        return Ok(());
    }
    let text_only_tokens = estimate_turn_tokens(content_trimmed, &[]);
    validate_prompt_fits_context(text_only_tokens, ctx_limit)
}

#[inline]
fn prompt_token_budget(ctx_limit: usize, max_tokens: Option<u32>) -> usize {
    let reserve = max_tokens
        .filter(|&v| v > 0)
        .map(|v| (v as usize).min(ctx_limit / 2))
        .unwrap_or_else(|| (ctx_limit / 4).clamp(256, 1024));
    ctx_limit.saturating_sub(reserve).max(512)
}

#[inline]
fn format_mcp_tool_result_message(tool_qualified_name: &str, is_error: bool, body: &str) -> String {
    format!(
        "<tool_result name=\"{tool_qualified_name}\" error=\"{is_error}\">\n{body}\n</tool_result>\nNow answer the user concisely based on this tool result."
    )
}

/// Truncates `text` on a valid UTF-8 character boundary so that the returned text
/// fits within both `max_chars` characters and `max_tokens` estimated tokens
/// (using `estimate_persian_tokens`), appending `MCP_TOOL_RESULT_TRUNCATION_MARKER`
/// whenever clipped.
fn truncate_text_to_token_and_char_budget(
    text: &str,
    max_chars: usize,
    max_tokens: usize,
) -> (String, bool) {
    if text.is_empty() {
        return (String::new(), false);
    }

    let mut total_chars = 0usize;
    let mut total_persian = 0usize;
    let mut total_other = 0usize;
    for ch in text.chars() {
        total_chars += 1;
        if is_persian_char(ch) {
            total_persian += 1;
        } else {
            total_other += 1;
        }
    }
    let total_tokens = ((total_persian * 10).div_ceil(19) + (total_other * 10).div_ceil(36)).max(1);
    if total_chars <= max_chars && total_tokens <= max_tokens {
        return (text.to_string(), false);
    }

    let marker = MCP_TOOL_RESULT_TRUNCATION_MARKER;
    let mut marker_chars = 0usize;
    let mut marker_persian = 0usize;
    let mut marker_other = 0usize;
    for ch in marker.chars() {
        marker_chars += 1;
        if is_persian_char(ch) {
            marker_persian += 1;
        } else {
            marker_other += 1;
        }
    }
    let marker_tokens =
        ((marker_persian * 10).div_ceil(19) + (marker_other * 10).div_ceil(36)).max(1);

    if max_chars < marker_chars || max_tokens < marker_tokens {
        return (String::new(), true);
    }

    let mut end_byte = 0usize;
    let mut prefix_persian = 0usize;
    let mut prefix_other = 0usize;
    for (prefix_chars, (byte_idx, ch)) in text.char_indices().enumerate() {
        let next_chars = prefix_chars + 1 + marker_chars;
        if next_chars > max_chars {
            break;
        }
        let next_persian = prefix_persian + usize::from(is_persian_char(ch));
        let next_other = prefix_other + usize::from(!is_persian_char(ch));
        let next_tokens = (((next_persian + marker_persian) * 10).div_ceil(19)
            + ((next_other + marker_other) * 10).div_ceil(36))
        .max(1);
        if next_tokens > max_tokens {
            break;
        }
        prefix_persian = next_persian;
        prefix_other = next_other;
        end_byte = byte_idx + ch.len_utf8();
    }

    let mut out = String::with_capacity(end_byte + marker.len());
    out.push_str(&text[..end_byte]);
    out.push_str(marker);
    (out, true)
}

/// Compacts the body of an earlier `<tool_result>` message in the active tool chain,
/// returning the number of estimated tokens reclaimed.
fn compact_tool_result_message(msg: &mut ChatMessagePayload, max_body_tokens: usize) -> usize {
    if msg.role != "user" || !msg.content.starts_with("<tool_result ") {
        return 0;
    }
    let Some(open_end) = msg.content.find(">\n") else {
        return 0;
    };
    let body_start = open_end + 2;
    let Some(close_rel) = msg.content[body_start..].rfind("\n</tool_result>") else {
        return 0;
    };
    let body_end = body_start + close_rel;

    let old_tokens = estimate_payload_message_tokens(msg);
    let (compacted_body, truncated) = truncate_text_to_token_and_char_budget(
        &msg.content[body_start..body_end],
        MAX_MCP_TOOL_RESULT_CHARS,
        max_body_tokens,
    );
    if !truncated {
        return 0;
    }

    let mut rebuilt =
        String::with_capacity(body_start + compacted_body.len() + (msg.content.len() - body_end));
    rebuilt.push_str(&msg.content[..body_start]);
    rebuilt.push_str(&compacted_body);
    rebuilt.push_str(&msg.content[body_end..]);
    let img_dims: Vec<(Option<u32>, Option<u32>)> = msg
        .images
        .iter()
        .map(|img| (img.width, img.height))
        .collect();
    let new_tokens = estimate_turn_tokens(&rebuilt, &img_dims);
    if new_tokens >= old_tokens {
        return 0;
    }

    msg.content = rebuilt;
    old_tokens - new_tokens
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ToolTurnAppendResult {
    dropped_messages: usize,
    estimated_tokens: usize,
    tool_result_truncated: bool,
}

/// Appends the assistant's tool-call turn and the formatted `<tool_result>` user turn
/// while keeping the running prompt within `prompt_token_budget(ctx_limit, max_tokens)`:
/// 1. Evicts oldest pre-turn history messages (in `(user, assistant)` pairs when possible),
///    preserving the leading `system` prompt and the active tool chain (`*active_turn_start_idx..`).
/// 2. Compacts earlier `<tool_result>` bodies in the active chain when fixed prompt tokens
///    leave minimal space for the latest tool result.
/// 3. Truncates the latest `<tool_result>` payload on valid UTF-8 boundaries within both the
///    6,000-character ceiling and remaining token budget (using a small safe floor when fixed
///    prompt tokens consume nearly the entire window).
#[allow(clippy::too_many_arguments)]
fn append_mcp_tool_turn_within_budget(
    messages: &mut Vec<ChatMessagePayload>,
    active_turn_start_idx: &mut usize,
    turn_text: String,
    tool_qualified_name: &str,
    is_error: bool,
    output_text: &str,
    ctx_limit: usize,
    max_tokens: Option<u32>,
) -> ToolTurnAppendResult {
    let cleaned_turn_text = strip_thinking_blocks(&turn_text);
    let stored_turn_text = if cleaned_turn_text.trim().is_empty() {
        turn_text
    } else {
        cleaned_turn_text
    };
    messages.push(ChatMessagePayload {
        role: "assistant".to_string(),
        content: stored_turn_text,
        images: Vec::new(),
    });

    if ctx_limit == 0 {
        let (capped_body, tool_result_truncated) = truncate_text_to_token_and_char_budget(
            output_text,
            MAX_MCP_TOOL_RESULT_CHARS,
            usize::MAX,
        );
        let tool_msg = format_mcp_tool_result_message(tool_qualified_name, is_error, &capped_body);
        messages.push(ChatMessagePayload {
            role: "user".to_string(),
            content: tool_msg,
            images: Vec::new(),
        });
        let estimated_tokens = messages.iter().map(estimate_payload_message_tokens).sum();
        return ToolTurnAppendResult {
            dropped_messages: 0,
            estimated_tokens,
            tool_result_truncated,
        };
    }

    let budget = prompt_token_budget(ctx_limit, max_tokens);
    let (char_capped_body, char_capped) =
        truncate_text_to_token_and_char_budget(output_text, MAX_MCP_TOOL_RESULT_CHARS, usize::MAX);
    let full_tool_msg =
        format_mcp_tool_result_message(tool_qualified_name, is_error, &char_capped_body);
    let full_tool_msg_tokens = estimate_turn_tokens(&full_tool_msg, &[]);
    let wrapper_tokens = estimate_turn_tokens(
        &format_mcp_tool_result_message(tool_qualified_name, is_error, ""),
        &[],
    );

    let msg_tokens: Vec<usize> = messages
        .iter()
        .map(estimate_payload_message_tokens)
        .collect();
    let mut current_tokens: usize = msg_tokens.iter().sum();

    let first_is_system = messages.first().is_some_and(|m| m.role == "system");
    let drop_idx = if first_is_system { 1 } else { 0 };
    *active_turn_start_idx = (*active_turn_start_idx).clamp(drop_idx, messages.len());

    // 1. Evict oldest pre-turn history messages (in (user, assistant) pairs when possible)
    let mut evict_end = drop_idx;
    while current_tokens + full_tool_msg_tokens > budget && evict_end < *active_turn_start_idx {
        if messages[evict_end].role == "user"
            && evict_end + 1 < *active_turn_start_idx
            && messages[evict_end + 1].role == "assistant"
        {
            current_tokens =
                current_tokens.saturating_sub(msg_tokens[evict_end] + msg_tokens[evict_end + 1]);
            evict_end += 2;
        } else {
            current_tokens = current_tokens.saturating_sub(msg_tokens[evict_end]);
            evict_end += 1;
        }
    }
    let dropped_messages = evict_end - drop_idx;
    if dropped_messages > 0 {
        messages.drain(drop_idx..evict_end);
        *active_turn_start_idx -= dropped_messages;
    }

    // 2. If fixed prompt tokens + earlier tool results leave minimal space for the latest
    //    <tool_result>, compact earlier <tool_result> bodies in the active chain before
    //    truncating the latest payload.
    let min_latest_total =
        full_tool_msg_tokens.min(wrapper_tokens + MIN_MCP_TOOL_RESULT_BODY_TOKENS);
    for compact_cap in [
        COMPACTED_PRIOR_TOOL_RESULT_TOKENS,
        TIGHT_COMPACTED_PRIOR_TOOL_RESULT_TOKENS,
    ] {
        if current_tokens + min_latest_total <= budget {
            break;
        }
        for msg in &mut messages[*active_turn_start_idx..] {
            if current_tokens + min_latest_total <= budget {
                break;
            }
            let saved = compact_tool_result_message(msg, compact_cap);
            current_tokens = current_tokens.saturating_sub(saved);
        }
    }

    // 3. Dynamically cap the latest <tool_result> body to the remaining token budget
    //    (with a small safe floor capped against remaining `ctx_limit` headroom so tight
    //    2K/4K windows never exceed `ctx_limit`).
    let (tool_msg, tool_result_truncated) = if current_tokens + full_tool_msg_tokens <= budget {
        (full_tool_msg, char_capped)
    } else {
        let remaining_for_latest = budget.saturating_sub(current_tokens);
        let ctx_headroom = ctx_limit
            .saturating_sub(current_tokens)
            .saturating_sub(wrapper_tokens);
        let effective_floor = MIN_MCP_TOOL_RESULT_BODY_TOKENS.min(ctx_headroom);
        let max_body_tokens = remaining_for_latest
            .saturating_sub(wrapper_tokens)
            .max(effective_floor);
        let (truncated_body, truncated) = truncate_text_to_token_and_char_budget(
            output_text,
            MAX_MCP_TOOL_RESULT_CHARS,
            max_body_tokens,
        );
        (
            format_mcp_tool_result_message(tool_qualified_name, is_error, &truncated_body),
            truncated,
        )
    };

    current_tokens += estimate_turn_tokens(&tool_msg, &[]);
    messages.push(ChatMessagePayload {
        role: "user".to_string(),
        content: tool_msg,
        images: Vec::new(),
    });

    ToolTurnAppendResult {
        dropped_messages,
        estimated_tokens: current_tokens,
        tool_result_truncated,
    }
}

#[cfg(test)]
#[inline]
fn estimate_message_tokens(msg: &ChatMessagePayload) -> usize {
    estimate_payload_message_tokens(msg)
}

/// Deterministic 64-bit FNV-1a hash of the static system prompt (override, profile,
/// Mode A inline knowledge grounding, or MCP tools) so changes invalidate the trim anchor
/// while per-turn dynamic grounding on the latest user turn does not.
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

fn trim_items_with_hysteresis<T, FRole, FContent, FImageDims>(
    items: Vec<T>,
    ctx_limit: usize,
    max_tokens: Option<u32>,
    pinned_start_idx: Option<usize>,
    role_of: FRole,
    content_of: FContent,
    image_dimensions_of: FImageDims,
) -> HysteresisTrimResult<T>
where
    FRole: Fn(&T) -> &str,
    FContent: Fn(&T) -> &str,
    FImageDims: Fn(&T) -> Vec<(Option<u32>, Option<u32>)>,
{
    let item_tokens: Vec<usize> = items
        .iter()
        .map(|m| {
            let dims = image_dimensions_of(m);
            estimate_turn_tokens(content_of(m), &dims)
        })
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

    let budget = prompt_token_budget(ctx_limit, max_tokens);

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
        |m| m.images.iter().map(|img| (img.width, img.height)).collect(),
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
    image_dimensions: Vec<(Option<u32>, Option<u32>)>,
    image_source: PromptImageSource<'a>,
}

/// Routes local knowledge grounding into either the static `system_prompt` (Mode A `full`,
/// which stays fixed at message index 0 for KV-cache prefix reuse) or per-turn
/// `dynamic_grounding` (Mode B `bm25` and Mode C `outline`, which attach to the latest user turn).
fn route_knowledge_grounding(
    grounding: crate::knowledge::KnowledgeGroundingContext,
    system_prompt: &mut String,
    dynamic_grounding: &mut String,
    knowledge_citations: &mut Vec<crate::knowledge::KnowledgeCitation>,
) {
    if grounding.mode == "full" {
        system_prompt.push_str(&grounding.prompt_block);
    } else {
        dynamic_grounding.push_str(&grounding.prompt_block);
    }
    knowledge_citations.extend(grounding.citations);
}

/// Appends per-turn dynamic grounding blocks onto the active user turn's in-memory content
/// without mutating persisted SQLite messages or dropping image parts on image-only turns.
fn attach_dynamic_grounding_to_user_content(content: &mut String, dynamic_grounding: &str) {
    let trimmed_grounding = dynamic_grounding.trim();
    if trimmed_grounding.is_empty() {
        return;
    }
    if content.trim().is_empty() {
        *content = trimmed_grounding.to_string();
    } else {
        content.push_str("\n\n");
        content.push_str(trimmed_grounding);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_prompt_messages_with_hysteresis_and_loader<F, P>(
    paths: &AppPaths,
    system_prompt: String,
    dynamic_grounding: Option<&str>,
    branch_for_prompt: &[Message],
    assistant_parent_id: Option<&str>,
    include_images: bool,
    newly_sent_user_images: Option<(&str, &[DecodedImage])>,
    ctx_limit: usize,
    max_tokens: Option<u32>,
    turn_scoped_user_prefix: Option<&str>,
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
        image_dimensions: Vec::new(),
        image_source: PromptImageSource::None,
    });
    raw_prompt_message_ids.push(None);

    for msg in branch_for_prompt {
        let cleaned = if msg.role == "assistant" {
            strip_thinking_blocks(&msg.content)
        } else {
            msg.content.clone()
        };

        let (image_dimensions, image_source) = if include_images {
            if let Some((new_user_id, decoded)) = newly_sent_user_images {
                if msg.id == new_user_id && !decoded.is_empty() {
                    (
                        decoded.iter().map(|img| (img.width, img.height)).collect(),
                        PromptImageSource::InMemory(decoded),
                    )
                } else if !msg.attachments.is_empty() {
                    (
                        collect_eligible_message_image_dimensions(paths, &msg.attachments),
                        PromptImageSource::Attachments(&msg.attachments),
                    )
                } else {
                    (Vec::new(), PromptImageSource::None)
                }
            } else if !msg.attachments.is_empty() {
                (
                    collect_eligible_message_image_dimensions(paths, &msg.attachments),
                    PromptImageSource::Attachments(&msg.attachments),
                )
            } else {
                (Vec::new(), PromptImageSource::None)
            }
        } else {
            (Vec::new(), PromptImageSource::None)
        };

        if !cleaned.trim().is_empty() || !image_dimensions.is_empty() {
            candidates.push(PromptTurnCandidate {
                role: msg.role.clone(),
                content: cleaned,
                image_dimensions,
                image_source,
            });
            raw_prompt_message_ids.push(Some(msg.id.clone()));
        }

        if assistant_parent_id == Some(msg.id.as_str()) {
            break;
        }
    }

    // Attach optional turn-scoped reference context (e.g., on-demand FYBY help in compact mode)
    // and dynamic per-turn grounding to the ephemeral latest user turn ONLY so message 0 stays
    // byte-identical for KV-cache reuse.
    if let Some(prefix) = turn_scoped_user_prefix.filter(|s| !s.trim().is_empty()) {
        if let Some(last_candidate) = candidates.last_mut().filter(|c| c.role == "user") {
            last_candidate.content = if last_candidate.content.trim().is_empty() {
                prefix.to_string()
            } else {
                format!("{prefix}\n\n{}", last_candidate.content)
            };
        }
    }
    if let Some(grounding) = dynamic_grounding.filter(|g| !g.trim().is_empty()) {
        if let Some(latest_user) = candidates.last_mut().filter(|c| c.role == "user") {
            attach_dynamic_grounding_to_user_content(&mut latest_user.content, grounding);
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
        |c| c.image_dimensions.clone(),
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
                    width: img.width,
                    height: img.height,
                })
                .collect(),
            PromptImageSource::Attachments(atts) if !turn.image_dimensions.is_empty() => {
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
        None,
        branch_for_prompt,
        assistant_parent_id,
        include_images,
        newly_sent_user_images,
        ctx_limit,
        max_tokens,
        None,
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

/// Context-aware variant of `resolve_generation_params` that selects compact FYBY preambles
/// when `ctx_limit <= 4096` for local models and always preserves full preambles when
/// `ctx_limit > 4096` or when `request.remote_provider.is_some()`.
pub fn resolve_generation_params_for_ctx(
    conv: &Conversation,
    profile: Option<&ModelProfile>,
    request: &SendMessageRequest,
    ctx_limit: usize,
) -> (String, f32, f32, f32, Option<u32>) {
    let locale = request.locale.as_deref().unwrap_or("fa");
    let preamble_ctx = if request.remote_provider.is_some() {
        usize::MAX
    } else {
        ctx_limit
    };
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
        .unwrap_or_else(|| {
            default_system_prompt_for_locale_and_ctx(locale, preamble_ctx).to_string()
        });

    let system_prompt =
        ensure_fyby_identity_in_system_prompt_for_ctx(&base_prompt, locale, preamble_ctx);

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
    resolve_generation_params_for_ctx(conv, profile, request, usize::MAX)
}

/// Resolves the safe context budget for local sidecar inference so
/// knowledge grounding, hysteresis trimming, and `TrimAnchor` invalidation all stay
/// within the unified KV buffer.
///
/// Solo desktop requests (`concurrent_active == false`) retain 100% of `ctx_size`
/// under `--kv-unified`; concurrent API+chat / multi-client requests split `ctx_size`
/// across `effective_parallel_slots()`.
pub(crate) fn resolve_local_ctx_limit(
    active_cfg: &crate::sidecar::SidecarLaunchConfig,
    concurrent_active: bool,
) -> usize {
    active_cfg.effective_ctx_size_for_request(concurrent_active) as usize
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
        let concurrent_active =
            state.api_server.is_running().await || state.sidecar.slot_limiter().in_flight() > 0;
        (
            Some(resolve_local_ctx_limit(&active_cfg, concurrent_active)),
            mmproj_active,
            Some(model_key),
        )
    } else {
        (None, true, None)
    };

    // Validate, decode, and normalize incoming image payloads once upfront off the async runtime
    // before mutating SQLite.
    let active_max_image_dim =
        resolve_max_image_dimension(request.max_image_dimension, local_ctx_size.unwrap_or(16384));
    let decoded_images = if !request.regenerate && !request.images.is_empty() {
        let raw_images = std::mem::take(&mut request.images);
        tokio::task::spawn_blocking(move || {
            decode_image_attachments_with_cap(&raw_images, active_max_image_dim)
        })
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
    let pre_stream_image_cache = Arc::clone(&state.image_base64_cache);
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
        mut dynamic_grounding,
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

                let ctx_limit = if pre_stream_req.remote_provider.is_some() {
                    16384
                } else {
                    local_ctx_size
                        .or_else(|| profile.as_ref().map(|p| p.ctx_size as usize))
                        .unwrap_or(16384)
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
                        validate_preflight_turn_before_persist(
                            pre_stream_req.remote_provider.is_some(),
                            content_trimmed,
                            ctx_limit,
                        )?;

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
                            let persisted = persist_message_images_with_cache(
                                &pre_stream_paths,
                                db,
                                &user_msg.id,
                                &decoded_images,
                                Some(&pre_stream_image_cache),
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
                    resolve_generation_params_for_ctx(
                        &pre_stream_conv,
                        profile.as_ref(),
                        &pre_stream_req,
                        ctx_limit,
                    );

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

                let mut dynamic_grounding = String::new();
                let mut knowledge_citations = Vec::new();
                let ephemeral_col_id = db
                    .get_ephemeral_collection_id_for_conversation(&pre_stream_req.conversation_id)
                    .ok()
                    .flatten();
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
                        route_knowledge_grounding(
                            grounding,
                            &mut system_prompt,
                            &mut dynamic_grounding,
                            &mut knowledge_citations,
                        );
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
                            route_knowledge_grounding(
                                grounding,
                                &mut system_prompt,
                                &mut dynamic_grounding,
                                &mut knowledge_citations,
                            );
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
                    dynamic_grounding,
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
                dynamic_grounding.push_str(&web_block);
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

    let on_demand_help_snippet =
        if request.remote_provider.is_none() && should_use_compact_preamble(ctx_limit) {
            let locale = request.locale.as_deref().unwrap_or("fa");
            build_on_demand_fyby_help_snippet(&active_query, locale)
        } else {
            None
        };

    // Batch lazy post-trim image loading, hysteresis context trimming, trim-anchor tracking,
    // and assistant placeholder creation into a single blocking task.
    let prompt_paths = state.paths.clone();
    let prompt_image_cache = Arc::clone(&state.image_base64_cache);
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

            let dynamic_grounding_opt =
                (!dynamic_grounding.trim().is_empty()).then_some(dynamic_grounding.as_str());

            let (
                prompt_messages,
                dropped_messages,
                estimated_tokens,
                first_kept_post_system_idx,
                raw_prompt_message_ids,
            ) = build_prompt_messages_with_hysteresis_and_loader(
                &prompt_paths,
                system_prompt,
                dynamic_grounding_opt,
                &branch_for_prompt,
                assistant_parent_id.as_deref(),
                include_images,
                newly_sent_user_images,
                ctx_limit,
                max_tokens,
                on_demand_help_snippet.as_deref(),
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
                |p, atts| load_message_image_parts_with_cache(p, atts, Some(&prompt_image_cache)),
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
        let mut active_turn_start_idx = running_req.messages.len().saturating_sub(1);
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

                            // Feed tool observation back into follow-up LLM turn within ctx_limit budget
                            let trim_res = append_mcp_tool_turn_within_budget(
                                &mut running_req.messages,
                                &mut active_turn_start_idx,
                                turn_text,
                                &tool_spec.qualified_name,
                                is_error,
                                &output_text,
                                ctx_limit,
                                running_req.max_tokens,
                            );
                            if trim_res.tool_result_truncated {
                                tracing::debug!(
                                    tool = %tool_spec.qualified_name,
                                    estimated_tokens = trim_res.estimated_tokens,
                                    ctx_limit,
                                    "Truncated MCP tool result to fit follow-up prompt token budget"
                                );
                            }
                            if trim_res.dropped_messages > 0 {
                                let _ = on_event.send(ChatStreamEvent::ContextTrimmed {
                                    conversation_id: conv_id.clone(),
                                    dropped_messages: trim_res.dropped_messages,
                                    estimated_tokens: trim_res.estimated_tokens,
                                    ctx_limit,
                                });
                            }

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
            max_image_dimension: None,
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
    fn mcp_tool_loop_caps_single_turn_4k_persian_overflow() {
        let ctx_limit = 4096;
        let budget = prompt_token_budget(ctx_limit, None);
        assert_eq!(budget, 3072);

        let mut messages = vec![
            ChatMessagePayload {
                role: "system".into(),
                content: "تو فای بای هستی و به ابزارهای MCP دسترسی داری.".into(),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "user".into(),
                content: "متن کامل گزارش فارسی را بخوان و خلاصه کن.".into(),
                images: Vec::new(),
            },
        ];
        let mut active_turn_start_idx = messages.len() - 1;
        // 6,000+ Persian characters (~3,200+ tokens on its own)
        let persian_output =
            "گزارش تحلیلی فارسی درباره عملکرد سیستم محلی و حافظه متنی. ".repeat(120);
        assert!(persian_output.chars().count() > MAX_MCP_TOOL_RESULT_CHARS);

        let res = append_mcp_tool_turn_within_budget(
            &mut messages,
            &mut active_turn_start_idx,
            "<tool_call>{\"name\":\"fs__read\",\"arguments\":{}}</tool_call>".into(),
            "fs__read",
            false,
            &persian_output,
            ctx_limit,
            None,
        );

        let actual_tokens: usize = messages.iter().map(estimate_message_tokens).sum();
        assert_eq!(res.estimated_tokens, actual_tokens);
        assert!(
            actual_tokens <= budget,
            "expected follow-up prompt ({actual_tokens}) <= budget ({budget})"
        );
        assert!(res.tool_result_truncated);
        assert_eq!(res.dropped_messages, 0);
        assert_eq!(messages.len(), 4);
        assert!(messages
            .last()
            .unwrap()
            .content
            .contains(MCP_TOOL_RESULT_TRUNCATION_MARKER));
    }

    #[test]
    fn mcp_tool_loop_stays_within_budget_across_three_turns_on_4k_and_8k_windows() {
        for ctx_limit in [4096usize, 8192usize] {
            let budget = prompt_token_budget(ctx_limit, None);
            let mut messages = vec![
                ChatMessagePayload {
                    role: "system".into(),
                    content: "تو فای بای هستی. فهرست ابزارهای متصل در دسترس است.".into(),
                    images: Vec::new(),
                },
                ChatMessagePayload {
                    role: "user".into(),
                    content: "سه پرونده فارسی را بررسی کن و مقایسه بنویس.".into(),
                    images: Vec::new(),
                },
            ];
            let mut active_turn_start_idx = messages.len() - 1;
            let persian_output =
                "نتیجه ابزار فارسی شامل جزئیات فراوان و متن پیوسته برای آزمون بودجه توکن است. "
                    .repeat(90);

            for step in 1..=3 {
                let res = append_mcp_tool_turn_within_budget(
                    &mut messages,
                    &mut active_turn_start_idx,
                    format!(
                        "<tool_call>{{\"name\":\"docs__read_{step}\",\"arguments\":{{\"id\":{step}}}}}</tool_call>"
                    ),
                    &format!("docs__read_{step}"),
                    false,
                    &persian_output,
                    ctx_limit,
                    None,
                );
                let actual_tokens: usize = messages.iter().map(estimate_message_tokens).sum();
                assert_eq!(res.estimated_tokens, actual_tokens);
                assert!(
                    actual_tokens <= budget,
                    "ctx_limit={ctx_limit} step={step}: actual_tokens ({actual_tokens}) exceeded budget ({budget})"
                );
            }

            // System prompt + triggering user turn + 3*(assistant + tool_result) = 8 messages
            assert_eq!(messages.len(), 8);
            assert_eq!(messages[0].role, "system");
            assert_eq!(
                messages[active_turn_start_idx].content,
                "سه پرونده فارسی را بررسی کن و مقایسه بنویس."
            );
        }
    }

    #[test]
    fn mcp_tool_loop_evicts_pre_turn_history_pairs_and_preserves_active_chain() {
        let ctx_limit = 4096;
        let budget = prompt_token_budget(ctx_limit, None);
        let old_chunk =
            "پیام قدیمی فارسی برای پر کردن تاریخچه گفتگو پیش از فراخوانی ابزار. ".repeat(25);

        let mut messages = vec![
            ChatMessagePayload {
                role: "system".into(),
                content: "تو فای بای هستی.".into(),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "user".into(),
                content: format!("قدیمی ۱: {old_chunk}"),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "assistant".into(),
                content: format!("پاسخ قدیمی ۱: {old_chunk}"),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "user".into(),
                content: format!("قدیمی ۲: {old_chunk}"),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "assistant".into(),
                content: format!("پاسخ قدیمی ۲: {old_chunk}"),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "user".into(),
                content: "سوال فعال کاربر برای اجرای ابزار".into(),
                images: Vec::new(),
            },
        ];
        let mut active_turn_start_idx = messages.len() - 1;
        let medium_output = "خروجی ابزار فارسی برای مرحله اول. ".repeat(45);

        let res = append_mcp_tool_turn_within_budget(
            &mut messages,
            &mut active_turn_start_idx,
            "<tool_call>{\"name\":\"search__query\",\"arguments\":{}}</tool_call>".into(),
            "search__query",
            false,
            &medium_output,
            ctx_limit,
            None,
        );

        let actual_tokens: usize = messages.iter().map(estimate_message_tokens).sum();
        assert_eq!(res.estimated_tokens, actual_tokens);
        assert!(actual_tokens <= budget);
        assert!(
            res.dropped_messages >= 2 && res.dropped_messages % 2 == 0,
            "expected pre-turn history to be evicted in (user, assistant) pairs, dropped={}",
            res.dropped_messages
        );
        assert_eq!(messages[0].role, "system");
        assert_eq!(
            messages[active_turn_start_idx].content,
            "سوال فعال کاربر برای اجرای ابزار"
        );
        assert_eq!(messages[active_turn_start_idx + 1].role, "assistant");
        assert!(messages[active_turn_start_idx + 2]
            .content
            .starts_with("<tool_result name=\"search__query\""));
    }

    #[test]
    fn mcp_tool_loop_handles_2k_window_utf8_truncation_and_prior_compaction() {
        let ctx_limit = 2048;
        let budget = prompt_token_budget(ctx_limit, None);
        assert_eq!(budget, 1536);

        // Simulate a large system prompt with many MCP tool schemas on a 2K window
        let heavy_system_prompt = format!(
            "تو فای بای هستی.\n{}",
            "Tool schema description for local MCP integration with JSON parameters. ".repeat(55)
        );
        let mut messages = vec![
            ChatMessagePayload {
                role: "system".into(),
                content: heavy_system_prompt,
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "user".into(),
                content: "متن‌های فارسی با نیم‌فاصله و ایموجی را پردازش کن.".into(),
                images: Vec::new(),
            },
        ];
        let mut active_turn_start_idx = messages.len() - 1;
        // Mix multi-byte Persian, ZWNJ (\u{200C}), and 4-byte emoji to exercise UTF-8 slicing
        let utf8_output = "می\u{200C}خواهم گزارش‌های فارسی را بررسی کنم 🚀✨ ".repeat(80);

        let res1 = append_mcp_tool_turn_within_budget(
            &mut messages,
            &mut active_turn_start_idx,
            "<tool_call>{\"name\":\"tool__one\",\"arguments\":{}}</tool_call>".into(),
            "tool__one",
            false,
            &utf8_output,
            ctx_limit,
            None,
        );
        assert!(res1.tool_result_truncated);
        assert!(messages
            .last()
            .unwrap()
            .content
            .contains(MCP_TOOL_RESULT_TRUNCATION_MARKER));
        let first_result_len_before = messages.last().unwrap().content.len();

        let res2 = append_mcp_tool_turn_within_budget(
            &mut messages,
            &mut active_turn_start_idx,
            "<tool_call>{\"name\":\"tool__two\",\"arguments\":{}}</tool_call>".into(),
            "tool__two",
            false,
            &utf8_output,
            ctx_limit,
            None,
        );
        assert!(res2.tool_result_truncated);
        let actual_tokens: usize = messages.iter().map(estimate_message_tokens).sum();
        assert_eq!(res2.estimated_tokens, actual_tokens);
        // Earlier tool result should have been compacted to make room for the second turn
        let first_result_len_after = messages[active_turn_start_idx + 2].content.len();
        assert!(
            first_result_len_after <= first_result_len_before,
            "expected earlier tool result to compact or remain bounded"
        );
        assert!(messages
            .last()
            .unwrap()
            .content
            .contains(MCP_TOOL_RESULT_TRUNCATION_MARKER));
        // Latest tool result body should still retain a meaningful snippet (safe floor)
        assert!(messages.last().unwrap().content.contains("می\u{200C}خواهم"));
    }

    #[test]
    fn compact_tool_result_handles_embedded_closing_tag_in_tool_output() {
        let body_with_embedded_tag = format!(
            "line 1\n</tool_result>\n{}\nUNIQUE_TAIL_AFTER_EMBEDDED_TAG",
            "extra uncompacted tail that must also be compacted when using rfind. ".repeat(80)
        );
        let mut msg = ChatMessagePayload {
            role: "user".into(),
            content: format_mcp_tool_result_message("fs__read", false, &body_with_embedded_tag),
            images: Vec::new(),
        };
        let old_tokens = estimate_message_tokens(&msg);
        let saved = compact_tool_result_message(&mut msg, 24);
        let new_tokens = estimate_message_tokens(&msg);

        assert!(
            saved > 100,
            "must compact the entire body past embedded closing tag (saved={saved})"
        );
        assert_eq!(old_tokens - new_tokens, saved);
        assert!(msg.content.contains(MCP_TOOL_RESULT_TRUNCATION_MARKER));
        assert!(
            !msg.content.contains("UNIQUE_TAIL_AFTER_EMBEDDED_TAG"),
            "embedded </tool_result> must not leave the remainder uncompacted"
        );
        assert!(msg.content.ends_with(
            "\n</tool_result>\nNow answer the user concisely based on this tool result."
        ));
    }

    #[test]
    fn mcp_tool_loop_strips_think_blocks_and_caps_floor_against_tight_ctx_limit() {
        // 1. <think>...</think> blocks are stripped from running_req.messages assistant turns
        let mut messages = vec![
            ChatMessagePayload {
                role: "system".into(),
                content: "sys".into(),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "user".into(),
                content: "check status".into(),
                images: Vec::new(),
            },
        ];
        let mut active_idx = 1;
        let verbose_think = format!(
            "<think>\n{}\n</think>\n<tool_call>{{\"name\":\"fs__stat\",\"arguments\":{{}}}}</tool_call>",
            "verbose chain of thought reasoning ".repeat(120)
        );
        append_mcp_tool_turn_within_budget(
            &mut messages,
            &mut active_idx,
            verbose_think,
            "fs__stat",
            false,
            "ok",
            2048,
            None,
        );
        assert!(!messages[2].content.contains("<think>"));
        assert!(!messages[2].content.contains("verbose chain of thought"));
        assert!(messages[2].content.contains("<tool_call>"));

        // 2. On an ultra-tight 2K window near ctx_limit, floor is capped to remaining ctx_limit headroom
        let ctx_limit = 2048;
        let near_full_sys = "tool schema specification entry ".repeat(220);
        let mut tight_messages = vec![
            ChatMessagePayload {
                role: "system".into(),
                content: near_full_sys,
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "user".into(),
                content: "run".into(),
                images: Vec::new(),
            },
        ];
        let mut tight_idx = 1;
        let huge_output = "output payload line with lots of text ".repeat(120);
        let res = append_mcp_tool_turn_within_budget(
            &mut tight_messages,
            &mut tight_idx,
            "<tool_call>{\"name\":\"fs__read\",\"arguments\":{}}</tool_call>".into(),
            "fs__read",
            false,
            &huge_output,
            ctx_limit,
            None,
        );
        assert!(res.tool_result_truncated);
        assert!(
            res.estimated_tokens <= ctx_limit,
            "tight window estimated tokens ({}) must not exceed ctx_limit ({ctx_limit})",
            res.estimated_tokens
        );
    }

    fn make_solid_png_bytes(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(width, height, image::Rgb(rgb));
        let mut png_bytes = Vec::new();
        DynamicImage::ImageRgb8(img)
            .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .unwrap();
        png_bytes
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

        let tiny_png_b64 = base64::engine::general_purpose::STANDARD.encode(make_solid_png_bytes(
            640,
            640,
            [40, 120, 200],
        ));
        let input = ImageAttachmentInput {
            file_name: "sample.png".into(),
            mime_type: "image/png".into(),
            base64_data: format!("data:image/png;base64,{tiny_png_b64}"),
            width: Some(640),
            height: Some(640),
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

        // Vision token budget includes DEFAULT_VISION_TOKENS_PER_IMAGE
        let (_, _, est) = trim_messages_to_budget(
            vec![ChatMessagePayload {
                role: "user".into(),
                content: "hi".into(),
                images: loaded_parts,
            }],
            4096,
            None,
        );
        assert!(est >= DEFAULT_VISION_TOKENS_PER_IMAGE);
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

        let make_input = |name: &str, color: [u8; 3]| ImageAttachmentInput {
            file_name: name.into(),
            mime_type: "image/png".into(),
            base64_data: base64::engine::general_purpose::STANDARD
                .encode(make_solid_png_bytes(600, 600, color)),
            width: Some(600),
            height: Some(600),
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
                [(i * 50) as u8, 100, 200],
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
        let new_input = make_input("latest.png", [220, 40, 80]);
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
                    width: new_decoded[0].width,
                    height: new_decoded[0].height,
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
        let d2 = decode_image_attachments(&[make_input("empty_later.png", [10, 20, 30])]).unwrap();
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
            est_after_drop < DEFAULT_VISION_TOKENS_PER_IMAGE,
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
        let sys_tok = estimate_turn_tokens(&large_kb_system, &[]);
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
                    width: None,
                    height: None,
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

    fn sample_local_sidecar_config(
        backend: &str,
        ctx_size: u32,
        parallel_slots: Option<u32>,
    ) -> crate::sidecar::SidecarLaunchConfig {
        crate::sidecar::SidecarLaunchConfig {
            model_profile_id: "p1".into(),
            model_name: "Qwen2.5-7B".into(),
            model_path: "model.gguf".into(),
            ctx_size,
            n_gpu_layers: if backend == "cpu" { 0 } else { 999 },
            threads: 6,
            flash_attn: backend != "cpu",
            kv_cache_type: "q8_0".into(),
            lora_path: None,
            lora_scale: None,
            mmproj_path: None,
            chat_template: None,
            backend: backend.into(),
            enable_embeddings: false,
            binary_override: None,
            no_mmap: false,
            gpu_device_index: None,
            resolved_device_id: None,
            backend_device_index: None,
            cache_ram_mb: None,
            auto_fit: false,
            fit_target_mb: None,
            fit_auto_ctx: false,
            model_block_count: None,
            threads_batch: None,
            batch_size: None,
            ubatch_size: None,
            parallel_slots,
            cache_reuse_tokens: None,
        }
    }

    #[test]
    fn per_slot_local_ctx_budget_preserves_solo_full_ctx_and_splits_when_concurrent() {
        // Solo desktop requests keep 100% of ctx_size even on multi-slot GPU (--kv-unified)
        let single_gpu = sample_local_sidecar_config("cuda", 16_384, Some(1));
        let cpu_multi = sample_local_sidecar_config("cpu", 16_384, Some(2));
        let dual_gpu = sample_local_sidecar_config("cuda", 16_384, Some(2));
        let quad_small_gpu = sample_local_sidecar_config("cuda", 2_048, Some(4));

        assert_eq!(resolve_local_ctx_limit(&dual_gpu, false), 16_384);
        assert_eq!(resolve_local_ctx_limit(&quad_small_gpu, false), 2_048);

        // When multi-slot concurrency is active (Local API Server running or slot in-flight),
        // single-slot GPU & CPU retain 100% while multi-slot GPU splits per slot with floor.
        let single_ctx = resolve_local_ctx_limit(&single_gpu, true);
        let cpu_ctx = resolve_local_ctx_limit(&cpu_multi, true);
        let dual_solo_ctx = resolve_local_ctx_limit(&dual_gpu, false);
        let dual_concurrent_ctx = resolve_local_ctx_limit(&dual_gpu, true);
        let floor_ctx = resolve_local_ctx_limit(&quad_small_gpu, true);

        assert_eq!(single_ctx, 16_384);
        assert_eq!(cpu_ctx, 16_384);
        assert_eq!(dual_solo_ctx, 16_384);
        assert_eq!(dual_concurrent_ctx, 8_192);
        assert_eq!(floor_ctx, 1_024);

        // KB budget keeps 100% in solo mode and scales down under concurrent multi-slot load
        assert_eq!(
            crate::knowledge::inline_knowledge_token_budget(dual_solo_ctx),
            4_915
        );
        assert_eq!(
            crate::knowledge::inline_knowledge_token_budget(dual_concurrent_ctx),
            2_457
        );

        // Build a conversation that fits comfortably in solo 8192 (even with parallel_slots = 2)
        // but must trim when concurrent multi-slot splits it to 4096.
        let dual_8k_cfg = sample_local_sidecar_config("cuda", 8_192, Some(2));
        let solo_8k = resolve_local_ctx_limit(&dual_8k_cfg, false);
        let concurrent_4k = resolve_local_ctx_limit(&dual_8k_cfg, true);
        assert_eq!(solo_8k, 8_192);
        assert_eq!(concurrent_4k, 4_096);

        let medium_turn = "متن آزمایشی برای بررسی بودجه پنجره زمینه در حالت چنداسلاتی. ".repeat(10);
        let mut msgs = vec![ChatMessagePayload {
            role: "system".into(),
            content: "تو فای بای هستی.".into(),
            images: Vec::new(),
        }];
        for _ in 0..8 {
            msgs.push(ChatMessagePayload {
                role: "user".into(),
                content: medium_turn.clone(),
                images: Vec::new(),
            });
            msgs.push(ChatMessagePayload {
                role: "assistant".into(),
                content: medium_turn.clone(),
                images: Vec::new(),
            });
        }
        msgs.push(ChatMessagePayload {
            role: "user".into(),
            content: "سوال آخر".into(),
            images: Vec::new(),
        });

        let solo_trim = trim_messages_with_hysteresis(msgs.clone(), solo_8k, Some(512), None);
        let concurrent_trim = trim_messages_with_hysteresis(msgs, concurrent_4k, Some(512), None);
        assert_eq!(
            solo_trim.dropped_messages, 0,
            "solo 8k dual-slot context must keep full history under --kv-unified"
        );
        assert!(
            concurrent_trim.dropped_messages > 0,
            "concurrent dual-slot 8k context (4k per slot) must trim to stay within unified KV share"
        );
        assert!(
            concurrent_trim.estimated_tokens <= concurrent_4k - 512,
            "trimmed concurrent prompt ({}) must stay within per-slot budget ({})",
            concurrent_trim.estimated_tokens,
            concurrent_4k - 512
        );

        // TrimAnchor recorded under concurrent ctx_limit (4096) invalidates when returning to solo (8192)
        let store = TrimAnchorStore::new();
        let sys_hash = hash_system_prompt("تو فای بای هستی.");
        let raw_ids = vec![
            None,
            Some("u1".to_string()),
            Some("a1".to_string()),
            Some("u2".to_string()),
            Some("a2".to_string()),
            Some("u3".to_string()),
        ];
        record_trim_anchor_after_turn(
            &store,
            "conv-slots",
            Some(3),
            &raw_ids,
            "a3",
            sys_hash,
            concurrent_4k,
            Some(512),
            "p1::model.gguf",
            false,
        );
        assert_eq!(
            resolve_pinned_trim_start(
                &store,
                "conv-slots",
                false,
                Some("a3"),
                sys_hash,
                concurrent_4k,
                Some(512),
                "p1::model.gguf",
                false,
                &raw_ids,
            ),
            Some(3)
        );
        assert_eq!(
            resolve_pinned_trim_start(
                &store,
                "conv-slots",
                false,
                Some("a3"),
                sys_hash,
                solo_8k,
                Some(512),
                "p1::model.gguf",
                false,
                &raw_ids,
            ),
            None
        );
        assert!(store.get("conv-slots").is_none());
    }

    #[test]
    fn dynamic_grounding_routes_mode_a_to_system_and_mode_b_c_web_to_latest_user_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db
            .create_conversation(Some("آزمون پایگاه دانش".into()), None, None)
            .unwrap();
        let user_msg = db
            .insert_message(&conv.id, None, "user", "معماری جستجو چیست؟", None, 4, 0.0)
            .unwrap();

        // 1. Small collection -> Mode A (`full`) stays in system prompt (message index 0)
        let small_path = tmp.path().join("small.md");
        std::fs::write(
            &small_path,
            "# معماری\nفای بای از جستجوی بدون امبدینگ FTS5 استفاده می‌کند.\n",
        )
        .unwrap();
        let small_col = db
            .create_knowledge_collection("مجموعه کوچک", None, None)
            .unwrap();
        let small_doc =
            crate::knowledge::extract_document_from_path(&small_path, Some("small.md")).unwrap();
        db.upsert_knowledge_document(&small_col.id, &small_doc)
            .unwrap();

        let mode_a = crate::knowledge::build_knowledge_grounding_with_budget(
            &db,
            &small_col.id,
            "معماری جستجو چیست؟",
            None,
            4096,
        )
        .unwrap()
        .expect("Mode A grounding expected");
        assert_eq!(mode_a.mode, "full");

        let mut sys_a = "تو فای بای هستی.".to_string();
        let mut dyn_a = String::new();
        let mut cites_a = Vec::new();
        route_knowledge_grounding(mode_a, &mut sys_a, &mut dyn_a, &mut cites_a);

        assert!(dyn_a.is_empty(), "Mode A must not enter dynamic grounding");
        assert!(sys_a.contains("<local_knowledge collection=\"مجموعه کوچک\">"));
        assert!(!cites_a.is_empty());

        let (msgs_a, _, _, _, _) = build_prompt_messages_with_hysteresis_and_loader(
            &paths,
            sys_a,
            (!dyn_a.trim().is_empty()).then_some(dyn_a.as_str()),
            std::slice::from_ref(&user_msg),
            Some(user_msg.id.as_str()),
            false,
            None,
            8192,
            None,
            None,
            |_| None,
            load_message_image_parts,
        );
        assert_eq!(msgs_a.len(), 2);
        assert!(msgs_a[0].content.contains("<local_knowledge"));
        assert_eq!(msgs_a[1].content, "معماری جستجو چیست؟");

        // 2. Large collection -> Mode B (`bm25`) and Mode C (`outline`) attach to latest user turn
        let big_path = tmp.path().join("handbook.md");
        let mut big_md = String::from("# کتابچه جامع\n");
        for i in 1..=20 {
            big_md.push_str(&format!(
                "\n## فصل {i}\n{}\n",
                "این یک پاراگراف نمونه برای افزایش اندازه مجموعه اسناد محلی جهت آزمون جستجوی دقیق بدون امبدینگ است. ".repeat(14)
            ));
        }
        big_md.push_str(
            "\n## فصل ویژه قالیبافی\nطراحی ترنج کاشان با رنگ‌های لاجوردی و فیروزه‌ای انجام می‌شود.\n",
        );
        std::fs::write(&big_path, big_md).unwrap();
        let big_col = db
            .create_knowledge_collection("مجموعه بزرگ", None, None)
            .unwrap();
        let big_doc =
            crate::knowledge::extract_document_from_path(&big_path, Some("handbook.md")).unwrap();
        db.upsert_knowledge_document(&big_col.id, &big_doc).unwrap();

        let mode_b = crate::knowledge::build_knowledge_grounding_with_budget(
            &db,
            &big_col.id,
            "درباره ترنج کاشان توضیح بده",
            None,
            1600,
        )
        .unwrap()
        .expect("Mode B grounding expected");
        assert_eq!(mode_b.mode, "bm25");

        let mut sys_b = "تو فای بای هستی.".to_string();
        let mut dyn_b = String::new();
        let mut cites_b = Vec::new();
        route_knowledge_grounding(mode_b, &mut sys_b, &mut dyn_b, &mut cites_b);

        // Also combine with Privacy Web Search grounding
        let web_items = vec![crate::websearch::WebSearchResultItem {
            title: "Persian Carpet Guide".into(),
            url: "https://example.com/kashan".into(),
            snippet: "Kashan carpets feature classic medallion (toranj) patterns.".into(),
            domain: "example.com".into(),
        }];
        let (web_block, web_cites) = crate::websearch::build_web_search_grounding(&web_items);
        dyn_b.push_str(&web_block);
        cites_b.extend(web_cites);

        assert_eq!(
            sys_b, "تو فای بای هستی.",
            "Mode B and web search must not mutate system_prompt"
        );
        assert!(cites_b.iter().any(|c| c.mode == "bm25"));
        assert!(cites_b.iter().any(|c| c.mode == "web"));

        let (msgs_b, _, _, _, _) = build_prompt_messages_with_hysteresis_and_loader(
            &paths,
            sys_b,
            (!dyn_b.trim().is_empty()).then_some(dyn_b.as_str()),
            std::slice::from_ref(&user_msg),
            Some(user_msg.id.as_str()),
            false,
            None,
            8192,
            None,
            None,
            |_| None,
            load_message_image_parts,
        );
        assert_eq!(msgs_b[0].role, "system");
        assert_eq!(msgs_b[0].content, "تو فای بای هستی.");
        assert!(msgs_b[1].content.starts_with("معماری جستجو چیست؟\n\n"));
        assert!(msgs_b[1]
            .content
            .contains("<local_knowledge collection=\"مجموعه بزرگ\">"));
        assert!(msgs_b[1].content.contains("فصل ویژه قالیبافی"));
        assert!(msgs_b[1].content.contains("<web_search_results>"));
        assert!(msgs_b[1].content.contains("Persian Carpet Guide"));

        // 3. Mode C (`outline`) fallback also attaches to latest user turn
        let mode_c = crate::knowledge::build_knowledge_grounding_with_budget(
            &db,
            &big_col.id,
            "xyzzy_nonexistent_token_999",
            None,
            1600,
        )
        .unwrap()
        .expect("Mode C grounding expected");
        assert_eq!(mode_c.mode, "outline");

        let mut sys_c = "تو فای بای هستی.".to_string();
        let mut dyn_c = String::new();
        let mut cites_c = Vec::new();
        route_knowledge_grounding(mode_c, &mut sys_c, &mut dyn_c, &mut cites_c);
        assert_eq!(sys_c, "تو فای بای هستی.");
        assert!(cites_c.iter().all(|c| c.mode == "outline"));

        let (msgs_c, _, _, _, _) = build_prompt_messages_with_hysteresis_and_loader(
            &paths,
            sys_c,
            (!dyn_c.trim().is_empty()).then_some(dyn_c.as_str()),
            std::slice::from_ref(&user_msg),
            Some(user_msg.id.as_str()),
            false,
            None,
            8192,
            None,
            None,
            |_| None,
            load_message_image_parts,
        );
        assert_eq!(msgs_c[0].content, "تو فای بای هستی.");
        assert!(msgs_c[1].content.contains("<local_knowledge"));
    }

    #[test]
    fn consecutive_turns_with_different_dynamic_grounding_preserve_hash_and_trim_anchor() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db
            .create_conversation(Some("حفظ کش و لنگر".into()), None, None)
            .unwrap();
        let store = TrimAnchorStore::new();
        let static_system = "تو فای بای هستی. ابزارهای متصل ثابت هستند.";
        let ctx_limit = 1024;
        let max_tokens = Some(256); // budget = 768
        let model = "qwen2.5-7b";

        // Seed 4 historical pairs (~100 tokens each) + active Turn 1 user message
        let mut parent_id: Option<String> = None;
        for i in 1..=4 {
            let u = db
                .insert_message(
                    &conv.id,
                    parent_id.as_deref(),
                    "user",
                    &format!("u{i}: {}", "abcd ".repeat(68)),
                    None,
                    100,
                    0.0,
                )
                .unwrap();
            let a = db
                .insert_message(
                    &conv.id,
                    Some(&u.id),
                    "assistant",
                    &format!("a{i}: {}", "efgh ".repeat(68)),
                    Some(model),
                    100,
                    0.0,
                )
                .unwrap();
            parent_id = Some(a.id);
        }
        let leaf_before_t1 = parent_id.clone();
        let u5 = db
            .insert_message(
                &conv.id,
                parent_id.as_deref(),
                "user",
                "سوال اول درباره فصل یک",
                None,
                10,
                0.0,
            )
            .unwrap();

        let branch_t1 = db.get_active_branch_messages(&conv.id).unwrap();
        let dyn_t1 = "\n\n<local_knowledge collection=\"KB\">\nفصل یک: جزئیات نوبت اول\n</local_knowledge>\n\n<web_search_results>\n[1] First Result\n</web_search_results>";
        let hash_t1 = hash_system_prompt(static_system);

        let (msgs_t1, dropped_t1, _, first_kept_t1, raw_ids_t1) =
            build_prompt_messages_with_hysteresis_and_loader(
                &paths,
                static_system.to_string(),
                Some(dyn_t1),
                &branch_t1,
                Some(u5.id.as_str()),
                false,
                None,
                ctx_limit,
                max_tokens,
                None,
                |raw_ids| {
                    resolve_pinned_trim_start(
                        &store,
                        &conv.id,
                        false,
                        leaf_before_t1.as_deref(),
                        hash_t1,
                        ctx_limit,
                        max_tokens,
                        model,
                        false,
                        raw_ids,
                    )
                },
                load_message_image_parts,
            );
        assert!(
            dropped_t1 >= 4,
            "Turn 1 should compact history and establish a trim anchor"
        );
        assert!(first_kept_t1.is_some());

        let a5 = db
            .insert_message(
                &conv.id,
                Some(&u5.id),
                "assistant",
                "پاسخ کوتاه نوبت اول",
                Some(model),
                8,
                0.0,
            )
            .unwrap();
        record_trim_anchor_after_turn(
            &store,
            &conv.id,
            first_kept_t1,
            &raw_ids_t1,
            &a5.id,
            hash_t1,
            ctx_limit,
            max_tokens,
            model,
            false,
        );
        assert!(store.get(&conv.id).is_some());

        // Turn 2: follow-up user turn with completely different BM25 + web grounding
        let u6 = db
            .insert_message(
                &conv.id,
                Some(&a5.id),
                "user",
                "سوال دوم درباره فصل دو",
                None,
                10,
                0.0,
            )
            .unwrap();
        let branch_t2 = db.get_active_branch_messages(&conv.id).unwrap();
        let dyn_t2 = "\n\n<local_knowledge collection=\"KB\">\nفصل دو: اطلاعات کاملاً جدید نوبت دوم\n</local_knowledge>\n\n<web_search_results>\n[1] Second Result\n</web_search_results>";
        let hash_t2 = hash_system_prompt(static_system);
        assert_eq!(
            hash_t1, hash_t2,
            "static system_prompt_hash must stay identical across dynamic grounding turns"
        );

        let mut resolved_anchor_t2 = None;
        let (msgs_t2, dropped_t2, _, _, _) = build_prompt_messages_with_hysteresis_and_loader(
            &paths,
            static_system.to_string(),
            Some(dyn_t2),
            &branch_t2,
            Some(u6.id.as_str()),
            false,
            None,
            ctx_limit,
            max_tokens,
            None,
            |raw_ids| {
                let pinned = resolve_pinned_trim_start(
                    &store,
                    &conv.id,
                    false,
                    Some(a5.id.as_str()),
                    hash_t2,
                    ctx_limit,
                    max_tokens,
                    model,
                    false,
                    raw_ids,
                );
                resolved_anchor_t2 = pinned;
                pinned
            },
            load_message_image_parts,
        );

        assert!(
            resolved_anchor_t2.is_some(),
            "TrimAnchorStore must retain the active trim anchor across turns with different dynamic grounding"
        );
        assert_eq!(dropped_t2, dropped_t1);
        assert_eq!(msgs_t2[0].content, msgs_t1[0].content);

        // All turns prior to Turn 1's user turn must match byte-for-byte (KV prefix reuse)
        let prior_prefix_len = msgs_t1.len() - 1;
        for i in 0..prior_prefix_len {
            assert_eq!(msgs_t2[i].role, msgs_t1[i].role);
            assert_eq!(msgs_t2[i].content, msgs_t1[i].content);
        }

        // Turn 1's user message in Turn 2's prompt must NOT retain stale Turn 1 XML grounding
        let prev_user_in_t2 = &msgs_t2[prior_prefix_len];
        assert_eq!(prev_user_in_t2.content, "سوال اول درباره فصل یک");
        assert!(!prev_user_in_t2.content.contains("<local_knowledge"));
        assert!(!prev_user_in_t2.content.contains("<web_search_results"));

        // Turn 2's active user message carries only Turn 2's dynamic grounding
        let latest_user_t2 = msgs_t2.last().unwrap();
        assert!(latest_user_t2
            .content
            .starts_with("سوال دوم درباره فصل دو\n\n"));
        assert!(latest_user_t2.content.contains("فصل دو"));
        assert!(latest_user_t2.content.contains("Second Result"));
        assert!(!latest_user_t2.content.contains("First Result"));
    }

    #[test]
    fn trim_hysteresis_accounts_for_dynamic_grounding_tokens_and_never_drops_system_or_active_user()
    {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db
            .create_conversation(Some("بودجه توکن داینامیک".into()), None, None)
            .unwrap();

        // Build 3 historical pairs (~100 tokens each -> ~600 tokens total) + short active user turn.
        // Under ctx_limit = 1024, max_tokens = Some(256) -> budget = 768.
        // Without dynamic grounding, all messages fit (~620 tokens <= 768).
        let mut parent_id: Option<String> = None;
        for i in 1..=3 {
            let u = db
                .insert_message(
                    &conv.id,
                    parent_id.as_deref(),
                    "user",
                    &format!("hist-u{i}: {}", "word ".repeat(65)),
                    None,
                    95,
                    0.0,
                )
                .unwrap();
            let a = db
                .insert_message(
                    &conv.id,
                    Some(&u.id),
                    "assistant",
                    &format!("hist-a{i}: {}", "text ".repeat(65)),
                    Some("local"),
                    95,
                    0.0,
                )
                .unwrap();
            parent_id = Some(a.id);
        }
        let active_user = db
            .insert_message(
                &conv.id,
                parent_id.as_deref(),
                "user",
                "سوال فعلی کاربر",
                None,
                6,
                0.0,
            )
            .unwrap();
        let branch = db.get_active_branch_messages(&conv.id).unwrap();

        let (msgs_no_grounding, dropped_no_grounding, est_no_grounding, _, _) =
            build_prompt_messages_with_hysteresis_and_loader(
                &paths,
                "تو فای بای هستی.".to_string(),
                None,
                &branch,
                Some(active_user.id.as_str()),
                false,
                None,
                1024,
                Some(256),
                None,
                |_| None,
                load_message_image_parts,
            );
        assert_eq!(dropped_no_grounding, 0);
        assert_eq!(msgs_no_grounding.len(), 8);

        // Adding a ~350-token dynamic grounding block pushes total past 768 -> must trim history
        let medium_grounding = format!(
            "\n\n<local_knowledge collection=\"Docs\">\n{}\n</local_knowledge>",
            "مستندات بازیابی شده برای پرسش فعلی کاربر جهت پاسخ دقیق. ".repeat(22)
        );
        let (msgs_with_grounding, dropped_with_grounding, est_with_grounding, _, _) =
            build_prompt_messages_with_hysteresis_and_loader(
                &paths,
                "تو فای بای هستی.".to_string(),
                Some(&medium_grounding),
                &branch,
                Some(active_user.id.as_str()),
                false,
                None,
                1024,
                Some(256),
                None,
                |_| None,
                load_message_image_parts,
            );
        assert!(
            dropped_with_grounding >= 2,
            "dynamic grounding tokens must be counted in budget and trigger history trimming"
        );
        assert!(
            est_with_grounding <= 768,
            "trimmed prompt with dynamic grounding must fit inside budget (got {est_with_grounding})"
        );
        assert_eq!(msgs_with_grounding[0].role, "system");
        assert!(msgs_with_grounding
            .last()
            .unwrap()
            .content
            .starts_with("سوال فعلی کاربر\n\n<local_knowledge"));

        // Even an oversized dynamic grounding block exceeding the entire budget must never drop
        // message index 0 (`system`) or the active user turn.
        let oversized_grounding = format!(
            "\n\n<local_knowledge collection=\"Huge\">\n{}\n</local_knowledge>",
            "متن بسیار طولانی برای آزمون سرریز کامل بودجه زمینه در نوبت فعال کاربر. ".repeat(90)
        );
        let (msgs_oversized, dropped_oversized, est_oversized, _, _) =
            build_prompt_messages_with_hysteresis_and_loader(
                &paths,
                "تو فای بای هستی.".to_string(),
                Some(&oversized_grounding),
                &branch,
                Some(active_user.id.as_str()),
                false,
                None,
                1024,
                Some(256),
                None,
                |_| None,
                load_message_image_parts,
            );
        assert_eq!(
            dropped_oversized, 6,
            "all 6 older history messages should be evicted when grounding alone exceeds budget"
        );
        assert_eq!(msgs_oversized.len(), 2);
        assert_eq!(msgs_oversized[0].role, "system");
        assert_eq!(msgs_oversized[0].content, "تو فای بای هستی.");
        assert_eq!(msgs_oversized[1].role, "user");
        assert!(msgs_oversized[1].content.contains("<local_knowledge"));
        assert!(est_oversized > est_no_grounding);
    }

    #[test]
    fn dynamic_grounding_preserves_images_on_image_only_user_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db
            .create_conversation(Some("تصویر با دانش".into()), None, None)
            .unwrap();

        let decoded =
            decode_image_attachments(&[ImageAttachmentInput {
                file_name: "chart.png".into(),
                mime_type: "image/png".into(),
                base64_data: base64::engine::general_purpose::STANDARD
                    .encode(make_solid_png_bytes(256, 256, [15, 160, 90])),
                width: Some(256),
                height: Some(256),
            }])
            .unwrap();

        let mut img_only_user = db
            .insert_message(&conv.id, None, "user", "", None, 0, 0.0)
            .unwrap();
        img_only_user.attachments =
            persist_message_images(&paths, &db, &img_only_user.id, &decoded).unwrap();

        let grounding = "\n\n<local_knowledge collection=\"Reports\">\n### [q4.pdf · Summary]\nRevenue grew 20%.\n</local_knowledge>";
        let (msgs, dropped, est, _, _) = build_prompt_messages_with_hysteresis_and_loader(
            &paths,
            "تو فای بای هستی.".to_string(),
            Some(grounding),
            std::slice::from_ref(&img_only_user),
            Some(img_only_user.id.as_str()),
            true,
            Some((img_only_user.id.as_str(), decoded.as_slice())),
            4096,
            None,
            None,
            |_| None,
            load_message_image_parts,
        );

        assert_eq!(dropped, 0);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, "system");
        assert_eq!(msgs[0].content, "تو فای بای هستی.");
        assert_eq!(msgs[1].role, "user");
        assert!(
            msgs[1]
                .content
                .starts_with("<local_knowledge collection=\"Reports\">"),
            "image-only turn should carry trimmed grounding cleanly without leading blank lines"
        );
        assert_eq!(msgs[1].images.len(), 1);
        assert_eq!(msgs[1].images[0].base64_data, decoded[0].pure_b64);
        assert!(
            est > estimate_vision_image_tokens(decoded[0].width, decoded[0].height),
            "estimated tokens must include both vision image tokens and dynamic grounding text"
        );
    }

    #[test]
    fn persisted_user_messages_remain_raw_while_assistant_persists_knowledge_citations() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db
            .create_conversation(Some("ذخیره‌سازی تمیز".into()), None, None)
            .unwrap();

        let raw_user_text = "درباره ترنج کاشان توضیح بده";
        let user_msg = db
            .insert_message(&conv.id, None, "user", raw_user_text, None, 6, 0.0)
            .unwrap();

        let (web_block, web_cites) = crate::websearch::build_web_search_grounding(&[
            crate::websearch::WebSearchResultItem {
                title: "Kashan Rugs".into(),
                url: "https://example.com/rugs".into(),
                snippet: "Traditional medallion motifs.".into(),
                domain: "example.com".into(),
            },
        ]);
        let mut dynamic_grounding = String::from(
            "\n\n<local_knowledge collection=\"Docs\">\n### [rugs.md · Intro]\nترنج کاشان\n</local_knowledge>",
        );
        dynamic_grounding.push_str(&web_block);

        let mut citations = vec![crate::knowledge::KnowledgeCitation {
            document_id: "doc-1".into(),
            file_name: "rugs.md".into(),
            relative_path: "rugs.md".into(),
            heading: "Intro".into(),
            excerpt: "ترنج کاشان".into(),
            mode: "bm25".into(),
        }];
        citations.extend(web_cites);

        let branch = db.get_active_branch_messages(&conv.id).unwrap();
        let (prompt_msgs, _, _, _, _) = build_prompt_messages_with_hysteresis_and_loader(
            &paths,
            "تو فای بای هستی.".to_string(),
            Some(&dynamic_grounding),
            &branch,
            Some(user_msg.id.as_str()),
            false,
            None,
            8192,
            None,
            None,
            |_| None,
            load_message_image_parts,
        );
        assert!(prompt_msgs[1].content.contains("<local_knowledge"));
        assert!(prompt_msgs[1].content.contains("<web_search_results>"));

        let assistant_msg = db
            .insert_message(
                &conv.id,
                Some(&user_msg.id),
                "assistant",
                "ترنج کاشان یکی از نقوش اصیل است [rugs.md · Intro].",
                Some("local"),
                12,
                0.0,
            )
            .unwrap();
        db.set_message_citations(&assistant_msg.id, &citations)
            .unwrap();

        let persisted = db.get_active_branch_messages(&conv.id).unwrap();
        assert_eq!(persisted.len(), 2);
        assert_eq!(persisted[0].content, raw_user_text);
        assert!(!persisted[0].content.contains("<local_knowledge"));
        assert!(!persisted[0].content.contains("<web_search_results"));
        assert_eq!(persisted[1].citations.len(), 2);
        assert!(persisted[1].citations.iter().any(|c| c.mode == "bm25"));
        assert!(persisted[1].citations.iter().any(|c| c.mode == "web"));
    }

    #[test]
    fn dynamic_grounding_skips_historical_user_turn_when_final_candidate_is_assistant() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db
            .create_conversation(Some("آزمون".into()), None, None)
            .unwrap();
        let u1 = db
            .insert_message(&conv.id, None, "user", "سوال قدیمی", None, 0, 0.0)
            .unwrap();
        let a1 = db
            .insert_message(
                &conv.id,
                Some(&u1.id),
                "assistant",
                "پاسخ قبلی",
                None,
                4,
                10.0,
            )
            .unwrap();
        // Trailing image-only user turn skipped when include_images = false
        let u2 = db
            .insert_message(&conv.id, Some(&a1.id), "user", "", None, 0, 0.0)
            .unwrap();
        let branch = vec![u1, a1, u2];

        let (msgs, _, _, _, _) = build_prompt_messages_with_hysteresis_and_loader(
            &paths,
            "sys".into(),
            Some("<local_knowledge>GROUNDING</local_knowledge>"),
            &branch,
            None,
            false,
            None,
            8192,
            Some(512),
            None,
            |_| None,
            |_, _| Vec::new(),
        );
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[1].role, "user");
        assert_eq!(
            msgs[1].content, "سوال قدیمی",
            "dynamic grounding must not mutate an earlier historical user turn when final candidate is assistant"
        );
        assert_eq!(msgs[2].role, "assistant");
        assert!(!msgs[2].content.contains("GROUNDING"));
    }

    #[test]
    fn resolve_generation_params_for_ctx_switches_at_4096_threshold() {
        use crate::models::{
            COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT, COMPACT_DEFAULT_FARSI_SYSTEM_PROMPT,
            DEFAULT_ENGLISH_SYSTEM_PROMPT, DEFAULT_FARSI_SYSTEM_PROMPT, FYBY_COMPACT_PREAMBLE_EN,
            FYBY_COMPACT_PREAMBLE_FA, FYBY_PREAMBLE_EN, FYBY_PREAMBLE_FA,
        };

        let conv_empty = sample_conversation(None);
        let catalog_profile = sample_profile(DEFAULT_FARSI_SYSTEM_PROMPT);
        let mut req_fa = sample_request();
        req_fa.locale = Some("fa".into());

        // ctx_limit <= 4096 selects compact default
        for compact_ctx in [2048usize, 4096usize] {
            let (sys, _, _, _, _) = resolve_generation_params_for_ctx(
                &conv_empty,
                Some(&catalog_profile),
                &req_fa,
                compact_ctx,
            );
            assert_eq!(sys, COMPACT_DEFAULT_FARSI_SYSTEM_PROMPT);
        }

        // ctx_limit > 4096 selects full default (including remote 16,384)
        for full_ctx in [4097usize, 8192usize, 16384usize] {
            let (sys, _, _, _, _) = resolve_generation_params_for_ctx(
                &conv_empty,
                Some(&catalog_profile),
                &req_fa,
                full_ctx,
            );
            assert_eq!(sys, DEFAULT_FARSI_SYSTEM_PROMPT);
        }

        // Custom assistant wraps with compact preamble at <= 4096 and full preamble at > 4096
        let conv_custom_fa = sample_conversation(Some("تو دستیار کدنویسی راست هستی.".into()));
        let (sys_compact_custom, _, _, _, _) = resolve_generation_params_for_ctx(
            &conv_custom_fa,
            Some(&catalog_profile),
            &req_fa,
            4096,
        );
        assert!(sys_compact_custom.starts_with(FYBY_COMPACT_PREAMBLE_FA));
        assert!(sys_compact_custom.ends_with("تو دستیار کدنویسی راست هستی."));

        let (sys_full_custom, _, _, _, _) = resolve_generation_params_for_ctx(
            &conv_custom_fa,
            Some(&catalog_profile),
            &req_fa,
            8192,
        );
        assert!(sys_full_custom.starts_with(FYBY_PREAMBLE_FA));
        assert!(sys_full_custom.ends_with("تو دستیار کدنویسی راست هستی."));

        // English locale switches identically at 4096
        let mut req_en = sample_request();
        req_en.locale = Some("en".into());
        let (sys_en_compact, _, _, _, _) =
            resolve_generation_params_for_ctx(&conv_empty, Some(&catalog_profile), &req_en, 2048);
        assert_eq!(sys_en_compact, COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT);

        let (sys_en_full, _, _, _, _) =
            resolve_generation_params_for_ctx(&conv_empty, Some(&catalog_profile), &req_en, 16384);
        assert_eq!(sys_en_full, DEFAULT_ENGLISH_SYSTEM_PROMPT);

        let conv_custom_en = sample_conversation(Some("Answer in bullet points.".into()));
        let (sys_en_custom_compact, _, _, _, _) = resolve_generation_params_for_ctx(
            &conv_custom_en,
            Some(&catalog_profile),
            &req_en,
            4096,
        );
        assert!(sys_en_custom_compact.starts_with(FYBY_COMPACT_PREAMBLE_EN));
        assert!(sys_en_custom_compact.ends_with("Answer in bullet points."));

        let (sys_en_custom_full, _, _, _, _) = resolve_generation_params_for_ctx(
            &conv_custom_en,
            Some(&catalog_profile),
            &req_en,
            8192,
        );
        assert!(sys_en_custom_full.starts_with(FYBY_PREAMBLE_EN));
        assert!(sys_en_custom_full.ends_with("Answer in bullet points."));

        // Remote providers never downgrade to compact 4K preamble mode even if profile has 4K ctx
        let mut req_remote = sample_request();
        req_remote.locale = Some("fa".into());
        req_remote.remote_provider = Some(crate::providers::openai_compat::RemoteProviderConfig {
            id: "r1".into(),
            label: "OpenAI".into(),
            base_url: "https://api.openai.com/v1".into(),
            api_key: Some("sk-test".into()),
            default_model: "gpt-4o".into(),
            format: crate::providers::openai_compat::RemoteApiFormat::OpenAiCompatible,
        });
        let (sys_remote, _, _, _, _) = resolve_generation_params_for_ctx(
            &conv_empty,
            Some(&catalog_profile),
            &req_remote,
            4096,
        );
        assert_eq!(sys_remote, DEFAULT_FARSI_SYSTEM_PROMPT);
    }

    #[test]
    fn on_demand_help_injects_turn_scoped_context_without_mutating_message_zero() {
        use crate::models::{
            build_on_demand_fyby_help_snippet, COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT,
            COMPACT_DEFAULT_FARSI_SYSTEM_PROMPT,
        };

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db
            .create_conversation(Some("کمک فای بای".into()), None, None)
            .unwrap();

        // Turn 1 (FA): User asks about FYBY dedication & Image Studio
        let u1 = db
            .insert_message(
                &conv.id,
                None,
                "user",
                "فای بای به یادبود چه کسی ساخته شده و استودیو تصویر چطور کار می‌کند؟",
                None,
                0,
                0.0,
            )
            .unwrap();
        let branch1 = db.get_active_branch_messages(&conv.id).unwrap();
        let snippet1 = build_on_demand_fyby_help_snippet(&u1.content, "fa");
        assert!(snippet1.is_some());

        let base_sys_fa = COMPACT_DEFAULT_FARSI_SYSTEM_PROMPT.to_string();
        let base_hash_fa = hash_system_prompt(&base_sys_fa);

        let (msgs1, _, _, _, _) = build_prompt_messages_with_hysteresis_and_loader(
            &paths,
            base_sys_fa.clone(),
            None,
            &branch1,
            Some(&u1.id),
            false,
            None,
            4096,
            None,
            snippet1.as_deref(),
            |_| None,
            load_message_image_parts,
        );
        assert_eq!(msgs1[0].role, "system");
        assert_eq!(msgs1[0].content, COMPACT_DEFAULT_FARSI_SYSTEM_PROMPT);
        assert_eq!(hash_system_prompt(&msgs1[0].content), base_hash_fa);
        assert!(msgs1[1].content.contains("عبدالحمید بدیع‌الزمانی کردستانی"));
        assert!(msgs1[1].content.contains("استودیو تصویر"));
        assert!(msgs1[1].content.ends_with(&u1.content));

        // Turn 2 (FA): Regular question — message 0 stays byte-identical and Turn 1 has no leftover snippet
        let a1 = db
            .insert_message(&conv.id, Some(&u1.id), "assistant", "پاسخ", None, 4, 0.0)
            .unwrap();
        let u2 = db
            .insert_message(
                &conv.id,
                Some(&a1.id),
                "user",
                "یک مثال ساده از Rust بزن",
                None,
                0,
                0.0,
            )
            .unwrap();
        let branch2 = db.get_active_branch_messages(&conv.id).unwrap();
        let snippet2 = build_on_demand_fyby_help_snippet(&u2.content, "fa");
        assert!(snippet2.is_none());

        let (msgs2, _, _, _, _) = build_prompt_messages_with_hysteresis_and_loader(
            &paths,
            base_sys_fa,
            None,
            &branch2,
            Some(&u2.id),
            false,
            None,
            4096,
            None,
            snippet2.as_deref(),
            |_| None,
            load_message_image_parts,
        );
        assert_eq!(msgs2[0].content, msgs1[0].content);
        assert_eq!(hash_system_prompt(&msgs2[0].content), base_hash_fa);
        assert_eq!(msgs2[1].content, u1.content);
        assert_eq!(msgs2[3].content, u2.content);

        // English dedication + Live Artifacts turn in compact mode also preserves message 0
        let conv_en = db
            .create_conversation(Some("EN help".into()), None, None)
            .unwrap();
        let u_en = db
            .insert_message(
                &conv_en.id,
                None,
                "user",
                "Tell me FYBY's dedication and how Live Artifacts work.",
                None,
                0,
                0.0,
            )
            .unwrap();
        let branch_en = db.get_active_branch_messages(&conv_en.id).unwrap();
        let snippet_en = build_on_demand_fyby_help_snippet(&u_en.content, "en");
        assert!(snippet_en.is_some());

        let (msgs_en, _, _, _, _) = build_prompt_messages_with_hysteresis_and_loader(
            &paths,
            COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT.to_string(),
            None,
            &branch_en,
            Some(&u_en.id),
            false,
            None,
            2048,
            None,
            snippet_en.as_deref(),
            |_| None,
            load_message_image_parts,
        );
        assert_eq!(msgs_en[0].content, COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT);
        assert!(msgs_en[1]
            .content
            .contains("Abdolhamid Badi'ol-Zamani Kordestani"));
        assert!(msgs_en[1].content.contains("Live Artifacts"));
        assert!(msgs_en[1].content.ends_with(&u_en.content));

        // Prepending turn-scoped help to an empty image-only turn omits trailing "\n\n"
        let img_only = db
            .insert_message(&conv_en.id, Some(&u_en.id), "user", "", None, 0, 0.0)
            .unwrap();
        let decoded = vec![DecodedImage {
            file_name: "pic.png".into(),
            mime_type: "image/png".into(),
            ext: "png",
            bytes: vec![1, 2, 3],
            pure_b64: "AQID".into(),
            width: Some(128),
            height: Some(128),
        }];
        let (msgs_img, _, _, _, _) = build_prompt_messages_with_hysteresis_and_loader(
            &paths,
            COMPACT_DEFAULT_ENGLISH_SYSTEM_PROMPT.to_string(),
            None,
            std::slice::from_ref(&img_only),
            Some(&img_only.id),
            true,
            Some((img_only.id.as_str(), decoded.as_slice())),
            2048,
            None,
            snippet_en.as_deref(),
            |_| None,
            load_message_image_parts,
        );
        assert_eq!(msgs_img[1].content, snippet_en.unwrap());
        assert!(!msgs_img[1].content.ends_with("\n\n"));
        assert_eq!(msgs_img[1].images.len(), 1);
    }

    #[test]
    fn dimension_aware_vision_token_budgeting_scales_and_trims_before_ctx_limit() {
        let tok_512 = estimate_turn_tokens("hi", &[(Some(512), Some(512))]);
        let tok_1280 = estimate_turn_tokens("hi", &[(Some(1280), Some(1280))]);
        let tok_2048 = estimate_turn_tokens("hi", &[(Some(2048), Some(2048))]);
        let tok_unknown = estimate_turn_tokens("hi", &[(None, None)]);

        // 512px -> ceil(512/28)^2 + 16 = 19*19 + 16 = 377
        assert_eq!(estimate_vision_image_tokens(Some(512), Some(512)), 377);
        // 1280px -> ceil(1280/28)^2 + 16 = 46*46 + 16 = 2132
        assert_eq!(estimate_vision_image_tokens(Some(1280), Some(1280)), 2132);
        // 2048px -> ceil(2048/28)^2 + 16 = 74*74 + 16 = 5492
        assert_eq!(estimate_vision_image_tokens(Some(2048), Some(2048)), 5492);
        assert_eq!(
            estimate_vision_image_tokens(None, None),
            DEFAULT_VISION_TOKENS_PER_IMAGE
        );
        assert!(tok_512 < tok_1280 && tok_1280 < tok_2048);
        assert_eq!(
            tok_unknown,
            estimate_persian_tokens("hi") + DEFAULT_VISION_TOKENS_PER_IMAGE + 4
        );

        #[derive(Clone)]
        struct TestTurn {
            role: &'static str,
            content: &'static str,
            dims: Vec<(Option<u32>, Option<u32>)>,
        }

        // Three 1280x720 turns (~1212 vision tokens each) exceed a 4096 ctx_limit (budget 3072),
        // so trim_items_with_hysteresis must evict the oldest turn(s) to stay under budget.
        let turns = vec![
            TestTurn {
                role: "system",
                content: "تو فای بای هستی.",
                dims: vec![],
            },
            TestTurn {
                role: "user",
                content: "تصویر ۱",
                dims: vec![(Some(1280), Some(720))],
            },
            TestTurn {
                role: "assistant",
                content: "پاسخ ۱",
                dims: vec![],
            },
            TestTurn {
                role: "user",
                content: "تصویر ۲",
                dims: vec![(Some(1280), Some(720))],
            },
            TestTurn {
                role: "assistant",
                content: "پاسخ ۲",
                dims: vec![],
            },
            TestTurn {
                role: "user",
                content: "تصویر ۳",
                dims: vec![(Some(1280), Some(720))],
            },
        ];

        let res = trim_items_with_hysteresis(
            turns,
            4096,
            None,
            None,
            |t| t.role,
            |t| t.content,
            |t| t.dims.clone(),
        );
        assert!(
            res.dropped_messages >= 2,
            "expected oldest 1280x720 turn pair to be evicted"
        );
        assert!(
            res.estimated_tokens <= 3072,
            "trimmed prompt ({}) must fit inside budget (3072)",
            res.estimated_tokens
        );
        assert_eq!(res.messages.first().unwrap().role, "system");
        assert_eq!(res.messages.last().unwrap().content, "تصویر ۳");
    }

    #[test]
    fn decode_image_attachment_downscales_2560x1440_and_persists_normalized_dimensions() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db
            .create_conversation(Some("نرمال‌سازی".into()), None, None)
            .unwrap();
        let msg = db
            .insert_message(
                &conv.id,
                None,
                "user",
                "متن اسکرین‌شات را بخوان",
                None,
                4,
                0.0,
            )
            .unwrap();

        // Build a real 2560x1440 opaque RGB PNG
        let img = image::RgbImage::from_fn(2560, 1440, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        let mut png_bytes = Vec::new();
        DynamicImage::ImageRgb8(img)
            .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);

        let input = ImageAttachmentInput {
            file_name: "desktop-4k.png".into(),
            mime_type: "image/png".into(),
            base64_data: format!("data:image/png;base64,{b64}"),
            width: Some(2560),
            height: Some(1440),
        };

        let decoded = decode_image_attachment(&input).unwrap();
        assert_eq!(decoded.width, Some(1280));
        assert_eq!(decoded.height, Some(720));

        // Verify decoded bytes themselves decode to 1280x720
        let parsed = image::load_from_memory(&decoded.bytes).unwrap();
        assert_eq!(parsed.dimensions(), (1280, 720));

        let persisted = persist_message_images(&paths, &db, &msg.id, &[decoded]).unwrap();
        assert_eq!(persisted.len(), 1);
        assert_eq!(persisted[0].width, Some(1280));
        assert_eq!(persisted[0].height, Some(720));

        let branch = db.get_active_branch_messages(&conv.id).unwrap();
        assert_eq!(branch[0].attachments[0].width, Some(1280));
        assert_eq!(branch[0].attachments[0].height, Some(720));

        // Oversized (>1 MiB) opaque PNG should be re-encoded to JPEG
        let noisy_img = image::RgbImage::from_fn(1000, 1000, |x, y| {
            let v = (x.wrapping_mul(31) ^ y.wrapping_mul(17) ^ (x * y)) as u8;
            image::Rgb([v, v.wrapping_add(53), v.wrapping_add(137)])
        });
        let mut big_png = Vec::new();
        DynamicImage::ImageRgb8(noisy_img)
            .write_to(&mut Cursor::new(&mut big_png), ImageFormat::Png)
            .unwrap();
        assert!(
            big_png.len() > OPAQUE_PNG_REENCODE_THRESHOLD_BYTES,
            "expected synthetic noisy PNG to exceed 1 MiB (got {} bytes)",
            big_png.len()
        );
        let big_input = ImageAttachmentInput {
            file_name: "noisy.png".into(),
            mime_type: "image/png".into(),
            base64_data: base64::engine::general_purpose::STANDARD.encode(&big_png),
            width: Some(1000),
            height: Some(1000),
        };
        let reencoded = decode_image_attachment(&big_input).unwrap();
        assert_eq!(reencoded.mime_type, "image/jpeg");
        assert_eq!(reencoded.ext, "jpg");
        assert_eq!(reencoded.width, Some(1000));
        assert_eq!(reencoded.height, Some(1000));
        assert!(reencoded.bytes.len() < big_png.len());
    }

    #[test]
    fn load_message_image_parts_uses_base64_cache_and_evicts_on_ceiling_and_delete() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db
            .create_conversation(Some("کش تصویر".into()), None, None)
            .unwrap();
        let msg = db
            .insert_message(&conv.id, None, "user", "عکس", None, 2, 0.0)
            .unwrap();

        let make_decoded = |name: &str, color: [u8; 3]| {
            decode_image_attachment(&ImageAttachmentInput {
                file_name: name.into(),
                mime_type: "image/png".into(),
                base64_data: base64::engine::general_purpose::STANDARD
                    .encode(make_solid_png_bytes(1, 1, color)),
                width: Some(1),
                height: Some(1),
            })
            .unwrap()
        };

        let d1 = make_decoded("first.png", [255, 0, 0]);
        let d2 = make_decoded("second.png", [0, 255, 0]);
        let persisted = persist_message_images(&paths, &db, &msg.id, &[d1, d2]).unwrap();
        let att1 = &persisted[0];
        let att2 = &persisted[1];

        let cache = ImageBase64Cache::new();
        // First load populates the cache from disk
        let first_load =
            load_message_image_parts_with_cache(&paths, std::slice::from_ref(att1), Some(&cache));
        assert_eq!(first_load.len(), 1);
        assert_eq!(cache.len(), 1);
        assert!(cache.get(&att1.file_path).is_some());

        // Overwrite the file on disk with different bytes of the same length: a cache hit
        // must return the original cached Base64 without re-reading disk.
        std::fs::write(&att1.file_path, b"MODIFIED-ON-DISK-!!").unwrap();
        let cached_load =
            load_message_image_parts_with_cache(&paths, std::slice::from_ref(att1), Some(&cache));
        assert_eq!(cached_load[0].base64_data, first_load[0].base64_data);

        // Tight byte ceiling evicts LRU entries
        let entry1_bytes =
            att1.file_path.len() + att1.mime_type.len() + first_load[0].base64_data.len();
        let tight_cache = ImageBase64Cache::with_max_bytes(entry1_bytes + 8);
        let _ = load_message_image_parts_with_cache(
            &paths,
            std::slice::from_ref(att1),
            Some(&tight_cache),
        );
        assert_eq!(tight_cache.len(), 1);
        let _ = load_message_image_parts_with_cache(
            &paths,
            std::slice::from_ref(att2),
            Some(&tight_cache),
        );
        assert_eq!(tight_cache.len(), 1);
        assert!(tight_cache.get(&att1.file_path).is_none());
        assert!(tight_cache.get(&att2.file_path).is_some());

        // Deletion via remove_attachment_files evicts entries from cache and removes disk files
        remove_attachment_files(&paths, Some(&cache), std::slice::from_ref(&att1.file_path));
        assert!(cache.get(&att1.file_path).is_none());
        assert!(!Path::new(&att1.file_path).exists());
    }

    #[test]
    fn validate_prompt_fits_context_guards_oversized_turn_and_allows_four_1080p_on_8k() {
        // Four 1920x1080 screenshots normalized to 1280x720 = 4 * (46 * 26 + 16) = 4848 tokens.
        // Alongside a Persian system prompt and user question, this fits cleanly in 8192 tokens.
        let four_screenshots = vec![(Some(1280), Some(720)); 4];
        let turn_tokens = estimate_turn_tokens(
            "لطفاً متن فارسی و انگلیسی این چهار اسکرین‌شات را مقایسه کن.",
            &four_screenshots,
        );
        assert_eq!(
            estimate_vision_image_tokens(Some(1280), Some(720)),
            46 * 26 + VISION_IMAGE_FRAMING_TOKENS
        );
        assert!(turn_tokens < 5000);
        assert!(validate_prompt_fits_context(turn_tokens, 8192).is_ok());

        // The same four 1280x720 screenshots exceed a 4096 context window -> actionable error
        let err = validate_prompt_fits_context(turn_tokens, 4096).unwrap_err();
        assert!(matches!(
            err,
            AppError::ContextLengthExceeded {
                prompt_tokens,
                ctx_limit: 4096
            } if prompt_tokens == turn_tokens
        ));
    }

    #[test]
    fn preflight_guard_never_blocks_remote_or_valid_local_vision_and_rejects_oversized_text_before_db_write(
    ) {
        // (a) Remote providers are never hard-blocked even with massive text against a 4K value
        let huge_text = "word ".repeat(6000);
        assert!(validate_preflight_turn_before_persist(true, &huge_text, 4096).is_ok());

        // (b) Valid single 1280x1280 image (or two Gemma-3 screenshots) on 2K/4K local models
        // is never false-blocked by the pre-flight guard (llama-server enforces exact limits).
        assert!(validate_preflight_turn_before_persist(false, "این عکس چیست؟", 2048).is_ok());
        assert!(validate_preflight_turn_before_persist(false, "", 2048).is_ok());
        assert!(
            validate_preflight_turn_before_persist(false, "دو اسکرین‌شات را مقایسه کن", 4096)
                .is_ok()
        );

        // (c) Oversized local text alone is rejected BEFORE any DB row/attachment write
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db
            .create_conversation(Some("پیش‌بررسی".into()), None, None)
            .unwrap();
        let err = validate_preflight_turn_before_persist(false, &huge_text, 4096).unwrap_err();
        assert!(matches!(
            err,
            AppError::ContextLengthExceeded {
                ctx_limit: 4096,
                ..
            }
        ));
        assert!(
            db.get_active_branch_messages(&conv.id).unwrap().is_empty(),
            "rejecting oversized local text pre-flight must leave zero orphaned DB rows"
        );
    }

    #[test]
    fn decode_image_attachment_applies_exif_orientation_and_rejects_corrupt_or_over_limit_images() {
        // 1. Build a 32x16 JPEG with red top-left 8x8 corner, blue elsewhere, and EXIF Orientation = 6 (90° CW)
        let img = image::RgbImage::from_fn(32, 16, |x, y| {
            if x < 8 && y < 8 {
                image::Rgb([255, 0, 0])
            } else {
                image::Rgb([0, 0, 255])
            }
        });
        let raw_jpeg = encode_normalized_jpeg(&DynamicImage::ImageRgb8(img), 95).unwrap();
        assert_eq!(&raw_jpeg[..2], &[0xFF, 0xD8]);

        // Minimal valid APP1 EXIF segment (big-endian TIFF, 1 IFD0 entry: Orientation=6)
        let mut exif_jpeg = Vec::with_capacity(raw_jpeg.len() + 36);
        exif_jpeg.extend_from_slice(&[0xFF, 0xD8]); // SOI
        exif_jpeg.extend_from_slice(&[0xFF, 0xE1, 0x00, 0x22]); // APP1, length 34
        exif_jpeg.extend_from_slice(b"Exif\0\0"); // 6 bytes
        exif_jpeg.extend_from_slice(b"MM"); // Big-endian TIFF
        exif_jpeg.extend_from_slice(&[0x00, 0x2A, 0x00, 0x00, 0x00, 0x08]); // Magic 42, IFD0 @ 8
        exif_jpeg.extend_from_slice(&[0x00, 0x01]); // 1 entry
        exif_jpeg.extend_from_slice(&[
            0x01, 0x12, // Tag: Orientation (274)
            0x00, 0x03, // Type: SHORT
            0x00, 0x00, 0x00, 0x01, // Count: 1
            0x00, 0x06, 0x00, 0x00, // Value: 6 (Rotate 90° CW)
        ]);
        exif_jpeg.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]); // Next IFD = 0
        exif_jpeg.extend_from_slice(&raw_jpeg[2..]);

        let decoded = decode_image_attachment(&ImageAttachmentInput {
            file_name: "phone-portrait.jpg".into(),
            mime_type: "image/jpeg".into(),
            base64_data: base64::engine::general_purpose::STANDARD.encode(&exif_jpeg),
            width: Some(32),
            height: Some(16),
        })
        .unwrap();

        // Orientation=6 rotates 32x16 -> 16x32 upright and moves red corner from top-left to top-right
        assert_eq!(decoded.width, Some(16));
        assert_eq!(decoded.height, Some(32));
        let upright = image::load_from_memory(&decoded.bytes).unwrap().to_rgb8();
        assert_eq!(upright.dimensions(), (16, 32));
        let top_right = upright.get_pixel(13, 2).0;
        let top_left = upright.get_pixel(2, 2).0;
        assert!(
            top_right[0] > 180 && top_right[2] < 80,
            "expected red corner at top-right after 90° CW EXIF rotation, got {top_right:?}"
        );
        assert!(
            top_left[2] > 180 && top_left[0] < 80,
            "expected blue at top-left after 90° CW EXIF rotation, got {top_left:?}"
        );

        // 2. Zero-copy alpha detection verifies both opaque and transparent RGBA images
        let opaque_rgba = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([10, 20, 30, 255]),
        ));
        let transparent_rgba = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([10, 20, 30, 128]),
        ));
        assert!(is_image_opaque(&opaque_rgba));
        assert!(!is_image_opaque(&transparent_rgba));

        // 3. Corrupt raw bytes are rejected cleanly instead of silently passing through
        let corrupt = decode_image_attachment(&ImageAttachmentInput {
            file_name: "corrupt.png".into(),
            mime_type: "image/png".into(),
            base64_data: base64::engine::general_purpose::STANDARD.encode(b"not-a-real-png"),
            width: Some(512),
            height: Some(512),
        });
        assert!(matches!(corrupt, Err(AppError::InvalidInput(_))));

        // 4. Over-limit dimensions (> 16384px) are rejected cleanly by ImageReader::limits
        let over_limit_img = image::GrayImage::new(MAX_DECODE_IMAGE_DIMENSION + 1, 1);
        let mut over_limit_png = Vec::new();
        DynamicImage::ImageLuma8(over_limit_img)
            .write_to(&mut Cursor::new(&mut over_limit_png), ImageFormat::Png)
            .unwrap();
        let bomb_res = decode_image_attachment(&ImageAttachmentInput {
            file_name: "too-wide.png".into(),
            mime_type: "image/png".into(),
            base64_data: base64::engine::general_purpose::STANDARD.encode(&over_limit_png),
            width: None,
            height: None,
        });
        assert!(matches!(bomb_res, Err(AppError::InvalidInput(_))));
    }

    #[test]
    fn decode_image_attachment_normalizes_sniffed_format_over_declared_mime() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let db = Database::open(&paths.db_path()).unwrap();
        let conv = db
            .create_conversation(Some("تشخیص فرمت".into()), None, None)
            .unwrap();
        let msg = db
            .insert_message(&conv.id, None, "user", "بررسی", None, 2, 0.0)
            .unwrap();

        // 1. PNG bytes uploaded with mismatched declared MIME image/jpeg (.jpg) must be
        // normalized and persisted as image/png (png) to prevent provider media_type 400s.
        let png_bytes = make_solid_png_bytes(64, 48, [12, 160, 220]);
        let png_b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
        let decoded_png = decode_image_attachment(&ImageAttachmentInput {
            file_name: "misnamed.jpg".into(),
            mime_type: "image/jpeg".into(),
            base64_data: format!("data:image/jpeg;base64,{png_b64}"),
            width: Some(64),
            height: Some(48),
        })
        .unwrap();
        assert_eq!(decoded_png.mime_type, "image/png");
        assert_eq!(decoded_png.ext, "png");
        assert_eq!(decoded_png.width, Some(64));
        assert_eq!(decoded_png.height, Some(48));

        let persisted = persist_message_images(&paths, &db, &msg.id, &[decoded_png]).unwrap();
        assert_eq!(persisted.len(), 1);
        assert_eq!(persisted[0].mime_type, "image/png");
        assert!(
            persisted[0].file_path.ends_with(".png"),
            "expected persisted file to use .png extension, got {}",
            persisted[0].file_path
        );
        assert!(persisted[0]
            .data_url
            .as_deref()
            .unwrap()
            .starts_with("data:image/png;base64,"));

        // 2. Oversized JPEG bytes disguised as image/gif must NOT bypass 1280px downscaling.
        let large_rgb = image::RgbImage::from_pixel(2000, 1000, image::Rgb([30, 80, 140]));
        let jpeg_bytes = encode_normalized_jpeg(&DynamicImage::ImageRgb8(large_rgb), 90).unwrap();
        let fake_gif = decode_image_attachment(&ImageAttachmentInput {
            file_name: "disguised.gif".into(),
            mime_type: "image/gif".into(),
            base64_data: base64::engine::general_purpose::STANDARD.encode(&jpeg_bytes),
            width: Some(2000),
            height: Some(1000),
        })
        .unwrap();
        assert_eq!(fake_gif.mime_type, "image/jpeg");
        assert_eq!(fake_gif.ext, "jpg");
        assert_eq!(fake_gif.width, Some(1280));
        assert_eq!(fake_gif.height, Some(640));

        // 3. Unsupported sniffed format (BMP magic header) declared as image/png is rejected.
        let bmp_header: [u8; 58] = [
            b'B', b'M', 58, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0,
            1, 0, 24, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 255, 0,
        ];
        let bmp_res = decode_image_attachment(&ImageAttachmentInput {
            file_name: "fake.png".into(),
            mime_type: "image/png".into(),
            base64_data: base64::engine::general_purpose::STANDARD.encode(bmp_header),
            width: Some(1),
            height: Some(1),
        });
        assert!(matches!(bmp_res, Err(AppError::InvalidInput(_))));
    }

    #[test]
    fn mcp_tool_loop_preserves_multimodal_image_dimensions_in_token_budget() {
        let mut messages = vec![
            ChatMessagePayload {
                role: "system".into(),
                content: "sys".into(),
                images: Vec::new(),
            },
            ChatMessagePayload {
                role: "user".into(),
                content: "inspect".into(),
                images: vec![ChatImagePart {
                    mime_type: "image/png".into(),
                    base64_data: "AA==".into(),
                    width: Some(1280),
                    height: Some(720),
                }],
            },
        ];
        let mut active_idx = 1;
        let res = append_mcp_tool_turn_within_budget(
            &mut messages,
            &mut active_idx,
            "<tool_call>{\"name\":\"fs__stat\",\"arguments\":{}}</tool_call>".into(),
            "fs__stat",
            false,
            "ok",
            8192,
            None,
        );
        // 1280x720 image alone is 1212 tokens (vs 512 default fallback)
        assert!(
            res.estimated_tokens > 1212,
            "MCP tool loop must preserve real 1280x720 image dimensions (got {})",
            res.estimated_tokens
        );
    }
}
