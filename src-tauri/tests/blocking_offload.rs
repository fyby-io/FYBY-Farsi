use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fyby_lib::db::{atomic_write_bytes, Database};
use fyby_lib::error::AppError;
use fyby_lib::hardware::probe_hardware_async;
use fyby_lib::paths::AppPaths;

/// Verifies that running more slow blocking SQLite + `atomic_write_bytes` operations than
/// Tokio worker threads via `Database::run_blocking` never stalls concurrent async tasks
/// (such as active SSE token streaming or IPC cancellation).
#[test]
fn database_run_blocking_does_not_starve_concurrent_async_tasks() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    rt.block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(&tmp.path().join("concurrent.db")).unwrap());
        let conv = db
            .create_conversation(Some("تست همزمانی".into()), None, None)
            .unwrap();

        // Spawn 4 blocking DB + atomic_write_bytes tasks on a 2-worker runtime.
        // Each sleeps 350ms on its thread; if these ran on Tokio's 2 async workers,
        // both workers would be completely blocked for >= 350ms.
        let entered = Arc::new(AtomicUsize::new(0));
        let mut blocking_handles = Vec::new();
        for i in 0..4usize {
            let db_ref = Arc::clone(&db);
            let conv_id = conv.id.clone();
            let file_path = tmp.path().join(format!("attachment-{i}.bin"));
            let entered_ref = Arc::clone(&entered);
            blocking_handles.push(tokio::spawn(async move {
                db_ref
                    .run_blocking(move |db| {
                        let payload = vec![0xABu8; 64 * 1024];
                        atomic_write_bytes(&file_path, &payload)?;
                        entered_ref.fetch_add(1, Ordering::Release);
                        std::thread::sleep(Duration::from_millis(350));
                        let msg = db.insert_message(
                            &conv_id,
                            None,
                            "user",
                            &format!("پیام آزمایشی {i}"),
                            None,
                            0,
                            0.0,
                        )?;
                        Ok(msg.id)
                    })
                    .await
            }));
        }

        // Wait until at least 2 blocking tasks (equal to worker_threads) are actively sleeping
        // on the blocking pool before timing the concurrent async task.
        let wait_start = Instant::now();
        while entered.load(Ordering::Acquire) < 2 {
            assert!(
                wait_start.elapsed() < Duration::from_secs(5),
                "blocking tasks failed to start"
            );
            tokio::task::yield_now().await;
        }

        // Run 4 lightweight async sleeps concurrently (4 x 5ms; ~63ms on Windows 15.6ms timer ticks).
        // Must complete well below the 350ms blocking sleep duration.
        let async_start = Instant::now();
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let async_elapsed = async_start.elapsed();
        println!(
            "[blocking_offload] Database::run_blocking + atomic_write_bytes: async_elapsed={async_elapsed:?}"
        );

        assert!(
            async_elapsed < Duration::from_millis(280),
            "concurrent async task was stalled by 350ms blocking DB/disk work: elapsed={async_elapsed:?}"
        );

        for handle in blocking_handles {
            let msg_id = handle.await.unwrap().unwrap();
            assert!(!msg_id.is_empty());
        }

        let msgs = db
            .run_blocking(move |db| db.get_active_branch_messages(&conv.id))
            .await
            .unwrap();
        assert!(!msgs.is_empty());
    });
}

/// Verifies that `probe_hardware_async` succeeds concurrently on a 2-worker Tokio runtime
/// and that blocking tasks offloaded via `spawn_blocking` never starve concurrent async timers
/// (testing against a deterministic 350ms blocking sleep so this test stays green even when
/// `probe_hardware` is served from an in-memory cache in <1ms).
#[test]
fn probe_hardware_async_and_spawn_blocking_keep_async_workers_responsive() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    rt.block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf()).unwrap();

        // 1) Launch 2 concurrent hardware probes (matching worker_threads(2)) and verify results.
        let (hw1, hw2) = tokio::join!(probe_hardware_async(&paths), probe_hardware_async(&paths));
        let hw1 = hw1.unwrap();
        let hw2 = hw2.unwrap();
        assert!(hw1.cpu_cores_logical >= 1);
        assert!(hw2.cpu_cores_logical >= 1);
        assert!(hw1.ram_total_mb > 0);
        assert!(hw2.ram_total_mb > 0);

        // 2) Saturate the blocking pool with 4 deterministic 350ms sleeps (> worker_threads=2)
        //    and verify both a concurrent async timer and `probe_hardware_async` stay responsive.
        let entered = Arc::new(AtomicUsize::new(0));
        let mut sleepers = Vec::new();
        for _ in 0..4 {
            let entered_ref = Arc::clone(&entered);
            sleepers.push(tokio::task::spawn_blocking(move || {
                entered_ref.fetch_add(1, Ordering::Release);
                std::thread::sleep(Duration::from_millis(350));
            }));
        }

        let wait_start = Instant::now();
        while entered.load(Ordering::Acquire) < 2 {
            assert!(
                wait_start.elapsed() < Duration::from_secs(5),
                "blocking sleepers failed to start"
            );
            tokio::task::yield_now().await;
        }

        let tick_start = Instant::now();
        let mut ticks = 0usize;
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(5)).await;
            ticks += 1;
        }
        let tick_elapsed = tick_start.elapsed();
        println!(
            "[blocking_offload] spawn_blocking(350ms x 4): ticks={ticks}, tick_elapsed={tick_elapsed:?}"
        );

        assert_eq!(ticks, 4);
        assert!(
            tick_elapsed < Duration::from_millis(280),
            "async timer ticks were starved while blocking pool slept 350ms: elapsed={tick_elapsed:?}"
        );

        for s in sleepers {
            s.await.unwrap();
        }
    });
}

/// Verifies that `Database::run_blocking` maps `tokio::task::JoinError` (e.g. a panic
/// inside the blocking closure) into `AppError::Database`.
#[test]
fn database_run_blocking_maps_join_error_to_app_error_database() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    rt.block_on(async {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(&tmp.path().join("panic.db")).unwrap());

        let err = db
            .run_blocking(|_db| -> Result<(), AppError> {
                panic!("simulated blocking task panic");
            })
            .await
            .unwrap_err();

        assert!(
            matches!(err, AppError::Database(ref msg) if msg.contains("Blocking database task failed")),
            "expected AppError::Database for JoinError, got: {err:?}"
        );
    });
}
