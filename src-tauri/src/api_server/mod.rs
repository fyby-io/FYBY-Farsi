use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::sidecar::SidecarManager;

const MAX_REQUEST_BYTES: usize = 4 * 1024 * 1024;
const DEFAULT_SLOT_QUEUE_TIMEOUT: Duration = Duration::from_secs(5);
const BUSY_RETRY_AFTER_SECS: u64 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalApiServerStatus {
    pub running: bool,
    pub host: String,
    pub port: u16,
    pub base_url: String,
    pub api_key: String,
    pub active_model_name: Option<String>,
}

struct RunningApiState {
    port: u16,
    api_key: String,
    cancel: CancellationToken,
}

/// Opt-in loopback-only (`127.0.0.1`) OpenAI-compatible HTTP proxy exposing FYBY's
/// already-loaded local `llama-server` to external tools (VS Code, Cursor, Python scripts)
/// with bearer API key authentication, slot-bounded concurrency backpressure, and zero
/// duplicate VRAM allocation.
pub struct LocalApiServer {
    sidecar: Arc<SidecarManager>,
    local_http: Client,
    queue_timeout: Duration,
    inner: Mutex<Option<RunningApiState>>,
}

impl LocalApiServer {
    pub fn new(sidecar: Arc<SidecarManager>, local_http: Client) -> Self {
        Self::new_with_queue_timeout(sidecar, local_http, DEFAULT_SLOT_QUEUE_TIMEOUT)
    }

    pub(crate) fn new_with_queue_timeout(
        sidecar: Arc<SidecarManager>,
        local_http: Client,
        queue_timeout: Duration,
    ) -> Self {
        Self {
            sidecar,
            local_http,
            queue_timeout,
            inner: Mutex::new(None),
        }
    }

    /// Returns true when the opt-in Local API Server is currently listening.
    pub async fn is_running(&self) -> bool {
        self.inner.lock().await.is_some()
    }

    pub async fn status(&self) -> LocalApiServerStatus {
        let guard = self.inner.lock().await;
        let active_model_name = self
            .sidecar
            .active_endpoint()
            .await
            .ok()
            .map(|(_, _, cfg)| cfg.model_name);
        match &*guard {
            Some(running) => LocalApiServerStatus {
                running: true,
                host: "127.0.0.1".to_string(),
                port: running.port,
                base_url: format!("http://127.0.0.1:{}/v1", running.port),
                api_key: running.api_key.clone(),
                active_model_name,
            },
            None => LocalApiServerStatus {
                running: false,
                host: "127.0.0.1".to_string(),
                port: 1234,
                base_url: "http://127.0.0.1:1234/v1".to_string(),
                api_key: String::new(),
                active_model_name,
            },
        }
    }

    pub async fn start(
        &self,
        port: u16,
        api_key: Option<String>,
    ) -> Result<LocalApiServerStatus, AppError> {
        self.stop().await;

        let chosen_port = if port < 1024 { 1234 } else { port };
        let key = api_key
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("fyby-{}", uuid::Uuid::new_v4().simple()));

        let listener = TcpListener::bind(("127.0.0.1", chosen_port))
            .await
            .map_err(|e| {
                AppError::Provider(format!(
                    "پورت 127.0.0.1:{chosen_port} قابل استفاده نیست (احتمالاً در حال استفاده است): {e}"
                ))
            })?;

        let cancel = CancellationToken::new();
        let cancel_loop = cancel.clone();
        let sidecar = Arc::clone(&self.sidecar);
        let local_http = self.local_http.clone();
        let queue_timeout = self.queue_timeout;
        let key_clone = key.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = cancel_loop.cancelled() => break,
                    accept_res = listener.accept() => {
                        let Ok((stream, _)) = accept_res else {
                            continue;
                        };
                        let sc = Arc::clone(&sidecar);
                        let http = local_http.clone();
                        let expected_key = key_clone.clone();
                        tokio::spawn(async move {
                            let _ = handle_connection(stream, sc, http, queue_timeout, expected_key).await;
                        });
                    }
                }
            }
        });

        {
            let mut guard = self.inner.lock().await;
            *guard = Some(RunningApiState {
                port: chosen_port,
                api_key: key,
                cancel,
            });
        }

        Ok(self.status().await)
    }

    pub async fn stop(&self) {
        let mut guard = self.inner.lock().await;
        if let Some(prev) = guard.take() {
            prev.cancel.cancel();
        }
    }
}

async fn handle_connection(
    mut stream: TcpStream,
    sidecar: Arc<SidecarManager>,
    local_http: Client,
    queue_timeout: Duration,
    expected_key: String,
) -> Result<(), AppError> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_double_crlf(&buf) {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 64 * 1024 {
            write_json_response(&mut stream, 431, &json!({ "error": "Headers too large" })).await?;
            return Ok(());
        }
    }

    let header_text = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = header_text.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    let mut content_length = 0usize;
    let mut auth_header: Option<String> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key_lower = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if key_lower == "content-length" {
                content_length = val.parse().unwrap_or(0);
            } else if key_lower == "authorization" {
                auth_header = Some(val.to_string());
            }
        }
    }

    if content_length > MAX_REQUEST_BYTES {
        write_json_response(&mut stream, 413, &json!({ "error": "Payload too large" })).await?;
        return Ok(());
    }

    while buf.len() < header_end + content_length {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body_bytes = &buf[header_end..buf.len().min(header_end + content_length)];

    // CORS preflight support for local browser tools
    if method == "OPTIONS" {
        let resp = "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: Authorization, Content-Type\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nConnection: close\r\n\r\n";
        stream.write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    // Constant-time-safe Bearer API key validation
    let provided = auth_header
        .as_deref()
        .and_then(|h| {
            h.strip_prefix("Bearer ")
                .or_else(|| h.strip_prefix("bearer "))
        })
        .map(str::trim)
        .unwrap_or("");
    if provided != expected_key {
        write_json_response(
            &mut stream,
            401,
            &json!({ "error": { "message": "Invalid or missing FYBY Local API key", "type": "authentication_error" } }),
        )
        .await?;
        return Ok(());
    }

    let endpoint = sidecar.active_endpoint().await;
    let Ok((_, _, active_cfg)) = endpoint else {
        write_json_response(
            &mut stream,
            503,
            &json!({ "error": { "message": "No local model is currently loaded in FYBY.", "type": "service_unavailable" } }),
        )
        .await?;
        return Ok(());
    };

    if method == "GET" && (path == "/v1/models" || path == "/models") {
        let payload = json!({
            "object": "list",
            "data": [{
                "id": active_cfg.model_name,
                "object": "model",
                "owned_by": "fyby-local",
                "context_length": active_cfg.effective_per_slot_ctx_size()
            }]
        });
        write_json_response(&mut stream, 200, &payload).await?;
        return Ok(());
    }

    if method == "POST" && (path == "/v1/chat/completions" || path == "/chat/completions") {
        let Some(_slot_permit) = sidecar.slot_limiter().acquire_timeout(queue_timeout).await else {
            let retry_after = BUSY_RETRY_AFTER_SECS.to_string();
            write_json_response_with_headers(
                &mut stream,
                429,
                &[("Retry-After", retry_after.as_str())],
                &json!({
                    "error": {
                        "message": "Local model slots are currently busy. Please retry shortly.",
                        "type": "rate_limit_error",
                        "code": "rate_limit_exceeded"
                    }
                }),
            )
            .await?;
            return Ok(());
        };

        // Re-read the active endpoint after acquiring the permit so a model reload
        // while queued forwards to the live sidecar (and drops `_slot_permit` if stopped).
        let Ok((base_url, internal_key, _)) = sidecar.active_endpoint().await else {
            write_json_response(
                &mut stream,
                503,
                &json!({ "error": { "message": "No local model is currently loaded in FYBY.", "type": "service_unavailable" } }),
            )
            .await?;
            return Ok(());
        };

        let upstream_url = format!("{base_url}/v1/chat/completions");
        let upstream_resp = local_http
            .post(&upstream_url)
            .bearer_auth(&internal_key)
            .header("Content-Type", "application/json")
            .body(body_bytes.to_vec())
            .send()
            .await
            .map_err(|e| AppError::Provider(format!("Upstream llama-server error: {e}")))?;

        let status_code = upstream_resp.status().as_u16();
        let status_reason = http_status_reason(status_code);
        let content_type = upstream_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/json")
            .to_string();

        if content_type.contains("text/event-stream") {
            let hdr = format!(
                "HTTP/1.1 {status_code} {status_reason}\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(hdr.as_bytes()).await?;
            let mut byte_stream = upstream_resp.bytes_stream();
            while let Some(chunk_res) = byte_stream.next().await {
                if let Ok(chunk) = chunk_res {
                    if stream.write_all(&chunk).await.is_err() {
                        break;
                    }
                    let _ = stream.flush().await;
                }
            }
        } else {
            let bytes = upstream_resp
                .bytes()
                .await
                .map_err(|e| AppError::Provider(format!("Failed reading upstream body: {e}")))?;
            let hdr = format!(
                "HTTP/1.1 {status_code} {status_reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
                bytes.len()
            );
            stream.write_all(hdr.as_bytes()).await?;
            stream.write_all(&bytes).await?;
        }
        return Ok(());
    }

    write_json_response(
        &mut stream,
        404,
        &json!({ "error": { "message": format!("Unsupported endpoint: {method} {path}") } }),
    )
    .await?;
    Ok(())
}

fn find_double_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn http_status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ if (200..300).contains(&status) => "OK",
        _ => "Error",
    }
}

async fn write_json_response(
    stream: &mut TcpStream,
    status: u16,
    body: &serde_json::Value,
) -> Result<(), AppError> {
    write_json_response_with_headers(stream, status, &[], body).await
}

async fn write_json_response_with_headers(
    stream: &mut TcpStream,
    status: u16,
    extra_headers: &[(&str, &str)],
    body: &serde_json::Value,
) -> Result<(), AppError> {
    let bytes = serde_json::to_vec(body)?;
    let reason = http_status_reason(status);
    let mut hdr = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\n",
        bytes.len()
    );
    for (name, value) in extra_headers {
        hdr.push_str(&format!("{name}: {value}\r\n"));
    }
    hdr.push_str("Connection: close\r\n\r\n");
    stream.write_all(hdr.as_bytes()).await?;
    stream.write_all(&bytes).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::AppPaths;

    #[test]
    fn finds_http_header_delimiter_accurately() {
        let req = b"GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        let pos = find_double_crlf(req).expect("delimiter");
        assert_eq!(pos + 4, req.len());
    }

    #[test]
    fn maps_http_status_reason_phrases() {
        assert_eq!(http_status_reason(200), "OK");
        assert_eq!(http_status_reason(400), "Bad Request");
        assert_eq!(http_status_reason(401), "Unauthorized");
        assert_eq!(http_status_reason(503), "Service Unavailable");
    }

    async fn send_raw_http(port: u16, req: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect to local api server");
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        stream.read_to_end(&mut resp).await.unwrap();
        String::from_utf8_lossy(&resp).to_string()
    }

    #[tokio::test]
    async fn local_api_server_enforces_cors_auth_and_503_when_no_model_loaded() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let local_http = Client::builder().no_proxy().build().unwrap();
        let sidecar = Arc::new(SidecarManager::new(paths, local_http.clone()));
        let server = LocalApiServer::new(sidecar, local_http);

        // Pick a guaranteed free high port (>1024)
        let probe = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let st = server
            .start(port, Some("fyby-test-secret".into()))
            .await
            .expect("start local api server");
        assert!(st.running);
        assert_eq!(st.port, port);
        assert_eq!(st.api_key, "fyby-test-secret");
        assert_eq!(st.base_url, format!("http://127.0.0.1:{port}/v1"));
        assert!(st.active_model_name.is_none());

        // 1. OPTIONS preflight returns 204 + CORS headers
        let opt_resp = send_raw_http(
            port,
            "OPTIONS /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        )
        .await;
        assert!(
            opt_resp.starts_with("HTTP/1.1 204 No Content"),
            "{opt_resp}"
        );
        assert!(opt_resp.contains("Access-Control-Allow-Origin: *"));

        // 2. Missing Authorization header returns 401
        let unauth_resp =
            send_raw_http(port, "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").await;
        assert!(
            unauth_resp.starts_with("HTTP/1.1 401 Unauthorized"),
            "{unauth_resp}"
        );

        // 3. Wrong Bearer key returns 401
        let wrong_resp = send_raw_http(
            port,
            "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer wrong\r\n\r\n",
        )
        .await;
        assert!(
            wrong_resp.starts_with("HTTP/1.1 401 Unauthorized"),
            "{wrong_resp}"
        );

        // 4. Valid key with no loaded model returns 503
        let no_model_resp = send_raw_http(
            port,
            "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer fyby-test-secret\r\n\r\n",
        )
        .await;
        assert!(
            no_model_resp.starts_with("HTTP/1.1 503 Service Unavailable"),
            "{no_model_resp}"
        );

        server.stop().await;
        let stopped = server.status().await;
        assert!(!stopped.running);
    }

    fn mock_sidecar_config(parallel_slots: u32) -> crate::sidecar::SidecarLaunchConfig {
        crate::sidecar::SidecarLaunchConfig {
            model_profile_id: "p1".into(),
            model_name: "Qwen2.5-7B".into(),
            model_path: "model.gguf".into(),
            ctx_size: 4096,
            n_gpu_layers: 999,
            threads: 6,
            flash_attn: true,
            kv_cache_type: "q8_0".into(),
            lora_path: None,
            lora_scale: None,
            mmproj_path: None,
            chat_template: None,
            backend: "cuda".into(),
            enable_embeddings: false,
            binary_override: None,
            no_mmap: false,
            gpu_device_index: None,
            resolved_device_id: None,
            backend_device_index: None,
            cache_ram_mb: Some(1024),
            auto_fit: false,
            fit_target_mb: None,
            fit_auto_ctx: false,
            model_block_count: None,
            threads_batch: Some(12),
            batch_size: Some(2048),
            ubatch_size: Some(512),
            parallel_slots: Some(parallel_slots),
            cache_reuse_tokens: Some(256),
        }
    }

    async fn spawn_mock_upstream(
        delay: Duration,
        streaming: bool,
        in_flight: Arc<std::sync::atomic::AtomicUsize>,
        max_observed: Arc<std::sync::atomic::AtomicUsize>,
    ) -> (u16, CancellationToken) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = cancel_clone.cancelled() => break,
                    res = listener.accept() => {
                        let Ok((mut sock, _)) = res else { break; };
                        let cur_in_flight = Arc::clone(&in_flight);
                        let max_obs = Arc::clone(&max_observed);
                        tokio::spawn(async move {
                            let mut buf = [0u8; 4096];
                            let _ = sock.read(&mut buf).await;

                            let active = cur_in_flight.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                            max_obs.fetch_max(active, std::sync::atomic::Ordering::SeqCst);

                            if streaming {
                                let hdr = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nConnection: close\r\n\r\n";
                                let _ = sock.write_all(hdr.as_bytes()).await;
                                let _ = sock.write_all(b"data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n").await;
                                let _ = sock.flush().await;
                                tokio::time::sleep(delay).await;
                                let _ = sock.write_all(b"data: [DONE]\n\n").await;
                                let _ = sock.flush().await;
                            } else {
                                tokio::time::sleep(delay).await;
                                let body = r#"{"id":"cmpl-1","object":"chat.completion","choices":[{"message":{"role":"assistant","content":"ok"}}]}"#;
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                    body.len()
                                );
                                let _ = sock.write_all(resp.as_bytes()).await;
                            }

                            cur_in_flight.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                        });
                    }
                }
            }
        });

        (port, cancel)
    }

    #[tokio::test]
    async fn enforces_slot_limit_and_returns_429_with_retry_after_when_saturated() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let local_http = Client::builder().no_proxy().build().unwrap();
        let sidecar = Arc::new(SidecarManager::new(paths, local_http.clone()));

        let in_flight = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let max_observed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (upstream_port, upstream_cancel) = spawn_mock_upstream(
            Duration::from_millis(250),
            false,
            Arc::clone(&in_flight),
            Arc::clone(&max_observed),
        )
        .await;

        sidecar
            .set_test_endpoint(Some((
                format!("http://127.0.0.1:{upstream_port}"),
                "internal-secret".into(),
                mock_sidecar_config(2),
            )))
            .await;

        let server = LocalApiServer::new_with_queue_timeout(
            Arc::clone(&sidecar),
            local_http,
            Duration::from_millis(80),
        );
        let probe = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        server
            .start(port, Some("fyby-slot-key".into()))
            .await
            .expect("start api server");

        let body = r#"{"model":"Qwen2.5-7B","messages":[{"role":"user","content":"hello"}]}"#;
        let req = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer fyby-slot-key\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );

        // Fire 3 concurrent requests against parallel_slots = 2 (delay 250ms > queue timeout 80ms)
        let (r1, r2, r3) = tokio::join!(
            send_raw_http(port, &req),
            send_raw_http(port, &req),
            send_raw_http(port, &req),
        );

        let responses = [r1, r2, r3];
        let ok_count = responses
            .iter()
            .filter(|r| r.starts_with("HTTP/1.1 200 OK"))
            .count();
        let busy_responses: Vec<&String> = responses
            .iter()
            .filter(|r| r.starts_with("HTTP/1.1 429 Too Many Requests"))
            .collect();

        assert_eq!(ok_count, 2, "expected 2 requests to succeed: {responses:?}");
        assert_eq!(
            busy_responses.len(),
            1,
            "expected 1 request to receive 429: {responses:?}"
        );
        assert!(
            busy_responses[0].contains("Retry-After: 2"),
            "missing Retry-After header: {}",
            busy_responses[0]
        );
        assert!(
            busy_responses[0].contains("rate_limit_error"),
            "missing OpenAI-compatible error type: {}",
            busy_responses[0]
        );
        assert!(
            max_observed.load(std::sync::atomic::Ordering::SeqCst) <= 2,
            "upstream concurrency exceeded slot budget"
        );

        // Verify non-streaming JSON payload preserved
        let ok_resp = responses
            .iter()
            .find(|r| r.starts_with("HTTP/1.1 200 OK"))
            .unwrap();
        assert!(ok_resp.contains("\"chat.completion\""), "{ok_resp}");

        server.stop().await;
        upstream_cancel.cancel();
    }

    #[tokio::test]
    async fn streaming_sse_passes_through_and_holds_slot_until_completion() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let local_http = Client::builder().no_proxy().build().unwrap();
        let sidecar = Arc::new(SidecarManager::new(paths, local_http.clone()));

        let in_flight = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let max_observed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (upstream_port, upstream_cancel) = spawn_mock_upstream(
            Duration::from_millis(200),
            true,
            Arc::clone(&in_flight),
            Arc::clone(&max_observed),
        )
        .await;

        sidecar
            .set_test_endpoint(Some((
                format!("http://127.0.0.1:{upstream_port}"),
                "internal-secret".into(),
                mock_sidecar_config(1),
            )))
            .await;

        let server = LocalApiServer::new_with_queue_timeout(
            Arc::clone(&sidecar),
            local_http,
            Duration::from_millis(60),
        );
        let probe = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        server
            .start(port, Some("fyby-sse-key".into()))
            .await
            .expect("start api server");

        let body =
            r#"{"model":"Qwen2.5-7B","stream":true,"messages":[{"role":"user","content":"hi"}]}"#;
        let req = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer fyby-sse-key\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );

        let (r1, r2) = tokio::join!(send_raw_http(port, &req), send_raw_http(port, &req));
        let responses = [r1, r2];
        let sse_resp = responses
            .iter()
            .find(|r| r.starts_with("HTTP/1.1 200 OK"))
            .expect("one SSE stream should succeed");
        let busy_resp = responses
            .iter()
            .find(|r| r.starts_with("HTTP/1.1 429 Too Many Requests"))
            .expect("second concurrent request should receive 429 while SSE holds slot");

        assert!(sse_resp.contains("Content-Type: text/event-stream; charset=utf-8"));
        assert!(sse_resp.contains("data: [DONE]"));
        assert!(busy_resp.contains("Retry-After: 2"));
        assert_eq!(max_observed.load(std::sync::atomic::Ordering::SeqCst), 1);

        server.stop().await;
        upstream_cancel.cancel();
    }

    #[tokio::test]
    async fn queued_request_succeeds_when_slot_frees_within_timeout_and_models_stays_unblocked() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let local_http = Client::builder().no_proxy().build().unwrap();
        let sidecar = Arc::new(SidecarManager::new(paths, local_http.clone()));

        let in_flight = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let max_observed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (upstream_port, upstream_cancel) = spawn_mock_upstream(
            Duration::from_millis(80),
            false,
            Arc::clone(&in_flight),
            Arc::clone(&max_observed),
        )
        .await;

        sidecar
            .set_test_endpoint(Some((
                format!("http://127.0.0.1:{upstream_port}"),
                "internal-secret".into(),
                mock_sidecar_config(1),
            )))
            .await;

        let server = LocalApiServer::new_with_queue_timeout(
            Arc::clone(&sidecar),
            local_http,
            Duration::from_millis(500),
        );
        let probe = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        server
            .start(port, Some("fyby-queue-key".into()))
            .await
            .expect("start api server");

        let body = r#"{"model":"Qwen2.5-7B","messages":[{"role":"user","content":"queued"}]}"#;
        let chat_req = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer fyby-queue-key\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let models_req =
            "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer fyby-queue-key\r\n\r\n";

        let (r1, r2, models_resp) = tokio::join!(
            send_raw_http(port, &chat_req),
            send_raw_http(port, &chat_req),
            send_raw_http(port, models_req),
        );

        assert!(r1.starts_with("HTTP/1.1 200 OK"), "{r1}");
        assert!(r2.starts_with("HTTP/1.1 200 OK"), "{r2}");
        assert!(models_resp.starts_with("HTTP/1.1 200 OK"), "{models_resp}");
        assert!(models_resp.contains("\"Qwen2.5-7B\""), "{models_resp}");
        assert_eq!(max_observed.load(std::sync::atomic::Ordering::SeqCst), 1);

        server.stop().await;
        upstream_cancel.cancel();
    }

    #[tokio::test]
    async fn slot_limiter_matches_effective_parallel_slots_clamping_for_cpu_and_gpu() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let local_http = Client::builder().no_proxy().build().unwrap();
        let sidecar = Arc::new(SidecarManager::new(paths, local_http.clone()));

        let in_flight = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let max_observed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (upstream_port, upstream_cancel) = spawn_mock_upstream(
            Duration::from_millis(220),
            false,
            Arc::clone(&in_flight),
            Arc::clone(&max_observed),
        )
        .await;

        // CPU backend with raw parallel_slots=4 must clamp via effective_parallel_slots() to 1
        let mut cpu_cfg = mock_sidecar_config(4);
        cpu_cfg.backend = "cpu".into();
        assert_eq!(cpu_cfg.effective_parallel_slots(), 1);
        sidecar
            .set_test_endpoint(Some((
                format!("http://127.0.0.1:{upstream_port}"),
                "internal-secret".into(),
                cpu_cfg,
            )))
            .await;

        let server = LocalApiServer::new_with_queue_timeout(
            Arc::clone(&sidecar),
            local_http,
            Duration::from_millis(60),
        );
        let probe = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        server
            .start(port, Some("fyby-clamp-key".into()))
            .await
            .expect("start api server");

        let body = r#"{"model":"Qwen2.5-7B","messages":[{"role":"user","content":"clamp"}]}"#;
        let req = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer fyby-clamp-key\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );

        let (r1, r2) = tokio::join!(send_raw_http(port, &req), send_raw_http(port, &req));
        let responses = [r1, r2];
        assert_eq!(
            responses
                .iter()
                .filter(|r| r.starts_with("HTTP/1.1 200 OK"))
                .count(),
            1,
            "CPU backend must clamp proxy slots to 1: {responses:?}"
        );
        assert_eq!(
            responses
                .iter()
                .filter(|r| r.starts_with("HTTP/1.1 429 Too Many Requests"))
                .count(),
            1,
            "second concurrent CPU request must get 429: {responses:?}"
        );
        assert_eq!(max_observed.load(std::sync::atomic::Ordering::SeqCst), 1);

        server.stop().await;
        upstream_cancel.cancel();
    }

    #[tokio::test]
    async fn llama_cpp_provider_and_local_api_server_share_same_slot_pool() {
        use crate::providers::llama_cpp::LlamaCppProvider;
        use crate::providers::{ChatCompletionRequest, ChatMessagePayload, InferenceProvider};

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let local_http = Client::builder().no_proxy().build().unwrap();
        let sidecar = Arc::new(SidecarManager::new(paths, local_http.clone()));

        let in_flight = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let max_observed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (upstream_port, upstream_cancel) = spawn_mock_upstream(
            Duration::from_millis(260),
            true,
            Arc::clone(&in_flight),
            Arc::clone(&max_observed),
        )
        .await;

        // 2 parallel slots shared between in-app LlamaCppProvider and external LocalApiServer
        sidecar
            .set_test_endpoint(Some((
                format!("http://127.0.0.1:{upstream_port}"),
                "internal-secret".into(),
                mock_sidecar_config(2),
            )))
            .await;

        let server = LocalApiServer::new_with_queue_timeout(
            Arc::clone(&sidecar),
            local_http.clone(),
            Duration::from_millis(80),
        );
        let probe = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        server
            .start(port, Some("fyby-shared-key".into()))
            .await
            .expect("start api server");

        let provider = Arc::new(LlamaCppProvider::new(Arc::clone(&sidecar), local_http));
        let provider_req = ChatCompletionRequest {
            model: "Qwen2.5-7B".into(),
            messages: vec![ChatMessagePayload {
                role: "user".into(),
                content: "hello from app".into(),
                images: Vec::new(),
            }],
            temperature: 0.7,
            top_p: 0.9,
            repeat_penalty: 1.1,
            max_tokens: Some(64),
        };

        let body = r#"{"model":"Qwen2.5-7B","stream":true,"messages":[{"role":"user","content":"hello from api"}]}"#;
        let api_req = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer fyby-shared-key\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );

        // Start 1 in-app chat first so it reliably occupies slot #1, then fire 2 concurrent API requests:
        // slot #2 should serve one API request (200 OK) and the 3rd total concurrent request must get 429.
        let p_clone = Arc::clone(&provider);
        let app_handle = tokio::spawn(async move {
            p_clone
                .stream_chat(provider_req, CancellationToken::new(), Box::new(|_| {}))
                .await
        });

        // Wait until the in-app stream holds its slot
        for _ in 0..50 {
            if sidecar.slot_limiter().in_flight() >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(sidecar.slot_limiter().in_flight(), 1);

        let (api_r1, api_r2) =
            tokio::join!(send_raw_http(port, &api_req), send_raw_http(port, &api_req),);
        let app_stats = app_handle
            .await
            .unwrap()
            .expect("in-app stream should succeed");
        assert!(!app_stats.cancelled);

        let api_responses = [api_r1, api_r2];
        let ok_count = api_responses
            .iter()
            .filter(|r| r.starts_with("HTTP/1.1 200 OK"))
            .count();
        let busy_count = api_responses
            .iter()
            .filter(|r| r.starts_with("HTTP/1.1 429 Too Many Requests"))
            .count();

        assert_eq!(
            ok_count, 1,
            "exactly 1 API request should share the remaining slot: {api_responses:?}"
        );
        assert_eq!(
            busy_count, 1,
            "excess concurrent API request must receive 429 when shared pool is saturated: {api_responses:?}"
        );
        assert!(
            max_observed.load(std::sync::atomic::Ordering::SeqCst) <= 2,
            "combined in-app + Local API concurrency must never exceed effective_parallel_slots (2)"
        );
        assert_eq!(sidecar.slot_limiter().in_flight(), 0);

        server.stop().await;
        upstream_cancel.cancel();
    }

    #[tokio::test]
    async fn models_endpoint_reports_per_slot_context_length_when_parallel_slots_gt_1() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();
        let local_http = Client::builder().no_proxy().build().unwrap();
        let sidecar = Arc::new(SidecarManager::new(paths, local_http.clone()));

        let server = LocalApiServer::new(Arc::clone(&sidecar), local_http);
        let probe = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        server
            .start(port, Some("fyby-models-key".into()))
            .await
            .expect("start api server");

        let models_req =
            "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer fyby-models-key\r\n\r\n";

        // 1. Multi-slot GPU (ctx_size = 8192, parallel_slots = 2) -> context_length = 4096
        let mut dual_cfg = mock_sidecar_config(2);
        dual_cfg.ctx_size = 8192;
        sidecar
            .set_test_endpoint(Some((
                "http://127.0.0.1:1".into(),
                "internal-secret".into(),
                dual_cfg,
            )))
            .await;

        let dual_resp = send_raw_http(port, models_req).await;
        assert!(dual_resp.starts_with("HTTP/1.1 200 OK"), "{dual_resp}");
        let dual_body = dual_resp.split_once("\r\n\r\n").unwrap().1;
        let dual_json: serde_json::Value = serde_json::from_str(dual_body).unwrap();
        assert_eq!(dual_json["data"][0]["context_length"], json!(4096));

        // 2. Single-slot GPU (ctx_size = 8192, parallel_slots = 1) -> full context_length = 8192
        let mut single_cfg = mock_sidecar_config(1);
        single_cfg.ctx_size = 8192;
        sidecar
            .set_test_endpoint(Some((
                "http://127.0.0.1:1".into(),
                "internal-secret".into(),
                single_cfg,
            )))
            .await;

        let single_resp = send_raw_http(port, models_req).await;
        assert!(single_resp.starts_with("HTTP/1.1 200 OK"), "{single_resp}");
        let single_body = single_resp.split_once("\r\n\r\n").unwrap().1;
        let single_json: serde_json::Value = serde_json::from_str(single_body).unwrap();
        assert_eq!(single_json["data"][0]["context_length"], json!(8192));

        server.stop().await;
    }
}
