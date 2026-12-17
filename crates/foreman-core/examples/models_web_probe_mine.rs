//! Read-only probe of the signed-in MakerWorld lists (doc 24, per-user accounts).
//!
//! Usage (from the repo root):
//!   cargo run -p foreman-core --example models_web_probe_mine -- <data_dir> <account_id>
//!
//! Opens `<data_dir>/foreman.db` read-only, unseals the account's token, and sends only GETs
//! to `api.bambulab.com/v1/design-service/`, one a second: the account's collections, the
//! models in its first collection, its liked models and its download history (each page 5).
//! Each list is also tried once without the token, to see which need it. Prints status codes
//! and JSON shapes (types, never values). The raw answers go to
//! `.dev-logs/scratch/models-web/mine/` (local only) to build scrubbed fixtures from.

use std::time::Duration;

use foreman_core::secrets::SecretBox;
use serde_json::Value;

const UA: &str = concat!("Foreman/", env!("CARGO_PKG_VERSION"));
const BASE: &str = "https://api.bambulab.com/v1/design-service/";

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data_dir, account_id] = args.as_slice() else {
        eprintln!("usage: models_web_probe_mine <data_dir> <account_id>");
        std::process::exit(2);
    };
    let data_dir = std::path::PathBuf::from(data_dir);
    let token = read_token(&data_dir, account_id.parse()?).await?;
    let http = reqwest::Client::builder()
        .user_agent(UA)
        .timeout(Duration::from_secs(30))
        .build()?;
    let out = std::path::Path::new(".dev-logs/scratch/models-web/mine");
    std::fs::create_dir_all(out)?;

    let page = "limit=5&offset=0";
    let mut lists = vec![
        (
            "collections",
            "my/favorites/listlite?limit=20&offset=0".to_string(),
        ),
        ("liked", format!("my/design/like?{page}")),
        (
            "downloaded",
            format!("my/favorites/download/designs?{page}"),
        ),
    ];
    let mut first_collection = None;
    let mut i = 0;
    while i < lists.len() {
        let (name, path) = lists[i].clone();
        i += 1;
        for with_token in [false, true] {
            tokio::time::sleep(Duration::from_millis(1100)).await;
            let mut req = http.get(format!("{BASE}{path}"));
            if with_token {
                req = req.bearer_auth(&token);
            }
            let resp = req.send().await?;
            let status = resp.status().as_u16();
            let text = resp.text().await?;
            let v: Option<Value> = serde_json::from_str(&text).ok();
            let total = v.as_ref().and_then(|v| v.get("total")).cloned();
            let hits = v
                .as_ref()
                .and_then(|v| v["hits"].as_array())
                .map_or(0, Vec::len);
            println!(
                "{name} token={with_token}: HTTP {status}, total={}, hits={hits}",
                total.map_or("-".into(), |t| t.to_string())
            );
            if !with_token {
                continue;
            }
            if let Some(v) = &v {
                println!("  shape: {}", shape_of(v));
                std::fs::write(out.join(format!("{name}.json")), &text)?;
                if name == "collections" {
                    first_collection = v["hits"]
                        .as_array()
                        .and_then(|h| h.iter().find(|c| c["designCnt"].as_i64() > Some(0)))
                        .or_else(|| v.get("default"))
                        .and_then(|c| c["id"].as_i64());
                }
            }
        }
        if name == "collections" {
            if let Some(id) = first_collection {
                lists.insert(
                    i,
                    (
                        "collection_designs",
                        format!("favorites/{id}/designs?{page}"),
                    ),
                );
            }
        }
    }
    Ok(())
}

/// Keys and value types of a JSON value (no values).
fn shape_of(v: &Value) -> String {
    match v {
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, x)| format!("{k}: {}", shape_of(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Array(a) => format!(
            "[{}; {}]",
            a.first().map(shape_of).unwrap_or_default(),
            a.len()
        ),
        Value::String(_) => "str".into(),
        Value::Number(_) => "num".into(),
        other => other.to_string(),
    }
}

async fn read_token(
    data_dir: &std::path::Path,
    account_id: i64,
) -> Result<String, Box<dyn std::error::Error>> {
    use sqlx::Row as _;
    let opts = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(data_dir.join("foreman.db"))
        .read_only(true);
    let pool = sqlx::SqlitePool::connect_with(opts).await?;
    let row = sqlx::query("SELECT token FROM bambu_account WHERE id = ?")
        .bind(account_id)
        .fetch_one(&pool)
        .await?;
    let sealed: Option<String> = row.try_get("token")?;
    let sb = SecretBox::load_or_create(&data_dir.join("secret.key"))?;
    Ok(sb.open(&sealed.ok_or("account has no token")?)?)
}
