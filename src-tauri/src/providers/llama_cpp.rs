use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_util::StreamExt;
use reqwest::Client;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::error::{detect_context_exceeded, extract_provider_error_detail, AppError};
use crate::sidecar::{detect_oom_line, SidecarManager};

use super::{
    serialize_openai_messages, ChatCompletionRequest, CompletionStats, InferenceProvider,
    ProviderHealth, ProviderModelInfo, StreamDelta,
};

pub const DEFAULT_SSE_IDLE_TIMEOUT: Duration = Duration::from_secs(180);
const METADATA_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Default `InferenceProvider` talking exclusively over `127.0.0.1` to the
/// managed `llama-server.exe` child sidecar with per-launch bearer auth.
pub struct LlamaCppProvider {
    sidecar: Arc<SidecarManager>,
    http: Client,
}

impl LlamaCppProvider {
    pub fn new(sidecar: Arc<SidecarManager>, http: Client) -> Self {
        Self { sidecar, http }
    }
}

#[async_trait]
impl InferenceProvider for LlamaCppProvider {
    fn id(&self) -> &str {
        "llama-cpp-local"
    }

    async fn health(&self) -> Result<ProviderHealth, AppError> {
        let (base_url, api_key, cfg) = self.sidecar.active_endpoint().await?;
        let resp = self
            .http
            .get(format!("{base_url}/health"))
            .bearer_auth(&api_key)
            .timeout(METADATA_REQUEST_TIMEOUT)
            .send()
            .await?;

        Ok(ProviderHealth {
            ok: resp.status().is_success(),
            provider_id: self.id().to_string(),
            detail: format!("{} ({})", cfg.model_name, cfg.backend),
        })
    }

    async fn list_models(&self) -> Result<Vec<ProviderModelInfo>, AppError> {
        let (base_url, api_key, _) = self.sidecar.active_endpoint().await?;
        let resp = self
            .http
            .get(format!("{base_url}/v1/models"))
            .bearer_auth(&api_key)
            .timeout(METADATA_REQUEST_TIMEOUT)
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            return Err(AppError::from_http_status(status, &body));
        }

        let body: Value = resp.json().await?;
        let models = body
            .get("data")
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
            .unwrap_or_default();

        Ok(models)
    }

    async fn tokenize(&self, text: &str) -> Result<usize, AppError> {
        let (base_url, api_key, _) = self.sidecar.active_endpoint().await?;
        let resp = self
            .http
            .post(format!("{base_url}/tokenize"))
            .bearer_auth(&api_key)
            .timeout(METADATA_REQUEST_TIMEOUT)
            .json(&json!({ "content": text }))
            .send()
            .await?;

        if !resp.status().is_success() {
            // Fallback character heuristic if endpoint disabled
            return Ok((text.chars().count() / 3).max(1));
        }

        let body: Value = resp.json().await?;
        Ok(body
            .get("tokens")
            .and_then(|t| t.as_array())
            .map(|a| a.len())
            .unwrap_or_else(|| (text.chars().count() / 3).max(1)))
    }

    async fn embeddings(&self, inputs: Vec<String>) -> Result<Vec<Vec<f32>>, AppError> {
        let (base_url, api_key, _) = self.sidecar.active_endpoint().await?;
        let resp = self
            .http
            .post(format!("{base_url}/v1/embeddings"))
            .bearer_auth(&api_key)
            .json(&json!({ "input": inputs }))
            .send()
            .await?;

        if !resp.status().is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(AppError::Provider(format!("Embeddings failed: {txt}")));
        }

        let body: Value = resp.json().await?;
        let mut out = Vec::new();
        if let Some(data) = body.get("data").and_then(|d| d.as_array()) {
            for item in data {
                if let Some(vec_vals) = item.get("embedding").and_then(|e| e.as_array()) {
                    let embedding: Vec<f32> = vec_vals
                        .iter()
                        .filter_map(|v| v.as_f64().map(|f| f as f32))
                        .collect();
                    out.push(embedding);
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
        let (base_url, api_key, cfg) = self.sidecar.active_endpoint().await?;

        let serialized_messages = serialize_openai_messages(&request.messages);
        let mut payload = json!({
            "model": request.model,
            "messages": serialized_messages,
            "temperature": request.temperature,
            "top_p": request.top_p,
            "repeat_penalty": request.repeat_penalty,
            "stream": true,
        });
        if let Some(max_tokens) = request.max_tokens {
            payload["max_tokens"] = json!(max_tokens);
        }

        let send_fut = self
            .http
            .post(format!("{base_url}/v1/chat/completions"))
            .bearer_auth(&api_key)
            .json(&payload)
            .send();

        let resp = tokio::select! {
            _ = cancel.cancelled() => {
                return Ok(CompletionStats {
                    total_tokens: 0,
                    tokens_per_sec: 0.0,
                    cancelled: true,
                    finish_reason: Some("cancelled".to_string()),
                });
            }
            res = send_fut => match res {
                Ok(resp) => resp,
                Err(err) => {
                    if let Some((ngl, ctx, detail)) = self.sidecar.check_oom_state().await {
                        return Err(AppError::VramOom {
                            detail,
                            suggested_ngl: Some(ngl),
                            suggested_ctx: Some(ctx),
                        });
                    }
                    return Err(err.into());
                }
            },
        };

        if !resp.status().is_success() {
            let status = resp.status();
            let err_text = resp.text().await.unwrap_or_default();
            if detect_oom_line(&err_text) {
                let (ngl, ctx, _) = crate::hardware::compute_smart_oom_fallback(
                    cfg.n_gpu_layers,
                    cfg.ctx_size,
                    cfg.model_block_count,
                );
                return Err(AppError::VramOom {
                    detail: err_text,
                    suggested_ngl: Some(ngl),
                    suggested_ctx: Some(ctx),
                });
            }
            if let Some((ngl, ctx, detail)) = self.sidecar.check_oom_state().await {
                return Err(AppError::VramOom {
                    detail,
                    suggested_ngl: Some(ngl),
                    suggested_ctx: Some(ctx),
                });
            }
            return Err(AppError::from_http_status(status.as_u16(), &err_text));
        }

        match parse_openai_sse_stream(resp, cancel, &mut *on_delta).await {
            Ok(stats) => Ok(stats),
            Err(err) => {
                if let Some((ngl, ctx, detail)) = self.sidecar.check_oom_state().await {
                    return Err(AppError::VramOom {
                        detail,
                        suggested_ngl: Some(ngl),
                        suggested_ctx: Some(ctx),
                    });
                }
                Err(err)
            }
        }
    }
}

/// Shared OpenAI-format SSE stream parser used by both local `llama-server`
/// and remote OpenAI-compatible backends (Ollama / Magnitude / vLLM / OpenAI).
///
/// Buffers raw bytes up to `b'\n'` BEFORE UTF-8 decoding so multi-byte Persian
/// characters and ZWNJ (`E2 80 8C`) split across TCP chunks never turn into `U+FFFD`.
pub async fn parse_openai_sse_stream(
    resp: reqwest::Response,
    cancel: CancellationToken,
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
) -> Result<CompletionStats, AppError> {
    parse_openai_sse_stream_with_timeout(resp, cancel, DEFAULT_SSE_IDLE_TIMEOUT, on_delta).await
}

pub async fn parse_openai_sse_stream_with_timeout(
    resp: reqwest::Response,
    cancel: CancellationToken,
    idle_timeout: Duration,
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
) -> Result<CompletionStats, AppError> {
    let started = Instant::now();
    let mut byte_stream = resp.bytes_stream();
    let mut raw_buf: Vec<u8> = Vec::with_capacity(4096);
    let mut total_tokens: usize = 0;
    let mut finish_reason: Option<String> = None;
    let mut in_reasoning = false;

    loop {
        let next_chunk = tokio::select! {
            _ = cancel.cancelled() => {
                // Dropping `byte_stream` immediately aborts the upstream HTTP connection
                // so `llama-server` halts slot generation cleanly.
                let elapsed = started.elapsed().as_secs_f64().max(0.001);
                return Ok(CompletionStats {
                    total_tokens,
                    tokens_per_sec: (total_tokens as f64) / elapsed,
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

            if let Some(done_stats) = process_openai_sse_line(
                &line,
                &started,
                &mut total_tokens,
                &mut finish_reason,
                &mut in_reasoning,
                on_delta,
            )? {
                return Ok(done_stats);
            }
        }
    }

    // Flush any final line without trailing newline
    if !raw_buf.is_empty() {
        let line = String::from_utf8_lossy(&raw_buf).trim().to_string();
        if let Some(done_stats) = process_openai_sse_line(
            &line,
            &started,
            &mut total_tokens,
            &mut finish_reason,
            &mut in_reasoning,
            on_delta,
        )? {
            return Ok(done_stats);
        }
    }

    if in_reasoning {
        on_delta(StreamDelta {
            text: "</think>\n".to_string(),
            finish_reason: None,
        });
    }

    let elapsed = started.elapsed().as_secs_f64().max(0.001);
    Ok(CompletionStats {
        total_tokens,
        tokens_per_sec: (total_tokens as f64) / elapsed,
        cancelled: false,
        finish_reason,
    })
}

fn process_openai_sse_line(
    line: &str,
    started: &Instant,
    total_tokens: &mut usize,
    finish_reason: &mut Option<String>,
    in_reasoning: &mut bool,
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
) -> Result<Option<CompletionStats>, AppError> {
    if line.is_empty() || line.starts_with(':') {
        return Ok(None);
    }

    // Some OpenAI-compatible proxies emit bare JSON error objects without `data:` prefix
    if line.starts_with('{') && line.contains("\"error\"") {
        if let Ok(json_val) = serde_json::from_str::<Value>(line) {
            if json_val.get("error").is_some_and(|v| !v.is_null()) {
                if let Some((prompt_tokens, ctx_limit)) = detect_context_exceeded(line) {
                    return Err(AppError::ContextLengthExceeded {
                        prompt_tokens,
                        ctx_limit,
                    });
                }
                return Err(AppError::Provider(extract_provider_error_detail(line)));
            }
        }
    }

    let Some(data) = line.strip_prefix("data:") else {
        return Ok(None);
    };
    let data = data.trim();
    if data == "[DONE]" {
        if *in_reasoning {
            *in_reasoning = false;
            on_delta(StreamDelta {
                text: "</think>\n".to_string(),
                finish_reason: None,
            });
        }
        let elapsed = started.elapsed().as_secs_f64().max(0.001);
        return Ok(Some(CompletionStats {
            total_tokens: *total_tokens,
            tokens_per_sec: (*total_tokens as f64) / elapsed,
            cancelled: false,
            finish_reason: finish_reason.clone().or_else(|| Some("stop".to_string())),
        }));
    }

    if let Ok(json_val) = serde_json::from_str::<Value>(data) {
        // Surface mid-stream OpenAI/OpenRouter/proxy JSON error frames
        if let Some(err_val) = json_val.get("error") {
            if !err_val.is_null() {
                if let Some((prompt_tokens, ctx_limit)) = detect_context_exceeded(data) {
                    return Err(AppError::ContextLengthExceeded {
                        prompt_tokens,
                        ctx_limit,
                    });
                }
                let detail = extract_provider_error_detail(data);
                return Err(AppError::Provider(if detail.is_empty() {
                    err_val.to_string()
                } else {
                    detail
                }));
            }
        }

        if let Some(comp_tokens) = json_val
            .get("usage")
            .and_then(|u| u.get("completion_tokens"))
            .and_then(|t| t.as_u64())
        {
            if (comp_tokens as usize) > *total_tokens {
                *total_tokens = comp_tokens as usize;
            }
        }

        if let Some(choice) = json_val.get("choices").and_then(|c| c.get(0)) {
            let delta = choice.get("delta");
            let reasoning_text = delta
                .and_then(|d| d.get("reasoning_content").or_else(|| d.get("reasoning")))
                .and_then(|c| c.as_str())
                .unwrap_or("");
            let content_text = delta
                .and_then(|d| d.get("content"))
                .and_then(|c| c.as_str())
                .unwrap_or("");
            let reason = choice
                .get("finish_reason")
                .and_then(|r| r.as_str())
                .map(String::from);

            let mut emitted = String::new();
            if !reasoning_text.is_empty() {
                if !*in_reasoning {
                    emitted.push_str("<think>");
                    *in_reasoning = true;
                }
                emitted.push_str(reasoning_text);
                *total_tokens += 1;
            }
            if !content_text.is_empty() {
                if *in_reasoning {
                    emitted.push_str("</think>\n");
                    *in_reasoning = false;
                }
                emitted.push_str(content_text);
                *total_tokens += 1;
            }
            if reason.is_some() {
                if *in_reasoning {
                    emitted.push_str("</think>\n");
                    *in_reasoning = false;
                }
                *finish_reason = reason.clone();
            }

            if !emitted.is_empty() || reason.is_some() {
                on_delta(StreamDelta {
                    text: emitted,
                    finish_reason: reason,
                });
            }
        }
    }

    Ok(None)
}
