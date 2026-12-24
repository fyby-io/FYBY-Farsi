use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use reqwest::Client;
use tokio::sync::{oneshot, Mutex};
use tokio_util::sync::CancellationToken;

use crate::api_server::LocalApiServer;
use crate::db::Database;
use crate::error::AppError;
use crate::imagegen::ImageSidecarManager;
use crate::mcp::McpManager;
use crate::models::downloader::lock_download_slot;
use crate::paths::AppPaths;
use crate::sidecar::SidecarManager;
use crate::stt::SttWorkerManager;
use crate::tts::TtsWorkerManager;

static NEXT_DOWNLOAD_TOKEN_ID: AtomicU64 = AtomicU64::new(1);
const MAX_TRIM_ANCHORS: usize = 256;
pub const MAX_IMAGE_BASE64_CACHE_BYTES: usize = 48 * 1024 * 1024;

/// Pinned hysteresis trim boundary for a conversation's active branch so consecutive
/// turns reuse the exact post-system prompt prefix in `llama-server`'s KV cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrimAnchor {
    /// Message ID of the first kept post-system turn in the trimmed prompt.
    pub anchor_message_id: String,
    /// Active branch leaf ID after the turn that recorded this anchor.
    pub branch_leaf_id: String,
    /// Deterministic hash of the resolved system prompt (including grounding/tools).
    pub system_prompt_hash: u64,
    /// Effective context window limit used when this anchor was computed.
    pub ctx_limit: usize,
    /// Optional `max_tokens` reserve override used when this anchor was computed.
    pub max_tokens: Option<u32>,
    /// Active model identifier so switching models at the same `ctx_limit` invalidates a cold KV cache.
    pub model_name: String,
    /// Whether vision images (mmproj/remote) were included when this anchor was computed.
    pub include_images: bool,
}

#[derive(Debug, Default)]
struct TrimAnchorStoreInner {
    seq: u64,
    entries: HashMap<String, (u64, TrimAnchor)>,
}

/// Bounded in-memory store of per-conversation trim anchors.
/// Uses `std::sync::Mutex` so both sync and async Tauri commands can read/reset
/// anchors without holding locks across `.await` points.
#[derive(Debug, Default)]
pub struct TrimAnchorStore {
    inner: StdMutex<TrimAnchorStoreInner>,
    capacity: usize,
}

impl TrimAnchorStore {
    pub fn new() -> Self {
        Self::with_capacity(MAX_TRIM_ANCHORS)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            inner: StdMutex::new(TrimAnchorStoreInner::default()),
            capacity: capacity.max(1),
        }
    }

    pub fn get(&self, conversation_id: &str) -> Option<TrimAnchor> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.seq = guard.seq.wrapping_add(1);
        let seq = guard.seq;
        if let Some((last_used, anchor)) = guard.entries.get_mut(conversation_id) {
            *last_used = seq;
            Some(anchor.clone())
        } else {
            None
        }
    }

    pub fn set(&self, conversation_id: String, anchor: TrimAnchor) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.seq = guard.seq.wrapping_add(1);
        let seq = guard.seq;
        if !guard.entries.contains_key(&conversation_id) && guard.entries.len() >= self.capacity {
            if let Some(oldest_key) = guard
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| k.clone())
            {
                guard.entries.remove(&oldest_key);
            }
        }
        guard.entries.insert(conversation_id, (seq, anchor));
    }

    pub fn invalidate(&self, conversation_id: &str) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.entries.remove(conversation_id);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Cached Base64 payload for a persisted multimodal chat attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedImageBase64 {
    pub mime_type: String,
    pub base64_data: String,
}

impl CachedImageBase64 {
    #[inline]
    pub fn byte_size(&self) -> usize {
        self.mime_type.len().saturating_add(self.base64_data.len())
    }
}

#[derive(Debug, Default)]
struct ImageBase64CacheInner {
    seq: u64,
    total_bytes: usize,
    entries: HashMap<String, (u64, CachedImageBase64)>,
}

/// Bounded in-memory LRU cache of Base64-encoded image attachments keyed by `file_path`.
/// Enforces a strict total byte ceiling (default 48 MiB) so multi-turn multimodal chats
/// avoid re-reading and re-encoding historical images from disk without unbounded RAM growth.
#[derive(Debug)]
pub struct ImageBase64Cache {
    inner: StdMutex<ImageBase64CacheInner>,
    max_bytes: usize,
}

impl Default for ImageBase64Cache {
    fn default() -> Self {
        Self::new()
    }
}

impl ImageBase64Cache {
    pub fn new() -> Self {
        Self::with_max_bytes(MAX_IMAGE_BASE64_CACHE_BYTES)
    }

    pub fn with_max_bytes(max_bytes: usize) -> Self {
        Self {
            inner: StdMutex::new(ImageBase64CacheInner::default()),
            max_bytes,
        }
    }

    #[inline]
    fn entry_byte_size(key: &str, value: &CachedImageBase64) -> usize {
        key.len().saturating_add(value.byte_size())
    }

    pub fn get(&self, file_path: &str) -> Option<CachedImageBase64> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.seq = guard.seq.wrapping_add(1);
        let seq = guard.seq;
        if let Some((last_used, cached)) = guard.entries.get_mut(file_path) {
            *last_used = seq;
            Some(cached.clone())
        } else {
            None
        }
    }

    /// Inserts or replaces an entry, evicting least-recently-used entries until the
    /// total cached byte size fits within `max_bytes`. Returns `false` if the single
    /// entry alone exceeds `max_bytes` (in which case it is not cached).
    pub fn insert(&self, file_path: String, mime_type: String, base64_data: String) -> bool {
        let value = CachedImageBase64 {
            mime_type,
            base64_data,
        };
        let new_bytes = Self::entry_byte_size(&file_path, &value);
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());

        if let Some((_, old)) = guard.entries.remove(&file_path) {
            let old_bytes = Self::entry_byte_size(&file_path, &old);
            guard.total_bytes = guard.total_bytes.saturating_sub(old_bytes);
        }

        if new_bytes > self.max_bytes {
            return false;
        }

        while guard.total_bytes.saturating_add(new_bytes) > self.max_bytes
            && !guard.entries.is_empty()
        {
            if let Some(oldest_key) = guard
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| k.clone())
            {
                if let Some((_, evicted)) = guard.entries.remove(&oldest_key) {
                    let evicted_bytes = Self::entry_byte_size(&oldest_key, &evicted);
                    guard.total_bytes = guard.total_bytes.saturating_sub(evicted_bytes);
                }
            } else {
                break;
            }
        }

        guard.seq = guard.seq.wrapping_add(1);
        let seq = guard.seq;
        guard.total_bytes = guard.total_bytes.saturating_add(new_bytes);
        guard.entries.insert(file_path, (seq, value));
        true
    }

    pub fn remove(&self, file_path: &str) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, removed)) = guard.entries.remove(file_path) {
            let removed_bytes = Self::entry_byte_size(file_path, &removed);
            guard.total_bytes = guard.total_bytes.saturating_sub(removed_bytes);
        }
    }

    pub fn remove_many(&self, file_paths: &[String]) {
        if file_paths.is_empty() {
            return;
        }
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for path in file_paths {
            if let Some((_, removed)) = guard.entries.remove(path.as_str()) {
                let removed_bytes = Self::entry_byte_size(path, &removed);
                guard.total_bytes = guard.total_bytes.saturating_sub(removed_bytes);
            }
        }
    }

    pub fn total_bytes(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .total_bytes
    }

    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn remove_if_matching(
    active: &mut HashMap<String, (u64, CancellationToken)>,
    download_id: &str,
    token_id: u64,
) {
    if active
        .get(download_id)
        .is_some_and(|(stored_id, _)| *stored_id == token_id)
    {
        active.remove(download_id);
    }
}

struct DownloadCleanupGuard {
    active_downloads: Arc<Mutex<HashMap<String, (u64, CancellationToken)>>>,
    download_id: String,
    token_id: u64,
    cancel: CancellationToken,
    armed: bool,
}

impl DownloadCleanupGuard {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for DownloadCleanupGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.cancel.cancel();
        if let Ok(mut active) = self.active_downloads.try_lock() {
            remove_if_matching(&mut active, &self.download_id, self.token_id);
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let active_downloads = Arc::clone(&self.active_downloads);
            let download_id = std::mem::take(&mut self.download_id);
            let token_id = self.token_id;
            handle.spawn(async move {
                let mut active = active_downloads.lock().await;
                remove_if_matching(&mut active, &download_id, token_id);
            });
        }
    }
}

pub struct AppState {
    pub paths: AppPaths,
    pub db: Arc<Database>,
    /// Proxy-aware HTTP client for external downloads and remote APIs (15s connect timeout).
    pub http: Client,
    /// Dedicated loopback HTTP client with `.no_proxy()` and 5s connect timeout so active
    /// system VPN/Clash/v2ray proxies never hijack `127.0.0.1` traffic to local engines.
    pub local_http: Client,
    pub sidecar: Arc<SidecarManager>,
    /// Managed persistent loopback `sd-server` daemon for fast multi-image sessions with idle VRAM eviction.
    pub image_sidecar: Arc<ImageSidecarManager>,
    /// Shared persistent warm Piper TTS worker manager (CPU-only, `--json-input`).
    pub tts_worker: Arc<TtsWorkerManager>,
    /// Shared persistent warm `whisper-server` STT worker manager (loopback HTTP, idle timeout).
    pub stt_worker: Arc<SttWorkerManager>,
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
    /// Bounded in-memory hysteresis trim anchors keyed by `conversation_id` for KV-cache reuse.
    pub trim_anchors: Arc<TrimAnchorStore>,
    /// Bounded in-memory Base64 LRU cache keyed by attachment `file_path` (48 MiB ceiling).
    pub image_base64_cache: Arc<ImageBase64Cache>,
    /// Active resumable file downloads (models, CUDA pack, TTS voices, STT engine/models)
    /// keyed by `download_id -> (monotonic_token_id, token)` so finishing/aborting an older run
    /// can never evict a newer run's entry even if both tokens are cancelled.
    pub active_downloads: Arc<Mutex<HashMap<String, (u64, CancellationToken)>>>,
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
        let image_sidecar = Arc::new(ImageSidecarManager::new(paths.clone(), local_http.clone()));
        image_sidecar.attach_llm_sidecar(Arc::downgrade(&sidecar));
        {
            let weak_img = Arc::downgrade(&image_sidecar);
            sidecar.set_before_start_hook(Arc::new(move || {
                let weak_img = weak_img.clone();
                Box::pin(async move {
                    if let Some(img) = weak_img.upgrade() {
                        let _ = img.stop().await;
                    }
                })
            }));
        }
        let tts_worker = Arc::new(TtsWorkerManager::new(paths.clone()));
        let stt_worker = Arc::new(SttWorkerManager::new(paths.clone(), local_http.clone()));
        let mcp = Arc::new(McpManager::new(http.clone()));
        let api_server = Arc::new(LocalApiServer::new(
            Arc::clone(&sidecar),
            local_http.clone(),
        ));

        Ok(Self {
            paths,
            db,
            http,
            local_http,
            sidecar,
            image_sidecar,
            tts_worker,
            stt_worker,
            mcp,
            pending_tool_approvals: Arc::new(Mutex::new(HashMap::new())),
            api_server,
            active_generations: Arc::new(Mutex::new(HashMap::new())),
            trim_anchors: Arc::new(TrimAnchorStore::new()),
            image_base64_cache: Arc::new(ImageBase64Cache::new()),
            active_downloads: Arc::new(Mutex::new(HashMap::new())),
            active_tts: Arc::new(Mutex::new(HashMap::new())),
            active_image_generations: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub async fn run_managed_download<T, F, Fut>(
        &self,
        download_id: impl Into<String>,
        work: F,
    ) -> Result<T, AppError>
    where
        F: FnOnce(CancellationToken) -> Fut,
        Fut: Future<Output = Result<T, AppError>>,
    {
        let download_id = download_id.into();
        let token_id = NEXT_DOWNLOAD_TOKEN_ID.fetch_add(1, Ordering::Relaxed);
        let cancel = CancellationToken::new();
        {
            let mut active = self.active_downloads.lock().await;
            if let Some((_, prev)) = active.insert(download_id.clone(), (token_id, cancel.clone()))
            {
                prev.cancel();
            }
        }
        let mut cleanup_guard = DownloadCleanupGuard {
            active_downloads: Arc::clone(&self.active_downloads),
            download_id: download_id.clone(),
            token_id,
            cancel: cancel.clone(),
            armed: true,
        };

        let _slot_guard = lock_download_slot(&download_id).await;
        let result = if cancel.is_cancelled() {
            Err(AppError::Cancelled)
        } else {
            work(cancel.clone()).await
        };

        {
            let mut active = self.active_downloads.lock().await;
            remove_if_matching(&mut active, &download_id, token_id);
        }
        cleanup_guard.disarm();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::Notify;

    fn make_test_state() -> (tempfile::TempDir, Arc<AppState>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::from_root(dir.path().to_path_buf()).expect("paths");
        let db = Arc::new(Database::open(&paths.db_path()).expect("db"));
        let http = Client::new();
        let local_http = Client::new();
        let sidecar = Arc::new(SidecarManager::new(paths.clone(), local_http.clone()));
        let image_sidecar = Arc::new(ImageSidecarManager::new(paths.clone(), local_http.clone()));
        image_sidecar.attach_llm_sidecar(Arc::downgrade(&sidecar));
        let tts_worker = Arc::new(TtsWorkerManager::new(paths.clone()));
        let stt_worker = Arc::new(SttWorkerManager::new(paths.clone(), local_http.clone()));
        let mcp = Arc::new(McpManager::new(http.clone()));
        let api_server = Arc::new(LocalApiServer::new(
            Arc::clone(&sidecar),
            local_http.clone(),
        ));
        let state = Arc::new(AppState {
            paths,
            db,
            http,
            local_http,
            sidecar,
            image_sidecar,
            tts_worker,
            stt_worker,
            mcp,
            pending_tool_approvals: Arc::new(Mutex::new(HashMap::new())),
            api_server,
            active_generations: Arc::new(Mutex::new(HashMap::new())),
            trim_anchors: Arc::new(TrimAnchorStore::new()),
            image_base64_cache: Arc::new(ImageBase64Cache::new()),
            active_downloads: Arc::new(Mutex::new(HashMap::new())),
            active_tts: Arc::new(Mutex::new(HashMap::new())),
            active_image_generations: Arc::new(Mutex::new(HashMap::new())),
        });
        (dir, state)
    }

    #[tokio::test]
    async fn run_managed_download_cleans_up_on_success_and_error() {
        let (_dir, state) = make_test_state();
        let id = "test-managed-ok-err";
        let state_ref = Arc::clone(&state);
        let res = state
            .run_managed_download(id, |_| async move {
                assert!(state_ref.active_downloads.lock().await.contains_key(id));
                Ok::<_, AppError>(42)
            })
            .await;
        assert_eq!(res.unwrap(), 42);
        assert!(!state.active_downloads.lock().await.contains_key(id));

        let err_res: Result<(), AppError> = state
            .run_managed_download(id, |_| async {
                Err(AppError::DownloadFailed("boom".into()))
            })
            .await;
        assert!(matches!(err_res, Err(AppError::DownloadFailed(_))));
        assert!(!state.active_downloads.lock().await.contains_key(id));
    }

    #[tokio::test]
    async fn run_managed_download_early_cancel_before_slot_cleans_up() {
        let (_dir, state) = make_test_state();
        let id = "test-managed-early-cancel";
        let slot = lock_download_slot(id).await;
        let ran = Arc::new(AtomicBool::new(false));
        let ran_clone = Arc::clone(&ran);
        let state_clone = Arc::clone(&state);

        let handle = tokio::spawn(async move {
            state_clone
                .run_managed_download(id, |_| async move {
                    ran_clone.store(true, Ordering::SeqCst);
                    Ok::<_, AppError>(())
                })
                .await
        });

        loop {
            if let Some((_, tok)) = state.active_downloads.lock().await.get(id) {
                tok.cancel();
                break;
            }
            tokio::task::yield_now().await;
        }
        drop(slot);

        assert!(matches!(handle.await.unwrap(), Err(AppError::Cancelled)));
        assert!(!ran.load(Ordering::SeqCst));
        assert!(!state.active_downloads.lock().await.contains_key(id));
    }

    #[tokio::test]
    async fn run_managed_download_restart_does_not_evict_newer_token() {
        let (_dir, state) = make_test_state();
        let id = "test-managed-restart";
        let first_started = Arc::new(Notify::new());
        let second_release = Arc::new(Notify::new());

        let s1 = Arc::clone(&state);
        let started1 = Arc::clone(&first_started);
        let first = tokio::spawn(async move {
            s1.run_managed_download(id, |cancel| async move {
                started1.notify_one();
                cancel.cancelled().await;
                Err::<(), AppError>(AppError::Cancelled)
            })
            .await
        });
        first_started.notified().await;

        let s2 = Arc::clone(&state);
        let rel2 = Arc::clone(&second_release);
        let second_entered = Arc::new(Notify::new());
        let entered2 = Arc::clone(&second_entered);
        let second = tokio::spawn(async move {
            s2.run_managed_download(id, |cancel| async move {
                entered2.notify_one();
                rel2.notified().await;
                assert!(!cancel.is_cancelled());
                Ok::<_, AppError>("restarted")
            })
            .await
        });

        assert!(matches!(first.await.unwrap(), Err(AppError::Cancelled)));
        second_entered.notified().await;
        {
            let active = state.active_downloads.lock().await;
            assert!(active.get(id).is_some_and(|(_, tok)| !tok.is_cancelled()));
        }
        second_release.notify_one();
        assert_eq!(second.await.unwrap().unwrap(), "restarted");
        assert!(!state.active_downloads.lock().await.contains_key(id));
    }

    #[tokio::test]
    async fn run_managed_download_drop_guard_cleans_up_aborted_future() {
        let (_dir, state) = make_test_state();
        let id = "test-managed-drop-guard";
        let entered = Arc::new(Notify::new());
        let entered_clone = Arc::clone(&entered);
        let captured_token: Arc<std::sync::Mutex<Option<CancellationToken>>> =
            Arc::new(std::sync::Mutex::new(None));
        let captured_clone = Arc::clone(&captured_token);
        let s = Arc::clone(&state);
        let handle = tokio::spawn(async move {
            let _ = s
                .run_managed_download(id, |cancel| async move {
                    *captured_clone.lock().unwrap() = Some(cancel);
                    entered_clone.notify_one();
                    std::future::pending::<Result<(), AppError>>().await
                })
                .await;
        });
        entered.notified().await;
        handle.abort();
        let _ = handle.await;
        assert!(!state.active_downloads.lock().await.contains_key(id));
        assert!(captured_token
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled));
    }

    #[test]
    fn remove_if_matching_checks_token_id_even_when_both_cancelled() {
        let mut active = HashMap::new();
        let tok2 = CancellationToken::new();
        tok2.cancel();
        active.insert("dl".to_string(), (2, tok2.clone()));

        // Stale run #1 (also cancelled) must not evict run #2.
        remove_if_matching(&mut active, "dl", 1);
        assert!(active
            .get("dl")
            .is_some_and(|(stored_id, tok)| *stored_id == 2 && tok.is_cancelled()));

        // Matching run #2 removes the entry.
        remove_if_matching(&mut active, "dl", 2);
        assert!(!active.contains_key("dl"));
    }

    #[tokio::test]
    async fn run_managed_download_restart_and_cancel_race_preserves_second_entry() {
        let (_dir, state) = make_test_state();
        let id = "test-managed-restart-cancel-race";
        let first_entered = Arc::new(Notify::new());
        let first_saw_cancel = Arc::new(Notify::new());
        let second_entered = Arc::new(Notify::new());
        let allow_second_exit = Arc::new(Notify::new());

        let s1 = Arc::clone(&state);
        let f_ent = Arc::clone(&first_entered);
        let f_can = Arc::clone(&first_saw_cancel);
        let first = tokio::spawn(async move {
            s1.run_managed_download(id, |cancel| async move {
                f_ent.notify_one();
                cancel.cancelled().await;
                f_can.notify_one();
                std::future::pending::<Result<(), AppError>>().await
            })
            .await
        });
        first_entered.notified().await;
        let first_token_id = state.active_downloads.lock().await.get(id).unwrap().0;

        let s2 = Arc::clone(&state);
        let s_ent = Arc::clone(&second_entered);
        let s_rel = Arc::clone(&allow_second_exit);
        let second = tokio::spawn(async move {
            s2.run_managed_download(id, |cancel| async move {
                s_ent.notify_one();
                s_rel.notified().await;
                if cancel.is_cancelled() {
                    Err::<(), AppError>(AppError::Cancelled)
                } else {
                    Ok(())
                }
            })
            .await
        });

        // Download #2 has inserted its token (cancelling Download #1) and is now waiting on the slot.
        first_saw_cancel.notified().await;

        // Hold `active_downloads` while aborting Download #1 so its Drop guard spawns an async
        // cleanup task AND releases the download slot, allowing Download #2 to enter `work`.
        let second_token_id = {
            let active = state.active_downloads.lock().await;
            let (id2, tok2) = active.get(id).expect("second download registered").clone();
            assert_ne!(id2, first_token_id);

            first.abort();
            let _ = first.await;

            // Download #2 now owns the slot and is running `work`.
            second_entered.notified().await;

            // Cancel Download #2 BEFORE Download #1's deferred cleanup runs.
            tok2.cancel();
            id2
        };

        // Give Download #1's spawned cleanup task time to run `remove_if_matching(..., first_token_id)`.
        for _ in 0..16 {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;

        // Download #2's entry must still be present while Download #2 is running.
        {
            let active = state.active_downloads.lock().await;
            assert!(active.get(id).is_some_and(
                |(stored_id, tok)| *stored_id == second_token_id && tok.is_cancelled()
            ));
        }

        allow_second_exit.notify_one();
        assert!(matches!(second.await.unwrap(), Err(AppError::Cancelled)));
        assert!(!state.active_downloads.lock().await.contains_key(id));
    }

    #[test]
    fn image_base64_cache_enforces_byte_ceiling_lru_and_explicit_eviction() {
        // Each entry: path (2 bytes) + mime (9 bytes) + data (16 bytes) = 27 bytes.
        // Max 60 bytes holds at most 2 entries (54 bytes <= 60; 3 entries = 81 > 60).
        let cache = ImageBase64Cache::with_max_bytes(60);
        assert!(cache.is_empty());

        assert!(cache.insert("p1".into(), "image/png".into(), "a".repeat(16)));
        assert!(cache.insert("p2".into(), "image/png".into(), "b".repeat(16)));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), 54);

        // Touch p1 so p2 becomes least-recently-used.
        let hit = cache.get("p1").expect("p1 should be cached");
        assert_eq!(hit.mime_type, "image/png");
        assert_eq!(hit.base64_data, "a".repeat(16));

        // Inserting p3 must evict p2 (LRU) while keeping p1.
        assert!(cache.insert("p3".into(), "image/png".into(), "c".repeat(16)));
        assert_eq!(cache.len(), 2);
        assert!(cache.total_bytes() <= 60);
        assert!(cache.get("p2").is_none());
        assert!(cache.get("p1").is_some());
        assert!(cache.get("p3").is_some());

        // Single entry exceeding max_bytes is rejected without corrupting total_bytes.
        assert!(!cache.insert("p4".into(), "image/png".into(), "x".repeat(100)));
        assert_eq!(cache.len(), 2);
        assert!(cache.total_bytes() <= 60);

        // remove_many evicts specified paths and resets byte accounting.
        cache.remove_many(&["p1".into(), "p3".into()]);
        assert!(cache.is_empty());
        assert_eq!(cache.total_bytes(), 0);
    }
}
