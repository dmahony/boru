//! Forwards injected protocol/blob event channels into the runtime UI event bus.
//!
//! This module deliberately has no frontend dependency. Each source is consumed
//! by its own task, preserving FIFO order within that source while keeping a slow
//! or closed source independent of the others.

use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

use crate::ui_events::UiEvent;

/// Event source receivers owned by the desktop runtime event pump.
///
/// The runtime can adapt any protocol handler to this boundary by forwarding
/// its typed events into an unbounded sender. Sources remain individually
/// ordered; no cross-source ordering is promised.
pub type EventSource = mpsc::UnboundedReceiver<UiEvent>;

/// Spawn event-forwarding workers until shutdown or source closure.
#[derive(Debug)]
pub struct EventPump {
    workers: Vec<JoinHandle<()>>,
}

impl EventPump {
    /// Start one forwarding worker for every injected event source.
    pub fn start(
        sources: impl IntoIterator<Item = EventSource>,
        ui_events: broadcast::Sender<UiEvent>,
        mut shutdown: watch::Receiver<bool>,
    ) -> Self {
        let workers = sources
            .into_iter()
            .map(|mut source| {
                let ui_events = ui_events.clone();
                let mut shutdown = shutdown.clone();
                tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            biased;
                            changed = shutdown.changed() => {
                                if changed.is_err() || *shutdown.borrow() {
                                    break;
                                }
                            }
                            event = source.recv() => match event {
                                Some(event) => {
                                    if ui_events.send(event).is_err() {
                                        tracing::debug!("UI event broadcast has no subscribers");
                                    }
                                }
                                None => {
                                    tracing::debug!("event source closed; stopping its forwarding worker");
                                    break;
                                }
                            }
                        }
                    }
                })
            })
            .collect();
        // Keep the original receiver's ownership semantics explicit: workers
        // hold independent clones and can all observe the same shutdown change.
        let _ = &mut shutdown;
        Self { workers }
    }

    /// Signal cooperative cancellation and await every worker deterministically.
    pub async fn shutdown(mut self) {
        for worker in self.workers.drain(..) {
            if let Err(error) = worker.await {
                tracing::warn!(%error, "event pump worker terminated unexpectedly");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::{timeout, Duration};

    #[tokio::test]
    async fn forwards_stub_source_and_shutdown_joins_workers() {
        let (source_tx, source_rx) = mpsc::unbounded_channel();
        let (ui_tx, mut ui_rx) = broadcast::channel(8);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let pump = EventPump::start([source_rx], ui_tx, shutdown_rx);

        source_tx
            .send(UiEvent::RoomChanged {
                room_id: "headless-room".to_owned(),
            })
            .expect("source receiver is alive");
        let event = timeout(Duration::from_secs(1), ui_rx.recv())
            .await
            .expect("forwarding timed out")
            .expect("UI event broadcast closed");
        assert!(matches!(event, UiEvent::RoomChanged { room_id } if room_id == "headless-room"));

        shutdown_tx.send(true).expect("shutdown receiver is alive");
        timeout(Duration::from_secs(1), pump.shutdown())
            .await
            .expect("pump workers did not stop");
    }
}
