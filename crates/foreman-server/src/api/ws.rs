//! `/ws/events` WebSocket handler.
//!
//! The client may send a JSON subscribe message at any time:
//! ```json
//! { "topics": ["printer.status", "attention.added"], "printer_ids": [1, 2] }
//! ```
//! An empty `topics` array (or absent field) means **all topics**.
//! An empty `printer_ids` array (or absent field) means **all printers**.
//!
//! The server filters every broadcast event through the client's current
//! [`SubscriptionFilter`] before forwarding. Heartbeats are always forwarded.

use axum::{
    extract::{
        ws::{Message, WebSocket},
        State, WebSocketUpgrade,
    },
    response::IntoResponse,
    Extension,
};
use foreman_core::events::{ServerEvent, SubscriptionFilter};
use futures_util::{SinkExt, StreamExt};
use sqlx::SqlitePool;
use std::sync::Arc;
use tokio::sync::{broadcast, mpsc, oneshot};
use tracing::{debug, info, warn};

use crate::{auth::AuthCtx, state::AppState};

/// `GET /ws/events`
pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    ctx: Option<Extension<AuthCtx>>,
) -> impl IntoResponse {
    let user_id = ctx.and_then(|Extension(c)| c.user_id);
    let pool = state.foreman_db.pool.clone();
    ws.on_upgrade(move |socket| handle_socket(socket, state.bus_tx, pool, user_id))
}

/// Attention events about one person's own Bambu account go to that person only.
async fn audience_ok(pool: &SqlitePool, user_id: Option<i64>, ev: &ServerEvent) -> bool {
    let id = match ev {
        ServerEvent::AttentionAdded { item } | ServerEvent::AttentionUpdated { item } => item.id,
        ServerEvent::AttentionCleared { item_id, .. } => *item_id,
        _ => return true,
    };
    match foreman_core::repo::attention::visible_to(pool, id, user_id).await {
        Ok(v) => v,
        Err(e) => {
            warn!("ws/events: attention audience: {e}");
            false
        }
    }
}

async fn handle_socket(
    socket: WebSocket,
    bus_tx: Arc<broadcast::Sender<ServerEvent>>,
    pool: SqlitePool,
    user_id: Option<i64>,
) {
    let mut rx = bus_tx.subscribe();
    let (mut sender, mut receiver) = socket.split();

    // Channel to pass subscribe messages from the reader task to the main loop.
    let (filter_tx, mut filter_rx) = mpsc::channel::<SubscriptionFilter>(8);
    // Signal that the client has closed the connection.
    let (close_tx, mut close_rx) = oneshot::channel::<()>();

    // Reader task: drain incoming client messages.
    // Parse any JSON subscribe messages and forward the new filter.
    tokio::spawn(async move {
        while let Some(msg) = receiver.next().await {
            match msg {
                Ok(Message::Text(text)) => {
                    match serde_json::from_str::<SubscriptionFilter>(&text) {
                        Ok(filter) => {
                            if filter_tx.send(filter).await.is_err() {
                                break; // main loop exited
                            }
                        }
                        Err(e) => {
                            debug!("ws/events: ignoring unparseable message: {e}");
                        }
                    }
                }
                Ok(Message::Close(_)) | Err(_) => break,
                _ => {}
            }
        }
        let _ = close_tx.send(());
    });

    info!("ws/events: client connected");

    // Current subscription state — default is accept everything.
    let mut filter = SubscriptionFilter::default();

    loop {
        tokio::select! {
            // Broadcast bus received an event — filter and forward.
            event = rx.recv() => {
                match event {
                    Ok(ev) => {
                        if filter.matches(&ev) && audience_ok(&pool, user_id, &ev).await {
                            match serde_json::to_string(&ev) {
                                Ok(json) => {
                                    if sender.send(Message::Text(json.into())).await.is_err() {
                                        break;
                                    }
                                }
                                Err(err) => warn!("ws event serialise error: {err}"),
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        warn!("ws/events: client lagged by {n} messages");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }

            // Client sent a new subscribe message.
            Some(new_filter) = filter_rx.recv() => {
                debug!(?new_filter, "ws/events: subscription updated");
                filter = new_filter;
            }

            // Client closed the connection.
            _ = &mut close_rx => {
                debug!("ws/events: client closed connection");
                break;
            }
        }
    }

    info!("ws/events: client disconnected");
}

#[cfg(test)]
mod tests {
    use super::*;
    use foreman_core::{db::ForemanDb, events::AttentionItemEvent, repo::attention};

    #[tokio::test]
    async fn a_personal_attention_event_reaches_its_owner_only() {
        let dir = tempfile::TempDir::new().expect("tmp");
        let db = ForemanDb::connect(&dir.path().join("f.db"))
            .await
            .expect("db");
        let pool = db.pool;
        let ann: i64 = sqlx::query_scalar(
            "INSERT INTO user (username, password_hash, role, created_at) \
             VALUES ('ann', 'x', 'operator', 'x') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .expect("ann");
        let event = |r: attention::Raised| ServerEvent::AttentionAdded {
            item: AttentionItemEvent {
                id: r.item.id,
                printer_id: None,
                kind: r.item.kind,
                title: r.item.title,
                body: r.item.body,
            },
        };
        let mine = attention::raise_for(&pool, None, "bambu_auth:1", "Sign in", None, Some(ann))
            .await
            .expect("raise")
            .expect("raised");
        let mine_id = mine.item.id;
        let mine = event(mine);
        let shared = event(
            attention::raise(&pool, None, "bambu_auth:2", "Shared", None)
                .await
                .expect("raise")
                .expect("raised"),
        );

        assert!(audience_ok(&pool, Some(ann), &mine).await);
        assert!(!audience_ok(&pool, Some(ann + 1), &mine).await);
        assert!(!audience_ok(&pool, None, &mine).await);
        assert!(audience_ok(&pool, Some(ann + 1), &shared).await);
        let cleared = ServerEvent::AttentionCleared {
            item_id: mine_id,
            printer_id: None,
        };
        assert!(!audience_ok(&pool, Some(ann + 1), &cleared).await);
        assert!(audience_ok(&pool, Some(ann), &cleared).await);
        assert!(audience_ok(&pool, None, &ServerEvent::heartbeat()).await);
    }
}
