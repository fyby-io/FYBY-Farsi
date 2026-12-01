pub mod llama_cpp;
pub mod openai_compat;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionStats {
    pub total_tokens: usize,
    pub tokens_per_sec: f64,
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
