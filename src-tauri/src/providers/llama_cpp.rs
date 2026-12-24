use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::error::{detect_context_exceeded, extract_provider_error_detail, AppError};
use crate::sidecar::{detect_oom_line, SidecarManager};

use super::sse::{drive_sse_stream_with_started, SseState};
use super::{
    parse_embeddings_list, parse_models_list, serialize_openai_messages, ChatCompletionRequest,
    CompletionStats, InferenceProvider, ProviderHealth, ProviderModelInfo, StreamDelta,
};

pub const DEFAULT_SSE_IDLE_TIMEOUT: Duration = Duration::from_secs(180);
const METADATA_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Builds the `/v1/chat/completions` JSON payload for local `llama-server`,
/// enabling `cache_prompt: true` so exact prompt prefixes reuse the server KV cache.
pub(crate) fn build_llama_cpp_chat_payload(request: &ChatCompletionRequest) -> Value {
    let serialized_messages = serialize_openai_messages(&request.messages);
    let mut payload = json!({
        "model": request.model,
        "messages": serialized_messages,
        "temperature": request.temperature,
        "top_p": request.top_p,
        "repeat_penalty": request.repeat_penalty,
        "stream": true,
        "stream_options": { "include_usage": true },
        "cache_prompt": true,
    });
    if let Some(max_tokens) = request.max_tokens {
        payload["max_tokens"] = json!(max_tokens);
    }
    payload
}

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
        Ok(parse_models_list(&body))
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
        Ok(parse_embeddings_list(&body))
    }

    async fn stream_chat(
        &self,
        request: ChatCompletionRequest,
        cancel: CancellationToken,
        mut on_delta: Box<dyn FnMut(StreamDelta) + Send>,
    ) -> Result<CompletionStats, AppError> {
        let _ = self.sidecar.active_endpoint().await?;
        let Some(_slot_permit) = self
            .sidecar
            .slot_limiter()
            .acquire_cancellable(&cancel)
            .await
        else {
            return Ok(CompletionStats {
                total_tokens: 0,
                tokens_per_sec: 0.0,
                ttft_ms: None,
                cancelled: true,
                finish_reason: Some("cancelled".to_string()),
            });
        };

        // Re-read the active endpoint after acquiring the permit so a model reload
        // while queued targets the live sidecar (and drops `_slot_permit` on error).
        let (base_url, api_key, cfg) = self.sidecar.active_endpoint().await?;

        let payload = build_llama_cpp_chat_payload(&request);

        let request_started = Instant::now();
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
                    ttft_ms: None,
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

        match parse_openai_sse_stream_with_started(
            resp,
            request_started,
            cancel,
            DEFAULT_SSE_IDLE_TIMEOUT,
            &mut *on_delta,
        )
        .await
        {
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
    parse_openai_sse_stream_with_started(resp, Instant::now(), cancel, idle_timeout, on_delta).await
}

pub(super) async fn parse_openai_sse_stream_with_started(
    resp: reqwest::Response,
    started: Instant,
    cancel: CancellationToken,
    idle_timeout: Duration,
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
) -> Result<CompletionStats, AppError> {
    drive_sse_stream_with_started(
        resp,
        started,
        cancel,
        idle_timeout,
        None,
        on_delta,
        process_openai_sse_line,
    )
    .await
}

/// Processes a single OpenAI SSE line. Returns `Ok(true)` on `[DONE]`.
fn process_openai_sse_line(
    line: &str,
    state: &mut SseState,
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
) -> Result<bool, AppError> {
    if line.is_empty() || line.starts_with(':') {
        return Ok(false);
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
        return Ok(false);
    };
    let data = data.trim();
    if data == "[DONE]" {
        return Ok(true);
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
            if (comp_tokens as usize) > state.total_tokens {
                state.total_tokens = comp_tokens as usize;
            }
        }

        if let Some(timings) = json_val.get("timings") {
            if let Some(predicted_n) = timings.get("predicted_n").and_then(|v| v.as_u64()) {
                if (predicted_n as usize) > state.total_tokens {
                    state.total_tokens = predicted_n as usize;
                }
            }
            if let Some(pps) = timings.get("predicted_per_second").and_then(|v| v.as_f64()) {
                if pps.is_finite() && pps > 0.0 {
                    state.server_predicted_per_second = Some(pps);
                }
            }
            if let Some(prompt_ms) = timings.get("prompt_ms").and_then(|v| v.as_f64()) {
                if prompt_ms.is_finite() && prompt_ms >= 0.0 {
                    state.server_prompt_ms = Some(prompt_ms);
                }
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

            if !reasoning_text.is_empty() || !content_text.is_empty() {
                state.record_token();
            }

            let mut emitted = String::new();
            if !reasoning_text.is_empty() {
                if !state.in_reasoning {
                    emitted.push_str("<think>");
                    state.in_reasoning = true;
                }
                emitted.push_str(reasoning_text);
                state.total_tokens += 1;
            }
            if !content_text.is_empty() {
                if state.in_reasoning {
                    emitted.push_str("</think>\n");
                    state.in_reasoning = false;
                }
                emitted.push_str(content_text);
                state.total_tokens += 1;
            }
            if reason.is_some() {
                if state.in_reasoning {
                    emitted.push_str("</think>\n");
                    state.in_reasoning = false;
                }
                state.finish_reason = reason.clone();
            }

            if !emitted.is_empty() || reason.is_some() {
                on_delta(StreamDelta {
                    text: emitted,
                    finish_reason: reason,
                });
            }
        }
    }

    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::AppPaths;
    use crate::providers::ChatMessagePayload;
    use crate::sidecar::SidecarLaunchConfig;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn sample_sidecar_config() -> SidecarLaunchConfig {
        SidecarLaunchConfig {
            model_profile_id: "p1".into(),
            model_name: "qwen2.5".into(),
            model_path: "model.gguf".into(),
            ctx_size: 4096,
            n_gpu_layers: 0,
            threads: 4,
            flash_attn: true,
            kv_cache_type: "q8_0".into(),
            lora_path: None,
            lora_scale: None,
            mmproj_path: None,
            chat_template: None,
            backend: "cpu".into(),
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
            parallel_slots: None,
            cache_reuse_tokens: None,
        }
    }

    #[tokio::test]
    async fn llama_cpp_stream_chat_includes_cache_prompt_true_in_request_body() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let captured_req = Arc::new(tokio::sync::Mutex::new(String::new()));
        let captured_clone = Arc::clone(&captured_req);

        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw_bytes = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = socket.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break;
                }
                raw_bytes.extend_from_slice(&chunk[..n]);
                if let Some(header_end) = raw_bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers_str = String::from_utf8_lossy(&raw_bytes[..header_end]);
                    let content_len = headers_str
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            if k.eq_ignore_ascii_case("content-length") {
                                v.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    if raw_bytes.len() >= header_end + 4 + content_len {
                        break;
                    }
                }
            }
            *captured_clone.lock().await = String::from_utf8_lossy(&raw_bytes).to_string();

            let sse_body = concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"سلام\"},\"finish_reason\":\"stop\"}]}\n\n",
                "data: [DONE]\n\n"
            );
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sse_body.len(),
                sse_body
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            let _ = socket.shutdown().await;
        });

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let http = Client::builder().no_proxy().build().unwrap();
        let sidecar = Arc::new(SidecarManager::new(paths, http.clone()));
        sidecar
            .set_test_endpoint(Some((
                format!("http://127.0.0.1:{port}"),
                "test-bearer-key".into(),
                sample_sidecar_config(),
            )))
            .await;

        let provider = LlamaCppProvider::new(sidecar, http);
        let collected = Arc::new(std::sync::Mutex::new(String::new()));
        let collected_cb = Arc::clone(&collected);

        let stats = provider
            .stream_chat(
                ChatCompletionRequest {
                    model: "qwen2.5".into(),
                    messages: vec![
                        ChatMessagePayload {
                            role: "system".into(),
                            content: "تو فای بای هستی.".into(),
                            images: Vec::new(),
                        },
                        ChatMessagePayload {
                            role: "user".into(),
                            content: "سلام".into(),
                            images: Vec::new(),
                        },
                    ],
                    temperature: 0.7,
                    top_p: 0.9,
                    repeat_penalty: 1.1,
                    max_tokens: Some(256),
                },
                CancellationToken::new(),
                Box::new(move |delta| {
                    collected_cb.lock().unwrap().push_str(&delta.text);
                }),
            )
            .await
            .unwrap();

        server.await.unwrap();

        assert_eq!(collected.lock().unwrap().as_str(), "سلام");
        assert!(!stats.cancelled);

        let raw_http = captured_req.lock().await.clone();
        assert!(raw_http.starts_with("POST /v1/chat/completions "));
        let body_str = raw_http
            .split_once("\r\n\r\n")
            .map(|(_, body)| body)
            .expect("HTTP request must contain body");
        let body_json: Value = serde_json::from_str(body_str).unwrap();
        assert_eq!(body_json["cache_prompt"], json!(true));
        assert_eq!(body_json["stream"], json!(true));
        assert_eq!(body_json["stream_options"]["include_usage"], json!(true));
        assert_eq!(body_json["max_tokens"], json!(256));
    }

    #[tokio::test]
    async fn cancelling_queued_stream_chat_exits_immediately_without_leaking_permit() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let http = Client::builder().no_proxy().build().unwrap();
        let sidecar = Arc::new(SidecarManager::new(paths, http.clone()));

        let mut cfg = sample_sidecar_config();
        cfg.backend = "cuda".into();
        cfg.parallel_slots = Some(1);
        sidecar
            .set_test_endpoint(Some((
                "http://127.0.0.1:1".into(),
                "test-bearer-key".into(),
                cfg,
            )))
            .await;

        // Occupy the single slot so stream_chat queues on the shared SlotLimiter
        let held_permit = sidecar.slot_limiter().acquire().await;
        assert_eq!(sidecar.slot_limiter().in_flight(), 1);

        let provider = Arc::new(LlamaCppProvider::new(Arc::clone(&sidecar), http));
        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();

        let chat_task = tokio::spawn(async move {
            provider
                .stream_chat(
                    ChatCompletionRequest {
                        model: "qwen2.5".into(),
                        messages: vec![ChatMessagePayload {
                            role: "user".into(),
                            content: "سلام".into(),
                            images: Vec::new(),
                        }],
                        temperature: 0.7,
                        top_p: 0.9,
                        repeat_penalty: 1.1,
                        max_tokens: Some(64),
                    },
                    cancel_clone,
                    Box::new(|_| {}),
                )
                .await
        });

        tokio::time::sleep(Duration::from_millis(30)).await;
        cancel.cancel();

        let stats = tokio::time::timeout(Duration::from_millis(250), chat_task)
            .await
            .expect("queued stream_chat must exit immediately on cancellation")
            .unwrap()
            .expect("cancelled stream_chat should return Ok(CompletionStats)");

        assert!(stats.cancelled);
        assert_eq!(stats.finish_reason.as_deref(), Some("cancelled"));
        assert_eq!(sidecar.slot_limiter().in_flight(), 1);

        drop(held_permit);
        assert_eq!(sidecar.slot_limiter().in_flight(), 0);

        // Verify the slot is immediately reusable after cancellation
        let next = sidecar
            .slot_limiter()
            .acquire_timeout(Duration::from_millis(100))
            .await
            .expect("slot must not leak after cancelling queued stream_chat");
        drop(next);
        assert_eq!(sidecar.slot_limiter().in_flight(), 0);
    }
}
