//! Read-only probe of the MakerWorld download endpoints (doc 24 §5.1).
//!
//! Usage (from the repo root):
//!   cargo run -p foreman-core --example models_web_probe -- <data_dir> <account_id> <design_id>
//!
//! Opens `<data_dir>/foreman.db` read-only, unseals the Bambu Cloud account's token with
//! `<data_dir>/secret.key`, reads the design, and tries both known download shapes on the
//! default print profile:
//!   A: makerworld.com/api/v1/design-service/instance/<instanceId>/f3mf?type=download
//!   B: api.bambulab.com/v1/iot-service/api/user/profile/<profileId>?model_id=<modelId>
//! each without and with the token. Prints only status codes, JSON keys and the host/path
//! of any returned link (never the token, never a signed query string). If a shape gives a
//! link, the file is saved to `.dev-logs/scratch/models-web/`. One request per second.

use std::time::Duration;

use foreman_core::secrets::SecretBox;
use serde_json::Value;

const UA: &str = concat!("Foreman/", env!("CARGO_PKG_VERSION"));

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data_dir, account_id, design_id] = args.as_slice() else {
        eprintln!("usage: models_web_probe <data_dir> <account_id> <design_id>");
        std::process::exit(2);
    };
    let data_dir = std::path::PathBuf::from(data_dir);
    let account_id: i64 = account_id.parse()?;

    let token = read_token(&data_dir, account_id).await?;
    let http = reqwest::Client::builder()
        .user_agent(UA)
        .timeout(Duration::from_secs(60))
        .build()?;

    let detail: Value = http
        .get(format!(
            "https://api.bambulab.com/v1/design-service/design/{design_id}"
        ))
        .send()
        .await?
        .json()
        .await?;
    let model_id = detail["modelId"].as_str().unwrap_or_default().to_owned();
    let default_id = detail["defaultInstanceId"].as_i64();
    let instances = detail["instances"].as_array().cloned().unwrap_or_default();
    let inst = instances
        .iter()
        .find(|i| i["id"].as_i64() == default_id)
        .or_else(|| instances.first())
        .ok_or("design has no instances")?;
    let instance_id = inst["id"].as_i64().ok_or("instance without id")?;
    let profile_id = inst["profileId"]
        .as_i64()
        .ok_or("instance without profileId")?;
    println!(
        "design {design_id}: modelId set={}, instance {instance_id}, profile {profile_id}, {} instances",
        !model_id.is_empty(),
        instances.len()
    );

    let a = format!(
        "https://makerworld.com/api/v1/design-service/instance/{instance_id}/f3mf?type=download"
    );
    let b = format!(
        "https://api.bambulab.com/v1/iot-service/api/user/profile/{profile_id}?model_id={model_id}"
    );
    let mut link = None;
    for (name, url) in [("A", &a), ("B", &b)] {
        for with_token in [false, true] {
            tokio::time::sleep(Duration::from_millis(1100)).await;
            let mut req = http.get(url.as_str());
            if with_token {
                req = req.bearer_auth(&token);
            }
            let resp = req.send().await?;
            let status = resp.status().as_u16();
            let ctype = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_owned();
            // Any header that could carry a daily download count or limit (doc 24 W12).
            let limit_headers: Vec<String> = resp
                .headers()
                .iter()
                .filter(|(k, _)| {
                    let k = k.as_str();
                    ["limit", "remain", "quota", "retry", "count"]
                        .iter()
                        .any(|w| k.contains(w))
                })
                .map(|(k, v)| format!("{k}={}", v.to_str().unwrap_or("?")))
                .collect();
            if !limit_headers.is_empty() {
                println!("  limit-like headers: {}", limit_headers.join("; "));
            }
            let text = resp.text().await?;
            let v: Option<Value> = serde_json::from_str(&text).ok();
            let keys = v
                .as_ref()
                .and_then(Value::as_object)
                .map(|o| o.keys().cloned().collect::<Vec<_>>().join(","))
                .unwrap_or_else(|| format!("non-JSON ({ctype}, {} bytes)", text.len()));
            // Scalar fields other than the link itself (a count or limit would show here).
            if let Some(o) = v.as_ref().and_then(Value::as_object) {
                let scalars: Vec<String> = o
                    .iter()
                    .filter(|(k, x)| *k != "url" && !x.is_object() && !x.is_array())
                    .map(|(k, x)| format!("{k}={x}"))
                    .collect();
                println!("  fields: {}", scalars.join(", "));
                if let Some(ctx) = o.get("context") {
                    println!("  context: {}", shape_of(ctx));
                }
            }
            let found = v
                .as_ref()
                .and_then(|v| v["url"].as_str())
                .map(str::to_owned);
            let msg = v
                .as_ref()
                .and_then(|v| {
                    ["message", "error", "msg", "code"]
                        .iter()
                        .find_map(|k| v.get(*k).filter(|x| !x.is_null()).map(|x| x.to_string()))
                })
                .unwrap_or_default();
            println!(
                "shape {name} token={with_token}: HTTP {status}, keys [{keys}] {msg} link={}",
                found.as_deref().map(scrub).unwrap_or_else(|| "-".into())
            );
            if with_token && link.is_none() {
                if let (Some(u), Some(v)) = (found, v.as_ref()) {
                    link = Some((name, u, v["name"].as_str().map(str::to_owned)));
                }
            }
        }
    }

    let Some((shape, url, name)) = link else {
        println!("no shape returned a link; nothing downloaded");
        return Ok(());
    };
    if std::env::var_os("PROBE_NO_DOWNLOAD").is_some() {
        println!("PROBE_NO_DOWNLOAD set; skipping the download");
        return Ok(());
    }
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let resp = http.get(&url).send().await?;
    let status = resp.status().as_u16();
    let bytes = resp.bytes().await?;
    let out_dir = std::path::Path::new(".dev-logs/scratch/models-web");
    std::fs::create_dir_all(out_dir)?;
    let file = name
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| format!("{design_id}-{instance_id}.3mf"));
    let file: String = file
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || ".-_ ".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = out_dir.join(&file);
    std::fs::write(&path, &bytes)?;
    let zip = bytes.starts_with(b"PK");
    println!(
        "downloaded via shape {shape}: HTTP {status}, {} bytes, zip={zip}, saved {}",
        bytes.len(),
        path.display()
    );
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
        Value::String(s) => format!("str({})", s.len()),
        other => other.to_string(),
    }
}

/// Host and path only: a signed link's query string is a credential of sorts.
fn scrub(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(u) => format!(
            "{}{} (query {} chars)",
            u.host_str().unwrap_or(""),
            u.path(),
            u.query().map_or(0, str::len)
        ),
        Err(_) => format!(
            "<not a URL: {} chars, starts {:?}>",
            url.len(),
            url.chars().take(8).collect::<String>()
        ),
    }
}

async fn read_token(
    data_dir: &std::path::Path,
    account_id: i64,
) -> Result<String, Box<dyn std::error::Error>> {
    use sqlx::Row as _;
    let db = data_dir.join("foreman.db");
    let opts = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&db)
        .read_only(true);
    let pool = sqlx::SqlitePool::connect_with(opts).await?;
    let row = sqlx::query("SELECT token FROM bambu_account WHERE id = ?")
        .bind(account_id)
        .fetch_one(&pool)
        .await?;
    let sealed: Option<String> = row.try_get("token")?;
    let sealed = sealed.ok_or("account has no token")?;
    let sb = SecretBox::load_or_create(&data_dir.join("secret.key"))?;
    Ok(sb.open(&sealed)?)
}
