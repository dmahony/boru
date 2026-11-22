//! Cancellation helper for message-page commands.
//!
//! The command layer creates one token per React Query invocation and cancels it
//! when the query's `AbortSignal` fires (including unmount); pass a clone into
//! [`run_cancellable_blocking`]. Dropping the caller's future also cancels the
//! request via [`RequestGuard`], so an unmounted query never leaves blocking
//! SQLite work running.
//!
//! Connections: this backend has no connection pool. `boru_core::storage::Storage`
//! owns a locked SQLite `Connection` per call and releases it when the call's
//! scope exits, so a cancelled or panicked task cannot leak a connection — there
//! is deliberately no pool guard here.
use crate::bridge::AppError;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// One request's cancellation flag, shared between the command layer and the
/// blocking closure. Cloning is cheap and shares the same flag.
#[derive(Clone)]
pub struct RequestCancel {
    cancelled: Arc<AtomicBool>,
}

impl RequestCancel {
    pub fn new() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Mark the request cancelled; the blocking closure observes this on its
    /// next check and returns [`AppError::Cancelled`].
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

impl Default for RequestCancel {
    fn default() -> Self {
        Self::new()
    }
}

/// Marks its request cancelled when dropped while still armed.
///
/// The async wrapper disarms it on normal completion, so only a dropped caller
/// future (React Query abort/unmount) flips the flag.
struct RequestGuard {
    cancelled: Arc<AtomicBool>,
    armed: bool,
}

impl Drop for RequestGuard {
    fn drop(&mut self) {
        if self.armed {
            self.cancelled.store(true, Ordering::Release);
        }
    }
}

/// Run one blocking operation off the UI thread, observing cancellation.
///
/// Exactly one `spawn_blocking` hop per request: the async layer only awaits, so
/// a page request never blocks the Tauri main/UI thread. The closure is checked
/// for cancellation before and after its work; a panic inside the closure maps
/// to [`AppError::Internal`] instead of escaping.
pub async fn run_cancellable_blocking<T, F>(cancel: RequestCancel, work: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
{
    let mut guard = RequestGuard {
        cancelled: Arc::clone(&cancel.cancelled),
        armed: true,
    };
    let task = tauri::async_runtime::spawn_blocking(move || {
        if cancel.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        let result = work();
        if cancel.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        result
    });
    let outcome = match task.await {
        Ok(result) => result,
        Err(error) => Err(AppError::Internal(format!("blocking task failed: {error}"))),
    };
    // Completed normally: leave the token clean for the caller's own checks.
    guard.armed = false;
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancelled_before_work_skips_closure() {
        let cancel = RequestCancel::new();
        cancel.cancel();
        let ran = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ran);
        let result = run_cancellable_blocking(cancel, move || {
            flag.store(true, Ordering::SeqCst);
            Ok(())
        })
        .await;
        assert!(matches!(result, Err(AppError::Cancelled)));
        assert!(!ran.load(Ordering::SeqCst));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dropped_caller_guard_cancels_in_flight_work() {
        let cancel = RequestCancel::new();
        let probe = cancel.clone();
        let worker_token = cancel.clone();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let task = tokio::spawn(run_cancellable_blocking(cancel, move || {
            let _ = started_tx.send(());
            // Hold the blocking thread so the caller future can be dropped while
            // the work is genuinely in flight.
            let _ = release_rx.recv();
            assert!(
                worker_token.is_cancelled(),
                "in-flight work must observe the caller's cancellation"
            );
            Err::<(), AppError>(AppError::Cancelled)
        }));
        started_rx.await.expect("blocking closure started");
        task.abort();
        // A second worker observes the abort and drops the caller-side guard;
        // blocking this worker thread is safe on the multi-thread runtime.
        std::thread::sleep(std::time::Duration::from_millis(100));
        release_tx.send(()).expect("release blocking closure");
        let outcome = task.await;
        assert!(outcome.is_err(), "aborted caller future must not resolve");
        assert!(
            probe.is_cancelled(),
            "dropping the caller future must cancel the token"
        );
    }

    #[tokio::test]
    async fn happy_path_returns_value_and_keeps_token_clean() {
        let cancel = RequestCancel::new();
        let probe = cancel.clone();
        let result = run_cancellable_blocking(cancel, || Ok(42)).await;
        assert!(matches!(result, Ok(42)));
        assert!(
            !probe.is_cancelled(),
            "successful completion must not mark the request cancelled"
        );
    }

    #[tokio::test]
    async fn panic_in_blocking_closure_maps_to_internal() {
        let result =
            run_cancellable_blocking::<(), _>(RequestCancel::new(), || panic!("test panic")).await;
        assert!(matches!(result, Err(AppError::Internal(_))));
    }
}
