//! Engine.IO v4 / Socket.IO framing for the room signaling (uu-remote-linux `src/viewer/signal.rs`).
//! Sans-IO: feed received frames in, get frames to send and decoded packets out.
//!
//! Text frames: `0{..}` open, `2`/`3` ping/pong, `40` connected, `41` closed,
//! `42[..]` event, `43N[..]` ack, `45K-[..]` / `46K-N[..]` binary event / ack followed by K
//! binary attachment frames. Attachments replace `{"_placeholder":true,"num":i}` as base64.
use base64::Engine;
use serde::Serialize;
use serde_json::{json, Value};

const MAX_ATTACHMENTS: usize = 8;
const MAX_ATTACHMENT: usize = 4 << 20;

/// `wss://host/socket.io/?transport=websocket&EIO=4` for a signaling base URL from the room join.
pub fn socket_url(base: &str) -> String { format!("{}/socket.io/?transport=websocket&EIO=4", base.trim_end_matches('/')) }

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "out", rename_all = "snake_case")]
pub enum Output {
    SendText { text: String },
    SendBinary { data: Vec<u8> },
    /// Socket.IO namespace connected: `control` may be sent now.
    Connected,
    Ack { id: u64, value: Value },
    Event { value: Value },
    Closed { reason: String },
}

#[derive(Default)]
pub struct Signal {
    opened: bool,
    connected: bool,
    next_ack: u64,
    legacy_prefix: bool,
    /// Binary packet waiting for attachments: (is_ack, ack id, body, attachments so far, expected).
    partial: Option<(bool, u64, Value, Vec<String>, usize)>,
}

impl Signal {
    /// `legacy_prefix`: prefix outgoing attachments with 0x04 as the official SDK does (uuremote-viewer "legacy").
    pub fn new(legacy_prefix: bool) -> Self { Self { next_ack: 10, legacy_prefix, ..Default::default() } }
    pub fn is_connected(&self) -> bool { self.connected }

    pub fn on_text(&mut self, t: &str) -> Vec<Output> {
        let closed = |r: &str| vec![Output::Closed { reason: r.into() }];
        if self.partial.is_some() && !t.starts_with('2') { self.partial = None; return closed("text frame inside binary packet") }
        if let Some(rest) = t.strip_prefix('0').filter(|_| !self.opened) {
            if serde_json::from_str::<Value>(rest).is_err() { return closed("invalid open packet") }
            self.opened = true;
            return vec![Output::SendText { text: "40".into() }];
        }
        if let Some(rest) = t.strip_prefix('2') { return vec![Output::SendText { text: format!("3{rest}") }] }
        if t == "41" || t == "1" { return closed("room closed") }
        if t.starts_with("40") && self.opened && !self.connected { self.connected = true; return vec![Output::Connected] }
        if let Some(rest) = t.strip_prefix("42") {
            return match rest.find('[').and_then(|i| serde_json::from_str(&rest[i..]).ok()) { Some(value) => vec![Output::Event { value }], None => closed("malformed event") }
        }
        if let Some(rest) = t.strip_prefix("43") {
            let Some(i) = rest.find('[') else { return closed("malformed ack") };
            return match (rest[..i].parse(), serde_json::from_str(&rest[i..])) { (Ok(id), Ok(value)) => vec![Output::Ack { id, value }], _ => closed("malformed ack") }
        }
        if t.starts_with("45") || t.starts_with("46") {
            let ack = t.starts_with("46");
            let (Some(dash), Some(begin)) = (t.find('-'), t.find('[')) else { return closed("malformed binary packet") };
            let Ok(count) = t[2..dash].parse::<usize>() else { return closed("malformed attachment count") };
            if count == 0 || count > MAX_ATTACHMENTS || begin < dash { return closed("bad attachment count") }
            let id = if ack { match t[dash + 1..begin].parse() { Ok(id) => id, Err(_) => return closed("malformed binary ack id") } } else { 0 };
            let Ok(body) = serde_json::from_str(&t[begin..]) else { return closed("malformed binary packet body") };
            self.partial = Some((ack, id, body, Vec::new(), count));
            return Vec::new();
        }
        Vec::new()
    }

    pub fn on_binary(&mut self, data: &[u8]) -> Vec<Output> {
        let Some((ack, id, mut body, mut parts, count)) = self.partial.take() else { return Vec::new() };
        if data.len() > MAX_ATTACHMENT { return vec![Output::Closed { reason: "attachment too large".into() }] }
        // Legacy framing: a 0x04 marker before a gzip stream.
        let data = if data.len() > 2 && data[0] == 4 && data[1] == 0x1f { &data[1..] } else { data };
        parts.push(base64::engine::general_purpose::STANDARD.encode(data));
        if parts.len() < count { self.partial = Some((ack, id, body, parts, count)); return Vec::new() }
        fill(&mut body, &parts);
        vec![if ack { Output::Ack { id, value: body } } else { Output::Event { value: body } }]
    }

    /// `control` event with ConnectOptions as binary attachment 0. Returns the ack id to wait for.
    pub fn control(&mut self, header: &Value, app_data: &[u8]) -> (u64, Vec<Output>) {
        self.next_ack += 1;
        let id = self.next_ack;
        let mut attachment = Vec::with_capacity(app_data.len() + 1);
        if self.legacy_prefix { attachment.push(4) }
        attachment.extend_from_slice(app_data);
        (id, vec![
            Output::SendText { text: format!("451-{id}{}", json!(["control", header])) },
            Output::SendBinary { data: attachment },
        ])
    }

    pub fn soac(&self, value: &Value) -> Output { Output::SendText { text: format!("42{}", json!(["soac", value])) } }
}

fn fill(v: &mut Value, parts: &[String]) {
    match v {
        Value::Object(o) if o.get("_placeholder") == Some(&Value::Bool(true)) => {
            if let Some(s) = o.get("num").and_then(Value::as_u64).and_then(|n| parts.get(n as usize)) { *v = Value::String(s.clone()) }
        }
        Value::Object(o) => o.values_mut().for_each(|x| fill(x, parts)),
        Value::Array(a) => a.iter_mut().for_each(|x| fill(x, parts)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_ping_and_events() {
        let mut s = Signal::new(true);
        assert_eq!(s.on_text(r#"0{"sid":"x"}"#), vec![Output::SendText { text: "40".into() }]);
        assert_eq!(s.on_text(r#"40{"sid":"y"}"#), vec![Output::Connected]);
        assert!(s.is_connected());
        assert_eq!(s.on_text("2"), vec![Output::SendText { text: "3".into() }]);
        assert_eq!(s.on_text(r#"42["soac",{"a":1}]"#), vec![Output::Event { value: json!(["soac", {"a": 1}]) }]);
        assert_eq!(s.on_text(r#"4311[["success",{}]]"#), vec![Output::Ack { id: 11, value: json!([["success", {}]]) }]);
        assert!(matches!(s.on_text("41")[0], Output::Closed { .. }));
    }

    #[test]
    fn control_sends_event_then_prefixed_attachment() {
        let mut s = Signal::new(true);
        let (id, out) = s.control(&json!({"app_control_id":"a"}), &[1, 2]);
        assert_eq!(id, 11);
        assert_eq!(out[0], Output::SendText { text: r#"451-11["control",{"app_control_id":"a"}]"#.into() });
        assert_eq!(out[1], Output::SendBinary { data: vec![4, 1, 2] });
        assert_eq!(Signal::new(false).control(&json!({}), &[1]).1[1], Output::SendBinary { data: vec![1] });
    }

    #[test]
    fn binary_event_collects_attachments_and_strips_legacy_marker() {
        let mut s = Signal::new(true);
        assert!(s.on_text(r#"451-["soac",{"data":{"type":"answer","gzip_sdp":{"_placeholder":true,"num":0}}}]"#).is_empty());
        assert_eq!(s.on_text("2"), vec![Output::SendText { text: "3".into() }]);
        let out = s.on_binary(&[4, 0x1f, 0x8b]);
        let b64 = base64::engine::general_purpose::STANDARD.encode([0x1f, 0x8b]);
        assert_eq!(out, vec![Output::Event { value: json!(["soac", {"data": {"type": "answer", "gzip_sdp": b64}}]) }]);
        assert!(s.on_text(r#"462-7[{"_placeholder":true,"num":0},{"_placeholder":true,"num":1}]"#).is_empty());
        assert!(s.on_binary(b"a").is_empty());
        assert!(matches!(&s.on_binary(b"b")[0], Output::Ack { id: 7, .. }));
    }

    #[test]
    fn rejects_bad_packets() {
        let mut s = Signal::new(false);
        assert!(matches!(s.on_text("0not json")[0], Output::Closed { .. }));
        let mut s = Signal::new(false);
        assert!(matches!(s.on_text(r#"459-["x"]"#)[0], Output::Closed { .. }));
        assert!(s.on_binary(b"stray").is_empty());
    }
}
