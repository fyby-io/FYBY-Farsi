use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Client;
use tokio::sync::{oneshot, Mutex};
use tokio_util::sync::CancellationToken;

use crate::api_server::LocalApiServer;
use crate::db::Database;
use crate::error::AppError;
use crate::mcp::McpManager;
use crate::paths::AppPaths;
use crate::sidecar::SidecarManager;

pub struct AppState {
    pub paths: AppPaths,
    pub db: Arc<Database>,
    /// Proxy-aware HTTP client for external downloads and remote APIs (15s connect timeout).
    pub http: Client,
    /// Dedicated loopback HTTP client with `.no_proxy()` and 5s connect timeout so active
    /// system VPN/Clash/v2ray proxies never hijack `127.0.0.1` traffic to local engines.
    pub local_http: Client,
    pub sidecar: Arc<SidecarManager>,
    /// Model Context Protocol (MCP) tool server manager (`stdio` + Streamable HTTP).
    pub mcp: Arc<McpManager>,
    /// Explicit per-tool user approval channels keyed by `call_id`.
    pub pending_tool_approvals: Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>,
    /// Opt-in loopback-only OpenAI-compatible local API proxy (`127.0.0.1:<port>/v1`).
    pub api_server: Arc<LocalApiServer>,
    /// Active LLM generations keyed by `conversation_id -> (assistant_message_id, token)` so
    /// switching chats never interrupts generation and finishing an older cancelled run can
    /// never evict a newer run's cancellation token.
    pub active_generations: Arc<Mutex<HashMap<String, (String, CancellationToken)>>>,
    /// Active resumable file downloads (models, CUDA pack, TTS voices) keyed by `download_id`.
    pub active_downloads: Arc<Mutex<HashMap<String, CancellationToken>>>,
    /// Active TTS playback synthesis sessions keyed by `session_id`.
    pub active_tts: Arc<Mutex<HashMap<String, CancellationToken>>>,
    /// Active offline image generation jobs (`sd-cli`) keyed by `job_id`.
    pub active_image_generations: Arc<Mutex<HashMap<String, CancellationToken>>>,
}

impl AppState {
    pub fn initialize(resource_dir: Option<std::path::PathBuf>) -> Result<Self, AppError> {
        let paths = AppPaths::resolve(resource_dir)?;
        let db = Arc::new(Database::open(&paths.db_path())?);
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| AppError::Provider(format!("Failed to initialize HTTP client: {e}")))?;
        let local_http = Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| {
                AppError::Provider(format!("Failed to initialize local HTTP client: {e}"))
            })?;
        let sidecar = Arc::new(SidecarManager::new(paths.clone(), local_http.clone()));
        let mcp = Arc::new(McpManager::new(http.clone()));
        let api_server = Arc::new(LocalApiServer::new(Arc::clone(&sidecar), local_http.clone()));

        Ok(Self {
            paths,
            db,
            http,
            local_http,
            sidecar,
            mcp,
            pending_tool_approvals: Arc::new(Mutex::new(HashMap::new())),
            api_server,
            active_generations: Arc::new(Mutex::new(HashMap::new())),
            active_downloads: Arc::new(Mutex::new(HashMap::new())),
            active_tts: Arc::new(Mutex::new(HashMap::new())),
            active_image_generations: Arc::new(Mutex::new(HashMap::new())),
        })
    }
}
