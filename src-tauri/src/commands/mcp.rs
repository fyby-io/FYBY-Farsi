use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;
use tauri::State;

use crate::error::AppError;
use crate::mcp::{
    parse_claude_desktop_mcp_json, McpServerConfig, McpServerRuntimeState, McpToolCallResult,
    McpToolSpec,
};
use crate::state::AppState;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveMcpServerRequest {
    pub id: Option<String>,
    pub name: String,
    pub transport: String,
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    pub url: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub auto_approve_read_only: bool,
}

fn default_true() -> bool {
    true
}

#[tauri::command]
pub async fn list_mcp_servers(
    state: State<'_, AppState>,
) -> Result<(Vec<McpServerConfig>, Vec<McpServerRuntimeState>), AppError> {
    let servers = state.db.list_mcp_servers()?;
    let runtimes = state.mcp.runtime_states(&servers).await;
    Ok((servers, runtimes))
}

#[tauri::command]
pub async fn save_mcp_server(
    state: State<'_, AppState>,
    request: SaveMcpServerRequest,
) -> Result<McpServerConfig, AppError> {
    let name = request.name.trim();
    if name.is_empty() {
        return Err(AppError::InvalidInput(
            "نام سرور MCP نمی‌تواند خالی باشد.".into(),
        ));
    }
    if request.transport != "stdio" && request.transport != "http" {
        return Err(AppError::InvalidInput(
            "پروتکل باید `stdio` یا `http` باشد.".into(),
        ));
    }
    let now = chrono::Utc::now().to_rfc3339();
    let cfg = McpServerConfig {
        id: request
            .id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        name: name.to_string(),
        transport: request.transport,
        command: request
            .command
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        args: request.args,
        env: request.env,
        url: request
            .url
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        headers: request.headers,
        enabled: request.enabled,
        auto_approve_read_only: request.auto_approve_read_only,
        created_at: now.clone(),
        updated_at: now,
    };
    state.db.upsert_mcp_server(&cfg)
}

#[tauri::command]
pub async fn delete_mcp_server(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    state.mcp.disconnect_server(&id).await;
    state.db.delete_mcp_server(&id)
}

#[tauri::command]
pub async fn import_mcp_servers_json(
    state: State<'_, AppState>,
    raw_json: String,
) -> Result<Vec<McpServerConfig>, AppError> {
    let parsed = parse_claude_desktop_mcp_json(&raw_json)?;
    let mut saved = Vec::new();
    for cfg in parsed {
        saved.push(state.db.upsert_mcp_server(&cfg)?);
    }
    Ok(saved)
}

#[tauri::command]
pub async fn connect_mcp_server(
    state: State<'_, AppState>,
    server_id: String,
) -> Result<McpServerRuntimeState, AppError> {
    let cfg = state
        .db
        .get_mcp_server(&server_id)?
        .ok_or_else(|| AppError::InvalidInput("سرور MCP یافت نشد.".into()))?;
    state.mcp.connect_server(cfg).await
}

#[tauri::command]
pub async fn disconnect_mcp_server(
    state: State<'_, AppState>,
    server_id: String,
) -> Result<(), AppError> {
    state.mcp.disconnect_server(&server_id).await;
    Ok(())
}

#[tauri::command]
pub async fn list_connected_mcp_tools(
    state: State<'_, AppState>,
) -> Result<Vec<McpToolSpec>, AppError> {
    Ok(state.mcp.list_all_connected_tools().await)
}

#[tauri::command]
pub async fn call_mcp_tool(
    state: State<'_, AppState>,
    server_id: String,
    tool_name: String,
    arguments: Value,
) -> Result<McpToolCallResult, AppError> {
    state.mcp.call_tool(&server_id, &tool_name, arguments).await
}

#[tauri::command]
pub async fn respond_mcp_tool_approval(
    state: State<'_, AppState>,
    call_id: String,
    approved: bool,
) -> Result<bool, AppError> {
    let tx = {
        let mut guard = state.pending_tool_approvals.lock().await;
        guard.remove(&call_id)
    };
    if let Some(sender) = tx {
        let _ = sender.send(approved);
        Ok(true)
    } else {
        Ok(false)
    }
}
