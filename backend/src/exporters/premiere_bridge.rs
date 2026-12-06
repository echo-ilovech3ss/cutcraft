use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::{RwLock, broadcast};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PremiereBridgeMessage {
    pub action: String,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeStatus {
    pub connected_clients: usize,
    pub last_event: Option<String>,
}

/// Manages live WebSocket connections from the Adobe Premiere Pro 2025/2026 UXP plugin.
#[derive(Clone)]
pub struct PremiereBridge {
    tx: broadcast::Sender<String>,
    connected: Arc<RwLock<usize>>,
    last_event: Arc<RwLock<Option<String>>>,
}

impl PremiereBridge {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(64);
        Self {
            tx,
            connected: Arc::new(RwLock::new(0)),
            last_event: Arc::new(RwLock::new(None)),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.tx.subscribe()
    }

    pub async fn client_connected(&self) {
        let mut c = self.connected.write().await;
        *c += 1;
        *self.last_event.write().await = Some("Premiere Pro UXP plugin connected".to_string());
    }

    pub async fn client_disconnected(&self) {
        let mut c = self.connected.write().await;
        *c = c.saturating_sub(1);
    }

    pub async fn record_event(&self, msg: String) {
        *self.last_event.write().await = Some(msg);
    }

    pub async fn status(&self) -> BridgeStatus {
        BridgeStatus {
            connected_clients: *self.connected.read().await,
            last_event: self.last_event.read().await.clone(),
        }
    }

    /// Sends an import command to all connected Premiere Pro UXP plugin panels.
    pub async fn send_command(&self, action: &str, payload: serde_json::Value) -> anyhow::Result<usize> {
        let count = *self.connected.read().await;
        let msg = PremiereBridgeMessage {
            action: action.to_string(),
            payload,
        };
        let raw = serde_json::to_string(&msg)?;
        let _ = self.tx.send(raw);
        *self.last_event.write().await = Some(format!("Sent {} to {} Premiere panel(s)", action, count));
        Ok(count)
    }
}
