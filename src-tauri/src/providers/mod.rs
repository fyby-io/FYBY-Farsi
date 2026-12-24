pub mod llama_cpp;
pub mod openai_compat;
mod sse;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::error::AppError;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatImagePart {
    pub mime_type: String,
    pub base64_data: String,
    #[serde(default, skip_serializing)]
    pub width: Option<u32>,
    #[serde(default, skip_serializing)]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessagePayload {
    pub role: String, // "system" | "user" | "assistant"
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ChatImagePart>,
}

/// Serializes chat messages for OpenAI-compatible endpoints (`llama-server`, Ollama, vLLM,
/// OpenAI, OpenRouter): emits standard string `content` for text-only turns and standard
/// multimodal `[{type: "image_url", ...}, {type: "text", ...}]` arrays when images are attached.
pub fn serialize_openai_messages(messages: &[ChatMessagePayload]) -> Vec<Value> {
    messages
        .iter()
        .map(|msg| {
            if msg.images.is_empty() {
                json!({
                    "role": msg.role,
                    "content": msg.content,
                })
            } else {
                let mut parts = Vec::with_capacity(msg.images.len() + 1);
                for img in &msg.images {
                    parts.push(json!({
                        "type": "image_url",
                        "image_url": {
                            "url": format!("data:{};base64,{}", img.mime_type, img.base64_data)
                        }
                    }));
                }
                if !msg.content.trim().is_empty() {
                    parts.push(json!({
                        "type": "text",
                        "text": msg.content,
                    }));
                }
                json!({
                    "role": msg.role,
                    "content": parts,
                })
            }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatCompletionRequest {
    pub model: String,
    pub messages: Vec<ChatMessagePayload>,
    pub temperature: f32,
    pub top_p: f32,
    pub repeat_penalty: f32,
    pub max_tokens: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamDelta {
    pub text: String,
    pub finish_reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionStats {
    pub total_tokens: usize,
    pub tokens_per_sec: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<f64>,
    pub cancelled: bool,
    pub finish_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderHealth {
    pub ok: bool,
    pub provider_id: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelInfo {
    pub id: String,
    pub owned_by: Option<String>,
}

/// Parses an OpenAI-compatible `/v1/models` JSON response body into `ProviderModelInfo` items.
pub(crate) fn parse_models_list(body: &Value) -> Vec<ProviderModelInfo> {
    body.get("data")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let id = item.get("id")?.as_str()?.to_string();
                    let owned_by = item
                        .get("owned_by")
                        .and_then(|v| v.as_str())
                        .map(String::from);
                    Some(ProviderModelInfo { id, owned_by })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Parses an OpenAI-compatible `/v1/embeddings` JSON response body into float vectors.
pub(crate) fn parse_embeddings_list(body: &Value) -> Vec<Vec<f32>> {
    let mut out = Vec::new();
    if let Some(data) = body.get("data").and_then(|d| d.as_array()) {
        for item in data {
            if let Some(arr) = item.get("embedding").and_then(|e| e.as_array()) {
                out.push(
                    arr.iter()
                        .filter_map(|v| v.as_f64().map(|f| f as f32))
                        .collect(),
                );
            }
        }
    }
    out
}

/// Pluggable inference backend trait.
/// Primary implementation: managed `llama-server.exe` sidecar (`LlamaCppProvider`).
/// Secondary implementations: OpenAI-compatible & Anthropic HTTP+SSE adapters
/// (`RemoteHttpProvider`) for Ollama, `magnitude serve`, vLLM, or cloud APIs.
#[async_trait]
pub trait InferenceProvider: Send + Sync {
    fn id(&self) -> &str;

    async fn health(&self) -> Result<ProviderHealth, AppError>;

    async fn list_models(&self) -> Result<Vec<ProviderModelInfo>, AppError>;

    async fn tokenize(&self, text: &str) -> Result<usize, AppError>;

    async fn embeddings(&self, inputs: Vec<String>) -> Result<Vec<Vec<f32>>, AppError>;

    async fn stream_chat(
        &self,
        request: ChatCompletionRequest,
        cancel: CancellationToken,
        on_delta: Box<dyn FnMut(StreamDelta) + Send>,
    ) -> Result<CompletionStats, AppError>;
}
