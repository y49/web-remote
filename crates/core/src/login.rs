//! Device registration and QR login (uu-remote-linux `src/login.rs`, mirroring the official Mac
//! client): gen/login has no body; the status long poll sends gen's `status_query_ticket` under
//! `token` together with the last status; regenerate on status 3 at once and on 0 after 0.35 s;
//! log in on 4. The caller should use a 60 s timeout for the status request.
use crate::http::{api_data, malformed, ApiError, Client, HttpRequest};
use crate::identity::{DeviceInfo, Session};
use serde::Serialize;
use serde_json::{json, Value};

pub const DEVICE_INIT: &str = "/api/v1/device/windows/init";
pub const QR_GEN: &str = "/api/v1/qrcode/gen/login";
pub const QR_STATUS: &str = "/api/v1/qrcode/login/status";
pub const QR_LOGIN: &str = "/api/v1/login/by_qrcode";

pub fn device_init(c: &Client, info: &DeviceInfo, now: u64) -> HttpRequest {
    let id = &c.identity;
    let body = json!({
        "name": info.name, "client_id": id.client_id, "system_id": id.system_id, "machine_guid": id.machine_guid,
        "os": info.os, "base_board": "Browser", "cpu": if info.cpu.is_empty() { "Unknown" } else { &info.cpu },
        "video": ["Browser"], "mac": id.pseudo_mac(), "memory": info.memory_mb, "screen": info.screen,
    });
    c.request("POST", DEVICE_INIT, Some(&body), now)
}
/// Returns the new device_id.
pub fn parse_device_init(http: u16, body: &Value) -> Result<String, ApiError> {
    api_data(http, body)?.get("device_id").and_then(Value::as_str).filter(|s| !s.is_empty())
        .map(str::to_owned).ok_or_else(|| malformed("device init without device_id"))
}

/// The QR content is a credential: show it only to its owner, never log it.
#[derive(Clone, Debug, Serialize, serde::Deserialize, PartialEq)]
pub struct QrCode {
    pub url: String,
    pub ticket: String,
}

pub fn qr_gen(c: &Client, now: u64) -> HttpRequest { c.request("POST", QR_GEN, None, now) }
pub fn parse_qr_gen(http: u16, body: &Value) -> Result<QrCode, ApiError> {
    let d = api_data(http, body)?;
    let url = d.get("qrcode_jump_url").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| malformed("no qrcode_jump_url"))?;
    // Sending gen's older `token` field instead made the cloud reject every QR within seconds (uu-remote-linux #68).
    let ticket = d.get("status_query_ticket").or_else(|| d.get("token")).and_then(Value::as_str).filter(|s| !s.is_empty())
        .ok_or_else(|| malformed("no status ticket"))?;
    Ok(QrCode { url: url.into(), ticket: ticket.into() })
}

pub fn qr_status(c: &Client, qr: &QrCode, last_status: i64, now: u64) -> HttpRequest {
    c.request("POST", QR_STATUS, Some(&json!({"token": qr.ticket, "qrcode_jump_url": qr.url, "login_status": last_status})), now)
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum QrPoll {
    /// Poll again at once with `status` as the new last status.
    Wait { status: i64 },
    /// First report of "scanned, confirm on the phone"; poll again with status 2.
    Scanned,
    /// Call `qr_login` next.
    Confirmed,
    /// Generate a new QR after `delay_ms`.
    Refresh { delay_ms: u64 },
    /// Stop and let the user ask for a new QR.
    Failed { error: ApiError },
}

pub fn parse_qr_status(last_status: i64, http: u16, body: &Value) -> QrPoll {
    let data = match api_data(http, body) { Ok(d) => d, Err(error) => return QrPoll::Failed { error } };
    match data.get("status").and_then(Value::as_i64) {
        Some(1) => QrPoll::Wait { status: 1 },
        Some(2) if last_status != 2 => QrPoll::Scanned,
        Some(2) => QrPoll::Wait { status: 2 },
        Some(0) => QrPoll::Refresh { delay_ms: 350 },
        Some(3) => QrPoll::Refresh { delay_ms: 0 },
        Some(4) => QrPoll::Confirmed,
        _ => QrPoll::Failed { error: malformed("unknown QR status") },
    }
}

pub fn qr_login(c: &Client, qr: &QrCode, now: u64) -> HttpRequest {
    c.request("POST", QR_LOGIN, Some(&json!({"token": qr.ticket, "qrcode_jump_url": qr.url})), now)
}
pub fn parse_qr_login(http: u16, body: &Value) -> Result<Session, ApiError> {
    let d = api_data(http, body)?;
    let token = d.get("token").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| malformed("no token"))?;
    let user_id = d.get("user_id").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| malformed("no user_id"))?;
    let csrf = csrf_from_token(token).ok_or_else(|| malformed("token without csrf claim"))?;
    let nickname = d.get("nickname").and_then(Value::as_str).unwrap_or("").to_owned();
    Ok(Session { user_id: user_id.into(), token: token.into(), csrf, nickname })
}

/// The csrf value is the `csrf` claim of the JWT payload.
pub fn csrf_from_token(token: &str) -> Option<String> {
    use base64::Engine;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice::<Value>(&bytes).ok()?.get("csrf")?.as_str().map(str::to_owned)
}

/// SVG for the login QR (rendered locally; the URL never leaves the page).
pub fn qr_svg(content: &str) -> Result<String, String> {
    let code = qrcode::QrCode::new(content.as_bytes()).map_err(|e| e.to_string())?;
    Ok(code.render::<qrcode::render::svg::Color>().min_dimensions(224, 224).quiet_zone(true).build())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;

    fn client() -> Client {
        let u = "0f8fad5b-d9cb-469f-a165-70867728950e";
        Client::new(Identity::from_uuids(u, u, u).unwrap())
    }

    #[test]
    fn device_init_body_has_official_fields() {
        let info = DeviceInfo { name: "Chrome · macOS".into(), os: "macOS".into(), cpu: String::new(), screen: "1512x982".into(), memory_mb: 8192 };
        let r = device_init(&client(), &info, 1);
        let body: Value = serde_json::from_str(&r.body).unwrap();
        for k in ["name", "client_id", "system_id", "machine_guid", "os", "base_board", "cpu", "video", "mac", "memory", "screen"] {
            assert!(body.get(k).is_some(), "{k}");
        }
        assert_eq!(r.path, DEVICE_INIT);
        assert_eq!(parse_device_init(200, &json!({"code":0,"data":{"device_id":"d9"}})), Ok("d9".into()));
        assert!(parse_device_init(200, &json!({"code":0,"data":{}})).is_err());
    }

    #[test]
    fn qr_gen_prefers_status_query_ticket() {
        let qr = parse_qr_gen(200, &json!({"code":0,"data":{"qrcode_jump_url":"u","token":"old","status_query_ticket":"t"}})).unwrap();
        assert_eq!(qr, QrCode { url: "u".into(), ticket: "t".into() });
        let r = qr_gen(&client(), 1);
        assert_eq!(r.body, "");
    }

    #[test]
    fn status_poll_follows_official_policy() {
        let s = |n: i64| json!({"code":0,"data":{"status":n}});
        assert_eq!(parse_qr_status(1, 200, &s(1)), QrPoll::Wait { status: 1 });
        assert_eq!(parse_qr_status(1, 200, &s(2)), QrPoll::Scanned);
        assert_eq!(parse_qr_status(2, 200, &s(2)), QrPoll::Wait { status: 2 });
        assert_eq!(parse_qr_status(1, 200, &s(0)), QrPoll::Refresh { delay_ms: 350 });
        assert_eq!(parse_qr_status(1, 200, &s(3)), QrPoll::Refresh { delay_ms: 0 });
        assert_eq!(parse_qr_status(2, 200, &s(4)), QrPoll::Confirmed);
        assert_eq!(parse_qr_status(1, 400, &json!({"code":1190})), QrPoll::Failed { error: ApiError::QrExpired });
        let body: Value = serde_json::from_str(&qr_status(&client(), &QrCode { url: "u".into(), ticket: "t".into() }, 2, 1).body).unwrap();
        assert_eq!(body, json!({"token":"t","qrcode_jump_url":"u","login_status":2}));
    }

    #[test]
    fn login_extracts_csrf_from_jwt() {
        use base64::Engine;
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(br#"{"csrf":"c1","sub":"x"}"#);
        let token = format!("h.{payload}.s");
        let s = parse_qr_login(200, &json!({"code":0,"data":{"token":token,"user_id":"u1","nickname":"n"}})).unwrap();
        assert_eq!((s.user_id.as_str(), s.csrf.as_str(), s.nickname.as_str()), ("u1", "c1", "n"));
        assert!(parse_qr_login(200, &json!({"code":0,"data":{"token":"no-jwt","user_id":"u"}})).is_err());
    }

    #[test]
    fn qr_svg_renders() {
        assert!(qr_svg("https://example.invalid/q?x=1").unwrap().contains("<svg"));
    }
}
