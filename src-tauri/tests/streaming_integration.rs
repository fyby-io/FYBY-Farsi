use std::sync::{Arc, Mutex};
use std::time::Duration;

use fyby_lib::commands::chat::export_conversation_to_markdown;
use fyby_lib::db::export::{export_curated_jsonl, DatasetFormat, ExportDatasetRequest};
use fyby_lib::db::Database;
use fyby_lib::error::AppError;
use fyby_lib::providers::llama_cpp::parse_openai_sse_stream_with_timeout;
use fyby_lib::providers::openai_compat::{
    parse_anthropic_sse_stream_with_timeout, RemoteApiFormat, RemoteHttpProvider,
    RemoteProviderConfig,
};
use fyby_lib::providers::{ChatCompletionRequest, ChatMessagePayload, InferenceProvider};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

/// End-to-end integration test verifying OpenAI-compatible SSE streaming over
/// `127.0.0.1`, Persian ZWNJ token integrity, SQLite FTS5 indexing, and SFT export.
#[tokio::test]
async fn streams_persian_sse_tokens_persists_to_sqlite_and_exports_jsonl() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = [0u8; 4096];
        let _ = socket.read(&mut req_buf).await;

        let sse_body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"سلام! \"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"من فای‌\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"بای هستم.\"},\"finish_reason\":\"stop\"}]}\n\n",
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

    let provider = RemoteHttpProvider::new(
        RemoteProviderConfig {
            id: "mock-loopback".into(),
            label: "Mock Loopback".into(),
            base_url: format!("http://127.0.0.1:{port}"),
            api_key: Some("test-session-key".into()),
            default_model: "qwen2.5-7b".into(),
            format: RemoteApiFormat::OpenAiCompatible,
        },
        reqwest::Client::new(),
    );

    let collected = Arc::new(Mutex::new(String::new()));
    let collected_cb = Arc::clone(&collected);
    let cancel = CancellationToken::new();

    let stats = provider
        .stream_chat(
            ChatCompletionRequest {
                model: "qwen2.5-7b".into(),
                messages: vec![ChatMessagePayload {
                    role: "user".into(),
                    content: "خودت را معرفی کن".into(),
                    images: Vec::new(),
                }],
                temperature: 0.7,
                top_p: 0.9,
                repeat_penalty: 1.1,
                max_tokens: Some(128),
            },
            cancel,
            Box::new(move |delta| {
                collected_cb.lock().unwrap().push_str(&delta.text);
            }),
        )
        .await
        .unwrap();

    server_task.await.unwrap();

    let reply = collected.lock().unwrap().clone();
    assert_eq!(reply, "سلام! من فای\u{200C}بای هستم.");
    assert!(!stats.cancelled);
    assert_eq!(stats.total_tokens, 3);

    // Persist into SQLite WAL + FTS5 and verify Persian search & SFT JSONL export
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open(&tmp.path().join("test.db")).unwrap();
    let conv = db
        .create_conversation(Some("معرفی".into()), None, None)
        .unwrap();
    let u = db
        .insert_message(&conv.id, None, "user", "خودت را معرفی کن", None, 4, 0.0)
        .unwrap();
    let a = db
        .insert_message(
            &conv.id,
            Some(&u.id),
            "assistant",
            &reply,
            Some("qwen2.5-7b"),
            stats.total_tokens as i64,
            stats.tokens_per_sec,
        )
        .unwrap();
    db.toggle_star_message(&a.id, true).unwrap();

    // Search with Arabic Yeh & no ZWNJ must hit the ZWNJ-preserved message
    let hits = db.search_messages("فاي باي", 5).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].message_id, a.id);

    // Export curated ShareGPT JSONL
    let out_jsonl = tmp.path().join("export.jsonl");
    let res = export_curated_jsonl(
        &db,
        &ExportDatasetRequest {
            format: DatasetFormat::ShareGpt,
            starred_only: true,
            output_path: out_jsonl.to_string_lossy().to_string(),
            default_system_prompt: None,
        },
    )
    .unwrap();
    assert_eq!(res.conversations_exported, 1);
    let exported = std::fs::read_to_string(&out_jsonl).unwrap();
    assert!(exported.contains("فای\u{200C}بای"));
}

/// Verifies cancelling an in-flight SSE stream aborts cleanly and preserves partial output.
#[tokio::test]
async fn cancelling_sse_stream_preserves_partial_output() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = [0u8; 4096];
        let _ = socket.read(&mut req_buf).await;

        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
        let _ = socket.write_all(headers.as_bytes()).await;

        let chunk1 = "data: {\"choices\":[{\"delta\":{\"content\":\"بخش اول \"}}]}\n\n";
        let frame1 = format!("{:x}\r\n{}\r\n", chunk1.len(), chunk1);
        let _ = socket.write_all(frame1.as_bytes()).await;
        let _ = socket.flush().await;

        // Stall so the client cancels mid-stream
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
    });

    let provider = RemoteHttpProvider::new(
        RemoteProviderConfig {
            id: "mock-cancel".into(),
            label: "Mock Cancel".into(),
            base_url: format!("http://127.0.0.1:{port}"),
            api_key: None,
            default_model: "local".into(),
            format: RemoteApiFormat::OpenAiCompatible,
        },
        reqwest::Client::new(),
    );

    let cancel = CancellationToken::new();
    let cancel_trigger = cancel.clone();
    let partial = Arc::new(Mutex::new(String::new()));
    let partial_cb = Arc::clone(&partial);

    let stats = provider
        .stream_chat(
            ChatCompletionRequest {
                model: "local".into(),
                messages: vec![ChatMessagePayload {
                    role: "user".into(),
                    content: "تست توقف".into(),
                    images: Vec::new(),
                }],
                temperature: 0.7,
                top_p: 0.9,
                repeat_penalty: 1.1,
                max_tokens: None,
            },
            cancel,
            Box::new(move |delta| {
                partial_cb.lock().unwrap().push_str(&delta.text);
                cancel_trigger.cancel();
            }),
        )
        .await
        .unwrap();

    assert!(stats.cancelled);
    assert_eq!(*partial.lock().unwrap(), "بخش اول ");
}

/// Verifies Markdown conversation export writes valid UTF-8 with title, timestamps,
/// system prompt override, starred markers, and Persian ZWNJ preservation.
#[test]
fn exports_conversation_to_clean_utf8_markdown() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::open(&tmp.path().join("md_export.db")).unwrap();

    let conv = db
        .create_conversation(
            Some("گفت‌وگوی ادبی فارسی".into()),
            None,
            Some("پاسخ‌ها را با فارسی معیار و نیم‌فاصله دقیق بنویس.".into()),
        )
        .unwrap();

    let u1 = db
        .insert_message(
            &conv.id,
            None,
            "user",
            "درباره می‌خواهم توضیح بده.",
            None,
            6,
            0.0,
        )
        .unwrap();
    let a1 = db
        .insert_message(
            &conv.id,
            Some(&u1.id),
            "assistant",
            "واژه «می\u{200C}خواهم» با نیم\u{200C}فاصله نوشته می\u{200C}شود.",
            Some("qwen2.5-7b"),
            14,
            38.0,
        )
        .unwrap();
    db.toggle_star_message(&a1.id, true).unwrap();

    let md_path = tmp.path().join("nested").join("chat_export.md");
    let written = export_conversation_to_markdown(&db, &conv.id, &md_path).unwrap();
    assert_eq!(written, md_path.to_string_lossy().to_string());

    let content = std::fs::read_to_string(&md_path).unwrap();
    assert!(content.starts_with("# گفت‌وگوی ادبی فارسی\n"));
    assert!(content.contains(&conv.created_at));
    assert!(content.contains("پاسخ‌ها را با فارسی معیار و نیم‌فاصله دقیق بنویس."));
    assert!(content.contains("### کاربر (User)"));
    assert!(content.contains("### دستیار (Assistant)"));
    assert!(content.contains("`qwen2.5-7b`"));
    assert!(content.contains("★"));
    assert!(content.contains("می\u{200C}خواهم"));
}

/// Verifies byte-buffered SSE framing preserves multi-byte Persian letters and 3-byte ZWNJ
/// (`E2 80 8C`) split right across separate TCP writes without introducing `U+FFFD`.
#[tokio::test]
async fn sse_byte_buffering_prevents_persian_utf8_chunk_split_corruption() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = [0u8; 4096];
        let _ = socket.read(&mut req_buf).await;

        let line = "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"تحلیل می‌خواهم\",\"content\":\"\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"پاسخ فای\u{200C}بای\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        let raw = line.as_bytes();
        let headers = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            raw.len()
        );
        socket.write_all(headers.as_bytes()).await.unwrap();

        // Write 3 bytes at a time to deliberately bisect 2-byte Persian chars & 3-byte ZWNJ
        for chunk in raw.chunks(3) {
            socket.write_all(chunk).await.unwrap();
            socket.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let _ = socket.shutdown().await;
    });

    // Pass `/v1` in base_url to verify `/v1/v1` normalization at the same time!
    let provider = RemoteHttpProvider::new(
        RemoteProviderConfig {
            id: "mock-split-utf8".into(),
            label: "Split UTF-8".into(),
            base_url: format!("http://127.0.0.1:{port}/v1/"),
            api_key: None,
            default_model: "deepseek-r1".into(),
            format: RemoteApiFormat::OpenAiCompatible,
        },
        reqwest::Client::builder().no_proxy().build().unwrap(),
    );

    let collected = Arc::new(Mutex::new(String::new()));
    let collected_cb = Arc::clone(&collected);
    provider
        .stream_chat(
            ChatCompletionRequest {
                model: "deepseek-r1".into(),
                messages: vec![ChatMessagePayload {
                    role: "user".into(),
                    content: "تست".into(),
                    images: Vec::new(),
                }],
                temperature: 0.5,
                top_p: 0.9,
                repeat_penalty: 1.1,
                max_tokens: None,
            },
            CancellationToken::new(),
            Box::new(move |delta| {
                collected_cb.lock().unwrap().push_str(&delta.text);
            }),
        )
        .await
        .unwrap();

    server_task.await.unwrap();
    let full = collected.lock().unwrap().clone();
    assert!(
        !full.contains('\u{FFFD}'),
        "UTF-8 corruption detected: {full}"
    );
    assert_eq!(full, "<think>تحلیل می‌خواهم</think>\nپاسخ فای\u{200C}بای");
}

/// Verifies Anthropic SSE `thinking_delta` + `text_delta` AND mid-stream HTTP 200 `overloaded_error`.
#[tokio::test]
async fn anthropic_sse_handles_thinking_deltas_and_surfaces_midstream_errors() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = [0u8; 4096];
        let _ = socket.read(&mut req_buf).await;

        let sse_body = concat!(
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"فکر اول\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"بخش اول پاسخ\"}}\n\n",
            "event: error\n",
            "data: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse_body.len(),
            sse_body
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
        let _ = socket.shutdown().await;
    });

    let provider = RemoteHttpProvider::new(
        RemoteProviderConfig {
            id: "mock-anthropic".into(),
            label: "Anthropic Mock".into(),
            base_url: format!("http://127.0.0.1:{port}/v1/messages"),
            api_key: Some("   ".into()), // blank key must not send empty x-api-key
            default_model: "claude-sonnet".into(),
            format: RemoteApiFormat::AnthropicMessages,
        },
        reqwest::Client::builder().no_proxy().build().unwrap(),
    );

    let collected = Arc::new(Mutex::new(String::new()));
    let collected_cb = Arc::clone(&collected);
    let res = provider
        .stream_chat(
            ChatCompletionRequest {
                model: "claude-sonnet".into(),
                messages: vec![ChatMessagePayload {
                    role: "user".into(),
                    content: "سلام".into(),
                    images: Vec::new(),
                }],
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
        .await;

    server_task.await.unwrap();
    assert!(
        matches!(res, Err(AppError::Provider(_))),
        "expected mid-stream error, got: {res:?}"
    );
    let partial = collected.lock().unwrap().clone();
    assert_eq!(partial, "<think>فکر اول</think>\nبخش اول پاسخ");
}

/// Verifies SSE idle watchdog terminates stalled streams cleanly with `AppError::StreamTimeout`.
#[tokio::test]
async fn sse_idle_watchdog_returns_stream_timeout() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = [0u8; 4096];
        let _ = socket.read(&mut req_buf).await;
        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
        let _ = socket.write_all(headers.as_bytes()).await;
        let _ = socket.flush().await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    });

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let resp = client
        .get(format!("http://127.0.0.1:{port}/stream"))
        .send()
        .await
        .unwrap();

    let res = parse_openai_sse_stream_with_timeout(
        resp,
        CancellationToken::new(),
        Duration::from_millis(120),
        &mut |_| {},
    )
    .await;

    assert!(matches!(res, Err(AppError::StreamTimeout)));
}

/// Verifies `probe_and_list_models` falls back to Ollama `/api/tags` on 404
/// and surfaces real HTTP 401 errors instead of fabricating fake model entries.
#[tokio::test]
async fn remote_probe_supports_ollama_fallback_and_surfaces_real_401() {
    // 1. Ollama fallback: /v1/models -> 404, /api/tags -> 200 with model list
    let ollama_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let ollama_port = ollama_listener.local_addr().unwrap().port();

    let ollama_srv = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut socket, _) = ollama_listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            if req.starts_with("GET /v1/models") {
                let body = "Not Found";
                let resp = format!(
                    "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                socket.write_all(resp.as_bytes()).await.unwrap();
            } else if req.starts_with("GET /api/tags") {
                let body = r#"{"models":[{"name":"qwen2.5:7b"},{"name":"gemma3:12b"}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                socket.write_all(resp.as_bytes()).await.unwrap();
            }
            let _ = socket.shutdown().await;
        }
    });

    let provider = RemoteHttpProvider::new(
        RemoteProviderConfig {
            id: "ollama-test".into(),
            label: "Ollama".into(),
            base_url: format!("http://127.0.0.1:{ollama_port}/v1"),
            api_key: None,
            default_model: "qwen2.5:7b".into(),
            format: RemoteApiFormat::OpenAiCompatible,
        },
        reqwest::Client::builder().no_proxy().build().unwrap(),
    );

    let (health, models) = provider.probe_and_list_models().await.unwrap();
    ollama_srv.await.unwrap();
    assert!(health.ok);
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "qwen2.5:7b");

    // 2. Unauthorized 401 must return Err instead of fabricating [default_model]
    let auth_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let auth_port = auth_listener.local_addr().unwrap().port();
    let auth_srv = tokio::spawn(async move {
        let (mut socket, _) = auth_listener.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let _ = socket.read(&mut buf).await;
        let body = r#"{"error":{"message":"Invalid API key"}}"#;
        let resp = format!(
            "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
        let _ = socket.shutdown().await;
    });

    let bad_provider = RemoteHttpProvider::new(
        RemoteProviderConfig {
            id: "bad-auth".into(),
            label: "OpenAI".into(),
            base_url: format!("http://127.0.0.1:{auth_port}/v1"),
            api_key: Some("sk-wrong".into()),
            default_model: "gpt-4o".into(),
            format: RemoteApiFormat::OpenAiCompatible,
        },
        reqwest::Client::builder().no_proxy().build().unwrap(),
    );

    let err = bad_provider.probe_and_list_models().await.unwrap_err();
    auth_srv.await.unwrap();
    assert!(err.to_payload().message_fa.contains("احراز هویت"));
}

/// Verifies delayed prefill is captured in `ttft_ms` and excluded from decode `tokens_per_sec`.
#[tokio::test]
async fn delayed_prefill_separates_ttft_from_decode_throughput() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = [0u8; 4096];
        let _ = socket.read(&mut req_buf).await;

        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
        socket.write_all(headers.as_bytes()).await.unwrap();
        socket.flush().await.unwrap();

        // Simulate 180ms prompt prefill before first token arrives
        tokio::time::sleep(Duration::from_millis(180)).await;

        for i in 0..10 {
            let line =
                format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"tok{i} \"}}}}]}}\n\n");
            let frame = format!("{:x}\r\n{}\r\n", line.len(), line);
            socket.write_all(frame.as_bytes()).await.unwrap();
            socket.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(2)).await;
        }

        let done = "data: [DONE]\n\n";
        let done_frame = format!("{:x}\r\n{}\r\n0\r\n\r\n", done.len(), done);
        socket.write_all(done_frame.as_bytes()).await.unwrap();
        let _ = socket.shutdown().await;
    });

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let wall_started = std::time::Instant::now();
    let resp = client
        .get(format!("http://127.0.0.1:{port}/stream"))
        .send()
        .await
        .unwrap();

    let mut received = String::new();
    let stats = parse_openai_sse_stream_with_timeout(
        resp,
        CancellationToken::new(),
        Duration::from_secs(5),
        &mut |delta| received.push_str(&delta.text),
    )
    .await
    .unwrap();
    let wall_elapsed = wall_started.elapsed().as_secs_f64();

    server_task.await.unwrap();

    assert!(!stats.cancelled);
    assert_eq!(stats.total_tokens, 10);
    assert!(received.contains("tok0 ") && received.contains("tok9 "));
    let ttft_ms = stats.ttft_ms.expect("expected ttft_ms to be populated");
    assert!(
        ttft_ms >= 140.0,
        "expected ttft_ms >= 140ms for 180ms prefill, got {ttft_ms}"
    );
    let wall_tps = (stats.total_tokens as f64) / wall_elapsed;
    assert!(
        stats.tokens_per_sec > wall_tps * 1.5,
        "expected decode tokens_per_sec ({:.2}) to significantly exceed wall-clock rate ({:.2})",
        stats.tokens_per_sec,
        wall_tps
    );
}

/// Verifies `llama-server` `timings` fields take precedence over local clock estimates.
#[tokio::test]
async fn llama_server_timings_preferred_over_local_clock() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = [0u8; 4096];
        let _ = socket.read(&mut req_buf).await;

        let sse_body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"سلام \"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"دنیا\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"completion_tokens\":14},\"timings\":{\"prompt_ms\":185.25,\"predicted_n\":16,\"predicted_per_second\":72.4}}\n\n",
            "data: [DONE]\n\n"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse_body.len(),
            sse_body
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
        let _ = socket.shutdown().await;
    });

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let resp = client
        .get(format!("http://127.0.0.1:{port}/stream"))
        .send()
        .await
        .unwrap();

    let mut received = String::new();
    let stats = parse_openai_sse_stream_with_timeout(
        resp,
        CancellationToken::new(),
        Duration::from_secs(5),
        &mut |delta| received.push_str(&delta.text),
    )
    .await
    .unwrap();

    server_task.await.unwrap();

    assert_eq!(received, "سلام دنیا");
    assert!(!stats.cancelled);
    assert_eq!(stats.finish_reason.as_deref(), Some("stop"));
    assert_eq!(stats.total_tokens, 16);
    assert!((stats.ttft_ms.unwrap() - 185.25).abs() < 1e-6);
    assert!((stats.tokens_per_sec - 72.4).abs() < 1e-6);
}

/// Verifies cursor-scanned SSE buffering handles multi-line chunks and 3-byte Persian ZWNJ
/// (`E2 80 8C`) split right across TCP chunk boundaries without corruption.
#[tokio::test]
async fn cursor_scan_preserves_multibyte_persian_zwnj_across_chunk_splits() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = [0u8; 4096];
        let _ = socket.read(&mut req_buf).await;

        let sse_body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"می\u{200C}خواهم \"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"فای\u{200C}بای \"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"بنویسم.\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let raw = sse_body.as_bytes();

        // Find the byte index of the first ZWNJ (`E2 80 8C`) and split right inside it
        let zwnj_pos = raw
            .windows(3)
            .position(|w| w == [0xE2, 0x80, 0x8C])
            .expect("ZWNJ bytes must be present");
        // Find the second ZWNJ and split after its first two bytes (crossing multiple lines)
        let second_zwnj_pos = raw[zwnj_pos + 3..]
            .windows(3)
            .position(|w| w == [0xE2, 0x80, 0x8C])
            .map(|rel| zwnj_pos + 3 + rel)
            .expect("second ZWNJ bytes must be present");

        let headers = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            raw.len()
        );
        socket.write_all(headers.as_bytes()).await.unwrap();

        let splits = [
            &raw[..zwnj_pos + 1],
            &raw[zwnj_pos + 1..second_zwnj_pos + 2],
            &raw[second_zwnj_pos + 2..],
        ];
        for part in splits {
            socket.write_all(part).await.unwrap();
            socket.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let _ = socket.shutdown().await;
    });

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let resp = client
        .get(format!("http://127.0.0.1:{port}/stream"))
        .send()
        .await
        .unwrap();

    let mut received = String::new();
    let stats = parse_openai_sse_stream_with_timeout(
        resp,
        CancellationToken::new(),
        Duration::from_secs(5),
        &mut |delta| received.push_str(&delta.text),
    )
    .await
    .unwrap();

    server_task.await.unwrap();

    assert!(
        !received.contains('\u{FFFD}'),
        "UTF-8 replacement char detected: {received}"
    );
    assert_eq!(received, "می\u{200C}خواهم فای\u{200C}بای بنویسم.");
    assert_eq!(stats.total_tokens, 3);
    assert!(stats.ttft_ms.is_some());
    assert!(stats.tokens_per_sec > 0.0);
}

/// Verifies cancelling before any token arrives yields `ttft_ms: None` and `tokens_per_sec: 0.0`.
#[tokio::test]
async fn cancellation_before_first_token_clears_ttft_and_throughput() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = [0u8; 4096];
        let _ = socket.read(&mut req_buf).await;

        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
        let _ = socket.write_all(headers.as_bytes()).await;
        let _ = socket.flush().await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    });

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let resp = client
        .get(format!("http://127.0.0.1:{port}/stream"))
        .send()
        .await
        .unwrap();

    let cancel = CancellationToken::new();
    let cancel_trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        cancel_trigger.cancel();
    });

    let stats =
        parse_openai_sse_stream_with_timeout(resp, cancel, Duration::from_secs(5), &mut |_| {})
            .await
            .unwrap();

    assert!(stats.cancelled);
    assert_eq!(stats.total_tokens, 0);
    assert_eq!(stats.ttft_ms, None);
    assert_eq!(stats.tokens_per_sec, 0.0);
    assert_eq!(stats.finish_reason.as_deref(), Some("cancelled"));
}

/// Verifies Anthropic SSE streams share cursor scanning, ZWNJ safety, TTFT, and decode timing.
#[tokio::test]
async fn anthropic_sse_cursor_scan_and_decode_timing() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = [0u8; 4096];
        let _ = socket.read(&mut req_buf).await;

        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
        socket.write_all(headers.as_bytes()).await.unwrap();
        socket.flush().await.unwrap();

        tokio::time::sleep(Duration::from_millis(120)).await;

        let chunk1 = concat!(
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"بررسی می\u{200C}کنم\"}}\n\n",
            "event: content_block_stop\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n"
        );
        let raw1 = chunk1.as_bytes();
        let zwnj_pos = raw1
            .windows(3)
            .position(|w| w == [0xE2, 0x80, 0x8C])
            .expect("ZWNJ bytes must be present");

        for part in [&raw1[..zwnj_pos + 1], &raw1[zwnj_pos + 1..]] {
            let frame = format!("{:x}\r\n", part.len());
            socket.write_all(frame.as_bytes()).await.unwrap();
            socket.write_all(part).await.unwrap();
            socket.write_all(b"\r\n").await.unwrap();
            socket.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(8)).await;
        }

        for i in 0..4 {
            let line = format!(
                "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":1,\"delta\":{{\"type\":\"text_delta\",\"text\":\"بخش {i} \"}}}}\n\n"
            );
            let frame = format!("{:x}\r\n{}\r\n", line.len(), line);
            socket.write_all(frame.as_bytes()).await.unwrap();
            socket.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(8)).await;
        }

        let tail = concat!(
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":5}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        let tail_frame = format!("{:x}\r\n{}\r\n0\r\n\r\n", tail.len(), tail);
        socket.write_all(tail_frame.as_bytes()).await.unwrap();
        let _ = socket.shutdown().await;
    });

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let resp = client
        .get(format!("http://127.0.0.1:{port}/v1/messages"))
        .send()
        .await
        .unwrap();

    let mut received = String::new();
    let stats = parse_anthropic_sse_stream_with_timeout(
        resp,
        CancellationToken::new(),
        Duration::from_secs(5),
        &mut |delta| received.push_str(&delta.text),
    )
    .await
    .unwrap();

    server_task.await.unwrap();

    assert!(!received.contains('\u{FFFD}'));
    assert!(received.contains("<think>بررسی می\u{200C}کنم</think>\n"));
    assert!(received.contains("بخش 0 ") && received.contains("بخش 3 "));
    assert_eq!(stats.total_tokens, 5);
    assert_eq!(stats.finish_reason.as_deref(), Some("end_turn"));
    let ttft_ms = stats.ttft_ms.expect("expected Anthropic ttft_ms");
    assert!(ttft_ms >= 90.0, "expected ttft_ms >= 90ms, got {ttft_ms}");
    assert!(stats.tokens_per_sec > 0.0);
}

/// Verifies `RemoteHttpProvider::stream_chat` captures pre-header prompt prefill latency in `ttft_ms`
/// and avoids 1000+ tok/s spikes on single-token replies.
#[tokio::test]
async fn remote_provider_captures_pre_header_prefill_and_avoids_single_token_spike() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = [0u8; 4096];
        let _ = socket.read(&mut req_buf).await;

        // Simulate 140ms prompt prefill BEFORE flushing HTTP 200 response headers
        tokio::time::sleep(Duration::from_millis(140)).await;

        let sse_body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"بله\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse_body.len(),
            sse_body
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
        let _ = socket.shutdown().await;
    });

    let provider = RemoteHttpProvider::new(
        RemoteProviderConfig {
            id: "test-remote".to_string(),
            label: "Test Remote".to_string(),
            base_url: format!("http://127.0.0.1:{port}"),
            api_key: None,
            default_model: "test-model".to_string(),
            format: RemoteApiFormat::OpenAiCompatible,
        },
        reqwest::Client::builder().no_proxy().build().unwrap(),
    );

    let received = Arc::new(Mutex::new(String::new()));
    let rec_clone = Arc::clone(&received);
    let stats = provider
        .stream_chat(
            ChatCompletionRequest {
                model: "test-model".to_string(),
                messages: vec![ChatMessagePayload {
                    role: "user".to_string(),
                    content: "سلام".to_string(),
                    images: vec![],
                }],
                temperature: 0.7,
                top_p: 0.9,
                repeat_penalty: 1.0,
                max_tokens: Some(16),
            },
            CancellationToken::new(),
            Box::new(move |delta| rec_clone.lock().unwrap().push_str(&delta.text)),
        )
        .await
        .unwrap();

    server_task.await.unwrap();

    assert_eq!(received.lock().unwrap().as_str(), "بله");
    assert_eq!(stats.total_tokens, 1);
    let ttft_ms = stats
        .ttft_ms
        .expect("expected ttft_ms including pre-header delay");
    assert!(
        ttft_ms >= 100.0,
        "expected ttft_ms >= 100ms for 140ms pre-header prefill, got {ttft_ms}"
    );
    // Single-token fallback uses total_tokens / (last_token_at - started), so ~7 tok/s, NEVER 1000 tok/s
    assert!(
        stats.tokens_per_sec > 0.0 && stats.tokens_per_sec < 50.0,
        "expected realistic single-token throughput (<50 tok/s), got {:.2}",
        stats.tokens_per_sec
    );
}

/// Verifies `CompletionStats` JSON serialization stays backward-compatible when `ttft_ms` is absent.
#[test]
fn completion_stats_serde_is_backward_compatible() {
    use fyby_lib::providers::CompletionStats;

    let legacy_json =
        r#"{"totalTokens":12,"tokensPerSec":45.5,"cancelled":false,"finishReason":"stop"}"#;
    let parsed: CompletionStats = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(parsed.total_tokens, 12);
    assert_eq!(parsed.ttft_ms, None);

    let serialized_without_ttft = serde_json::to_string(&parsed).unwrap();
    assert!(!serialized_without_ttft.contains("ttftMs"));

    let with_ttft = CompletionStats {
        ttft_ms: Some(123.5),
        ..Default::default()
    };
    let serialized_with_ttft = serde_json::to_string(&with_ttft).unwrap();
    assert!(serialized_with_ttft.contains("\"ttftMs\":123.5"));
}
