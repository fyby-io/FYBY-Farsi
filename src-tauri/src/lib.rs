pub mod api_server;
pub mod commands;
pub mod db;
pub mod error;
pub mod hardware;
pub mod imagegen;
pub mod knowledge;
pub mod mcp;
pub mod models;
pub mod normalization;
pub mod paths;
pub mod providers;
pub mod sidecar;
pub mod state;
pub mod stt;
pub mod tts;
pub mod websearch;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{Manager, PhysicalPosition, PhysicalSize, RunEvent, WindowEvent};

use crate::db::Database;
use crate::state::AppState;

const WINDOW_GEOMETRY_KEY: &str = "window_geometry";
const MIN_WINDOW_WIDTH: u32 = 900;
const MIN_WINDOW_HEIGHT: u32 = 600;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WindowGeometry {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    maximized: bool,
}

/// Checks whether a saved physical window rectangle has at least a usable 120×80px
/// region intersecting any currently connected monitor so disconnected external
/// displays or DPI shifts never restore an unreachable off-screen window.
fn is_geometry_visible_on_monitors(
    geom: &WindowGeometry,
    monitors: &[(i32, i32, u32, u32)],
) -> bool {
    let win_left = geom.x as i64;
    let win_top = geom.y as i64;
    let win_right = win_left + geom.width as i64;
    let win_bottom = win_top + geom.height as i64;

    monitors.iter().any(|&(mx, my, mw, mh)| {
        let m_left = mx as i64;
        let m_top = my as i64;
        let m_right = m_left + mw as i64;
        let m_bottom = m_top + mh as i64;

        let overlap_w = (win_right.min(m_right) - win_left.max(m_left)).max(0);
        let overlap_h = (win_bottom.min(m_bottom) - win_top.max(m_top)).max(0);
        overlap_w >= 120 && overlap_h >= 80
    })
}

fn restore_window_geometry(window: &tauri::WebviewWindow, state: &AppState) {
    let Ok(Some(val)) = state.db.get_setting(WINDOW_GEOMETRY_KEY) else {
        return;
    };
    let Ok(mut geom) = serde_json::from_value::<WindowGeometry>(val) else {
        return;
    };

    geom.width = geom.width.clamp(MIN_WINDOW_WIDTH, 7680);
    geom.height = geom.height.clamp(MIN_WINDOW_HEIGHT, 4320);

    let monitors: Vec<(i32, i32, u32, u32)> = window
        .available_monitors()
        .unwrap_or_default()
        .into_iter()
        .map(|m| {
            let pos = m.position();
            let size = m.size();
            (pos.x, pos.y, size.width, size.height)
        })
        .collect();

    if !monitors.is_empty() && is_geometry_visible_on_monitors(&geom, &monitors) {
        let _ = window.set_size(PhysicalSize::new(geom.width, geom.height));
        let _ = window.set_position(PhysicalPosition::new(geom.x, geom.y));
    } else if let Ok(Some(primary)) = window.primary_monitor() {
        let msize = primary.size();
        let clamped_w = geom
            .width
            .min(msize.width.saturating_sub(40).max(MIN_WINDOW_WIDTH));
        let clamped_h = geom
            .height
            .min(msize.height.saturating_sub(80).max(MIN_WINDOW_HEIGHT));
        let _ = window.set_size(PhysicalSize::new(clamped_w, clamped_h));
        let _ = window.center();
    }

    if geom.maximized {
        let _ = window.maximize();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WindowGeometrySnapshot {
    maximized: bool,
    outer_pos: Option<(i32, i32)>,
    outer_size: Option<(u32, u32)>,
}

/// Captures current window geometry on the Tauri main event loop thread without
/// acquiring any database locks or performing blocking I/O.
fn capture_window_geometry(window: &tauri::Window) -> Option<WindowGeometrySnapshot> {
    let minimized = window.is_minimized().unwrap_or(false);
    if minimized {
        return None;
    }
    let maximized = window.is_maximized().unwrap_or(false);
    let outer_pos = window.outer_position().ok().map(|p| (p.x, p.y));
    let outer_size = window.outer_size().ok().map(|s| (s.width, s.height));

    if !maximized {
        outer_pos?;
        let (width, height) = outer_size?;
        if width < 400 || height < 300 {
            return None;
        }
    }

    Some(WindowGeometrySnapshot {
        maximized,
        outer_pos,
        outer_size,
    })
}

fn resolve_window_geometry(
    snapshot: WindowGeometrySnapshot,
    existing: Option<WindowGeometry>,
) -> Option<WindowGeometry> {
    if snapshot.maximized {
        if let Some(mut prev) = existing {
            prev.maximized = true;
            Some(prev)
        } else {
            let (x, y) = snapshot.outer_pos?;
            let (width, height) = snapshot.outer_size?;
            Some(WindowGeometry {
                x,
                y,
                width: width.max(MIN_WINDOW_WIDTH),
                height: height.max(MIN_WINDOW_HEIGHT),
                maximized: true,
            })
        }
    } else {
        let (x, y) = snapshot.outer_pos?;
        let (width, height) = snapshot.outer_size?;
        if width < 400 || height < 300 {
            return None;
        }
        Some(WindowGeometry {
            x,
            y,
            width,
            height,
            maximized: false,
        })
    }
}

async fn persist_window_geometry_snapshot(db: Arc<Database>, snapshot: WindowGeometrySnapshot) {
    let _ = db
        .run_blocking(move |db| {
            let existing = db
                .get_setting(WINDOW_GEOMETRY_KEY)
                .ok()
                .flatten()
                .and_then(|v| serde_json::from_value::<WindowGeometry>(v).ok());
            if let Some(geom) = resolve_window_geometry(snapshot, existing) {
                if let Ok(val) = serde_json::to_value(geom) {
                    let _ = db.set_setting(WINDOW_GEOMETRY_KEY, &val);
                }
            }
            Ok(())
        })
        .await;
}

#[derive(Default)]
struct WindowGeometryWriterState {
    pending: Option<WindowGeometrySnapshot>,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
}

/// Serializes and coalesces asynchronous window geometry writes off the Tauri main
/// thread, while allowing `RunEvent::Exit` to flush the latest pending bounds.
#[derive(Default)]
struct WindowGeometryWriter {
    inner: Mutex<WindowGeometryWriterState>,
}

impl WindowGeometryWriter {
    fn enqueue(self: &Arc<Self>, db: Arc<Database>, snapshot: WindowGeometrySnapshot) {
        let Ok(mut guard) = self.inner.lock() else {
            return;
        };
        guard.pending = Some(snapshot);
        if guard.task.is_some() {
            return;
        }
        let writer = Arc::clone(self);
        let handle = tauri::async_runtime::spawn(async move {
            loop {
                let next = {
                    let Ok(mut guard) = writer.inner.lock() else {
                        return;
                    };
                    match guard.pending.take() {
                        Some(snap) => snap,
                        None => {
                            guard.task = None;
                            return;
                        }
                    }
                };
                persist_window_geometry_snapshot(Arc::clone(&db), next).await;
            }
        });
        guard.task = Some(handle);
    }

    async fn flush(self: &Arc<Self>, timeout: Duration) {
        let deadline = tokio::time::Instant::now() + timeout;
        while let Some(handle) = self
            .inner
            .lock()
            .ok()
            .and_then(|mut guard| guard.task.take())
        {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            if tokio::time::timeout(remaining, handle).await.is_err() {
                break;
            }
        }
    }
}

fn persist_window_geometry(
    window: &tauri::Window,
    state: &AppState,
    writer: &Arc<WindowGeometryWriter>,
) {
    if let Some(snapshot) = capture_window_geometry(window) {
        writer.enqueue(Arc::clone(&state.db), snapshot);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "fyby=info".into()),
        )
        .init();

    let last_geom_save = Arc::new(Mutex::new(
        Instant::now()
            .checked_sub(Duration::from_secs(5))
            .unwrap_or_else(Instant::now),
    ));
    let geom_writer = Arc::new(WindowGeometryWriter::default());
    let geom_writer_events = Arc::clone(&geom_writer);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let resource_dir = app.path().resource_dir().ok();
            let app_state = AppState::initialize(resource_dir)
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            if let Some(main_win) = app.get_webview_window("main") {
                restore_window_geometry(&main_win, &app_state);
            }
            app.manage(app_state);
            Ok(())
        })
        .on_window_event(move |window, event| match event {
            WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                let should_save = last_geom_save
                    .lock()
                    .map(|mut t| {
                        if t.elapsed() >= Duration::from_millis(500) {
                            *t = Instant::now();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if should_save {
                    if let Some(state) = window.app_handle().try_state::<AppState>() {
                        persist_window_geometry(window, &state, &geom_writer_events);
                    }
                }
            }
            WindowEvent::CloseRequested { .. } => {
                if let Some(state) = window.app_handle().try_state::<AppState>() {
                    persist_window_geometry(window, &state, &geom_writer_events);
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            // Chat, branching, FTS5 search, backend-owned streaming
            commands::chat::list_conversations,
            commands::chat::create_conversation,
            commands::chat::rename_conversation,
            commands::chat::pin_conversation,
            commands::chat::archive_conversation,
            commands::chat::update_conversation_settings,
            commands::chat::delete_conversation,
            commands::chat::clear_conversation_messages,
            commands::chat::export_conversation_markdown,
            commands::chat::get_conversation_messages,
            commands::chat::switch_message_branch,
            commands::chat::toggle_star_message,
            commands::chat::edit_message_content,
            commands::chat::delete_message,
            commands::chat::read_message_attachment_data_url,
            commands::chat::search_messages,
            commands::chat::send_message_stream,
            commands::chat::cancel_generation,
            commands::chat::active_generation_ids,
            // Hardware probe (DXGI + dynamic nvml.dll) & CUDA DLL pack
            commands::hardware::probe_system_hardware,
            commands::hardware::recommend_model_launch,
            commands::hardware::get_cuda_pack_status,
            commands::hardware::download_cuda_pack,
            commands::hardware::remove_cuda_pack,
            // Model catalog, resumable HF downloads, custom GGUF + LoRA, sidecar, SFT export
            commands::models::get_model_catalog,
            commands::models::list_model_profiles,
            commands::models::inspect_local_gguf,
            commands::models::import_custom_model,
            commands::models::save_model_profile,
            commands::models::delete_model_profile,
            commands::models::download_catalog_model,
            commands::models::search_hf_models,
            commands::models::inspect_hf_repo,
            commands::models::download_hf_model,
            commands::models::cancel_download,
            commands::models::list_partial_downloads,
            commands::models::cleanup_partial_downloads,
            commands::models::load_local_model,
            commands::models::recover_from_vram_oom,
            commands::models::stop_local_model,
            commands::models::get_sidecar_status,
            commands::models::export_finetune_dataset,
            commands::models::default_export_path,
            // Local Persian TTS (Piper / Sherpa-ONNX CPU streaming)
            commands::tts::get_tts_status,
            commands::tts::download_tts_voice,
            commands::tts::remove_tts_voice,
            commands::tts::speak_text_stream,
            commands::tts::stop_tts,
            // Offline Persian & Bilingual STT (whisper.cpp)
            commands::stt::get_stt_status,
            commands::stt::install_whisper_engine,
            commands::stt::download_stt_model,
            commands::stt::remove_stt_model,
            commands::stt::transcribe_audio_wav,
            // Offline Image Generation Studio (stable-diffusion.cpp / Z-Image-Turbo)
            commands::imagegen::get_image_gen_status,
            commands::imagegen::install_image_engine,
            commands::imagegen::download_image_model,
            commands::imagegen::remove_image_model,
            commands::imagegen::generate_image,
            commands::imagegen::cancel_image_generation,
            commands::imagegen::list_generated_images,
            commands::imagegen::read_generated_image_data_url,
            commands::imagegen::delete_generated_image,
            commands::imagegen::export_generated_image,
            commands::imagegen::enhance_image_prompt,
            // Zero-Embedding Local Document & Folder Knowledge Base (Persian FTS5 BM25)
            commands::knowledge::list_knowledge_collections,
            commands::knowledge::create_knowledge_collection,
            commands::knowledge::rename_knowledge_collection,
            commands::knowledge::delete_knowledge_collection,
            commands::knowledge::list_knowledge_documents,
            commands::knowledge::delete_knowledge_document,
            commands::knowledge::import_knowledge_files,
            commands::knowledge::import_knowledge_folder,
            commands::knowledge::resync_knowledge_collection,
            commands::knowledge::search_knowledge,
            commands::knowledge::set_conversation_knowledge_collection,
            commands::knowledge::extract_chat_document,
            commands::knowledge::remove_chat_document,
            commands::knowledge::list_conversation_ephemeral_documents,
            commands::knowledge::bind_ephemeral_knowledge_collection,
            // Model Context Protocol (MCP) tool servers & approval loop
            commands::mcp::list_mcp_servers,
            commands::mcp::save_mcp_server,
            commands::mcp::delete_mcp_server,
            commands::mcp::import_mcp_servers_json,
            commands::mcp::connect_mcp_server,
            commands::mcp::disconnect_mcp_server,
            commands::mcp::list_connected_mcp_tools,
            commands::mcp::call_mcp_tool,
            commands::mcp::respond_mcp_tool_approval,
            // Custom Assistants, Local OpenAI API Server & Privacy Web Search
            commands::assistants::list_assistants,
            commands::assistants::save_assistant,
            commands::assistants::delete_assistant,
            commands::assistants::get_local_api_status,
            commands::assistants::start_local_api_server,
            commands::assistants::stop_local_api_server,
            commands::assistants::run_web_search,
            // Settings, backups, active work & remote provider adapter
            commands::settings::get_all_settings,
            commands::settings::set_setting,
            commands::settings::reset_all_settings,
            commands::settings::get_app_data_dir,
            commands::settings::get_storage_stats,
            commands::settings::open_data_dir,
            commands::settings::backup_database,
            commands::settings::export_full_backup_json,
            commands::settings::import_full_backup_json,
            commands::settings::get_active_background_work,
            commands::settings::list_remote_providers,
            commands::settings::save_remote_provider,
            commands::settings::delete_remote_provider,
            commands::settings::test_remote_provider,
        ])
        .build(tauri::generate_context!())
        .expect("Failed to build FYBY Tauri application");

    app.run(move |app_handle, event| {
        if let RunEvent::Exit = event {
            // Gracefully stop sidecar & any active image generation on normal exit with a hard
            // timeout so an in-flight model load can never hang shutdown (Windows Job Object
            // guarantees kernel-level cleanup on process exit).
            let geom_writer = Arc::clone(&geom_writer);
            if let Some(state) = app_handle.try_state::<AppState>() {
                let sidecar = state.sidecar.clone();
                let image_sidecar = state.image_sidecar.clone();
                let tts_worker = state.tts_worker.clone();
                let stt_worker = state.stt_worker.clone();
                let active_generations = state.active_generations.clone();
                let active_tts = state.active_tts.clone();
                let active_imgs = state.active_image_generations.clone();
                let mcp = state.mcp.clone();
                let api_server = state.api_server.clone();
                tauri::async_runtime::block_on(async move {
                    if let Ok(mut guard) =
                        tokio::time::timeout(Duration::from_millis(100), active_generations.lock())
                            .await
                    {
                        for (_, (_, tok)) in guard.drain() {
                            tok.cancel();
                        }
                    }
                    if let Ok(mut guard) =
                        tokio::time::timeout(Duration::from_millis(100), active_tts.lock()).await
                    {
                        for (_, tok) in guard.drain() {
                            tok.cancel();
                        }
                    }
                    if let Ok(mut guard) =
                        tokio::time::timeout(Duration::from_millis(100), active_imgs.lock()).await
                    {
                        for (_, tok) in guard.drain() {
                            tok.cancel();
                        }
                    }
                    // Flush any in-flight or coalesced window geometry write with a bounded
                    // timeout so closing the window does not drop the final saved bounds.
                    geom_writer.flush(Duration::from_secs(2)).await;
                    let _ = tokio::time::timeout(Duration::from_secs(3), async {
                        tts_worker.stop().await;
                        stt_worker.stop().await;
                        api_server.stop().await;
                        mcp.disconnect_all().await;
                        let _ = image_sidecar.stop().await;
                        let _ = sidecar.stop().await;
                    })
                    .await;
                });
            } else {
                tauri::async_runtime::block_on(async move {
                    geom_writer.flush(Duration::from_secs(2)).await;
                });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_geometry_monitor_visibility_rejects_disconnected_display() {
        let primary = vec![(0, 0, 1920, 1080)];
        let on_screen = WindowGeometry {
            x: 200,
            y: 120,
            width: 1340,
            height: 880,
            maximized: false,
        };
        assert!(is_geometry_visible_on_monitors(&on_screen, &primary));

        let off_screen_right = WindowGeometry {
            x: 2560,
            y: 100,
            width: 1200,
            height: 800,
            maximized: false,
        };
        assert!(!is_geometry_visible_on_monitors(
            &off_screen_right,
            &primary
        ));
    }

    #[test]
    fn default_capability_allows_window_close_and_destroy() {
        let cap: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json"))
                .expect("default.json must be valid JSON");
        let perms = cap["permissions"]
            .as_array()
            .expect("permissions must be an array");
        let has = |name: &str| perms.iter().any(|p| p.as_str() == Some(name));
        assert!(
            has("core:window:allow-close"),
            "missing core:window:allow-close"
        );
        assert!(
            has("core:window:allow-destroy"),
            "missing core:window:allow-destroy"
        );
    }

    #[test]
    fn resolve_window_geometry_preserves_previous_bounds_when_maximized() {
        let prev = WindowGeometry {
            x: 150,
            y: 90,
            width: 1280,
            height: 820,
            maximized: false,
        };
        let snap = WindowGeometrySnapshot {
            maximized: true,
            outer_pos: Some((0, 0)),
            outer_size: Some((1920, 1080)),
        };
        let resolved = resolve_window_geometry(snap, Some(prev)).expect("should resolve");
        assert!(resolved.maximized);
        assert_eq!(resolved.x, 150);
        assert_eq!(resolved.y, 90);
        assert_eq!(resolved.width, 1280);
        assert_eq!(resolved.height, 820);
    }

    #[tokio::test]
    async fn async_db_and_window_geometry_do_not_block_caller_while_conn_locked() {
        let db = Arc::new(Database::open_in_memory().expect("in-memory db"));
        let writer = Arc::new(WindowGeometryWriter::default());

        // Hold Database.conn on a background OS thread to simulate a long-running
        // VACUUM INTO backup or knowledge base import.
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let db_holder = Arc::clone(&db);
        let holder = std::thread::spawn(move || {
            let _guard = db_holder.lock_conn_for_test();
            locked_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        locked_rx.recv().unwrap();

        // Dispatch an async DB command (matching converted commands) and enqueue two
        // window geometry snapshots while the mutex is held. Neither call may block
        // the calling thread.
        let start = Instant::now();
        let db_query = Arc::clone(&db);
        let mut query_task = tokio::spawn(async move {
            db_query
                .run_blocking(|db| db.list_conversations(false))
                .await
        });

        writer.enqueue(
            Arc::clone(&db),
            WindowGeometrySnapshot {
                maximized: false,
                outer_pos: Some((100, 100)),
                outer_size: Some((1000, 700)),
            },
        );
        writer.enqueue(
            Arc::clone(&db),
            WindowGeometrySnapshot {
                maximized: false,
                outer_pos: Some((240, 180)),
                outer_size: Some((1360, 860)),
            },
        );
        assert!(
            start.elapsed() < Duration::from_millis(50),
            "dispatching async DB work and enqueueing window geometry must not block caller"
        );

        // Confirm the DB query is waiting off-thread while the lock is held.
        assert!(
            tokio::time::timeout(Duration::from_millis(30), &mut query_task)
                .await
                .is_err(),
            "query should remain pending while Database.conn is held"
        );

        // Release the lock and verify both the queued command and final coalesced
        // window geometry write complete promptly.
        release_tx.send(()).unwrap();
        holder.join().unwrap();

        let convs = tokio::time::timeout(Duration::from_secs(2), query_task)
            .await
            .expect("query should complete after lock release")
            .expect("join should succeed")
            .expect("list_conversations should succeed");
        assert!(convs.is_empty());

        writer.flush(Duration::from_secs(2)).await;
        let saved = db
            .run_blocking(|db| db.get_setting(WINDOW_GEOMETRY_KEY))
            .await
            .expect("get_setting should succeed")
            .expect("window_geometry should be persisted");
        let geom: WindowGeometry =
            serde_json::from_value(saved).expect("window_geometry should deserialize");
        assert_eq!(geom.x, 240);
        assert_eq!(geom.y, 180);
        assert_eq!(geom.width, 1360);
        assert_eq!(geom.height, 860);
        assert!(!geom.maximized);
    }
}
