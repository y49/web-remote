//! Browser bindings. Requests come back as `{method, path, headers: [[k, v]], body}`; the page
//! sends them through the relay and passes `(status, bodyText)` to the matching `parse*`.
//! Errors are `ApiError` objects (`{kind, ...}`).
use crate::{api, http::{malformed, ApiError}, login, Client, DeviceInfo, Identity, Session};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use wasm_bindgen::prelude::*;

fn to_js<T: Serialize>(value: &T) -> Result<JsValue, JsValue> {
    value.serialize(&serde_wasm_bindgen::Serializer::json_compatible()).map_err(|e| JsValue::from_str(&e.to_string()))
}
fn from_js<T: DeserializeOwned>(value: JsValue, what: &str) -> Result<T, JsValue> {
    serde_wasm_bindgen::from_value(value).map_err(|_| to_js(&malformed(what)).unwrap_or(JsValue::NULL))
}
fn err(e: ApiError) -> JsValue { to_js(&e).unwrap_or(JsValue::NULL) }
fn body(text: &str) -> Value { serde_json::from_str(text).unwrap_or(Value::Null) }
fn secs(now_ms: f64) -> u64 { (now_ms / 1000.0) as u64 }

/// New identity from three `crypto.randomUUID()` values.
#[wasm_bindgen(js_name = newIdentity)]
pub fn new_identity(client_id: &str, system_id: &str, machine_guid: &str) -> Result<JsValue, JsValue> {
    to_js(&Identity::from_uuids(client_id, system_id, machine_guid).map_err(|e| JsValue::from_str(&e))?)
}

#[wasm_bindgen]
pub struct WebClient { inner: Client }

#[wasm_bindgen]
impl WebClient {
    /// `session` may be null.
    #[wasm_bindgen(constructor)]
    pub fn new(identity: JsValue, session: JsValue) -> Result<WebClient, JsValue> {
        let mut inner = Client::new(from_js(identity, "identity")?);
        if !session.is_null() && !session.is_undefined() { inner.session = Some(from_js::<Session>(session, "session")?); }
        Ok(WebClient { inner })
    }
    /// Reported client version (`x-param-vn` / `x-param-vc`). The cloud rejects old controllers
    /// with code 2007, so this must track the official clients.
    #[wasm_bindgen(js_name = setVersion)]
    pub fn set_version(&mut self, name: &str, code: &str) { self.inner.version_name = name.into(); self.inner.version_code = code.into(); }
    #[wasm_bindgen(js_name = setDeviceId)]
    pub fn set_device_id(&mut self, device_id: &str) { self.inner.identity.device_id = device_id.into(); }
    #[wasm_bindgen(js_name = setSession)]
    pub fn set_session(&mut self, session: JsValue) -> Result<(), JsValue> {
        self.inner.session = if session.is_null() || session.is_undefined() { None } else { Some(from_js(session, "session")?) };
        Ok(())
    }
    pub fn identity(&self) -> Result<JsValue, JsValue> { to_js(&self.inner.identity) }

    #[wasm_bindgen(js_name = deviceInit)]
    pub fn device_init(&self, info: JsValue, now_ms: f64) -> Result<JsValue, JsValue> {
        let info: DeviceInfo = from_js(info, "device info")?;
        to_js(&login::device_init(&self.inner, &info, secs(now_ms)))
    }
    #[wasm_bindgen(js_name = qrGen)]
    pub fn qr_gen(&self, now_ms: f64) -> Result<JsValue, JsValue> { to_js(&login::qr_gen(&self.inner, secs(now_ms))) }
    #[wasm_bindgen(js_name = qrStatus)]
    pub fn qr_status(&self, qr: JsValue, last_status: i32, now_ms: f64) -> Result<JsValue, JsValue> {
        let qr: login::QrCode = from_js(qr, "qr")?;
        to_js(&login::qr_status(&self.inner, &qr, last_status.into(), secs(now_ms)))
    }
    #[wasm_bindgen(js_name = qrLogin)]
    pub fn qr_login(&self, qr: JsValue, now_ms: f64) -> Result<JsValue, JsValue> {
        let qr: login::QrCode = from_js(qr, "qr")?;
        to_js(&login::qr_login(&self.inner, &qr, secs(now_ms)))
    }
    #[wasm_bindgen(js_name = deviceList)]
    pub fn device_list(&self, now_ms: f64) -> Result<JsValue, JsValue> { to_js(&api::device_list(&self.inner, secs(now_ms))) }
}

#[wasm_bindgen(js_name = parseDeviceInit)]
pub fn parse_device_init(status: u16, text: &str) -> Result<String, JsValue> { login::parse_device_init(status, &body(text)).map_err(err) }
#[wasm_bindgen(js_name = parseQrGen)]
pub fn parse_qr_gen(status: u16, text: &str) -> Result<JsValue, JsValue> { to_js(&login::parse_qr_gen(status, &body(text)).map_err(err)?) }
/// `{action: "wait"|"scanned"|"confirmed"|"refresh"|"failed", ...}`
#[wasm_bindgen(js_name = parseQrStatus)]
pub fn parse_qr_status(last_status: i32, status: u16, text: &str) -> Result<JsValue, JsValue> { to_js(&login::parse_qr_status(last_status.into(), status, &body(text))) }
#[wasm_bindgen(js_name = parseQrLogin)]
pub fn parse_qr_login(status: u16, text: &str) -> Result<JsValue, JsValue> { to_js(&login::parse_qr_login(status, &body(text)).map_err(err)?) }
#[wasm_bindgen(js_name = parseDeviceList)]
pub fn parse_device_list(status: u16, text: &str) -> Result<JsValue, JsValue> { to_js(&api::parse_device_list(status, &body(text)).map_err(err)?) }
#[wasm_bindgen(js_name = qrSvg)]
pub fn qr_svg(content: &str) -> Result<String, JsValue> { login::qr_svg(content).map_err(|e| JsValue::from_str(&e)) }

// ---- M2: room, signaling, CONTROL, input ----

#[wasm_bindgen]
impl WebClient {
    /// Room join request for a device id; `parseJoin` the reply.
    pub fn join(&self, device: &str, force: bool, now_ms: f64) -> Result<JsValue, JsValue> {
        to_js(&crate::session::join(&self.inner, device, force, secs(now_ms)).map_err(err)?)
    }
    /// Signed GET of an arbitrary API path (development: exploring endpoints).
    #[wasm_bindgen(js_name = signedGet)]
    pub fn signed_get(&self, path: &str, now_ms: f64) -> Result<JsValue, JsValue> {
        if !path.starts_with("/api/") { return Err(JsValue::from_str("path must start with /api/")) }
        to_js(&self.inner.request("GET", path, None, secs(now_ms)))
    }
    /// Account entitlements request; `parseEntitlements` the reply and pass it to `SignalSession`.
    pub fn entitlements(&self, now_ms: f64) -> Result<JsValue, JsValue> { to_js(&crate::session::entitlements(&self.inner, secs(now_ms))) }
    #[wasm_bindgen(js_name = deviceId)]
    pub fn device_id(&self) -> String { self.inner.identity.device_id.clone() }
}
#[wasm_bindgen(js_name = parseEntitlements)]
pub fn parse_entitlements(status: u16, text: &str) -> Result<String, JsValue> { crate::session::parse_entitlements(status, &body(text)).map_err(err) }
#[wasm_bindgen(js_name = parseJoin)]
pub fn parse_join(status: u16, text: &str) -> Result<JsValue, JsValue> { to_js(&crate::session::parse_join(status, &body(text)).map_err(err)?) }
#[wasm_bindgen(js_name = joinRetryable)]
pub fn join_retryable(error: JsValue) -> bool {
    from_js::<RetryProbe>(error, "error").is_ok_and(|p| p.kind == "api" && crate::session::join_retryable(&ApiError::Api { http: 0, code: p.code, msg: String::new() }))
}
#[derive(serde::Deserialize)]
struct RetryProbe { kind: String, #[serde(default)] code: i64 }
#[wasm_bindgen(js_name = signalUrl)]
pub fn signal_url(base: &str) -> String { crate::signal::socket_url(base) }

/// One desktop session's signaling: feed WebSocket frames in, send what comes out.
#[wasm_bindgen]
pub struct SignalSession { signal: crate::signal::Signal, app: String, device_id: String, ack_id: Option<u64>, route: Option<crate::session::Route>, entitlements: Option<String>, now: u64 }

#[wasm_bindgen]
impl SignalSession {
    /// `app_control_id`: a fresh `crypto.randomUUID()`; `device_id`: this browser's device.
    #[wasm_bindgen(constructor)]
    /// `entitlements`: `parseEntitlements` result (or null); `now_ms`: connect time.
    pub fn new(app_control_id: &str, device_id: &str, entitlements: Option<String>, now_ms: f64) -> SignalSession {
        SignalSession { signal: crate::signal::Signal::new(true), app: app_control_id.into(), device_id: device_id.into(), ack_id: None, route: None, entitlements, now: secs(now_ms) }
    }
    /// Outputs: `{out: "send_text"|"send_binary"|"connected"|"ack"|"event"|"closed", ...}`.
    #[wasm_bindgen(js_name = onText)]
    pub fn on_text(&mut self, text: &str) -> Result<JsValue, JsValue> { to_js(&self.signal.on_text(text)) }
    #[wasm_bindgen(js_name = onBinary)]
    pub fn on_binary(&mut self, data: &[u8]) -> Result<JsValue, JsValue> { to_js(&self.signal.on_binary(data)) }
    /// Frames to send after `connected`.
    pub fn control(&mut self) -> Result<JsValue, JsValue> {
        let (id, out) = self.signal.control(&crate::session::control_header(&self.app), &crate::session::connect_options_with(&self.device_id, true, self.entitlements.as_deref(), self.now));
        self.ack_id = Some(id);
        to_js(&out)
    }
    /// For an `ack` output: `{ice_servers, force_relay, route}` when it answers our control, else null.
    pub fn accept(&mut self, id: f64, value: JsValue) -> Result<JsValue, JsValue> {
        if self.ack_id != Some(id as u64) { return Ok(JsValue::NULL) }
        let value: Value = from_js(value, "ack")?;
        let accepted = crate::session::parse_control_ack(&self.app, &value).map_err(err)?;
        self.route = Some(accepted.route.clone());
        to_js(&accepted)
    }
    /// Text frame carrying our offer.
    pub fn offer(&self, sdp: &str) -> Result<String, JsValue> { Ok(self.soac(&crate::session::offer(self.route()?, sdp))) }
    /// Text frame carrying one `RTCIceCandidate.toJSON()`.
    pub fn candidate(&self, candidate: JsValue) -> Result<String, JsValue> {
        let c: Value = from_js(candidate, "candidate")?;
        Ok(self.soac(&crate::session::candidate(self.route()?, &c)))
    }
    /// For an `event` output: `{type: "answer"|"candidate"|"released"|"ignored", ...}`.
    pub fn remote(&self, event: JsValue) -> Result<JsValue, JsValue> {
        let e: Value = from_js(event, "event")?;
        to_js(&crate::session::remote_event(self.route()?, &e).map_err(err)?)
    }
    fn route(&self) -> Result<&crate::session::Route, JsValue> { self.route.as_ref().ok_or_else(|| JsValue::from_str("no accepted session")) }
    fn soac(&self, v: &Value) -> String { match self.signal.soac(v) { crate::signal::Output::SendText { text } => text, _ => String::new() } }
}

/// CONTROL channel and input state for one desktop session.
#[wasm_bindgen]
pub struct Controller { input: crate::input::Input }

#[wasm_bindgen]
impl Controller {
    #[wasm_bindgen(constructor)]
    pub fn new(mac: bool) -> Controller { Controller { input: crate::input::Input::new(mac) } }
    #[wasm_bindgen(js_name = setCtrlAsCmd)]
    pub fn set_ctrl_as_cmd(&mut self, on: bool) { self.input.ctrl_as_cmd = on }
    /// Each input method returns the JSON text to send on CONTROL (as UTF-8 bytes), or undefined.
    pub fn key(&mut self, code: &str, down: bool) -> Option<String> { self.input.key(code, down).map(|v| v.to_string()) }
    #[wasm_bindgen(js_name = keyRepeat)]
    pub fn key_repeat(&mut self, code: &str) -> Option<String> { self.input.key_repeat(code).map(|v| v.to_string()) }
    pub fn button(&mut self, button: i16, down: bool) -> Option<String> { self.input.button(button, down).map(|v| v.to_string()) }
    pub fn motion(&self, x: f64, y: f64) -> Option<String> { self.input.motion(x, y).map(|v| v.to_string()) }
    pub fn wheel(&mut self, dx: f64, dy: f64, mode: u32) -> Option<String> { self.input.wheel(dx, dy, mode).map(|v| v.to_string()) }
    #[wasm_bindgen(js_name = releaseAll)]
    pub fn release_all(&mut self) -> Vec<String> { self.input.release_all().into_iter().map(|v| v.to_string()).collect() }
    pub fn heartbeat() -> String { crate::input::Input::heartbeat().to_string() }
    #[wasm_bindgen(js_name = keysHeld)]
    pub fn keys_held(&self) -> bool { self.input.keys_held() }
    /// Send when CONTROL opens, first this…
    #[wasm_bindgen(js_name = echoRequest)]
    pub fn echo_request() -> Vec<u8> { crate::control::echo_request(true) }
    /// …then this (RPC 15: without it the host may send no keyframe).
    #[wasm_bindgen(js_name = videoTrackRequest)]
    pub fn video_track_request() -> Vec<u8> { crate::control::request_video_track() }
    /// `{kind: "echo_request"|"ready"|"cursor"|"chroma"|"other", ...}`
    pub fn incoming(data: &[u8]) -> Result<JsValue, JsValue> { to_js(&crate::control::incoming(data, true)) }
    /// `text_input` (committed IME text). Verified on official Windows hosts; Mac host: being tested.
    #[wasm_bindgen(js_name = textInput)]
    pub fn text_input(text: &str) -> String { serde_json::json!({"action": "text_input", "content": text}).to_string() }
    /// RPC 15 with flat [field, value, …] pairs (multi-screen experiment).
    #[wasm_bindgen(js_name = videoTrackRequestWith)]
    pub fn video_track_request_with(seq: f64, fields: Vec<u32>) -> Vec<u8> {
        let pairs: Vec<(u32, u64)> = fields.chunks_exact(2).map(|p| (p[0], u64::from(p[1]))).collect();
        crate::control::request_video_track_with(seq as u64, &pairs)
    }
    /// Switch screen: both forms the hosts accept (capture-setting field 4, SimpleAction 8).
    #[wasm_bindgen(js_name = selectScreen)]
    pub fn select_screen(seq: f64, id: u32) -> Vec<u8> { crate::control::select_screen(seq as u64, id.into()) }
    #[wasm_bindgen(js_name = selectScreenAction)]
    pub fn select_screen_action(seq: f64, id: u32) -> Vec<u8> { crate::control::select_screen_action(seq as u64, id.into()) }
    /// Official opening messages as [channel index, bytes] pairs (see control.rs).
    #[wasm_bindgen(js_name = officialOpening)]
    pub fn official_opening() -> Result<JsValue, JsValue> { to_js(&crate::control::official_opening(true)) }
    /// Messages the official viewer sends on TEXT after connecting (see control.rs).
    #[wasm_bindgen(js_name = viewerSettings)]
    pub fn viewer_settings() -> Result<JsValue, JsValue> { to_js(&crate::control::viewer_settings()) }
    #[wasm_bindgen(js_name = captureSetting)]
    pub fn capture_setting(seq: f64, fields: Vec<u32>) -> Vec<u8> {
        let pairs: Vec<(u32, u64)> = fields.chunks_exact(2).map(|p| (p[0], u64::from(p[1]))).collect();
        crate::control::capture_setting(seq as u64, &pairs)
    }
    /// Debug: nested protobuf field view.
    pub fn dump(data: &[u8]) -> String { crate::wire::dump(data, 5) }
    #[wasm_bindgen(js_name = channelLabels)]
    pub fn channel_labels() -> Vec<String> { crate::control::CHANNELS.iter().map(|s| s.to_string()).collect() }
}

/// Text clipboard for one session. `seed`: random u32 for transfer keys.
#[wasm_bindgen]
pub struct ClipboardSync { inner: crate::clipboard::Clipboard }

#[wasm_bindgen]
impl ClipboardSync {
    #[wasm_bindgen(constructor)]
    pub fn new(target_mac: bool, seed: u32) -> ClipboardSync { ClipboardSync { inner: crate::clipboard::Clipboard::new(target_mac, seed) } }
    /// Local copy → `[Uint8Array…]` to send on the TEXT channel (empty when unchanged).
    pub fn local(&mut self, text: &str) -> Result<JsValue, JsValue> {
        to_js(&self.inner.local(text).map_err(JsValue::from_str)?)
    }
    /// Message from CONTROL or TEXT → `{replies: number[][], text?: string}`.
    pub fn receive(&mut self, data: &[u8]) -> Result<JsValue, JsValue> {
        let r = self.inner.receive(data).map_err(JsValue::from_str)?;
        to_js(&serde_json::json!({"replies": r.replies, "text": r.text}))
    }
}
