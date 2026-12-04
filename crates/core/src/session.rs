//! Desktop session setup (uu-remote-linux `src/viewer/{api,session,rtc,wire}.rs`, verified live
//! against the official Mac host from a browser on 2026-11-23):
//! join room → signaling `control` (ConnectOptions attachment) → ack {iceServers, ice_id, client_id}
//! → browser offer via `soac` → answer / candidates via `soac`.
use crate::http::{api_data, malformed, ApiError, Client, HttpRequest};
use crate::wire::{bytes, int};
use base64::Engine;
use serde::Serialize;
use serde_json::{json, Value};

/// What we advertise: the official Mac viewer's request (uuremote-viewer DEFAULT_SHAPE) limited to
/// H.264 4:2:0, which every browser decodes in hardware.
/// ConnectOptions field 12, kept in step with the reported header version (http.rs); the official
/// viewer sends the full four-part version.
const CLIENT_VERSION: &str = crate::http::DEFAULT_VERSION_NAME;
const PLATFORM: u64 = 3;
/// Requested stream box. A host scales a newly selected screen to fit this box (observed: a
/// 3024×1964 screen arrived as 1662×1080 with 1920×1080 here), so it matches the decoder limit.
const WIDTH: u64 = 3840;
const HEIGHT: u64 = 2160;
const FPS: u64 = 60;
const DECODER: [u64; 5] = [60, 1, 3840, 2160, 1]; // fps, codec H.264, width, height, chroma 4:2:0
/// FeatureFlag {field, version}; 8 = clipboard, added only when the page can do clipboard. The set the
/// official Windows viewer declares (trace 2026-11-26): with the older uuremote-viewer set
/// (2=2, 3=1, no 5/10/11) the official Mac host never started clipboard sync.
const FEATURES: [(u32, u64); 10] = [(1, 6), (2, 3), (3, 3), (4, 2), (5, 1), (6, 2), (7, 2), (9, 1), (10, 1), (11, 1)];

pub fn join(c: &Client, device: &str, force: bool, now: u64) -> Result<HttpRequest, ApiError> {
    if device.is_empty() || device == "." || device == ".." { return Err(malformed("device id")) }
    let segment: String = device.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    Ok(c.request("POST", &format!("/api/v1/room/join/by_device/{segment}"), Some(&json!({"force_join": force})), now))
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Room {
    /// Room credential for X-NRD-AUTH: never log it.
    pub token: String,
    pub signaling: Vec<String>,
    pub connect_timeout_ms: u64,
    /// 1 Windows / Linux host, 4 Mac (None: look it up in the device list).
    pub platform: Option<i64>,
}

/// Codes worth retrying after 3 s (up to 5 times), as uuremote-viewer does. 2002 = already controlled.
pub fn join_retryable(e: &ApiError) -> bool {
    matches!(e, ApiError::Api { code, .. } if ![-1, 2002, 2006, 2007, 4042].contains(code))
}

pub fn parse_join(http: u16, body: &Value) -> Result<Room, ApiError> {
    let d = api_data(http, body).map_err(|e| match e {
        // Join errors are user-facing ("device offline", ...) and carry no credentials.
        ApiError::Api { http, code, .. } => ApiError::Api { http, code, msg: server_msg(body) },
        e => e,
    })?;
    let token = d.get("token").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| malformed("room without token"))?;
    let signaling: Vec<String> = d.get("signaling_list").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    if signaling.is_empty() { return Err(malformed("room without signaling")) }
    Ok(Room {
        token: token.into(), signaling,
        connect_timeout_ms: d.get("ws_connect_timeout_ms").and_then(Value::as_u64).filter(|v| *v > 0).unwrap_or(12_000),
        platform: d.get("publisher_platform").and_then(Value::as_i64),
    })
}

fn server_msg(body: &Value) -> String {
    body.get("msg").and_then(Value::as_str).unwrap_or("").chars().filter(|c| !c.is_control()).take(120).collect()
}

/// Account entitlements as the official viewer passes them (trace 2026-11-26): ConnectOptions field 13
/// is `{"features": …}` from GET /api/v1/member/entitlements, verbatim, and field 14 the connect time
/// (Unix seconds). The host gates features on it (without it the official Mac host never started
/// clipboard sync). Passed through unchanged: never edited or invented.
pub const ENTITLEMENTS: &str = "/api/v1/member/entitlements";
pub fn entitlements(c: &Client, now: u64) -> HttpRequest { c.request("GET", ENTITLEMENTS, None, now) }
pub fn parse_entitlements(http: u16, body: &Value) -> Result<String, ApiError> {
    let features = api_data(http, body)?.get("features").filter(|f| f.is_object()).ok_or_else(|| malformed("entitlements without features"))?;
    Ok(json!({ "features": features }).to_string())
}

/// ConnectOptions for a desktop connection (capture_type 1), field layout as the official viewer sends it.
pub fn connect_options(device_id: &str, clipboard: bool) -> Vec<u8> { connect_options_with(device_id, clipboard, None, 0) }
pub fn connect_options_with(device_id: &str, clipboard: bool, entitlements: Option<&str>, now: u64) -> Vec<u8> {
    let mut size = Vec::new(); int(1, WIDTH, &mut size); int(2, HEIGHT, &mut size);
    let mut params = Vec::new();
    int(1, 2, &mut params); int(2, 4, &mut params); int(4, 2, &mut params);
    bytes(5, &size, &mut params); bytes(6, &[], &mut params);
    int(7, 1, &mut params); int(9, 1, &mut params); int(11, FPS, &mut params);
    let mut out = Vec::new();
    int(1, 1, &mut out);
    int(2, u64::MAX, &mut out);
    bytes(3, &params, &mut out);
    let mut cap = Vec::new();
    for (f, v) in (1..).zip(DECODER) { int(f, v, &mut cap) }
    bytes(4, &cap, &mut out);
    let mut mode = Vec::new(); int(1, WIDTH, &mut mode); int(2, HEIGHT, &mut mode); int(3, FPS, &mut mode);
    bytes(6, &mode, &mut out);
    bytes(7, &size, &mut out);
    int(8, PLATFORM, &mut out);
    bytes(9, device_id.as_bytes(), &mut out);
    int(10, 1, &mut out);
    bytes(11, &feature_flags(clipboard), &mut out);
    bytes(12, CLIENT_VERSION.as_bytes(), &mut out);
    if let Some(e) = entitlements { bytes(13, e.as_bytes(), &mut out); int(14, now, &mut out); }
    out
}

pub fn feature_flags(clipboard: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for (f, v) in FEATURES {
        if f == 9 && clipboard { int(8, 3, &mut out) } // official order: …7, 8, 9…
        int(f, v, &mut out)
    }
    out
}

/// Header of the `control` event. Official Control::SerializeSioMsg sends only these three keys;
/// the cloud assigns the session ice_id in the ack.
pub fn control_header(app_control_id: &str) -> Value {
    let streamer = json!({"control_id": app_control_id, "device_capability": {
        "display_info": [{"id": 1, "fps": FPS, "type": 0, "hdr": 0}], "ice_id": "",
        "video_codec_capability": [{"video_codec": 1, "chroma_sampling": 1, "codec_impl": 34, "bit_depth": 8, "width": 3840, "height": 2160}],
    }});
    json!({"app_control_id": app_control_id, "app_data": {"_placeholder": true, "num": 0}, "streamer_data": streamer.to_string()})
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Route { pub app_control_id: String, pub ice_id: String, pub client_id: String }

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Accepted {
    pub route: Route,
    /// RTCIceServer list for the browser (contains TURN credentials: page only, never logged).
    pub ice_servers: Vec<Value>,
    pub force_relay: bool,
}

/// The `control` ack: `[["success", {...}]]` or `["success", {...}]`.
pub fn parse_control_ack(app_control_id: &str, ack: &Value) -> Result<Accepted, ApiError> {
    let a = match ack.as_array() { Some(a) if a.len() == 1 && a[0].is_array() => a[0].as_array(), a => a }.ok_or_else(|| malformed("control ack"))?;
    // Refusals come as ["fail", {"code": 900006, "msg": "international_connect_denied"}]. The message is
    // kept only when it is a plain identifier (never free text that could echo anything sensitive).
    if a.len() == 2 && a[0].as_str() == Some("fail") {
        let code = a[1].get("code").and_then(Value::as_i64).unwrap_or(-1);
        let msg = a[1].get("msg").and_then(Value::as_str).filter(|m| m.len() <= 64 && m.chars().all(|c| c.is_ascii_lowercase() || c == '_')).unwrap_or("");
        return Err(ApiError::Api { http: 200, code, msg: msg.into() });
    }
    if a.len() != 2 || a[0].as_str() != Some("success") || !a[1].is_object() { return Err(malformed("control refused")) }
    let r = &a[1];
    if r.get("app_control_id").and_then(Value::as_str).is_some_and(|v| v != app_control_id) { return Err(malformed("ack for another session")) }
    let client_id = r.get("client_id").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| malformed("ack without client_id"))?;
    let ice_id = r.get("ice_id").and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= 128).ok_or_else(|| malformed("ack without ice_id"))?;
    let mut ice_servers = Vec::new();
    for s in r.get("iceServers").and_then(Value::as_array).into_iter().flatten() {
        let urls: Vec<&str> = match s.get("urls") { Some(Value::String(u)) => vec![u.as_str()], Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(), _ => vec![] };
        let urls: Vec<&str> = urls.into_iter().filter(|u| ["stun:", "stuns:", "turn:", "turns:"].iter().any(|p| u.starts_with(p))).collect();
        if urls.is_empty() { continue }
        let mut server = json!({"urls": urls});
        for k in ["username", "credential"] { if let Some(v) = s.get(k).and_then(Value::as_str) { server[k] = json!(v) } }
        ice_servers.push(server);
    }
    Ok(Accepted {
        route: Route { app_control_id: app_control_id.into(), ice_id: ice_id.into(), client_id: client_id.into() },
        ice_servers, force_relay: r.get("force_relay").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// `soac` payload for the browser's offer. The official Mac viewer's offer carries a bare
/// session-level `a=x-uuremote-quic`.
pub fn offer(route: &Route, sdp: &str) -> Value {
    let mut sdp = sdp.to_owned();
    if !sdp.contains("a=x-uuremote-quic") { if let Some(i) = sdp.find("a=group:BUNDLE") { sdp.insert_str(i, "a=x-uuremote-quic\r\n") } }
    json!({"client_id": route.client_id, "data": {"type": "offer", "sdp": sdp, "ice_id": route.ice_id, "app_control_id": route.app_control_id, "ice_network_type": 3}})
}

/// `soac` payload for a browser `RTCIceCandidate.toJSON()`.
pub fn candidate(route: &Route, candidate: &Value) -> Value {
    json!({"client_id": route.client_id, "data": {"type": "candidate", "candidate": candidate, "ice_id": route.ice_id, "app_control_id": route.app_control_id}})
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Remote {
    Answer { sdp: String },
    /// RTCIceCandidateInit
    Candidate { candidate: Value },
    /// The host or cloud ended this session.
    Released { reason: String },
    /// Not for this session, or not relevant.
    Ignored,
}

/// Interpret a signaling event `["soac", {...}]` / `["released", {...}]` for this session.
pub fn remote_event(route: &Route, event: &Value) -> Result<Remote, ApiError> {
    let name = event.get(0).and_then(Value::as_str).unwrap_or("");
    let body = event.get(1).unwrap_or(&Value::Null);
    let data = body.get("data").unwrap_or(body);
    let other = |v: Option<&Value>, mine: &str| v.and_then(Value::as_str).is_some_and(|v| v != mine);
    if other(data.get("ice_id"), &route.ice_id) || other(data.get("app_control_id"), &route.app_control_id) || other(body.get("client_id"), &route.client_id) {
        return Ok(Remote::Ignored);
    }
    Ok(match (name, data.get("type").and_then(Value::as_str)) {
        ("soac", Some("answer")) => Remote::Answer { sdp: answer_sdp(data)? },
        ("soac", Some("candidate")) => Remote::Candidate { candidate: normalize_candidate(data) },
        // Only when the event names this session: a leave without ids (or for the previous session,
        // still being torn down while we reconnect) must not end a new one (observed reconnect loop).
        ("released" | "left" | "leave", _) if names_us(route, body, data) => Remote::Released { reason: name.into() },
        _ => Remote::Ignored,
    })
}

/// At least one identifier present and equal to ours (mismatches were already filtered out).
fn names_us(route: &Route, body: &Value, data: &Value) -> bool {
    let is = |v: Option<&Value>, mine: &str| v.and_then(Value::as_str) == Some(mine);
    is(data.get("ice_id"), &route.ice_id) || is(data.get("app_control_id"), &route.app_control_id) || is(body.get("client_id"), &route.client_id)
}

fn answer_sdp(data: &Value) -> Result<String, ApiError> {
    if let Some(s) = data.get("sdp").and_then(Value::as_str) { return Ok(s.into()) }
    let s = data.get("gzip_sdp").and_then(Value::as_str).ok_or_else(|| malformed("answer without sdp"))?;
    let gz = base64::engine::general_purpose::STANDARD.decode(s).map_err(|_| malformed("answer gzip_sdp base64"))?;
    use std::io::Read;
    let mut sdp = String::new();
    flate2::read::GzDecoder::new(gz.as_slice()).take(1 << 20).read_to_string(&mut sdp).map_err(|_| malformed("answer gzip_sdp"))?;
    Ok(sdp)
}

fn normalize_candidate(data: &Value) -> Value {
    match data.get("candidate") {
        Some(Value::String(s)) => json!({"candidate": s, "sdpMid": data.get("sdp_mid").or(data.get("sdpMid")), "sdpMLineIndex": data.get("sdp_mline_index").or(data.get("sdpMLineIndex"))}),
        Some(Value::Object(o)) => {
            let mut o = o.clone();
            if let Some(v) = o.remove("sdp_mid") { o.entry("sdpMid").or_insert(v); }
            if let Some(v) = o.remove("sdp_mline_index") { o.entry("sdpMLineIndex").or_insert(v); }
            Value::Object(o)
        }
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{decode, Value as W};

    fn route() -> Route { Route { app_control_id: "app".into(), ice_id: "ice".into(), client_id: "cli".into() } }

    #[test]
    fn join_request_and_parse() {
        let u = "0f8fad5b-d9cb-469f-a165-70867728950e";
        let c = Client::new(crate::Identity::from_uuids(u, u, u).unwrap());
        assert_eq!(join(&c, "a/b?c", false, 1).unwrap().path, "/api/v1/room/join/by_device/a%2Fb%3Fc");
        assert!(join(&c, "..", false, 1).is_err());
        let ok = json!({"code":0,"msg":"ok","data":{"token":"t","signaling_list":["wss://s.nie.163.com"],"publisher_platform":4}});
        assert_eq!(parse_join(200, &ok).unwrap(), Room { token: "t".into(), signaling: vec!["wss://s.nie.163.com".into()], connect_timeout_ms: 12_000, platform: Some(4) });
        let busy = parse_join(400, &json!({"code":2002,"msg":"正在被控制\n","data":{}})).unwrap_err();
        assert_eq!(busy, ApiError::Api { http: 400, code: 2002, msg: "正在被控制".into() });
        assert!(!join_retryable(&busy));
        assert!(join_retryable(&ApiError::Api { http: 500, code: 5000, msg: String::new() }));
    }

    #[test]
    fn connect_options_field_layout_matches_uuremote_viewer() {
        let b = connect_options("dev", false);
        let numbers: Vec<u32> = decode(&b).unwrap().iter().map(|f| f.number).collect();
        assert_eq!(numbers, vec![1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12]);
        assert!(decode(&b).unwrap().iter().any(|f| f.number == 2 && f.value == W::Varint(u64::MAX)));
        let cap = crate::wire::blob(&b, 4).unwrap();
        assert_eq!(decode(cap).unwrap().len(), 5);
        assert!(!crate::wire::has(&feature_flags(false), 8));
        assert_eq!(crate::wire::uint(&feature_flags(true), 8), 3);
    }

    #[test]
    fn entitlements_pass_through_into_field_13() {
        let body = json!({"code":0,"data":{"version":1,"features":{"multi_window":{"periods":[{"grant_type":0}]}},"checkpoint_at":1}});
        let e = parse_entitlements(200, &body).unwrap();
        assert_eq!(e, r#"{"features":{"multi_window":{"periods":[{"grant_type":0}]}}}"#);
        let b = connect_options_with("d", true, Some(&e), 1795685814);
        assert_eq!(crate::wire::blob(&b, 13), Some(e.as_bytes()));
        assert_eq!(crate::wire::uint(&b, 14), 1795685814);
        assert!(!crate::wire::has(&connect_options("d", true), 13));
        assert!(parse_entitlements(200, &json!({"code":0,"data":{}})).is_err());
    }

    #[test]
    fn control_header_shape() {
        let h = control_header("app");
        let streamer: Value = serde_json::from_str(h["streamer_data"].as_str().unwrap()).unwrap();
        assert_eq!(streamer["control_id"], "app");
        assert_eq!(h["app_data"], json!({"_placeholder": true, "num": 0}));
    }

    #[test]
    fn ack_parsing_filters_ice_servers() {
        let ack = json!([["success", {"app_control_id":"app","client_id":"cli","ice_id":"ice","force_relay":true,
            "iceServers":[{"urls":"turn:t.example:3478","username":"u","credential":"p"},{"urls":["http://bad"]},{"urls":["stun:s:1","x:y"]}]}]]);
        let a = parse_control_ack("app", &ack).unwrap();
        assert_eq!(a.route, route());
        assert!(a.force_relay);
        assert_eq!(a.ice_servers, vec![json!({"urls":["turn:t.example:3478"],"username":"u","credential":"p"}), json!({"urls":["stun:s:1"]})]);
        assert!(parse_control_ack("other", &ack).is_err());
        assert!(parse_control_ack("app", &json!(["fail", {}])).is_err());
    }

    #[test]
    fn offer_gets_quic_marker_once() {
        let v = offer(&route(), "v=0\r\na=group:BUNDLE 0\r\n");
        let sdp = v["data"]["sdp"].as_str().unwrap();
        assert_eq!(sdp, "v=0\r\na=x-uuremote-quic\r\na=group:BUNDLE 0\r\n");
        assert_eq!(offer(&route(), sdp)["data"]["sdp"].as_str().unwrap(), sdp);
        assert_eq!(v["data"]["ice_network_type"], 3);
    }

    #[test]
    fn remote_events() {
        let r = route();
        assert_eq!(remote_event(&r, &json!(["soac", {"client_id":"cli","data":{"type":"answer","sdp":"x","ice_id":"ice"}}])).unwrap(), Remote::Answer { sdp: "x".into() });
        assert_eq!(remote_event(&r, &json!(["soac", {"data":{"type":"answer","sdp":"x","ice_id":"other"}}])).unwrap(), Remote::Ignored);
        assert_eq!(remote_event(&r, &json!(["soac", {"data":{"type":"candidate","candidate":"candidate:1","sdp_mid":"0","sdp_mline_index":0}}])).unwrap(),
            Remote::Candidate { candidate: json!({"candidate":"candidate:1","sdpMid":"0","sdpMLineIndex":0}) });
        assert_eq!(remote_event(&r, &json!(["released", {"client_id":"cli"}])).unwrap(), Remote::Released { reason: "released".into() });
        assert_eq!(remote_event(&r, &json!(["left", {"data":{"ice_id":"ice"}}])).unwrap(), Remote::Released { reason: "left".into() });
        assert_eq!(remote_event(&r, &json!(["left", {}])).unwrap(), Remote::Ignored, "no ids: not ours");
        assert_eq!(remote_event(&r, &json!(["left", {"client_id":"other"}])).unwrap(), Remote::Ignored);
        // gzip_sdp, as the official host sends its answer (binary attachment → base64 by signal.rs).
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(b"v=0 answer").unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(gz.finish().unwrap());
        assert_eq!(remote_event(&r, &json!(["soac", {"data":{"type":"answer","gzip_sdp":b64}}])).unwrap(), Remote::Answer { sdp: "v=0 answer".into() });
    }
    #[test]
    fn control_refusal_keeps_code_and_identifier_message() {
        let e = parse_control_ack("a", &json!([["fail", {"code": 900006, "msg": "international_connect_denied"}]])).unwrap_err();
        assert_eq!(e, ApiError::Api { http: 200, code: 900006, msg: "international_connect_denied".into() });
        let e = parse_control_ack("a", &json!(["fail", {"code": 1, "msg": "token abc123 is bad"}])).unwrap_err();
        assert_eq!(e, ApiError::Api { http: 200, code: 1, msg: String::new() });
    }

}

#[cfg(test)]
mod size_check {
    #[test]
    fn requested_box_is_4k() {
        let b = super::connect_options("d", false);
        let size = crate::wire::blob(&b, 7).unwrap();
        assert_eq!((crate::wire::uint(size, 1), crate::wire::uint(size, 2)), (3840, 2160));
        let mode = crate::wire::blob(&b, 6).unwrap();
        assert_eq!(crate::wire::uint(mode, 1), 3840);
    }
}
