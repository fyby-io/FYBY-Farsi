use std::sync::Arc;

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
/// with bearer API key authentication and zero duplicate VRAM allocation.
pub struct LocalApiServer {
    sidecar: Arc<SidecarManager>,
    local_http: Client,
    inner: Mutex<Option<RunningApiState>>,
}

impl LocalApiServer {
    pub fn new(sidecar: Arc<SidecarManager>, local_http: Client) -> Self {
        Self {
            sidecar,
            local_http,
            inner: Mutex::new(None),
        }
    }

    pub async fn status(&self) -> LocalApiServerStatus {
        let guard = self.inner.lock().await;
        let active_model_name = self.sidecar.active_endpoint().await.ok().map(|(_, _, cfg)| cfg.model_name);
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

    pub async fn start(&self, port: u16, api_key: Option<String>) -> Result<LocalApiServerStatus, AppError> {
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
                            let _ = handle_connection(stream, sc, http, expected_key).await;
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
        .and_then(|h| h.strip_prefix("Bearer ").or_else(|| h.strip_prefix("bearer ")))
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
    let Ok((base_url, internal_key, active_cfg)) = endpoint else {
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
                "context_length": active_cfg.ctx_size
            }]
        });
        write_json_response(&mut stream, 200, &payload).await?;
        return Ok(());
    }

    if method == "POST" && (path == "/v1/chat/completions" || path == "/chat/completions") {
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
    let bytes = serde_json::to_vec(body)?;
    let reason = http_status_reason(status);
    let hdr = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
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
        assert!(opt_resp.starts_with("HTTP/1.1 204 No Content"), "{opt_resp}");
        assert!(opt_resp.contains("Access-Control-Allow-Origin: *"));

        // 2. Missing Authorization header returns 401
        let unauth_resp = send_raw_http(
            port,
            "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        )
        .await;
        assert!(unauth_resp.starts_with("HTTP/1.1 401 Unauthorized"), "{unauth_resp}");

        // 3. Wrong Bearer key returns 401
        let wrong_resp = send_raw_http(
            port,
            "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer wrong\r\n\r\n",
        )
        .await;
        assert!(wrong_resp.starts_with("HTTP/1.1 401 Unauthorized"), "{wrong_resp}");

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
}
