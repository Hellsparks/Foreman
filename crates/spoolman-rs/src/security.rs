//! Browser origin and host guards, mirroring upstream `spoolman/security.py`.
//!
//! Spoolman has no authentication, so without these any website the user visits can make
//! their browser write to it (CSRF), read it over a websocket (exempt from CORS), or reach
//! it under its own name (DNS rebinding). Clients that send no `Origin` (Moonraker,
//! OctoPrint, Home Assistant, curl) are unaffected.
//!
//! * `SPOOLMAN_CORS_ORIGIN` unset: same origin only. A list: those plus our own.
//!   `*` (or `SPOOLMAN_DEBUG_MODE`): no checks.
//! * `SPOOLMAN_ALLOWED_HOSTS`: opts in to the host check.

use std::{env, net::IpAddr, sync::Arc};

use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Json, Router,
};
use tower_http::cors::{AllowHeaders, AllowMethods, AllowOrigin, CorsLayer};

const WILDCARD: &str = "*";

/// Names nobody can register on the public internet, so none can be rebound.
const LOCAL_SUFFIXES: &[&str] = &[
    ".local",
    ".localhost",
    ".lan",
    ".home",
    ".home.arpa",
    ".internal",
];

#[derive(Debug, Clone, Default)]
pub struct SecurityPolicy {
    cors_origins: Vec<String>,
    allowed_hosts: Vec<String>,
    debug: bool,
}

impl SecurityPolicy {
    pub fn from_env() -> Self {
        Self::new(
            env::var("SPOOLMAN_CORS_ORIGIN").ok().as_deref(),
            env::var("SPOOLMAN_ALLOWED_HOSTS").ok().as_deref(),
            env::var("SPOOLMAN_DEBUG_MODE")
                .is_ok_and(|v| v.eq_ignore_ascii_case("TRUE") || v == "1"),
        )
    }

    /// Build from the raw, comma-separated values of the two environment variables.
    pub fn new(cors_origin: Option<&str>, allowed_hosts: Option<&str>, debug: bool) -> Self {
        let list = |raw: Option<&str>, trim_end: char| -> Vec<String> {
            raw.unwrap_or_default()
                .split(',')
                .map(|e| e.trim().trim_end_matches(trim_end).to_lowercase())
                .filter(|e| !e.is_empty())
                .collect()
        };
        // `FALSE` / `0` mean "not set" for CORS upstream.
        let cors_origin =
            cors_origin.filter(|v| !v.trim().eq_ignore_ascii_case("FALSE") && v.trim() != "0");
        Self {
            cors_origins: list(cors_origin, '/'),
            allowed_hosts: list(allowed_hosts, '.'),
            debug,
        }
    }

    fn trusts_all_origins(&self) -> bool {
        self.debug || self.cors_origins.iter().any(|o| o == WILDCARD)
    }

    fn is_trusted_origin(&self, origin: Option<&str>, host: &str, forwarded: Option<&str>) -> bool {
        let Some(origin) = origin.map(str::trim).filter(|o| !o.is_empty()) else {
            return true;
        };
        if self.trusts_all_origins() {
            return true;
        }
        let origin = origin.trim_end_matches('/').to_lowercase();
        if origin == "null" {
            return false;
        }
        if self.cors_origins.contains(&origin) {
            return true;
        }
        let own = [Some(host), forwarded.and_then(first_of_chain)];
        authority(&origin)
            .is_some_and(|a| own.into_iter().flatten().any(|h| normalize_host(h) == a))
    }

    fn host_checking(&self) -> bool {
        !self.trusts_all_origins() && !self.allowed_hosts.is_empty()
    }

    fn is_allowed_host(&self, host: &str, forwarded: Option<&str>) -> bool {
        if !self.host_checking() {
            return true;
        }
        [Some(host), forwarded.and_then(first_of_chain)]
            .into_iter()
            .flatten()
            .map(hostname)
            .filter(|h| !h.is_empty())
            .all(|h| self.is_allowed_name(&h))
    }

    fn is_allowed_name(&self, host: &str) -> bool {
        // A declared CORS origin declares its hostname too.
        let declared = self.allowed_hosts.iter().cloned().chain(
            self.cors_origins
                .iter()
                .filter_map(|o| authority(o))
                .map(|a| hostname(&a)),
        );
        for pattern in declared {
            let hit = match pattern.strip_prefix("*.") {
                Some(domain) => host == domain || host.ends_with(&format!(".{domain}")),
                None => pattern == WILDCARD || pattern == host,
            };
            if hit {
                return true;
            }
        }
        host.parse::<IpAddr>().is_ok()
            || !host.contains('.')
            || LOCAL_SUFFIXES.iter().any(|s| host.ends_with(s))
    }

    fn cors_layer(&self) -> Option<CorsLayer> {
        let wildcard = self.trusts_all_origins();
        let origin = if wildcard {
            AllowOrigin::any()
        } else {
            if self.cors_origins.is_empty() {
                return None;
            }
            AllowOrigin::list(
                self.cors_origins
                    .iter()
                    .filter_map(|o| HeaderValue::from_str(o).ok()),
            )
        };
        let expose = [
            "x-total-count",
            "x-total-spools",
            "x-total-remaining-weight",
        ];
        let layer = CorsLayer::new()
            .allow_origin(origin)
            .expose_headers(expose.map(HeaderName::from_static));
        // Credentials and "any origin" together would let every site act as the user.
        Some(if wildcard {
            layer
                .allow_methods(AllowMethods::any())
                .allow_headers(AllowHeaders::any())
        } else {
            layer
                .allow_methods(AllowMethods::mirror_request())
                .allow_headers(AllowHeaders::mirror_request())
                .allow_credentials(true)
        })
    }
}

/// A proxy chain appends to `X-Forwarded-Host`; the first entry is what the browser asked for.
fn first_of_chain(value: &str) -> Option<&str> {
    value.split(',').next().filter(|v| !v.trim().is_empty())
}

/// `host[:port]` of an origin, without the scheme's default port.
fn authority(origin: &str) -> Option<String> {
    let (scheme, rest) = origin.split_once("://")?;
    let netloc = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let default_port = match scheme {
        "http" => ":80",
        "https" => ":443",
        _ => "",
    };
    let netloc = netloc.strip_suffix(default_port).unwrap_or(netloc);
    (!netloc.is_empty()).then(|| netloc.to_owned())
}

fn normalize_host(host: &str) -> String {
    let host = host.trim().to_lowercase();
    let host = host.strip_suffix(":80").unwrap_or(&host);
    host.strip_suffix(":443").unwrap_or(host).to_owned()
}

/// Bare hostname of a `Host`-style value, without port or trailing root dot.
fn hostname(value: &str) -> String {
    let value = value.trim().to_lowercase();
    let host = match value.strip_prefix('[') {
        Some(v6) => v6.split(']').next(),
        None => value.split(':').next(),
    };
    host.unwrap_or_default().trim_end_matches('.').to_owned()
}

fn header_str(headers: &HeaderMap, name: impl header::AsHeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

fn is_websocket(headers: &HeaderMap) -> bool {
    header_str(headers, header::UPGRADE).is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
}

fn refuse(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "message": message }))).into_response()
}

async fn guard(State(policy): State<Arc<SecurityPolicy>>, req: Request, next: Next) -> Response {
    let headers = req.headers();
    let host = header_str(headers, header::HOST).unwrap_or_default();
    let forwarded = header_str(headers, "x-forwarded-host");
    let websocket = is_websocket(headers);

    if !policy.is_allowed_host(host, forwarded) {
        tracing::warn!(
            host,
            ?forwarded,
            "refused a request for an unknown host; add it to SPOOLMAN_ALLOWED_HOSTS if it is yours"
        );
        // A refused websocket handshake is a 403 upstream, whatever the reason.
        let status = if websocket {
            StatusCode::FORBIDDEN
        } else {
            StatusCode::BAD_REQUEST
        };
        return refuse(
            status,
            "Request refused: it was addressed to a hostname this Spoolman instance does not \
             answer to. If you reach Spoolman on a public domain name, list it in \
             SPOOLMAN_ALLOWED_HOSTS.",
        );
    }

    let writes = matches!(
        *req.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    let origin = header_str(headers, header::ORIGIN);
    if (writes || websocket) && !policy.is_trusted_origin(origin, host, forwarded) {
        tracing::warn!(
            ?origin,
            host,
            "refused an untrusted origin; add it to SPOOLMAN_CORS_ORIGIN if it is yours"
        );
        return refuse(
            StatusCode::FORBIDDEN,
            "Request refused: it came from an origin this Spoolman instance does not trust. \
             Set SPOOLMAN_CORS_ORIGIN if this origin should be allowed.",
        );
    }

    next.run(req).await
}

/// Put the guards (and CORS, when configured) in front of a Spoolman router.
pub fn protect(router: Router, policy: SecurityPolicy) -> Router {
    let cors = policy.cors_layer();
    let router = router.layer(middleware::from_fn_with_state(Arc::new(policy), guard));
    // CORS outermost, so an allowed client can read a refusal.
    match cors {
        Some(cors) => router.layer(cors),
        None => router,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_origin_and_originless_clients_are_trusted_by_default() {
        let p = SecurityPolicy::default();
        let host = "10.0.0.5:7912";
        assert!(p.is_trusted_origin(None, host, None));
        assert!(p.is_trusted_origin(Some("http://10.0.0.5:7912"), host, None));
        assert!(p.is_trusted_origin(Some("https://Spool.lan"), "spool.lan:443", None));
        assert!(!p.is_trusted_origin(Some("https://evil.example"), host, None));
        assert!(!p.is_trusted_origin(Some("null"), host, None));
        // Another port on the same machine is another origin.
        assert!(!p.is_trusted_origin(Some("http://10.0.0.5:9090"), host, None));
    }

    #[test]
    fn configured_origins_and_wildcard() {
        let p = SecurityPolicy::new(Some("https://ha.lan/, https://a.example.com"), None, false);
        assert!(p.is_trusted_origin(Some("https://ha.lan"), "x:7912", None));
        assert!(!p.is_trusted_origin(Some("https://b.example.com"), "x:7912", None));
        assert!(p.cors_layer().is_some());
        let all = SecurityPolicy::new(Some("*"), Some("a.example.com"), false);
        assert!(all.is_trusted_origin(Some("https://evil.example"), "x", None));
        assert!(all.is_allowed_host("evil.example", None));
        assert!(SecurityPolicy::new(Some("FALSE"), None, false)
            .cors_layer()
            .is_none());
    }

    #[test]
    fn host_check_is_opt_in() {
        assert!(SecurityPolicy::default().is_allowed_host("evil.example", None));
        let p = SecurityPolicy::new(None, Some("*.example.com"), false);
        for ok in [
            "example.com",
            "spool.example.com:7912",
            "192.168.1.4:7912",
            "[::1]:7912",
            "spoolman",
            "pi.local",
        ] {
            assert!(p.is_allowed_host(ok, None), "{ok}");
        }
        assert!(!p.is_allowed_host("evil.net", None));
        assert!(!p.is_allowed_host("pi.local", Some("evil.net, proxy")));
    }
}
