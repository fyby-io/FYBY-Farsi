use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

struct SlotGateState {
    capacity: usize,
    in_flight: usize,
}

/// Shared concurrency gate for local `llama-server` inference slots.
///
/// Tracks `in_flight` permits and target `capacity` under a single lock with a
/// `tokio::sync::Notify` waiter queue so capacity changes across model reloads never
/// drop accounting for permits that are still in flight.
pub struct SlotLimiter {
    state: Mutex<SlotGateState>,
    notify: Notify,
}

/// RAII permit representing one active slot on the local `llama-server` sidecar.
/// Automatically releases the slot and wakes a queued waiter on drop (including early
/// returns, errors, stream cancellations, or task panics).
pub struct SlotPermit {
    limiter: Arc<SlotLimiter>,
}

impl Drop for SlotPermit {
    fn drop(&mut self) {
        let should_notify = {
            let mut guard = self.limiter.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.in_flight = guard.in_flight.saturating_sub(1);
            guard.in_flight < guard.capacity
        };
        if should_notify {
            self.limiter.notify.notify_one();
        }
    }
}

impl SlotLimiter {
    pub fn new(initial_capacity: usize) -> Self {
        Self {
            state: Mutex::new(SlotGateState {
                capacity: initial_capacity.max(1),
                in_flight: 0,
            }),
            notify: Notify::new(),
        }
    }

    /// Updates the target slot capacity without resetting `in_flight` accounting.
    /// If capacity increases above current `in_flight` occupancy, wakes waiting callers.
    pub fn set_capacity(&self, target_slots: usize) {
        let target = target_slots.max(1);
        let should_wake = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let prev = guard.capacity;
            guard.capacity = target;
            target > prev && guard.in_flight < guard.capacity
        };
        if should_wake {
            self.notify.notify_waiters();
        }
    }

    /// Returns the currently configured slot capacity.
    pub fn capacity(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .capacity
    }

    /// Returns the number of currently active in-flight permits.
    pub fn in_flight(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .in_flight
    }

    /// Acquires a permit against the current capacity, waiting until `in_flight < capacity`.
    pub async fn acquire(self: &Arc<Self>) -> SlotPermit {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            // Register in the Notify waiter queue BEFORE checking state under the lock
            // so a concurrent Drop cannot notify in between unlocking and awaiting.
            notified.as_mut().enable();

            {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if guard.in_flight < guard.capacity {
                    guard.in_flight += 1;
                    return SlotPermit {
                        limiter: Arc::clone(self),
                    };
                }
            }

            notified.await;
        }
    }

    /// Acquires a permit against the current capacity set by `SidecarManager`,
    /// returning `None` immediately if `cancel` is triggered while waiting.
    /// Never leaks a permit on cancellation and never mutates slot capacity.
    pub async fn acquire_cancellable(
        self: &Arc<Self>,
        cancel: &CancellationToken,
    ) -> Option<SlotPermit> {
        if cancel.is_cancelled() {
            return None;
        }
        tokio::select! {
            biased;
            _ = cancel.cancelled() => None,
            permit = self.acquire() => Some(permit),
        }
    }

    /// Acquires a permit against the current capacity set by `SidecarManager`,
    /// returning `None` if `timeout` elapses before a slot becomes available.
    /// Never leaks a permit on timeout and never mutates slot capacity.
    pub async fn acquire_timeout(self: &Arc<Self>, timeout: Duration) -> Option<SlotPermit> {
        tokio::time::timeout(timeout, self.acquire()).await.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn never_exceeds_capacity_under_concurrent_acquisitions() {
        let limiter = Arc::new(SlotLimiter::new(2));
        let active = Arc::new(AtomicUsize::new(0));
        let max_observed = Arc::new(AtomicUsize::new(0));

        let mut handles = Vec::new();
        for _ in 0..16 {
            let lim = Arc::clone(&limiter);
            let act = Arc::clone(&active);
            let max_obs = Arc::clone(&max_observed);
            handles.push(tokio::spawn(async move {
                let _permit = lim.acquire().await;
                let cur = act.fetch_add(1, Ordering::SeqCst) + 1;
                max_obs.fetch_max(cur, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(15)).await;
                act.fetch_sub(1, Ordering::SeqCst);
            }));
        }

        for h in handles {
            h.await.unwrap();
        }

        assert_eq!(max_observed.load(Ordering::SeqCst), 2);
        assert_eq!(limiter.in_flight(), 0);
    }

    #[tokio::test]
    async fn capacity_reduction_from_2_to_1_preserves_in_flight_accounting() {
        let limiter = Arc::new(SlotLimiter::new(2));

        // Hold 1 permit under capacity = 2
        let p1 = limiter.acquire().await;
        assert_eq!(limiter.in_flight(), 1);
        assert_eq!(limiter.capacity(), 2);

        // Reduce capacity to 1 while p1 is still held: a new acquisition must block!
        limiter.set_capacity(1);
        let blocked = limiter.acquire_timeout(Duration::from_millis(50)).await;
        assert!(
            blocked.is_none(),
            "new request must block while 1 permit is still in flight under capacity 1"
        );
        assert_eq!(limiter.capacity(), 1);
        assert_eq!(limiter.in_flight(), 1);

        // Spawn a waiter that should acquire only after p1 drops
        let lim_clone = Arc::clone(&limiter);
        let acquired = Arc::new(AtomicUsize::new(0));
        let acq_clone = Arc::clone(&acquired);
        let waiter = tokio::spawn(async move {
            let permit = lim_clone.acquire().await;
            acq_clone.store(1, Ordering::SeqCst);
            permit
        });

        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(acquired.load(Ordering::SeqCst), 0);

        // Drop p1 -> waiter wakes and takes the single slot
        drop(p1);
        let p2 = tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("waiter should wake after p1 drops")
            .unwrap();
        assert_eq!(acquired.load(Ordering::SeqCst), 1);
        assert_eq!(limiter.in_flight(), 1);

        drop(p2);
        assert_eq!(limiter.in_flight(), 0);
    }

    #[tokio::test]
    async fn capacity_reduction_from_2_to_1_with_two_in_flight_waits_for_both_to_drain() {
        let limiter = Arc::new(SlotLimiter::new(2));
        let p1 = limiter.acquire().await;
        let p2 = limiter.acquire().await;
        assert_eq!(limiter.in_flight(), 2);

        // Reduce capacity to 1 while 2 permits are held
        limiter.set_capacity(1);
        assert_eq!(limiter.capacity(), 1);

        let lim_clone = Arc::clone(&limiter);
        let acquired = Arc::new(AtomicUsize::new(0));
        let acq_clone = Arc::clone(&acquired);
        let waiter = tokio::spawn(async move {
            let permit = lim_clone.acquire().await;
            acq_clone.store(1, Ordering::SeqCst);
            permit
        });

        // Dropping only p1 leaves in_flight == 1 == capacity, so waiter must remain blocked
        drop(p1);
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(limiter.in_flight(), 1);
        assert_eq!(
            acquired.load(Ordering::SeqCst),
            0,
            "waiter must not acquire while in_flight == 1 under capacity 1"
        );

        // Dropping p2 brings in_flight to 0 < 1, allowing waiter to acquire
        drop(p2);
        let p3 = tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("waiter should acquire once occupancy drops below 1")
            .unwrap();
        assert_eq!(limiter.in_flight(), 1);
        drop(p3);
        assert_eq!(limiter.in_flight(), 0);
    }

    #[tokio::test]
    async fn capacity_increase_from_1_to_2_wakes_queued_waiter() {
        let limiter = Arc::new(SlotLimiter::new(1));
        let p1 = limiter.acquire().await;

        let lim_clone = Arc::clone(&limiter);
        let waiter = tokio::spawn(async move { lim_clone.acquire().await });
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(limiter.in_flight(), 1);

        // Increasing capacity to 2 should wake waiter even while p1 is held
        limiter.set_capacity(2);
        let p2 = tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("waiter should wake when capacity increases")
            .unwrap();
        assert_eq!(limiter.in_flight(), 2);

        drop(p1);
        drop(p2);
        assert_eq!(limiter.in_flight(), 0);
    }

    #[tokio::test]
    async fn cancelling_queued_acquire_exits_immediately_without_leaking_permit() {
        let limiter = Arc::new(SlotLimiter::new(1));
        let p1 = limiter.acquire().await;
        let cancel = CancellationToken::new();

        let lim_clone = Arc::clone(&limiter);
        let cancel_clone = cancel.clone();
        let queued =
            tokio::spawn(async move { lim_clone.acquire_cancellable(&cancel_clone).await });

        tokio::time::sleep(Duration::from_millis(30)).await;
        cancel.cancel();

        let result = tokio::time::timeout(Duration::from_millis(200), queued)
            .await
            .expect("cancelled waiter should return immediately")
            .unwrap();
        assert!(result.is_none());
        assert_eq!(limiter.in_flight(), 1);

        drop(p1);
        assert_eq!(limiter.in_flight(), 0);

        // Verify slot is fully reusable without leak
        let p2 = limiter
            .acquire_timeout(Duration::from_millis(100))
            .await
            .expect("slot must not leak after cancellation");
        assert_eq!(limiter.in_flight(), 1);
        drop(p2);
        assert_eq!(limiter.in_flight(), 0);
    }

    #[tokio::test]
    async fn stale_caller_cannot_raise_capacity_after_reload_to_single_slot() {
        // Model A loaded with 2 slots
        let limiter = Arc::new(SlotLimiter::new(2));
        let p1 = limiter.acquire().await;
        assert_eq!(limiter.capacity(), 2);
        assert_eq!(limiter.in_flight(), 1);

        // Model reloads to Model B with 1 slot (SidecarManager::start is sole writer)
        limiter.set_capacity(1);
        assert_eq!(limiter.capacity(), 1);

        // Stale caller that began when Model A was active enters acquire_cancellable /
        // acquire_timeout after reload: it must NOT raise capacity back to 2 and must block
        // while p1 is still held.
        let cancel = CancellationToken::new();
        let blocked_timeout = limiter.acquire_timeout(Duration::from_millis(40)).await;
        assert!(
            blocked_timeout.is_none(),
            "stale timeout caller must not raise capacity or bypass capacity=1"
        );
        assert_eq!(limiter.capacity(), 1);

        let lim_clone = Arc::clone(&limiter);
        let cancel_clone = cancel.clone();
        let blocked_cancellable =
            tokio::spawn(async move { lim_clone.acquire_cancellable(&cancel_clone).await });
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(limiter.capacity(), 1);
        assert_eq!(limiter.in_flight(), 1);

        // Dropping p1 allows the single queued caller to proceed, still capped at capacity=1
        drop(p1);
        let p2 = tokio::time::timeout(Duration::from_secs(1), blocked_cancellable)
            .await
            .expect("waiter should acquire after p1 drops")
            .unwrap()
            .expect("waiter was not cancelled");
        assert_eq!(limiter.capacity(), 1);
        assert_eq!(limiter.in_flight(), 1);
        assert!(
            limiter
                .acquire_timeout(Duration::from_millis(40))
                .await
                .is_none(),
            "capacity must remain 1 after stale caller acquires"
        );

        drop(p2);
        assert_eq!(limiter.in_flight(), 0);
    }
}
