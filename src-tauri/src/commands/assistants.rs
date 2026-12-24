use serde::Deserialize;
use tauri::State;

use crate::api_server::LocalApiServerStatus;
use crate::db::AssistantPersona;
use crate::error::AppError;
use crate::state::AppState;
use crate::websearch::{run_privacy_web_search, WebSearchConfig, WebSearchResultItem};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveAssistantRequest {
    pub id: Option<String>,
    pub name: String,
    pub name_fa: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub description_fa: String,
    #[serde(default = "default_icon")]
    pub icon: String,
    #[serde(default)]
    pub system_prompt: String,
    pub model_profile_id: Option<String>,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub knowledge_collection_id: Option<String>,
    #[serde(default)]
    pub allowed_mcp_servers: Vec<String>,
}

fn default_icon() -> String {
    "spark".to_string()
}

#[tauri::command]
pub async fn list_assistants(
    state: State<'_, AppState>,
) -> Result<Vec<AssistantPersona>, AppError> {
    state.db.run_blocking(|db| db.list_assistants()).await
}

#[tauri::command]
pub async fn save_assistant(
    state: State<'_, AppState>,
    request: SaveAssistantRequest,
) -> Result<AssistantPersona, AppError> {
    let name_en = request.name.trim();
    let name_fa = request.name_fa.trim();
    if name_en.is_empty() && name_fa.is_empty() {
        return Err(AppError::InvalidInput(
            "نام دستیار نمی‌تواند خالی باشد.".into(),
        ));
    }
    let now = chrono::Utc::now().to_rfc3339();
    let persona = AssistantPersona {
        id: request
            .id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("custom-{}", uuid::Uuid::new_v4())),
        name: if name_en.is_empty() {
            name_fa.to_string()
        } else {
            name_en.to_string()
        },
        name_fa: if name_fa.is_empty() {
            name_en.to_string()
        } else {
            name_fa.to_string()
        },
        description: request.description.trim().to_string(),
        description_fa: request.description_fa.trim().to_string(),
        icon: request.icon,
        system_prompt: request.system_prompt.trim().to_string(),
        model_profile_id: request
            .model_profile_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        temperature: request.temperature,
        top_p: request.top_p,
        knowledge_collection_id: request
            .knowledge_collection_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        allowed_mcp_servers: request.allowed_mcp_servers,
        is_builtin: false,
        created_at: now.clone(),
        updated_at: now,
    };
    state
        .db
        .run_blocking(move |db| db.upsert_assistant(&persona))
        .await
}

#[tauri::command]
pub async fn delete_assistant(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    state
        .db
        .run_blocking(move |db| db.delete_assistant(&id))
        .await
}

// ---------------------------------------------------------------------------
// Opt-In Local OpenAI-Compatible API Server (`127.0.0.1:<port>/v1`)
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_local_api_status(
    state: State<'_, AppState>,
) -> Result<LocalApiServerStatus, AppError> {
    Ok(state.api_server.status().await)
}

#[tauri::command]
pub async fn start_local_api_server(
    state: State<'_, AppState>,
    port: Option<u16>,
    api_key: Option<String>,
) -> Result<LocalApiServerStatus, AppError> {
    state.api_server.start(port.unwrap_or(1234), api_key).await
}

#[tauri::command]
pub async fn stop_local_api_server(
    state: State<'_, AppState>,
) -> Result<LocalApiServerStatus, AppError> {
    state.api_server.stop().await;
    Ok(state.api_server.status().await)
}

// ---------------------------------------------------------------------------
// Optional Privacy-First Web Search (Strictly OFF by default)
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn run_web_search(
    state: State<'_, AppState>,
    query: String,
    config: Option<WebSearchConfig>,
) -> Result<Vec<WebSearchResultItem>, AppError> {
    let cfg = config.unwrap_or_default();
    run_privacy_web_search(&state.http, &query, &cfg).await
}
