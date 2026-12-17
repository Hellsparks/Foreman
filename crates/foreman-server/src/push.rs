//! Web Push to the installed app on a phone (RFC 8030/8291/8292).
//!
//! The browser hands over a subscription (endpoint + keys); a new Attention item
//! is then encrypted for it and POSTed to the endpoint, which is Apple's,
//! Google's, Mozilla's or Microsoft's push service. The payload is Declarative
//! Web Push JSON, so iOS can show it without the service worker and `sw.js`
//! reads the same thing everywhere else. Only the item's title and text leave
//! this machine, readable by the subscribed device alone.

use std::{sync::Arc, time::Duration};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine as _};
use foreman_core::{
    error::AppError,
    events::{AttentionItemEvent, ServerEvent},
    repo::{self, push::PushSubscription},
    secrets::SecretBox,
};
use p256::{
    ecdsa::{signature::Signer as _, Signature, SigningKey},
    elliptic_curve::sec1::ToSec1Point as _,
};
use serde_json::json;
use sqlx::SqlitePool;
use tokio::sync::{broadcast, OnceCell};
use tracing::{debug, info, warn};
use web_push_native::{Auth, WebPushBuilder};

use crate::driver_manager::{HMS_ATTENTION, RUNOUT_ATTENTION, WAITING_ATTENTION};

/// Kinds a device can switch on or off.
pub const EVENTS: [&str; 5] = ["print_done", "error", "waiting", "runout", "offline"];
/// What a newly subscribed device gets: everything but "offline".
pub const DEFAULT_EVENTS: [&str; 4] = ["print_done", "error", "waiting", "runout"];

/// Sealed P-256 private key in `setting`.
const KEY_SETTING: &str = "push.vapid_key";
/// VAPID `sub`: who a push service may contact about this sender. The project,
/// never a person's address.
const VAPID_SUBJECT: &str = "https://github.com/Hellsparks/Foreman";
/// How long a push service keeps a message for a phone that is off.
const TTL: Duration = Duration::from_secs(12 * 3600);
/// Waits before the second and third try after a 429, 5xx or network error.
const RETRY_AFTER: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(30)];
const MAX_TEXT: usize = 400;

/// The toggle an Attention kind belongs to; None is never pushed.
pub fn event_of(kind: &str) -> Option<&'static str> {
    match kind {
        crate::scheduler::PLATE_ATTENTION => Some("print_done"),
        "error" | HMS_ATTENTION => Some("error"),
        WAITING_ATTENTION => Some("waiting"),
        RUNOUT_ATTENTION => Some("runout"),
        "offline" => Some("offline"),
        _ => None,
    }
}

/// Hosts of the browser vendors' push services. The server only ever POSTs to
/// these, so a made-up subscription can't point it at something on the network.
fn is_push_host(host: &str) -> bool {
    host == "fcm.googleapis.com"
        || [
            ".push.apple.com",
            ".push.services.mozilla.com",
            ".notify.windows.com",
        ]
        .iter()
        .any(|s| host.ends_with(s))
}

fn decode(value: &str, what: &str) -> Result<Vec<u8>, AppError> {
    B64.decode(value.trim_end_matches('='))
        .map_err(|_| AppError::InvalidInput(format!("{what} is not base64url")))
}

fn user_key(p256dh: &str) -> Result<p256::PublicKey, AppError> {
    p256::PublicKey::from_sec1_bytes(&decode(p256dh, "p256dh")?)
        .map_err(|_| AppError::InvalidInput("p256dh is not a P-256 key".into()))
}

fn user_auth(auth: &str) -> Result<Auth, AppError> {
    decode(auth, "auth")?
        .try_into()
        .map_err(|_| AppError::InvalidInput("auth must be 16 bytes".into()))
}

fn clip(text: &str) -> String {
    match text.char_indices().nth(MAX_TEXT) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// One message as the device receives it. `origin` is where it subscribed from.
pub fn payload(origin: &str, title: &str, body: Option<&str>, tag: &str) -> String {
    json!({
        "web_push": 8030,
        "notification": {
            "title": clip(title),
            "body": clip(body.unwrap_or_default()),
            "navigate": format!("{origin}/attention"),
            "tag": tag,
        }
    })
    .to_string()
}

enum Outcome {
    Accepted,
    /// The device unsubscribed: forget it.
    Gone,
    Retry(String),
    Refused(String),
}

/// VAPID keys, the HTTP client and the subscriptions' database.
pub struct Push {
    pool: SqlitePool,
    secrets: Arc<SecretBox>,
    client: reqwest::Client,
    key: OnceCell<p256::SecretKey>,
    /// Tests only (`FOREMAN_PUSH_TEST_ORIGIN`): one more origin endpoints may
    /// use, so a script can stand in for a push service.
    test_origin: Option<String>,
}

impl Push {
    pub fn new(pool: SqlitePool, secrets: Arc<SecretBox>, test_origin: Option<String>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            // A redirect could leave the allowed hosts.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_default();
        Self {
            pool,
            secrets,
            client,
            key: OnceCell::new(),
            test_origin,
        }
    }

    async fn key(&self) -> Result<&p256::SecretKey, AppError> {
        self.key
            .get_or_try_init(|| async {
                if let Some(sealed) = repo::setting::get(&self.pool, KEY_SETTING).await? {
                    let bytes = decode(&self.secrets.open(&sealed)?, "VAPID key")?;
                    return p256::SecretKey::from_slice(&bytes)
                        .map_err(|_| AppError::Internal("stored VAPID key is invalid".into()));
                }
                let key = loop {
                    let mut bytes = [0u8; 32];
                    getrandom::fill(&mut bytes)
                        .map_err(|e| AppError::Internal(format!("getrandom: {e}")))?;
                    // Fails only for the few values at or above the curve order.
                    if let Ok(key) = p256::SecretKey::from_slice(&bytes) {
                        break key;
                    }
                };
                let sealed = self.secrets.seal(&B64.encode(key.to_bytes()))?;
                repo::setting::set(&self.pool, KEY_SETTING, &sealed).await?;
                Ok(key)
            })
            .await
    }

    /// The `applicationServerKey` browsers subscribe with.
    pub async fn public_key(&self) -> Result<String, AppError> {
        let public = self.key().await?.public_key();
        Ok(B64.encode(public.to_sec1_point(false).as_bytes()))
    }

    /// `Authorization: vapid t=<ES256 JWT>, k=<public key>` for one push service.
    async fn vapid_header(&self, audience: &str) -> Result<String, AppError> {
        let signer = SigningKey::from(self.key().await?.clone());
        let claims = json!({
            "aud": audience,
            "exp": chrono::Utc::now().timestamp() + 12 * 3600,
            "sub": VAPID_SUBJECT,
        });
        let unsigned = format!(
            "{}.{}",
            B64.encode(br#"{"typ":"JWT","alg":"ES256"}"#),
            B64.encode(claims.to_string())
        );
        let signature: Signature = signer.sign(unsigned.as_bytes());
        Ok(format!(
            "vapid t={unsigned}.{}, k={}",
            B64.encode(signature.to_bytes()),
            self.public_key().await?
        ))
    }

    fn endpoint_origin(&self, endpoint: &str) -> Result<String, AppError> {
        let url = url::Url::parse(endpoint)
            .map_err(|_| AppError::InvalidInput("endpoint is not a URL".into()))?;
        let origin = url.origin().ascii_serialization();
        let vendor = url.scheme() == "https" && url.host_str().is_some_and(is_push_host);
        if vendor || self.test_origin.as_deref() == Some(origin.as_str()) {
            Ok(origin)
        } else {
            Err(AppError::InvalidInput(
                "endpoint is not a known push service".into(),
            ))
        }
    }

    /// Check what a browser sent; returns its origin in canonical form.
    pub fn check(
        &self,
        endpoint: &str,
        p256dh: &str,
        auth: &str,
        origin: &str,
    ) -> Result<String, AppError> {
        self.endpoint_origin(endpoint)?;
        user_key(p256dh)?;
        user_auth(auth)?;
        let url = url::Url::parse(origin)
            .map_err(|_| AppError::InvalidInput("origin is not a URL".into()))?;
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if url.scheme() == "https" || (url.scheme() == "http" && local) {
            Ok(url.origin().ascii_serialization())
        } else {
            Err(AppError::InvalidInput("origin must be https".into()))
        }
    }

    async fn post(&self, sub: &PushSubscription, message: &str) -> Result<Outcome, AppError> {
        let audience = self.endpoint_origin(&sub.endpoint)?;
        let uri: http::Uri = sub
            .endpoint
            .parse()
            .map_err(|_| AppError::InvalidInput("endpoint is not a URL".into()))?;
        let mut request = WebPushBuilder::new(uri, user_key(&sub.p256dh)?, user_auth(&sub.auth)?)
            .with_valid_duration(TTL)
            .build(message.as_bytes().to_vec())
            .map_err(|e| AppError::Internal(format!("encrypt push: {e}")))?;
        let authorization = self
            .vapid_header(&audience)
            .await?
            .parse()
            .map_err(|_| AppError::Internal("bad VAPID header".into()))?;
        let headers = request.headers_mut();
        headers.insert(http::header::AUTHORIZATION, authorization);
        headers.insert("urgency", http::HeaderValue::from_static("high"));
        let request = reqwest::Request::try_from(request)
            .map_err(|e| AppError::Internal(format!("push request: {e}")))?;
        Ok(match self.client.execute(request).await {
            Ok(response) => {
                let status = response.status().as_u16();
                match status {
                    200..=202 => Outcome::Accepted,
                    404 | 410 => Outcome::Gone,
                    _ => {
                        let text = response.text().await.unwrap_or_default();
                        let why = format!("push service answered {status} {}", clip(text.trim()));
                        if status == 429 || status >= 500 {
                            Outcome::Retry(why)
                        } else {
                            Outcome::Refused(why)
                        }
                    }
                }
            }
            // The URL holds the device's secret token: keep it out of logs.
            Err(e) => Outcome::Retry(format!("push service unreachable: {}", e.without_url())),
        })
    }

    /// Send to one device, record how it went and forget a device that is gone.
    /// `tries` > 1 waits and tries again on a passing error.
    pub async fn deliver(
        &self,
        sub: &PushSubscription,
        title: &str,
        body: Option<&str>,
        tag: &str,
        tries: usize,
    ) -> Result<(), AppError> {
        let message = payload(&sub.origin, title, body, tag);
        let mut waits = RETRY_AFTER.iter().take(tries.saturating_sub(1));
        loop {
            let why = match self.post(sub, &message).await? {
                Outcome::Accepted => {
                    repo::push::mark(&self.pool, sub.id, None).await?;
                    return Ok(());
                }
                Outcome::Gone => {
                    repo::push::delete(&self.pool, sub.id).await?;
                    info!(id = sub.id, "push: device unsubscribed, removed");
                    return Err(AppError::NotFound(
                        "this device is no longer subscribed; turn notifications on again".into(),
                    ));
                }
                Outcome::Retry(why) => match waits.next() {
                    Some(wait) => {
                        debug!(id = sub.id, "push: {why}; trying again");
                        tokio::time::sleep(*wait).await;
                        continue;
                    }
                    None => why,
                },
                Outcome::Refused(why) => why,
            };
            repo::push::mark(&self.pool, sub.id, Some(&why)).await?;
            return Err(AppError::Driver(why));
        }
    }

    /// Push one Attention item to every device that wants its kind.
    async fn send_item(self: &Arc<Self>, item: AttentionItemEvent) {
        let Some(event) = event_of(&item.kind) else {
            return;
        };
        // Push devices have no owner yet: an item meant for one person (their own Bambu
        // account) goes to nobody's phone rather than to everyone's.
        match repo::attention::owner_of(&self.pool, item.id).await {
            Ok(None) => {}
            Ok(Some(_)) => return,
            Err(e) => return warn!("push: item audience: {e}"),
        }
        // The printer's own rules: "inbox" keeps it off every phone.
        match foreman_core::notify::level(&self.pool, item.printer_id, &item.kind).await {
            Ok(foreman_core::notify::Level::Push) => {}
            Ok(_) => return,
            Err(e) => return warn!("push: notify rules: {e}"),
        }
        let devices = match repo::push::list(&self.pool).await {
            Ok(d) => d,
            Err(e) => return warn!("push: list devices: {e}"),
        };
        for sub in devices {
            if !sub.events.iter().any(|e| e == event) {
                continue;
            }
            let (push, item) = (Arc::clone(self), item.clone());
            tokio::spawn(async move {
                let tag = format!("foreman-{}", item.id);
                if let Err(e) = push
                    .deliver(&sub, &item.title, item.body.as_deref(), &tag, 3)
                    .await
                {
                    warn!(id = sub.id, "push: {e}");
                }
            });
        }
    }
}

/// Listen for new Attention items. An item that is only updated (the same
/// problem, still there) is not sent again.
pub fn start(push: Arc<Push>, bus: &broadcast::Sender<ServerEvent>) {
    let mut rx = bus.subscribe();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ServerEvent::AttentionAdded { item }) => push.send_item(item).await,
                Ok(_) => {}
                Err(broadcast::error::RecvError::Lagged(n)) => warn!("push: lagged by {n} events"),
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

#[cfg(test)]
#[path = "push_tests.rs"]
mod tests;
