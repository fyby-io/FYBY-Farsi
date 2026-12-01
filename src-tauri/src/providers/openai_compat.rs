use std::net::IpAddr;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::error::{detect_context_exceeded, extract_provider_error_detail, AppError};

use super::llama_cpp::{parse_openai_sse_stream, DEFAULT_SSE_IDLE_TIMEOUT};
use super::{
    serialize_openai_messages, ChatCompletionRequest, ChatImagePart, ChatMessagePayload,
    CompletionStats, InferenceProvider, ProviderHealth, ProviderModelInfo, StreamDelta,
};

const REMOTE_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RemoteApiFormat {
    OpenAiCompatible, // Ollama, magnitude serve, vLLM, OpenAI
    AnthropicMessages,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProviderConfig {
    pub id: String,
    pub label: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub default_model: String,
    pub format: RemoteApiFormat,
}

/// Validates and normalizes a user-supplied remote provider base URL:
/// trims whitespace, requires `http://` or `https://` with a valid host,
/// and strips redundant `/v1`, `/v1/chat/completions`, `/v1/messages`,
/// `/v1/models`, `/v1/embeddings`, and trailing slashes so endpoints never
/// become `/v1/v1/...`.
pub fn normalize_remote_base_url(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "نشانی پایه سرور راه دور نمی‌تواند خالی باشد.".into(),
        ));
    }

    let mut parsed = Url::parse(trimmed).map_err(|_| {
        AppError::InvalidInput(
            "نشانی سرور نامعتبر است. لطفاً یک نشانی کامل مانند http://127.0.0.1:11434 یا https://api.openai.com وارد کنید."
                .into(),
        )
    })?;

    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AppError::InvalidInput(
            "نشانی سرور باید با http:// یا https:// شروع شود.".into(),
        ));
    }

    if parsed.host_str().is_none() {
        return Err(AppError::InvalidInput(
            "نام میزبان (Host) در نشانی سرور یافت نشد.".into(),
        ));
    }

    parsed.set_query(None);
    parsed.set_fragment(None);

    let mut path = parsed.path().trim_end_matches('/').to_string();
    let lower = path.to_ascii_lowercase();
    for suffix in [
        "/v1/chat/completions",
        "/v1/messages",
        "/v1/models",
        "/v1/embeddings",
        "/v1",
    ] {
        if lower.ends_with(suffix) {
            let new_len = path.len() - suffix.len();
            path.truncate(new_len);
            path = path.trim_end_matches('/').to_string();
            break;
        }
    }

    parsed.set_path(&path);
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

/// Returns true when the target URL resolves to loopback (`127.0.0.1`, `localhost`, `::1`),
/// so callers route through the `.no_proxy()` client to avoid VPN/proxy interception.
pub fn is_loopback_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw.trim()) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Sanitizes message history for Anthropic's strict alternating `user`/`assistant`
/// contract: removes system/empty turns, merges consecutive same-role messages,
/// preserves multimodal `image` base64 source blocks, and ensures the sequence
/// begins with a `user` turn.
pub fn sanitize_anthropic_messages(messages: &[ChatMessagePayload]) -> Vec<Value> {
    let mut merged: Vec<(String, Vec<String>, Vec<ChatImagePart>)> = Vec::new();
    for msg in messages {
        if msg.role == "system" {
            continue;
        }
        let text = msg.content.trim();
        if text.is_empty() && msg.images.is_empty() {
            continue;
        }
        let role = if msg.role == "assistant" {
            "assistant"
        } else {
            "user"
        };
        if let Some((last_role, last_texts, last_images)) = merged.last_mut() {
            if last_role == role {
                if !text.is_empty() {
                    last_texts.push(text.to_string());
                }
                last_images.extend(msg.images.iter().cloned());
                continue;
            }
        }
        let texts = if text.is_empty() {
            Vec::new()
        } else {
            vec![text.to_string()]
        };
        merged.push((role.to_string(), texts, msg.images.clone()));
    }

    // Anthropic requires the first message to have role "user"
    while merged.first().is_some_and(|(r, _, _)| r != "user") {
        merged.remove(0);
    }

    merged
        .into_iter()
        .map(|(role, texts, images)| {
            let joined = texts.join("\n\n");
            if images.is_empty() {
                json!({ "role": role, "content": joined })
            } else {
                let mut blocks = Vec::with_capacity(images.len() + 1);
                for img in images {
                    blocks.push(json!({
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": img.mime_type,
                            "data": img.base64_data,
                        }
                    }));
                }
                if !joined.is_empty() {
                    blocks.push(json!({
                        "type": "text",
                        "text": joined,
                    }));
                }
                json!({ "role": role, "content": blocks })
            }
        })
        .collect()
}

/// Optional HTTP/SSE adapter implementing `InferenceProvider` for external
/// OpenAI-compatible (Ollama, `magnitude serve`, vLLM, cloud) and Anthropic endpoints.
pub struct RemoteHttpProvider {
    config: RemoteProviderConfig,
    http: Client,
}

impl RemoteHttpProvider {
    pub fn new(config: RemoteProviderConfig, http: Client) -> Self {
        Self { config, http }
    }

    /// Selects the `.no_proxy()` `local_http` client automatically when the remote
    /// provider targets a loopback address (`localhost`, `127.0.0.1`, `::1`).
    pub fn with_clients(
        config: RemoteProviderConfig,
        external_http: Client,
        local_http: Client,
    ) -> Self {
        let client = if is_loopback_url(&config.base_url) {
            local_http
        } else {
            external_http
        };
        Self {
            config,
            http: client,
        }
    }

    fn normalized_base_url(&self) -> Result<String, AppError> {
        normalize_remote_base_url(&self.config.base_url)
    }

    fn apply_auth(&self, mut req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self.config.format {
            RemoteApiFormat::OpenAiCompatible => {
                if let Some(key) = self
                    .config
                    .api_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                {
                    req = req.bearer_auth(key);
                }
            }
            RemoteApiFormat::AnthropicMessages => {
                req = req.header("anthropic-version", "2023-06-01");
                if let Some(key) = self
                    .config
                    .api_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                {
                    req = req.header("x-api-key", key);
                }
            }
        }
        req
    }

    /// Single-call connection probe & model discovery (with Ollama `/api/tags`
    /// fallback when `/v1/models` returns 404/405). Never fabricates fake models on error.
    pub async fn probe_and_list_models(
        &self,
    ) -> Result<(ProviderHealth, Vec<ProviderModelInfo>), AppError> {
        let base = self.normalized_base_url()?;
        let models_url = format!("{base}/v1/models");
        let resp = self
            .apply_auth(self.http.get(&models_url).timeout(REMOTE_PROBE_TIMEOUT))
            .send()
            .await?;

        let status = resp.status();
        if status.is_success() {
            let body: Value = resp.json().await?;
            let models = parse_models_list(&body);
            return Ok((
                ProviderHealth {
                    ok: true,
                    provider_id: self.config.id.clone(),
                    detail: format!("{} (HTTP {})", self.config.label, status.as_u16()),
                },
                models,
            ));
        }

        // Fallback to Ollama's native `/api/tags` when `/v1/models` returns 404/405
        if self.config.format == RemoteApiFormat::OpenAiCompatible
            && matches!(status.as_u16(), 404 | 405)
        {
            let ollama_url = format!("{base}/api/tags");
            if let Ok(ollama_resp) = self
                .apply_auth(self.http.get(&ollama_url).timeout(REMOTE_PROBE_TIMEOUT))
                .send()
                .await
            {
                if ollama_resp.status().is_success() {
                    if let Ok(body) = ollama_resp.json::<Value>().await {
                        let models = parse_ollama_tags(&body);
                        return Ok((
                            ProviderHealth {
                                ok: true,
                                provider_id: self.config.id.clone(),
                                detail: format!("{} (Ollama /api/tags)", self.config.label),
                            },
                            models,
                        ));
                    }
                }
            }
        }

        let err_body = resp.text().await.unwrap_or_default();
        Err(AppError::from_http_status(status.as_u16(), &err_body))
    }
}

fn parse_models_list(body: &Value) -> Vec<ProviderModelInfo> {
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

fn parse_ollama_tags(body: &Value) -> Vec<ProviderModelInfo> {
    body.get("models")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let id = item
                        .get("name")
                        .or_else(|| item.get("model"))
                        .and_then(|v| v.as_str())?
                        .to_string();
                    Some(ProviderModelInfo {
                        id,
                        owned_by: Some("ollama".to_string()),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[async_trait]
impl InferenceProvider for RemoteHttpProvider {
    fn id(&self) -> &str {
        &self.config.id
    }

    async fn health(&self) -> Result<ProviderHealth, AppError> {
        let (health, _) = self.probe_and_list_models().await?;
        Ok(health)
    }

    async fn list_models(&self) -> Result<Vec<ProviderModelInfo>, AppError> {
        let (_, models) = self.probe_and_list_models().await?;
        Ok(models)
    }

    async fn tokenize(&self, text: &str) -> Result<usize, AppError> {
        Ok((text.chars().count() / 3).max(1))
    }

    async fn embeddings(&self, inputs: Vec<String>) -> Result<Vec<Vec<f32>>, AppError> {
        if self.config.format != RemoteApiFormat::OpenAiCompatible {
            return Err(AppError::Provider(
                "Embeddings are only supported on OpenAI-compatible endpoints".into(),
            ));
        }
        let base = self.normalized_base_url()?;
        let req = self
            .apply_auth(self.http.post(format!("{base}/v1/embeddings")))
            .timeout(Duration::from_secs(30))
            .json(&json!({ "model": self.config.default_model, "input": inputs }));
        let resp = req.send().await?;
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            return Err(AppError::from_http_status(status, &body));
        }
        let body: Value = resp.json().await?;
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
        Ok(out)
    }

    async fn stream_chat(
        &self,
        request: ChatCompletionRequest,
        cancel: CancellationToken,
        mut on_delta: Box<dyn FnMut(StreamDelta) + Send>,
    ) -> Result<CompletionStats, AppError> {
        let base = self.normalized_base_url()?;
        let model = if request.model.trim().is_empty() {
            self.config.default_model.clone()
        } else {
            request.model.clone()
        };

        match self.config.format {
            RemoteApiFormat::OpenAiCompatible => {
                let serialized_messages = serialize_openai_messages(&request.messages);
                let mut payload = json!({
                    "model": model,
                    "messages": serialized_messages,
                    "temperature": request.temperature,
                    "top_p": request.top_p,
                    "stream": true,
                });
                if let Some(max_tokens) = request.max_tokens {
                    payload["max_tokens"] = json!(max_tokens);
                }

                let req = self
                    .apply_auth(self.http.post(format!("{base}/v1/chat/completions")))
                    .json(&payload);

                let resp = tokio::select! {
                    _ = cancel.cancelled() => {
                        return Ok(CompletionStats {
                            total_tokens: 0,
                            tokens_per_sec: 0.0,
                            cancelled: true,
                            finish_reason: Some("cancelled".to_string()),
                        });
                    }
                    r = req.send() => r?,
                };

                if !resp.status().is_success() {
                    let status = resp.status().as_u16();
                    let body = resp.text().await.unwrap_or_default();
                    return Err(AppError::from_http_status(status, &body));
                }

                parse_openai_sse_stream(resp, cancel, &mut *on_delta).await
            }
            RemoteApiFormat::AnthropicMessages => {
                let system_prompt: String = request
                    .messages
                    .iter()
                    .filter(|m| m.role == "system")
                    .map(|m| m.content.trim())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");

                let messages = sanitize_anthropic_messages(&request.messages);

                let mut payload = json!({
                    "model": model,
                    "max_tokens": request.max_tokens.unwrap_or(2048),
                    "temperature": request.temperature,
                    "messages": messages,
                    "stream": true,
                });
                if !system_prompt.is_empty() {
                    payload["system"] = json!(system_prompt);
                }

                let req = self
                    .apply_auth(self.http.post(format!("{base}/v1/messages")))
                    .json(&payload);

                let resp = tokio::select! {
                    _ = cancel.cancelled() => {
                        return Ok(CompletionStats {
                            total_tokens: 0,
                            tokens_per_sec: 0.0,
                            cancelled: true,
                            finish_reason: Some("cancelled".to_string()),
                        });
                    }
                    r = req.send() => r?,
                };

                if !resp.status().is_success() {
                    let status = resp.status().as_u16();
                    let body = resp.text().await.unwrap_or_default();
                    return Err(AppError::from_http_status(status, &body));
                }

                parse_anthropic_sse_stream(resp, cancel, &mut *on_delta).await
            }
        }
    }
}

pub async fn parse_anthropic_sse_stream(
    resp: reqwest::Response,
    cancel: CancellationToken,
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
) -> Result<CompletionStats, AppError> {
    parse_anthropic_sse_stream_with_timeout(resp, cancel, DEFAULT_SSE_IDLE_TIMEOUT, on_delta).await
}

pub async fn parse_anthropic_sse_stream_with_timeout(
    resp: reqwest::Response,
    cancel: CancellationToken,
    idle_timeout: Duration,
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
) -> Result<CompletionStats, AppError> {
    let started = Instant::now();
    let mut byte_stream = resp.bytes_stream();
    let mut raw_buf: Vec<u8> = Vec::with_capacity(4096);
    let mut total_tokens = 0usize;
    let mut finish_reason: Option<String> = None;
    let mut in_thinking = false;

    loop {
        let next_chunk = tokio::select! {
            _ = cancel.cancelled() => {
                let elapsed = started.elapsed().as_secs_f64().max(0.001);
                return Ok(CompletionStats {
                    total_tokens,
                    tokens_per_sec: total_tokens as f64 / elapsed,
                    cancelled: true,
                    finish_reason: Some("cancelled".to_string()),
                });
            }
            res = tokio::time::timeout(idle_timeout, byte_stream.next()) => {
                match res {
                    Ok(chunk_opt) => chunk_opt,
                    Err(_) => return Err(AppError::StreamTimeout),
                }
            }
        };

        let Some(chunk_res) = next_chunk else {
            break;
        };
        let chunk = chunk_res?;
        raw_buf.extend_from_slice(&chunk);

        while let Some(pos) = raw_buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = raw_buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line_bytes).trim().to_string();

            if process_anthropic_sse_line(
                &line,
                &mut total_tokens,
                &mut finish_reason,
                &mut in_thinking,
                on_delta,
            )? {
                let elapsed = started.elapsed().as_secs_f64().max(0.001);
                return Ok(CompletionStats {
                    total_tokens,
                    tokens_per_sec: total_tokens as f64 / elapsed,
                    cancelled: false,
                    finish_reason: finish_reason.or_else(|| Some("stop".to_string())),
                });
            }
        }
    }

    if !raw_buf.is_empty() {
        let line = String::from_utf8_lossy(&raw_buf).trim().to_string();
        let _ = process_anthropic_sse_line(
            &line,
            &mut total_tokens,
            &mut finish_reason,
            &mut in_thinking,
            on_delta,
        )?;
    }

    if in_thinking {
        on_delta(StreamDelta {
            text: "</think>\n".to_string(),
            finish_reason: None,
        });
    }

    let elapsed = started.elapsed().as_secs_f64().max(0.001);
    Ok(CompletionStats {
        total_tokens,
        tokens_per_sec: total_tokens as f64 / elapsed,
        cancelled: false,
        finish_reason: finish_reason.or_else(|| Some("stop".to_string())),
    })
}

/// Processes a single Anthropic SSE line. Returns `Ok(true)` on `message_stop`.
fn process_anthropic_sse_line(
    line: &str,
    total_tokens: &mut usize,
    finish_reason: &mut Option<String>,
    in_thinking: &mut bool,
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
) -> Result<bool, AppError> {
    let Some(data) = line.strip_prefix("data:") else {
        return Ok(false);
    };
    let data = data.trim();
    if data.is_empty() {
        return Ok(false);
    }

    let Ok(val) = serde_json::from_str::<Value>(data) else {
        return Ok(false);
    };

    let ev_type = val.get("type").and_then(|t| t.as_str()).unwrap_or("");
    match ev_type {
        "error" => {
            if let Some((prompt_tokens, ctx_limit)) = detect_context_exceeded(data) {
                return Err(AppError::ContextLengthExceeded {
                    prompt_tokens,
                    ctx_limit,
                });
            }
            let err_type = val
                .get("error")
                .and_then(|e| e.get("type"))
                .and_then(|t| t.as_str())
                .unwrap_or("api_error");
            let detail = extract_provider_error_detail(data);
            if err_type == "overloaded_error" {
                return Err(AppError::Provider(format!("HTTP 529 overloaded: {detail}")));
            }
            if err_type == "rate_limit_error" {
                return Err(AppError::Provider(format!("HTTP 429 rate_limit: {detail}")));
            }
            if err_type == "authentication_error" {
                return Err(AppError::Provider(format!("HTTP 401 authentication: {detail}")));
            }
            return Err(AppError::Provider(format!("{err_type}: {detail}")));
        }
        "content_block_start" => {
            let block_type = val
                .get("content_block")
                .and_then(|b| b.get("type"))
                .and_then(|t| t.as_str());
            if block_type == Some("thinking") && !*in_thinking {
                *in_thinking = true;
                on_delta(StreamDelta {
                    text: "<think>".to_string(),
                    finish_reason: None,
                });
            }
        }
        "content_block_delta" => {
            let delta = val.get("delta");
            let delta_type = delta
                .and_then(|d| d.get("type"))
                .and_then(|t| t.as_str())
                .unwrap_or("");
            if delta_type == "thinking_delta" {
                if let Some(thinking) = delta.and_then(|d| d.get("thinking")).and_then(|t| t.as_str())
                {
                    if !thinking.is_empty() {
                        let mut out = String::new();
                        if !*in_thinking {
                            out.push_str("<think>");
                            *in_thinking = true;
                        }
                        out.push_str(thinking);
                        *total_tokens += 1;
                        on_delta(StreamDelta {
                            text: out,
                            finish_reason: None,
                        });
                    }
                }
            } else if let Some(text) = delta.and_then(|d| d.get("text")).and_then(|t| t.as_str()) {
                if !text.is_empty() {
                    let mut out = String::new();
                    if *in_thinking {
                        out.push_str("</think>\n");
                        *in_thinking = false;
                    }
                    out.push_str(text);
                    *total_tokens += 1;
                    on_delta(StreamDelta {
                        text: out,
                        finish_reason: None,
                    });
                }
            }
        }
        "content_block_stop" => {
            if *in_thinking {
                *in_thinking = false;
                on_delta(StreamDelta {
                    text: "</think>\n".to_string(),
                    finish_reason: None,
                });
            }
        }
        "message_delta" => {
            if let Some(sr) = val
                .get("delta")
                .and_then(|d| d.get("stop_reason"))
                .and_then(|s| s.as_str())
            {
                *finish_reason = Some(sr.to_string());
            }
            if let Some(out_tokens) = val
                .get("usage")
                .and_then(|u| u.get("output_tokens"))
                .and_then(|n| n.as_u64())
            {
                if (out_tokens as usize) > *total_tokens {
                    *total_tokens = out_tokens as usize;
                }
            }
        }
        "message_stop" => {
            if *in_thinking {
                *in_thinking = false;
                on_delta(StreamDelta {
                    text: "</think>\n".to_string(),
                    finish_reason: None,
                });
            }
            return Ok(true);
        }
        _ => {}
    }

    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_remote_urls_without_double_v1() {
        assert_eq!(
            normalize_remote_base_url("  https://api.openai.com/v1/  ").unwrap(),
            "https://api.openai.com"
        );
        assert_eq!(
            normalize_remote_base_url("http://127.0.0.1:11434/v1").unwrap(),
            "http://127.0.0.1:11434"
        );
        assert_eq!(
            normalize_remote_base_url("https://openrouter.ai/api/v1").unwrap(),
            "https://openrouter.ai/api"
        );
        assert_eq!(
            normalize_remote_base_url("http://localhost:1234/v1/chat/completions").unwrap(),
            "http://localhost:1234"
        );
        assert_eq!(
            normalize_remote_base_url("https://api.anthropic.com/v1/messages/").unwrap(),
            "https://api.anthropic.com"
        );
        assert!(normalize_remote_base_url("ftp://example.com").is_err());
        assert!(normalize_remote_base_url("   ").is_err());
    }

    #[test]
    fn detects_loopback_urls_accurately() {
        assert!(is_loopback_url("http://127.0.0.1:11434/v1"));
        assert!(is_loopback_url("http://localhost:1234"));
        assert!(is_loopback_url("http://[::1]:8080"));
        assert!(!is_loopback_url("https://api.openai.com/v1"));
        assert!(!is_loopback_url("https://api.anthropic.com"));
    }

    #[test]
    fn sanitizes_anthropic_turn_alternation() {
        let msgs = vec![
            ChatMessagePayload { role: "system".into(), content: "sys".into(), images: Vec::new() },
            ChatMessagePayload { role: "assistant".into(), content: "orphan".into(), images: Vec::new() },
            ChatMessagePayload { role: "user".into(), content: "سلام".into(), images: Vec::new() },
            ChatMessagePayload { role: "user".into(), content: "ادامه سوال".into(), images: Vec::new() },
            ChatMessagePayload { role: "assistant".into(), content: "   ".into(), images: Vec::new() },
            ChatMessagePayload { role: "assistant".into(), content: "پاسخ".into(), images: Vec::new() },
        ];
        let sanitized = sanitize_anthropic_messages(&msgs);
        assert_eq!(sanitized.len(), 2);
        assert_eq!(sanitized[0]["role"], "user");
        assert_eq!(sanitized[0]["content"], "سلام\n\nادامه سوال");
        assert_eq!(sanitized[1]["role"], "assistant");
        assert_eq!(sanitized[1]["content"], "پاسخ");
    }

    #[test]
    fn serializes_multimodal_images_for_openai_and_anthropic() {
        let img = ChatImagePart {
            mime_type: "image/png".into(),
            base64_data: "iVBORw0KGgo=".into(),
        };
        let msgs = vec![ChatMessagePayload {
            role: "user".into(),
            content: "این تصویر چیست؟".into(),
            images: vec![img],
        }];

        let openai = serialize_openai_messages(&msgs);
        let openai_parts = openai[0]["content"].as_array().unwrap();
        assert_eq!(openai_parts.len(), 2);
        assert_eq!(openai_parts[0]["type"], "image_url");
        assert_eq!(openai_parts[0]["image_url"]["url"], "data:image/png;base64,iVBORw0KGgo=");
        assert_eq!(openai_parts[1]["type"], "text");
        assert_eq!(openai_parts[1]["text"], "این تصویر چیست؟");

        let anthropic = sanitize_anthropic_messages(&msgs);
        let anth_parts = anthropic[0]["content"].as_array().unwrap();
        assert_eq!(anth_parts.len(), 2);
        assert_eq!(anth_parts[0]["type"], "image");
        assert_eq!(anth_parts[0]["source"]["type"], "base64");
        assert_eq!(anth_parts[0]["source"]["media_type"], "image/png");
        assert_eq!(anth_parts[0]["source"]["data"], "iVBORw0KGgo=");
        assert_eq!(anth_parts[1]["type"], "text");
    }
}
