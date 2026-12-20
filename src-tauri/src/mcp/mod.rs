use std::collections::HashMap;
#[cfg(any(target_os = "windows", test))]
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

use crate::error::AppError;
use crate::sidecar::job_object::{configure_hidden_command, JobGuard};

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
const MCP_CALL_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerConfig {
    pub id: String,
    pub name: String,
    /// `"stdio"` or `"http"`
    pub transport: String,
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    pub url: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    pub enabled: bool,
    pub auto_approve_read_only: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolSpec {
    pub server_id: String,
    pub server_name: String,
    pub name: String,
    /// Namespaced identifier used by LLMs: `<server_slug>__<tool_name>`
    pub qualified_name: String,
    pub description: String,
    pub input_schema: Value,
    pub read_only_hint: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerRuntimeState {
    pub server_id: String,
    pub connected: bool,
    pub tools: Vec<McpToolSpec>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolCallResult {
    pub server_id: String,
    pub tool_name: String,
    pub is_error: bool,
    pub content_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedLlmToolCall {
    pub qualified_name: String,
    pub arguments: Value,
}

struct StdioConnection {
    _job_guard: Option<JobGuard>,
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

#[allow(clippy::large_enum_variant)]
enum ActiveTransport {
    Stdio(StdioConnection),
    Http {
        url: String,
        headers: HashMap<String, String>,
        session_id: Option<String>,
    },
}

struct ActiveMcpClient {
    config: McpServerConfig,
    transport: Mutex<ActiveTransport>,
    tools: Vec<McpToolSpec>,
    next_id: AtomicU64,
}

pub struct McpManager {
    http: Client,
    clients: Mutex<HashMap<String, Arc<ActiveMcpClient>>>,
    last_errors: Mutex<HashMap<String, String>>,
}

impl McpManager {
    pub fn new(http: Client) -> Self {
        Self {
            http,
            clients: Mutex::new(HashMap::new()),
            last_errors: Mutex::new(HashMap::new()),
        }
    }

    pub async fn connect_server(
        &self,
        config: McpServerConfig,
    ) -> Result<McpServerRuntimeState, AppError> {
        // Disconnect any previous connection for this server first
        self.disconnect_server(&config.id).await;

        let transport = match config.transport.as_str() {
            "stdio" => {
                let cmd_str = config
                    .command
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        AppError::InvalidInput(
                            "دستور اجرایی سرور MCP (command) وارد نشده است.".into(),
                        )
                    })?;
                let (program, full_args) = resolve_stdio_command_invocation(cmd_str, &config.args);
                let mut cmd = Command::new(&program);
                cmd.args(&full_args)
                    .envs(&config.env)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null());
                configure_hidden_command(&mut cmd);
                let mut child = cmd.spawn().map_err(|e| {
                    AppError::Provider(format!("اجرای سرور MCP ({cmd_str}) ناموفق بود: {e}"))
                })?;
                let job_guard = JobGuard::new()
                    .ok()
                    .and_then(|guard| guard.assign_child(&child).ok().map(|()| guard));
                let stdin = child
                    .stdin
                    .take()
                    .ok_or_else(|| AppError::Provider("Failed to attach MCP stdio stdin".into()))?;
                let stdout = child.stdout.take().ok_or_else(|| {
                    AppError::Provider("Failed to attach MCP stdio stdout".into())
                })?;
                ActiveTransport::Stdio(StdioConnection {
                    _job_guard: job_guard,
                    _child: child,
                    stdin,
                    stdout: BufReader::new(stdout),
                })
            }
            "http" => {
                let url = config
                    .url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
                    .ok_or_else(|| {
                        AppError::InvalidInput("نشانی HTTP/HTTPS سرور MCP معتبر نیست.".into())
                    })?
                    .to_string();
                ActiveTransport::Http {
                    url,
                    headers: config.headers.clone(),
                    session_id: None,
                }
            }
            other => {
                return Err(AppError::InvalidInput(format!(
                    "پروتکل MCP نامعتبر: {other}"
                )));
            }
        };

        let client = Arc::new(ActiveMcpClient {
            config: config.clone(),
            transport: Mutex::new(transport),
            tools: Vec::new(),
            next_id: AtomicU64::new(1),
        });

        // 1. MCP JSON-RPC `initialize`
        let init_res = self
            .send_rpc(
                &client,
                "initialize",
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "FYBY", "version": env!("CARGO_PKG_VERSION") }
                }),
            )
            .await;

        if let Err(err) = init_res {
            self.last_errors
                .lock()
                .await
                .insert(config.id.clone(), err.to_string());
            return Err(err);
        }

        // 2. MCP `notifications/initialized` (best-effort notification)
        let _ = self
            .send_notification(&client, "notifications/initialized", json!({}))
            .await;

        // 3. MCP `tools/list`
        let list_val = match self.send_rpc(&client, "tools/list", json!({})).await {
            Ok(v) => v,
            Err(err) => {
                self.last_errors
                    .lock()
                    .await
                    .insert(config.id.clone(), err.to_string());
                return Err(err);
            }
        };

        let tools = parse_mcp_tools_list(&config.id, &config.name, &list_val);

        let connected_client = Arc::new(ActiveMcpClient {
            config: config.clone(),
            transport: Mutex::new(std::mem::replace(
                &mut *client.transport.lock().await,
                ActiveTransport::Http {
                    url: String::new(),
                    headers: HashMap::new(),
                    session_id: None,
                },
            )),
            tools: tools.clone(),
            next_id: AtomicU64::new(client.next_id.load(Ordering::Relaxed)),
        });

        self.clients
            .lock()
            .await
            .insert(config.id.clone(), connected_client);
        self.last_errors.lock().await.remove(&config.id);

        Ok(McpServerRuntimeState {
            server_id: config.id,
            connected: true,
            tools,
            last_error: None,
        })
    }

    pub async fn disconnect_server(&self, server_id: &str) {
        self.clients.lock().await.remove(server_id);
    }

    pub async fn disconnect_all(&self) {
        self.clients.lock().await.clear();
    }

    pub async fn runtime_states(
        &self,
        configured: &[McpServerConfig],
    ) -> Vec<McpServerRuntimeState> {
        let clients = self.clients.lock().await;
        let errors = self.last_errors.lock().await;
        configured
            .iter()
            .map(|cfg| {
                if let Some(client) = clients.get(&cfg.id) {
                    McpServerRuntimeState {
                        server_id: cfg.id.clone(),
                        connected: true,
                        tools: client.tools.clone(),
                        last_error: None,
                    }
                } else {
                    McpServerRuntimeState {
                        server_id: cfg.id.clone(),
                        connected: false,
                        tools: Vec::new(),
                        last_error: errors.get(&cfg.id).cloned(),
                    }
                }
            })
            .collect()
    }

    pub async fn list_all_connected_tools(&self) -> Vec<McpToolSpec> {
        let clients = self.clients.lock().await;
        let mut out = Vec::new();
        for c in clients.values() {
            out.extend(c.tools.clone());
        }
        out.sort_by(|a, b| a.qualified_name.cmp(&b.qualified_name));
        out
    }

    pub async fn resolve_tool_by_qualified_name(
        &self,
        qualified_name: &str,
    ) -> Option<(McpServerConfig, McpToolSpec)> {
        let clients = self.clients.lock().await;
        for c in clients.values() {
            for t in &c.tools {
                if t.qualified_name == qualified_name || t.name == qualified_name {
                    return Some((c.config.clone(), t.clone()));
                }
            }
        }
        None
    }

    pub async fn call_tool(
        &self,
        server_id: &str,
        tool_name: &str,
        arguments: Value,
    ) -> Result<McpToolCallResult, AppError> {
        let client = {
            let guard = self.clients.lock().await;
            guard.get(server_id).cloned()
        }
        .ok_or_else(|| AppError::Provider("سرور MCP انتخاب‌شده متصل نیست.".into()))?;

        let result_val = self
            .send_rpc(
                &client,
                "tools/call",
                json!({
                    "name": tool_name,
                    "arguments": if arguments.is_object() { arguments } else { json!({}) }
                }),
            )
            .await?;

        let is_error = result_val
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let content_text = extract_mcp_result_text(&result_val);

        Ok(McpToolCallResult {
            server_id: server_id.to_string(),
            tool_name: tool_name.to_string(),
            is_error,
            content_text,
        })
    }

    async fn send_notification(
        &self,
        client: &ActiveMcpClient,
        method: &str,
        params: Value,
    ) -> Result<(), AppError> {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        });
        let mut transport = client.transport.lock().await;
        match &mut *transport {
            ActiveTransport::Stdio(conn) => {
                let mut line = serde_json::to_string(&payload)?;
                line.push('\n');
                conn.stdin.write_all(line.as_bytes()).await?;
                conn.stdin.flush().await?;
                Ok(())
            }
            ActiveTransport::Http {
                url,
                headers,
                session_id,
            } => {
                let mut req = self
                    .http
                    .post(url.as_str())
                    .header("Content-Type", "application/json")
                    .header("Accept", "application/json, text/event-stream");
                if let Some(sid) = session_id {
                    req = req.header("Mcp-Session-Id", sid.as_str());
                }
                for (k, v) in headers.iter() {
                    req = req.header(k.as_str(), v.as_str());
                }
                let _ =
                    tokio::time::timeout(Duration::from_secs(10), req.json(&payload).send()).await;
                Ok(())
            }
        }
    }

    async fn send_rpc(
        &self,
        client: &ActiveMcpClient,
        method: &str,
        params: Value,
    ) -> Result<Value, AppError> {
        let req_id = client.next_id.fetch_add(1, Ordering::Relaxed);
        let payload = json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params
        });

        let mut transport = client.transport.lock().await;
        match &mut *transport {
            ActiveTransport::Stdio(conn) => {
                let mut line = serde_json::to_string(&payload)?;
                line.push('\n');
                conn.stdin.write_all(line.as_bytes()).await?;
                conn.stdin.flush().await?;

                let read_fut = async {
                    let mut buf = String::new();
                    loop {
                        buf.clear();
                        let n = conn.stdout.read_line(&mut buf).await?;
                        if n == 0 {
                            return Err(AppError::Provider("اتصال سرور MCP بسته شد.".into()));
                        }
                        let trimmed = buf.trim();
                        if trimmed.is_empty() || !trimmed.starts_with('{') {
                            continue;
                        }
                        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                            continue;
                        };
                        if val.get("id").and_then(Value::as_u64) == Some(req_id) {
                            return unwrap_jsonrpc_response(&val);
                        }
                    }
                };

                tokio::time::timeout(MCP_CALL_TIMEOUT, read_fut)
                    .await
                    .map_err(|_| {
                        AppError::Provider(format!(
                            "پاسخ سرور MCP برای «{method}» با وقفه مواجه شد."
                        ))
                    })?
            }
            ActiveTransport::Http {
                url,
                headers,
                session_id,
            } => {
                let mut req = self
                    .http
                    .post(url.as_str())
                    .header("Content-Type", "application/json")
                    .header("Accept", "application/json, text/event-stream");
                if let Some(sid) = session_id.as_deref() {
                    req = req.header("Mcp-Session-Id", sid);
                }
                for (k, v) in headers.iter() {
                    req = req.header(k.as_str(), v.as_str());
                }

                let resp = tokio::time::timeout(MCP_CALL_TIMEOUT, req.json(&payload).send())
                    .await
                    .map_err(|_| {
                        AppError::Provider(format!(
                            "اتصال HTTP به سرور MCP برای «{method}» قطع شد."
                        ))
                    })?
                    .map_err(|e| AppError::Provider(format!("خطای شبکه MCP: {e}")))?;

                if let Some(sid) = resp
                    .headers()
                    .get("mcp-session-id")
                    .and_then(|v| v.to_str().ok())
                {
                    *session_id = Some(sid.to_string());
                }

                let status = resp.status();
                let body = resp
                    .text()
                    .await
                    .map_err(|e| AppError::Provider(format!("خواندن پاسخ MCP ناموفق بود: {e}")))?;

                if !status.is_success() {
                    return Err(AppError::Provider(format!(
                        "خطای سرور MCP (HTTP {}): {}",
                        status.as_u16(),
                        body.chars().take(200).collect::<String>()
                    )));
                }

                let val = parse_http_or_sse_jsonrpc(&body, req_id)?;
                unwrap_jsonrpc_response(&val)
            }
        }
    }
}

/// Resolves stdio MCP commands cross-platform.
/// On Windows, Node/Python launchers like `npx`, `npm`, `pnpm`, `yarn`, or explicit `.cmd`/`.bat`
/// scripts cannot be executed directly via `CreateProcessW` without wrapping in `cmd.exe /C`.
pub fn resolve_stdio_command_invocation(cmd_str: &str, args: &[String]) -> (String, Vec<String>) {
    #[cfg(target_os = "windows")]
    {
        if should_wrap_windows_cmd_shim(cmd_str) {
            let mut wrapped = Vec::with_capacity(args.len() + 2);
            wrapped.push("/C".to_string());
            wrapped.push(cmd_str.to_string());
            wrapped.extend(args.iter().cloned());
            return ("cmd.exe".to_string(), wrapped);
        }
    }
    (cmd_str.to_string(), args.to_vec())
}

#[cfg(any(target_os = "windows", test))]
fn should_wrap_windows_cmd_shim(cmd_str: &str) -> bool {
    let lower = cmd_str.trim().to_ascii_lowercase();
    if lower.ends_with(".cmd") || lower.ends_with(".bat") {
        return true;
    }
    if lower.ends_with(".exe") {
        return false;
    }
    // Check PATH if bare command resolves to a .cmd/.bat shim rather than an .exe
    let path_obj = Path::new(cmd_str);
    if path_obj.components().count() == 1 {
        if let Ok(path_env) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_env) {
                if dir.join(format!("{cmd_str}.exe")).is_file() {
                    return false;
                }
                if dir.join(format!("{cmd_str}.cmd")).is_file()
                    || dir.join(format!("{cmd_str}.bat")).is_file()
                {
                    return true;
                }
            }
        }
        if matches!(lower.as_str(), "npx" | "npm" | "pnpm" | "yarn" | "corepack") {
            return true;
        }
    }
    false
}

fn unwrap_jsonrpc_response(val: &Value) -> Result<Value, AppError> {
    if let Some(err) = val.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Unknown MCP error");
        return Err(AppError::Provider(format!("خطای ابزار MCP: {msg}")));
    }
    Ok(val.get("result").cloned().unwrap_or(Value::Null))
}

fn parse_http_or_sse_jsonrpc(body: &str, req_id: u64) -> Result<Value, AppError> {
    let trimmed = body.trim();
    if trimmed.starts_with('{') {
        return serde_json::from_str(trimmed)
            .map_err(|e| AppError::Provider(format!("پاسخ JSON نامعتبر از سرور MCP: {e}")));
    }
    // Parse Streamable HTTP SSE frames (`data: {...}`)
    let mut fallback = None;
    for line in trimmed.lines() {
        if let Some(data) = line.strip_prefix("data:") {
            let chunk = data.trim();
            if chunk.is_empty() || chunk == "[DONE]" {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(chunk) {
                if val.get("id").and_then(Value::as_u64) == Some(req_id) {
                    return Ok(val);
                }
                fallback = Some(val);
            }
        }
    }
    fallback.ok_or_else(|| AppError::Provider("پاسخ قابل خواندنی از سرور MCP دریافت نشد.".into()))
}

pub fn slugify_server_name(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "mcp".to_string()
    } else {
        trimmed.chars().take(24).collect()
    }
}

pub fn parse_mcp_tools_list(
    server_id: &str,
    server_name: &str,
    result: &Value,
) -> Vec<McpToolSpec> {
    let Some(arr) = result.get("tools").and_then(Value::as_array) else {
        return Vec::new();
    };
    let slug = slugify_server_name(server_name);
    arr.iter()
        .filter_map(|item| {
            let name = item.get("name").and_then(Value::as_str)?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            let description = item
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let input_schema = item
                .get("inputSchema")
                .cloned()
                .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
            let explicit_ro = item
                .get("annotations")
                .and_then(|a| a.get("readOnlyHint"))
                .and_then(Value::as_bool);
            let lower = name.to_ascii_lowercase();
            let inferred_ro = lower.starts_with("get_")
                || lower.starts_with("list_")
                || lower.starts_with("read_")
                || lower.starts_with("search_")
                || lower.starts_with("find_")
                || lower.starts_with("fetch_");
            Some(McpToolSpec {
                server_id: server_id.to_string(),
                server_name: server_name.to_string(),
                qualified_name: format!("{slug}__{name}"),
                name,
                description,
                input_schema,
                read_only_hint: explicit_ro.unwrap_or(inferred_ro),
            })
        })
        .collect()
}

pub fn extract_mcp_result_text(result: &Value) -> String {
    if let Some(arr) = result.get("content").and_then(Value::as_array) {
        let mut parts = Vec::new();
        for item in arr {
            if let Some(text) = item.get("text").and_then(Value::as_str) {
                parts.push(text.to_string());
            } else if let Some(res) = item.get("resource") {
                if let Some(text) = res.get("text").and_then(Value::as_str) {
                    parts.push(text.to_string());
                }
            } else {
                parts.push(item.to_string());
            }
        }
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    serde_json::to_string_pretty(result).unwrap_or_else(|_| result.to_string())
}

/// Parses Claude Desktop / Codex compatible `mcpServers` JSON into FYBY `McpServerConfig` entries.
pub fn parse_claude_desktop_mcp_json(raw_json: &str) -> Result<Vec<McpServerConfig>, AppError> {
    let root: Value = serde_json::from_str(raw_json)
        .map_err(|e| AppError::InvalidInput(format!("قالب JSON سرورهای MCP معتبر نیست: {e}")))?;

    let map = root
        .get("mcpServers")
        .and_then(Value::as_object)
        .or_else(|| root.as_object())
        .ok_or_else(|| {
            AppError::InvalidInput("فایل JSON باید شامل کلید `mcpServers` باشد.".into())
        })?;

    let now = chrono::Utc::now().to_rfc3339();
    let mut configs = Vec::new();
    for (name, val) in map {
        let Some(obj) = val.as_object() else {
            continue;
        };
        let url = obj
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let command = obj
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let transport = if url.is_some() {
            "http".to_string()
        } else if command.is_some() {
            "stdio".to_string()
        } else {
            continue;
        };

        let args = obj
            .get("args")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let env = obj
            .get("env")
            .and_then(Value::as_object)
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let headers = obj
            .get("headers")
            .and_then(Value::as_object)
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();

        configs.push(McpServerConfig {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.clone(),
            transport,
            command,
            args,
            env,
            url,
            headers,
            enabled: true,
            auto_approve_read_only: false,
            created_at: now.clone(),
            updated_at: now.clone(),
        });
    }

    if configs.is_empty() {
        return Err(AppError::InvalidInput(
            "هیچ سرور MCP معتبری با کلید `command` یا `url` در JSON یافت نشد.".into(),
        ));
    }
    Ok(configs)
}

/// Builds a concise prompt instruction block describing currently connected MCP tools so both
/// local GGUF models and cloud models can emit structured `<tool_call>` invocations.
pub fn build_mcp_tools_system_block(tools: &[McpToolSpec]) -> String {
    if tools.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "\n\n<mcp_tools>\nYou have access to the following external MCP tools. Only call a tool when genuinely needed to answer the user's request. To invoke a tool, emit EXACTLY ONE tag block like:\n<tool_call>{\"name\": \"qualified_tool_name\", \"arguments\": {...}}</tool_call>\nand stop to await the user-approved tool result.\n\nTools:\n",
    );
    for t in tools.iter().take(24) {
        let schema_compact = serde_json::to_string(&t.input_schema).unwrap_or_default();
        let schema_trim: String = schema_compact.chars().take(260).collect();
        out.push_str(&format!(
            "- `{}` ({}): {} | params: {}\n",
            t.qualified_name, t.server_name, t.description, schema_trim
        ));
    }
    out.push_str("</mcp_tools>");
    out
}

/// Extracts the first structured `<tool_call>{...}</tool_call>` invocation from assistant output.
pub fn extract_first_tool_call(text: &str) -> Option<ParsedLlmToolCall> {
    let start_tag = "<tool_call>";
    let end_tag = "</tool_call>";
    let start = text.find(start_tag)?;
    let rest = &text[start + start_tag.len()..];
    let end = rest.find(end_tag)?;
    let raw_json = rest[..end].trim();
    let val: Value = serde_json::from_str(raw_json).ok()?;
    let qualified_name = val.get("name").and_then(Value::as_str)?.trim().to_string();
    if qualified_name.is_empty() {
        return None;
    }
    let arguments = val.get("arguments").cloned().unwrap_or_else(|| json!({}));
    Some(ParsedLlmToolCall {
        qualified_name,
        arguments,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_claude_desktop_mcp_servers_json() {
        let raw = r#"{
          "mcpServers": {
            "filesystem": {
              "command": "npx",
              "args": ["-y", "@modelcontextprotocol/server-filesystem", "C:/Docs"]
            },
            "github-remote": {
              "url": "https://api.example.com/mcp",
              "headers": { "Authorization": "Bearer tok" }
            }
          }
        }"#;
        let parsed = parse_claude_desktop_mcp_json(raw).unwrap();
        assert_eq!(parsed.len(), 2);
        assert!(parsed
            .iter()
            .any(|c| c.name == "filesystem" && c.transport == "stdio"));
        assert!(parsed
            .iter()
            .any(|c| c.name == "github-remote" && c.transport == "http"));
    }

    #[test]
    fn extracts_tool_call_and_formats_mcp_tools_block() {
        let tools = parse_mcp_tools_list(
            "s1",
            "Local Files",
            &json!({
                "tools": [{
                    "name": "read_file",
                    "description": "Read a local file",
                    "inputSchema": { "type": "object", "properties": { "path": { "type": "string" } } }
                }]
            }),
        );
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].qualified_name, "local_files__read_file");
        assert!(tools[0].read_only_hint);

        let block = build_mcp_tools_system_block(&tools);
        assert!(block.contains("local_files__read_file"));

        let parsed = extract_first_tool_call(
            "بیایید فایل را بخوانیم.\n<tool_call>{\"name\":\"local_files__read_file\",\"arguments\":{\"path\":\"README.md\"}}</tool_call>",
        )
        .expect("expected tool call");
        assert_eq!(parsed.qualified_name, "local_files__read_file");
        assert_eq!(parsed.arguments["path"], "README.md");
    }

    #[test]
    fn wraps_windows_cmd_shims_and_preserves_native_binaries() {
        assert!(should_wrap_windows_cmd_shim("npx"));
        assert!(should_wrap_windows_cmd_shim("C:\\Tools\\server.cmd"));
        assert!(should_wrap_windows_cmd_shim("run.BAT"));
        assert!(!should_wrap_windows_cmd_shim("C:\\Tools\\python.exe"));

        #[cfg(target_os = "windows")]
        {
            let (prog, args) = resolve_stdio_command_invocation(
                "npx",
                &[
                    "-y".to_string(),
                    "@modelcontextprotocol/server-memory".to_string(),
                ],
            );
            assert_eq!(prog, "cmd.exe");
            assert_eq!(
                args,
                vec!["/C", "npx", "-y", "@modelcontextprotocol/server-memory"]
            );
        }
    }
}
