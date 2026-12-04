//! Stateless relay. Stores nothing and does not interpret payloads; it only does what a browser
//! cannot: call the UU API without CORS, and send `User-Agent` / `Cookie` (taken from
//! `X-Relay-UA` / `X-Relay-Cookie`). Optionally serves the web page from the same origin.
//!
//! Environment:
//!   RELAY_LISTEN         default 127.0.0.1:8080
//!   RELAY_STATIC_DIR     web page directory (default ./web/dist when it exists)
//!   RELAY_API_BASE       default https://api.nrd.nie.163.com (must be https://*.nie.163.com)
//!   RELAY_ALLOW_ORIGINS  extra page origins allowed to use this relay (comma separated)
//!   RELAY_DEBUG=1        print the page's ?debug=1 lines (development)
//!
//! Routes: /api/* (signed REST), /sig (signaling WebSocket, see sig.rs), anything else = page.
use axum::{
    body::{Body, Bytes},
    extract::{Request, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{any, get},
    Router,
};
use http_body_util::BodyExt;
use std::{sync::Arc, time::{Duration, Instant}};

mod sig;

const MAX_REQUEST: usize = 1 << 20;
const MAX_RESPONSE: usize = 4 << 20;
/// The QR status long poll waits up to 60 s upstream.
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(70);

pub(crate) struct Config { api_base: url::Url, pub(crate) allow_origins: Vec<String>, http: reqwest::Client }

#[tokio::main]
async fn main() {
    let listen = std::env::var("RELAY_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let api_base = std::env::var("RELAY_API_BASE").unwrap_or_else(|_| "https://api.nrd.nie.163.com".into());
    let api_base = match allowed_upstream(&api_base) { Some(u) => u, None => fail("RELAY_API_BASE must be https://*.nie.163.com") };
    let allow_origins = std::env::var("RELAY_ALLOW_ORIGINS").unwrap_or_default()
        .split(',').map(|s| s.trim().trim_end_matches('/').to_owned()).filter(|s| !s.is_empty()).collect();
    let http = reqwest::Client::builder().timeout(UPSTREAM_TIMEOUT).pool_idle_timeout(Duration::from_secs(15)).redirect(reqwest::redirect::Policy::none()).no_proxy()
        .build().unwrap_or_else(|_| fail("cannot build HTTP client"));
    let state = Arc::new(Config { api_base, allow_origins, http });

    let mut app = Router::new().route("/api/*rest", any(api)).route("/sig", get(sig::handler));
    // Development only: the page's ?debug=1 lines are printed here so they can be read in one place.
    if std::env::var("RELAY_DEBUG").is_ok_and(|v| v == "1") {
        app = app.route("/debug-log", axum::routing::post(debug_log));
        println!("RELAY_DEBUG=1: printing page debug lines (may include key codes)");
    }
    let mut app = app.with_state(state);
    let dir = std::env::var("RELAY_STATIC_DIR").ok().or_else(|| std::path::Path::new("web/dist").is_dir().then(|| "web/dist".into()));
    if let Some(dir) = &dir { app = app.fallback_service(tower_http::services::ServeDir::new(dir)); }

    let listener = tokio::net::TcpListener::bind(&listen).await.unwrap_or_else(|e| fail(&format!("cannot listen on {listen}: {e}")));
    println!("relay listening on http://{listen}{}", dir.map(|d| format!(" (page: {d})")).unwrap_or_default());
    axum::serve(listener, app).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await.unwrap_or_else(|e| fail(&e.to_string()));
}

fn fail(msg: &str) -> ! { eprintln!("{msg}"); std::process::exit(2) }

/// Only NetEase UU hosts over https: the relay must not become an open proxy or reach internal hosts.
fn allowed_upstream(raw: &str) -> Option<url::Url> {
    let u = url::Url::parse(raw.trim_end_matches('/')).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    (u.scheme() == "https" && host.ends_with(".nie.163.com") && u.username().is_empty() && u.query().is_none()).then_some(u)
}

/// Same-origin pages (Origin host == Host) and configured origins. Requests without Origin are
/// not cross-site fetches the browser lets a page read, so they pass.
pub(crate) fn origin_allowed(headers: &HeaderMap, allow: &[String]) -> Result<Option<String>, ()> {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else { return Ok(None) };
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    let same = origin.split_once("://").is_some_and(|(_, h)| h == host);
    if same { Ok(None) } else if allow.iter().any(|a| a == origin) { Ok(Some(origin.to_owned())) } else { Err(()) }
}

/// Browser headers to upstream headers: a fixed allow-list plus the two renames.
fn upstream_headers(incoming: &HeaderMap) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (name, value) in incoming {
        let n = name.as_str();
        let target = match n {
            "x-relay-ua" => header::USER_AGENT,
            "x-relay-cookie" => header::COOKIE,
            "content-type" | "accept" | "authorization" | "x-csrf-token" => name.clone(),
            _ if n.starts_with("x-param-") => name.clone(),
            _ => continue,
        };
        out.insert(target, value.clone());
    }
    out
}

fn cors(resp: &mut Response, origin: &Option<String>) {
    if let Some(o) = origin.as_deref().and_then(|o| HeaderValue::from_str(o).ok()) {
        let h = resp.headers_mut();
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, o);
        h.insert(header::VARY, HeaderValue::from_static("Origin"));
    }
}

async fn debug_log(headers: HeaderMap, body: Bytes) -> StatusCode {
    if origin_allowed(&headers, &[]).is_err() || body.len() > 64 << 10 { return StatusCode::FORBIDDEN }
    for line in String::from_utf8_lossy(&body).lines() { println!("PAGE {}", line.chars().take(400).collect::<String>()); }
    StatusCode::NO_CONTENT
}

async fn api(State(cfg): State<Arc<Config>>, req: Request) -> Response {
    let started = Instant::now();
    let (parts, body) = req.into_parts();
    let origin = match origin_allowed(&parts.headers, &cfg.allow_origins) { Ok(o) => o, Err(()) => return StatusCode::FORBIDDEN.into_response() };
    if parts.method == Method::OPTIONS {
        let mut resp = StatusCode::NO_CONTENT.into_response();
        cors(&mut resp, &origin);
        let h = resp.headers_mut();
        h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, PUT, DELETE"));
        if let Some(asked) = parts.headers.get(header::ACCESS_CONTROL_REQUEST_HEADERS) { h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, asked.clone()); }
        h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
        return resp;
    }
    let body: Bytes = match http_body_util::Limited::new(body, MAX_REQUEST).collect().await { Ok(b) => b.to_bytes(), Err(_) => return StatusCode::PAYLOAD_TOO_LARGE.into_response() };

    let mut target = cfg.api_base.clone();
    target.set_path(parts.uri.path());
    target.set_query(parts.uri.query());
    let method = reqwest::Method::from_bytes(parts.method.as_str().as_bytes()).unwrap_or(reqwest::Method::GET);
    let headers = upstream_headers(&parts.headers);
    let mut sent = cfg.http.request(method.clone(), target.clone()).headers(headers.clone()).body(body.clone()).send().await;
    // A pooled connection the server already closed fails at once (seen live right after device
    // init). Retry such transport failures once on a fresh attempt; never retry timeouts.
    if sent.as_ref().is_err_and(|e| !e.is_timeout()) {
        sent = cfg.http.request(method, target).headers(headers).body(body).send().await;
    }
    let mut resp = match sent {
        Err(e) => {
            // Error chain without the URL; reqwest/hyper errors carry no header values or bodies.
            let mut cause = String::new();
            let mut source: Option<&dyn std::error::Error> = Some(&e);
            while let Some(s) = source { cause.push_str(&format!(": {s}")); source = s.source(); }
            println!("{} {} -> upstream error{} ({} ms)", parts.method, parts.uri.path(), cause.replace(cfg.api_base.as_str(), ""), started.elapsed().as_millis());
            StatusCode::BAD_GATEWAY.into_response()
        }
        Ok(r) => {
            let status = StatusCode::from_u16(r.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            let ctype = r.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| HeaderValue::from_bytes(v.as_bytes()).ok());
            if r.content_length().is_some_and(|n| n as usize > MAX_RESPONSE) { return StatusCode::BAD_GATEWAY.into_response() }
            let bytes = match r.bytes().await { Ok(b) if b.len() <= MAX_RESPONSE => b, _ => return StatusCode::BAD_GATEWAY.into_response() };
            // Method, path, status and timing only: never headers or bodies (tokens, QR URLs).
            println!("{} {} -> {} {} ms", parts.method, parts.uri.path(), status.as_u16(), started.elapsed().as_millis());
            let mut resp = Response::new(Body::from(bytes));
            *resp.status_mut() = status;
            if let Some(c) = ctype { resp.headers_mut().insert(header::CONTENT_TYPE, c); }
            resp.headers_mut().insert(HeaderName::from_static("cache-control"), HeaderValue::from_static("no-store"));
            resp
        }
    };
    cors(&mut resp, &origin);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upstream_allow_list() {
        assert!(allowed_upstream("https://api.nrd.nie.163.com").is_some());
        assert!(allowed_upstream("https://api.nrd.nie.163.com/").is_some());
        for bad in ["http://api.nrd.nie.163.com", "https://evil.com", "https://nie.163.com.evil.com", "https://a.nie.163.com@evil.com",
            "https://user@api.nrd.nie.163.com", "https://127.0.0.1", "https://api.nrd.nie.163.com/?x=1", "not a url"] {
            assert!(allowed_upstream(bad).is_none(), "{bad}");
        }
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        pairs.iter().map(|(k, v)| (HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(v).unwrap())).collect()
    }

    #[test]
    fn header_mapping_renames_and_drops() {
        let out = upstream_headers(&headers(&[("x-relay-ua", "UA"), ("x-relay-cookie", "c=1"), ("x-param-ts", "1"), ("authorization", "Bearer t"),
            ("cookie", "relay-site=1"), ("origin", "http://x"), ("host", "relay"), ("x-forwarded-for", "1.2.3.4"), ("content-type", "application/json")]));
        assert_eq!(out.get(header::USER_AGENT).unwrap(), "UA");
        assert_eq!(out.get(header::COOKIE).unwrap(), "c=1");
        assert_eq!(out.get("x-param-ts").unwrap(), "1");
        assert_eq!(out.get(header::AUTHORIZATION).unwrap(), "Bearer t");
        assert_eq!(out.len(), 5);
    }

    #[test]
    fn origin_rules() {
        let allow = vec!["https://pages.example".to_owned()];
        assert_eq!(origin_allowed(&headers(&[("host", "127.0.0.1:8080")]), &allow), Ok(None));
        assert_eq!(origin_allowed(&headers(&[("host", "127.0.0.1:8080"), ("origin", "http://127.0.0.1:8080")]), &allow), Ok(None));
        assert_eq!(origin_allowed(&headers(&[("host", "relay"), ("origin", "https://pages.example")]), &allow), Ok(Some("https://pages.example".into())));
        assert_eq!(origin_allowed(&headers(&[("host", "relay"), ("origin", "https://evil.example")]), &allow), Err(()));
    }
}
