//! Web Push against a stand-in push service: what is sent, to whom, and what
//! happens to a device that is gone.

use std::sync::{Arc, Mutex};

use axum::{body::Bytes, extract::State, http::HeaderMap, http::StatusCode, routing::post, Router};
use foreman_core::{db::ForemanDb, events::ServerEvent, repo};
use p256::ecdsa::{signature::Verifier as _, VerifyingKey};

use super::*;

/// The device's half of a subscription.
struct Device {
    secret: p256::SecretKey,
    p256dh: String,
    auth: [u8; 16],
}

impl Device {
    fn new() -> Self {
        let secret = p256::SecretKey::from_slice(&[9u8; 32]).expect("key");
        let p256dh = B64.encode(secret.public_key().to_sec1_point(false).as_bytes());
        Self {
            secret,
            p256dh,
            auth: [3u8; 16],
        }
    }

    fn read(&self, body: &[u8]) -> serde_json::Value {
        let plain = web_push_native::decrypt(body.to_vec(), &self.secret, &self.auth)
            .expect("decrypt push");
        serde_json::from_slice(&plain).expect("json")
    }
}

type Received = Arc<Mutex<Vec<(HeaderMap, Vec<u8>)>>>;

/// A push service answering `status` to every message; returns its origin.
async fn service(status: StatusCode) -> (String, Received) {
    let received = Received::default();
    let app = Router::new()
        .route(
            "/send",
            post(
                move |State(r): State<Received>, h: HeaderMap, b: Bytes| async move {
                    r.lock().expect("lock").push((h, b.to_vec()));
                    status
                },
            ),
        )
        .with_state(Arc::clone(&received));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let origin = format!("http://{}", listener.local_addr().expect("addr"));
    tokio::spawn(async move { axum::serve(listener, app).await });
    (origin, received)
}

async fn setup(origin: &str) -> (tempfile::TempDir, ForemanDb, Arc<Push>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = ForemanDb::connect(&dir.path().join("f.db"))
        .await
        .expect("db");
    let secrets = Arc::new(SecretBox::from_key([1u8; 32]));
    let push = Arc::new(Push::new(db.pool.clone(), secrets, Some(origin.to_owned())));
    (dir, db, push)
}

async fn subscribe(
    db: &ForemanDb,
    endpoint: &str,
    device: &Device,
    events: &[&str],
) -> PushSubscription {
    let events: Vec<String> = events.iter().map(|e| (*e).to_owned()).collect();
    repo::push::upsert(
        &db.pool,
        &repo::push::NewSubscription {
            endpoint,
            p256dh: &device.p256dh,
            auth: &B64.encode(device.auth),
            origin: "https://farm.tail1234.ts.net",
            label: "Phone",
            events: Some(&events),
            default_events: &[],
        },
    )
    .await
    .expect("subscribe")
}

fn item(id: i64, kind: &str, title: &str) -> AttentionItemEvent {
    AttentionItemEvent {
        id,
        printer_id: Some(1),
        kind: kind.to_owned(),
        title: title.to_owned(),
        body: Some("body".into()),
    }
}

async fn wait_for(received: &Received, n: usize) {
    for _ in 0..100 {
        if received.lock().expect("lock").len() >= n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_new_item_is_sent_once_to_devices_that_want_it() {
    let (origin, received) = service(StatusCode::CREATED).await;
    let (_dir, db, push) = setup(&origin).await;
    let device = Device::new();
    subscribe(&db, &format!("{origin}/send"), &device, &["print_done"]).await;
    let (bus, _rx) = broadcast::channel(16);
    start(Arc::clone(&push), &bus);

    // Not wanted, only updated, and never pushed: none of these go out.
    for event in [
        ServerEvent::AttentionAdded {
            item: item(1, "error", "Sim: printer error"),
        },
        ServerEvent::AttentionUpdated {
            item: item(2, "print_finished", "old"),
        },
        ServerEvent::AttentionAdded {
            item: item(3, "backup_failed", "Backup failed"),
        },
        ServerEvent::AttentionAdded {
            item: item(4, "print_finished", "Sim: print finished"),
        },
    ] {
        bus.send(event).expect("send");
    }
    wait_for(&received, 1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    let got = received.lock().expect("lock").clone();
    assert_eq!(got.len(), 1);
    let (headers, body) = &got[0];
    assert_eq!(headers["content-encoding"], "aes128gcm");
    assert_eq!(headers["ttl"], "43200");
    assert_eq!(headers["urgency"], "high");
    let message = device.read(body);
    assert_eq!(message["web_push"], 8030);
    assert_eq!(message["notification"]["title"], "Sim: print finished");
    assert_eq!(
        message["notification"]["navigate"],
        "https://farm.tail1234.ts.net/attention"
    );

    // The VAPID token is signed with the published key, for this service.
    let authorization = headers["authorization"].to_str().expect("ascii");
    let (token, key) = authorization
        .strip_prefix("vapid t=")
        .and_then(|v| v.split_once(", k="))
        .expect("vapid header");
    assert_eq!(key, push.public_key().await.expect("key"));
    let (signed, signature) = token.rsplit_once('.').expect("jwt");
    VerifyingKey::from_sec1_bytes(&B64.decode(key).expect("b64"))
        .expect("public key")
        .verify(
            signed.as_bytes(),
            &Signature::from_slice(&B64.decode(signature).expect("b64")).expect("signature"),
        )
        .expect("signature verifies");
    let claims = B64
        .decode(signed.split_once('.').expect("claims").1)
        .expect("b64");
    let claims: serde_json::Value = serde_json::from_slice(&claims).expect("json");
    assert_eq!(claims["aud"], origin);
    assert!(claims["sub"].as_str().expect("sub").starts_with("https://"));
}

#[tokio::test]
async fn a_gone_device_is_removed_and_a_refusal_is_recorded() {
    let device = Device::new();
    for (status, kept) in [(StatusCode::GONE, false), (StatusCode::BAD_REQUEST, true)] {
        let (origin, _received) = service(status).await;
        let (_dir, db, push) = setup(&origin).await;
        let sub = subscribe(&db, &format!("{origin}/send"), &device, &["error"]).await;
        assert!(push.deliver(&sub, "t", None, "x", 3).await.is_err());
        let left = repo::push::list(&db.pool).await.expect("list");
        assert_eq!(left.len(), usize::from(kept), "{status}");
        if kept {
            let why = left[0].last_error.as_deref().expect("error recorded");
            assert!(why.contains("400"), "{why}");
        }
    }
}

#[tokio::test]
async fn the_key_is_stored_sealed_and_survives_a_restart() {
    let (_dir, db, push) = setup("http://127.0.0.1:1").await;
    let first = push.public_key().await.expect("key");
    let stored = repo::setting::get(&db.pool, KEY_SETTING)
        .await
        .expect("get")
        .expect("stored");
    assert!(SecretBox::is_sealed(&stored));
    let secrets = Arc::new(SecretBox::from_key([1u8; 32]));
    let again = Push::new(db.pool.clone(), secrets, None);
    assert_eq!(again.public_key().await.expect("key"), first);
}

#[tokio::test]
async fn only_push_services_are_accepted() {
    let (_dir, _db, push) = setup("http://127.0.0.1:1234").await;
    let device = Device::new();
    let auth = B64.encode(device.auth);
    let check = |endpoint: &str, origin: &str| push.check(endpoint, &device.p256dh, &auth, origin);
    let farm = "https://farm.tail1234.ts.net";
    for ok in [
        "https://web.push.apple.com/abc",
        "https://fcm.googleapis.com/fcm/send/abc",
        "https://updates.push.services.mozilla.com/wpush/v2/abc",
        "http://127.0.0.1:1234/send",
    ] {
        check(ok, farm).expect(ok);
    }
    for bad in [
        "http://web.push.apple.com/abc",
        "https://10.0.0.11/send",
        "https://push.apple.com.evil.example/x",
        "http://127.0.0.1:9090/api/backup",
    ] {
        assert!(check(bad, farm).is_err(), "{bad}");
    }
    assert!(check("https://web.push.apple.com/a", "http://farm.example").is_err());
    assert_eq!(
        check("https://web.push.apple.com/a", "http://localhost:5173/x").expect("dev"),
        "http://localhost:5173"
    );
}

#[test]
fn every_toggle_has_a_kind() {
    let kinds = [
        "print_finished",
        "error",
        "hms",
        "waiting",
        "runout",
        "offline",
    ];
    let mut seen: Vec<_> = kinds.iter().filter_map(|k| event_of(k)).collect();
    seen.dedup();
    assert_eq!(seen, EVENTS);
    assert_eq!(event_of("path_switched"), None);
    assert_eq!(event_of("usage_attribute:4"), None);
}
