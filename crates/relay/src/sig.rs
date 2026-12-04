//! Signaling pass-through. Browsers cannot set `X-NRD-AUTH` on a WebSocket, so the page opens
//! `/sig`, sends one text frame `{"url": "wss://….nie.163.com/socket.io/?…", "token": "…"}`, and
//! from then on every frame is relayed unchanged in both directions. The token goes in the first
//! frame, not the URL, so it never appears in access logs.
use crate::{origin_allowed, Config};
use axum::{
    extract::{ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade}, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use futures_util::{SinkExt, StreamExt};
use std::{sync::Arc, time::Duration};
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest, protocol::WebSocketConfig};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_FRAME: usize = 8 << 20;

pub async fn handler(State(cfg): State<Arc<Config>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if origin_allowed(&headers, &cfg.allow_origins).is_err() { return StatusCode::FORBIDDEN.into_response() }
    ws.max_message_size(MAX_FRAME).on_upgrade(relay)
}

/// Only `wss://*.nie.163.com` with no credentials in the URL.
pub fn allowed_signal_url(raw: &str) -> Option<url::Url> {
    let u = url::Url::parse(raw).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    (u.scheme() == "wss" && host.ends_with(".nie.163.com") && u.username().is_empty() && u.password().is_none()).then_some(u)
}

async fn close(mut ws: WebSocket, reason: &'static str) {
    let _ = ws.send(Message::Close(Some(CloseFrame { code: 1011, reason: reason.into() }))).await;
}

async fn relay(mut browser: WebSocket) {
    let first = match tokio::time::timeout(FIRST_FRAME_TIMEOUT, browser.recv()).await {
        Ok(Some(Ok(Message::Text(t)))) => t,
        _ => return close(browser, "expected target frame").await,
    };
    let Ok(target) = serde_json::from_str::<serde_json::Value>(&first) else { return close(browser, "bad target frame").await };
    let (Some(url), Some(token)) = (target.get("url").and_then(|v| v.as_str()), target.get("token").and_then(|v| v.as_str())) else {
        return close(browser, "bad target frame").await;
    };
    let Some(url) = allowed_signal_url(url) else { return close(browser, "target not allowed").await };
    let host = url.host_str().unwrap_or("").to_owned();
    let Ok(mut request) = url.as_str().into_client_request() else { return close(browser, "bad target").await };
    let Ok(auth) = token.parse() else { return close(browser, "bad token").await };
    request.headers_mut().insert("X-NRD-AUTH", auth);
    let config = WebSocketConfig { max_message_size: Some(MAX_FRAME), max_frame_size: Some(MAX_FRAME), ..Default::default() };
    let upstream = match tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async_with_config(request, Some(config), false)).await {
        Ok(Ok((ws, _))) => ws,
        Ok(Err(e)) => { println!("SIG {host} -> connect failed: {}", short(&e)); return close(browser, "upstream connect failed").await }
        Err(_) => { println!("SIG {host} -> connect timeout"); return close(browser, "upstream connect timeout").await }
    };
    println!("SIG {host} -> open");
    let (mut up_tx, mut up_rx) = upstream.split();
    let (mut br_tx, mut br_rx) = browser.split();
    let (mut to_up, mut to_br) = (0u64, 0u64);
    // Frames are forwarded unchanged; only counts are logged, never contents.
    loop {
        tokio::select! {
            m = br_rx.next() => {
                let m = match m {
                    Some(Ok(Message::Text(t))) => tungstenite::Message::Text(t),
                    Some(Ok(Message::Binary(b))) => tungstenite::Message::Binary(b),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => break,
                };
                to_up += 1;
                if up_tx.send(m).await.is_err() { break }
            }
            m = up_rx.next() => {
                let m = match m {
                    Some(Ok(tungstenite::Message::Text(t))) => Message::Text(t),
                    Some(Ok(tungstenite::Message::Binary(b))) => Message::Binary(b),
                    Some(Ok(tungstenite::Message::Ping(p))) => { let _ = up_tx.send(tungstenite::Message::Pong(p)).await; continue }
                    Some(Ok(tungstenite::Message::Pong(_) | tungstenite::Message::Frame(_))) => continue,
                    _ => break,
                };
                to_br += 1;
                if br_tx.send(m).await.is_err() { break }
            }
        }
    }
    let _ = up_tx.close().await;
    let _ = br_tx.close().await;
    println!("SIG {host} -> closed (frames up {to_up}, down {to_br})");
}

/// Error kind without URLs or header values.
fn short(e: &tungstenite::Error) -> String {
    match e {
        tungstenite::Error::Http(r) => format!("http {}", r.status()),
        tungstenite::Error::Io(e) => format!("io {}", e.kind()),
        tungstenite::Error::Tls(_) => "tls".into(),
        _ => "protocol".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::allowed_signal_url as ok;

    #[test]
    fn signal_target_allow_list() {
        assert!(ok("wss://sig-3303-g.nrd.nie.163.com/socket.io/?transport=websocket&EIO=4").is_some());
        for bad in ["ws://sig.nrd.nie.163.com/", "https://sig.nrd.nie.163.com/", "wss://evil.com/", "wss://x.nie.163.com.evil.com/",
            "wss://u:p@sig.nrd.nie.163.com/", "wss://127.0.0.1/", "nope"] {
            assert!(ok(bad).is_none(), "{bad}");
        }
    }
}
