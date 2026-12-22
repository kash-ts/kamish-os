use serde::Serialize;
use serde_json::Value;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize)]
pub struct SystemEvent {
    pub event: String,
    pub payload: Value,
    pub timestamp: String,
}

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<SystemEvent>,
}

impl Default for EventBus {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(128);
        Self { tx }
    }
}

impl EventBus {
    pub fn emit(&self, event: impl Into<String>, payload: Value) {
        let msg = SystemEvent {
            event: event.into(),
            payload,
            timestamp: chrono::Utc::now().to_rfc3339(),
        };
        let _ = self.tx.send(msg);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SystemEvent> {
        self.tx.subscribe()
    }
}
