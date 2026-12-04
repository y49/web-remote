//! CONTROL data channel messages (uu-remote-linux `src/viewer/{wire,cursor}.rs`, AGENTS.md §7).
//! Binary messages are protobuf `Message {1 seq, <kind> payload}`; input goes out as JSON text
//! encoded as bytes (see input.rs).
use crate::wire::{blob, bytes, decode, double, envelope, int, uint, Value};
use serde::Serialize;

/// Data channels in creation order; index 0 is CONTROL.
pub const CHANNELS: [&str; 5] = ["CONTROL_DATA_CHANNEL", "TEXT_DATA_CHANNEL", "STREAMER_DATA_CHANNEL", "FILE_DATA_CHANNEL", "BINARY_DATA_CHANNEL"];

/// Seq of our echo request; the host's reply carries `{"seq": 1}`.
pub const ECHO_SEQ: u64 = 1;

/// SimpleAction 0 (echo request) with our FeatureFlag.
pub fn echo_request(clipboard: bool) -> Vec<u8> {
    let mut action = Vec::new();
    int(1, 0, &mut action);
    bytes(4, &crate::session::feature_flags(clipboard), &mut action);
    envelope(ECHO_SEQ, 3, &action)
}

/// Answer to a host echo request: action 1, args `{"seq": request}`, our FeatureFlag.
pub fn echo_response(request_seq: u64, clipboard: bool) -> Vec<u8> {
    let mut action = Vec::new();
    int(1, 1, &mut action);
    bytes(2, format!("{{\"seq\":{request_seq}}}").as_bytes(), &mut action);
    bytes(4, &crate::session::feature_flags(clipboard), &mut action);
    envelope(1_000_000 + request_seq, 3, &action)
}

/// RPC 15 SendVideoTrackReq. Without it a second session only joins the stream already encoded
/// for another viewer: no SPS/PPS/IDR, black picture (uu-remote-linux #124, #233).
pub fn request_video_track() -> Vec<u8> { rpc(2_000_001, 15, &[]) }

/// RPC 15 SendVideoTrackReq with explicit fields, for asking a multi-screen host to stream another
/// screen's track. Field meaning not yet verified (experiment).
pub fn request_video_track_with(seq: u64, fields: &[(u32, u64)]) -> Vec<u8> {
    let mut body = Vec::new();
    for &(f, v) in fields { int(f, v, &mut body) }
    rpc(seq, 15, &body)
}

/// What the official Windows viewer sends on TEXT right after connecting (trace 2026-11-26), bare
/// Message fields without seq: SimpleAction 11 with three {1 item, 2 value} pairs. Meaning not yet
/// known; suspected viewer settings the host checks, e.g. clipboard sync (experiment).
pub fn viewer_settings() -> Vec<Vec<u8>> {
    [(1, 1), (2, 2), (3, 1)].iter().map(|&(item, value)| {
        let mut pair = Vec::new(); int(1, item, &mut pair); int(2, value, &mut pair);
        let mut action = Vec::new(); int(1, 11, &mut action); bytes(3, &pair, &mut action);
        let mut out = Vec::new(); bytes(3, &action, &mut out); out
    }).collect()
}

/// The rest of the official viewer's opening (trace 2026-11-26, exact bytes): on CONTROL the bare echo
/// request `{3:{4:flags}}` (no seq, no action); on TEXT SystemMetrics `{13:{1:[1,2]}}` and RPC 16
/// subscribing the `wow_queue_notification` plugin. Being tested as the clipboard trigger on the
/// official Mac host. Returns (channel index, message).
pub fn official_opening(clipboard: bool) -> Vec<(usize, Vec<u8>)> {
    let mut echo = Vec::new(); bytes(4, &crate::session::feature_flags(clipboard), &mut echo);
    let mut bare_echo = Vec::new(); bytes(3, &echo, &mut bare_echo);
    let mut metrics_body = Vec::new(); bytes(1, &[1, 2], &mut metrics_body);
    let mut metrics = Vec::new(); bytes(13, &metrics_body, &mut metrics);
    let mut plugin = Vec::new(); bytes(1, b"wow_queue_notification", &mut plugin);
    vec![(0, bare_echo), (1, metrics), (1, rpc(2_000_014, 16, &plugin))]
}

/// RPC 2 CaptureSettingRequest. Fields: 1 fps option index (1=30, 2=60, 3=90), 18 fps count,
/// 2 quality (1 Fast … 4 Bluray, 5 Auto), 7 chroma, 10 resolution_type (3 = follow remote), 16/17 size.
pub fn capture_setting(seq: u64, fields: &[(u32, u64)]) -> Vec<u8> {
    let mut setting = Vec::new();
    for &(f, v) in fields { int(f, v, &mut setting) }
    rpc(seq, 2, &setting)
}

fn rpc(id: u64, case: u32, body: &[u8]) -> Vec<u8> {
    let mut header = Vec::new();
    int(1, id, &mut header);
    let mut r = Vec::new();
    bytes(1, &header, &mut r);
    bytes(case, body, &mut r);
    envelope(id, 21, &r)
}

/// What a received CONTROL message means for the page.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Incoming {
    /// The host asked for an echo: send `reply` back on CONTROL.
    EchoRequest { reply: Vec<u8> },
    /// The host answered our echo: the session is ready for input.
    Ready { clipboard: bool },
    /// Remote pointer shape. Empty `png` means "use the default arrow".
    Cursor { png: Vec<u8>, width: u32, height: u32, hot_x: u32, hot_y: u32 },
    /// Message 25 CaptureSettingSync: chroma actually encoded.
    Chroma { chroma: u32 },
    /// Message 7 ScreenSources: the host's displays and which one is shown.
    Screens { screens: Vec<Screen>, current: i64 },
    Other,
}

pub fn incoming(data: &[u8], clipboard: bool) -> Incoming {
    let Some(fields) = decode(data) else { return Incoming::Other };
    let seq = fields.iter().find_map(|f| match f.value { Value::Varint(v) if f.number == 1 => Some(v), _ => None });
    for f in &fields {
        let Value::Bytes(body) = f.value else { continue };
        match f.number {
            3 => {
                // proto3 omits the default action 0, so a SimpleAction without field 1 is a request too.
                match uint(body, 1) {
                    0 => if let Some(seq) = seq { return Incoming::EchoRequest { reply: echo_response(seq, clipboard) } },
                    1 => {
                        let args = blob(body, 2).and_then(|a| serde_json::from_slice::<serde_json::Value>(a).ok());
                        if matches!(args.and_then(|a| a.get("seq").and_then(|s| s.as_u64())), Some(ECHO_SEQ | 0)) {
                            let host_clipboard = blob(body, 4).is_some_and(|flags| uint(flags, 8) >= 3);
                            return Incoming::Ready { clipboard: host_clipboard };
                        }
                    }
                    _ => {}
                }
            }
            15 => if let Some(c) = cursor(body) { return c },
            25 => { let c = uint(body, 3); if c == 1 || c == 3 { return Incoming::Chroma { chroma: c as u32 } } }
            7 => if let Some(s) = screens(body) { return s },
            _ => {}
        }
    }
    Incoming::Other
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Screen {
    pub id: i64,
    pub name: String,
    /// Native pixel size (first WinRect, field 3).
    pub width: i64,
    pub height: i64,
    /// Logical size (points on a Retina Mac).
    pub logical_width: i64,
    pub logical_height: i64,
    /// Position in the host's desktop layout.
    pub left: i64,
    pub top: i64,
    pub primary: bool,
    /// Video track carrying this screen, -1 = not streamed.
    pub track: i64,
}

/// Protobuf int32 (negative values are sign-extended 64-bit varints).
fn int32(data: &[u8], n: u32) -> i64 { uint(data, n) as i64 as i32 as i64 }

/// ScreenSources {repeated 1 Screen {1 id, 2 fps, 3 WinRect…, 4 current, 7 primary, 10 name, 12 track}, 2 current_id}
/// with WinRect {1 left, 2 top, 3 width, 4 height, 5/6 pixel size} (uu-remote-linux initialization.rs).
fn screens(body: &[u8]) -> Option<Incoming> {
    let fields = decode(body)?;
    let mut screens = Vec::new();
    for f in &fields {
        let Value::Bytes(s) = f.value else { continue };
        if f.number != 1 { continue }
        let rect = blob(s, 3).unwrap_or_default();
        let px = |pixel: u32, logical: u32| { let v = int32(rect, pixel); if v > 0 { v } else { int32(rect, logical) } };
        screens.push(Screen {
            id: int32(s, 1),
            name: blob(s, 10).map(|b| String::from_utf8_lossy(b).chars().take(64).collect()).unwrap_or_default(),
            width: px(5, 3), height: px(6, 4), left: int32(rect, 1), top: int32(rect, 2),
            logical_width: int32(rect, 3), logical_height: int32(rect, 4),
            primary: uint(s, 7) != 0,
            track: if crate::wire::has(s, 12) { int32(s, 12) } else { 0 },
        });
    }
    if screens.is_empty() || screens.len() > 16 { return None }
    Some(Incoming::Screens { screens, current: int32(body, 2) })
}

/// Switch the streamed screen. Hosts accept CaptureSettingRequest field 4 = screen id
/// (and SimpleAction 8 `{"screen_id"}`, see `select_screen_action`).
pub fn select_screen(seq: u64, id: u64) -> Vec<u8> { capture_setting(seq, &[(4, id)]) }
pub fn select_screen_action(seq: u64, id: u64) -> Vec<u8> {
    let mut body = Vec::new();
    int(1, 8, &mut body);
    bytes(2, format!("{{\"screen_id\":{id}}}").as_bytes(), &mut body);
    envelope(seq, 3, &body)
}

const MAX_SIDE: u64 = 512;
const MAX_PNG: usize = 1 << 20;

/// SystemStateChange field 2 = pointer shape {1 hot_x, 2 hot_y, 3 width, 4 height, 5 png, 7/8 scale}.
fn cursor(change: &[u8]) -> Option<Incoming> {
    let shape = blob(change, 2)?;
    let png = blob(shape, 5).unwrap_or_default();
    if png.is_empty() { return Some(Incoming::Cursor { png: Vec::new(), width: 0, height: 0, hot_x: 0, hot_y: 0 }) }
    let (w, h, x, y) = (uint(shape, 3), uint(shape, 4), uint(shape, 1), uint(shape, 2));
    let scales_ok = [7, 8].iter().all(|n| double(shape, *n).is_none_or(|s| s.is_finite() && s > 0.0 && s <= 16.0));
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || x >= w || y >= h || !scales_ok { return None }
    if png.len() < 33 || png.len() > MAX_PNG || !png.starts_with(b"\x89PNG\r\n\x1a\n") || &png[12..16] != b"IHDR" { return None }
    Some(Incoming::Cursor { png: png.to_vec(), width: w as u32, height: h as u32, hot_x: x as u32, hot_y: y as u32 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_round_trip() {
        // Host request (action 0 omitted) → our reply carries the request seq.
        let request = envelope(42, 3, &[]);
        let Incoming::EchoRequest { reply } = incoming(&request, false) else { panic!() };
        let action = blob(&reply, 3).unwrap();
        assert_eq!(uint(action, 1), 1);
        assert_eq!(blob(action, 2), Some(&br#"{"seq":42}"#[..]));
        assert_eq!(uint(&reply, 1), 1_000_042);
        // Host reply to our echo → ready; clipboard follows the host's flag 8.
        let mut flags = Vec::new(); int(8, 3, &mut flags);
        let mut a = Vec::new(); int(1, 1, &mut a); bytes(2, br#"{"seq":1}"#, &mut a); bytes(4, &flags, &mut a);
        assert_eq!(incoming(&envelope(9, 3, &a), false), Incoming::Ready { clipboard: true });
        let mut other = Vec::new(); int(1, 1, &mut other); bytes(2, br#"{"seq":7}"#, &mut other);
        assert_eq!(incoming(&envelope(9, 3, &other), false), Incoming::Other);
        // Our own request is action 0 with features.
        assert_eq!(uint(blob(&echo_request(false), 3).unwrap(), 1), 0);
    }

    #[test]
    fn screen_sources_and_switch() {
        let rect = |l: u64, w: u64, h: u64| { let mut r = Vec::new(); int(1, l, &mut r); int(3, w / 2, &mut r); int(4, h / 2, &mut r); int(5, w, &mut r); int(6, h, &mut r); r };
        let screen = |id: u64, name: &str, l: u64, primary: bool, track: i64| {
            let mut s = Vec::new(); int(1, id, &mut s); int(2, 60, &mut s); bytes(3, &rect(l, 3840, 2160), &mut s);
            if primary { int(7, 1, &mut s) } bytes(10, name.as_bytes(), &mut s); int(12, track as u64, &mut s); s };
        let mut body = Vec::new();
        bytes(1, &screen(0, "Built-in", 0, true, 0), &mut body);
        bytes(1, &screen(1, "DELL", 1920, false, -1), &mut body);
        int(2, 0, &mut body);
        let Incoming::Screens { screens, current } = incoming(&envelope(3, 7, &body), false) else { panic!() };
        assert_eq!(current, 0);
        assert_eq!(screens[1], Screen { id: 1, name: "DELL".into(), width: 3840, height: 2160, logical_width: 1920, logical_height: 1080, left: 1920, top: 0, primary: false, track: -1 });
        assert!(screens[0].primary);
        let m = select_screen(9, 1);
        assert_eq!(uint(blob(blob(&m, 21).unwrap(), 2).unwrap(), 4), 1);
        let a = blob(&select_screen_action(9, 1), 3).unwrap().to_vec();
        assert_eq!((uint(&a, 1), blob(&a, 2)), (8, Some(&br#"{"screen_id":1}"#[..])));
    }

    #[test]
    fn video_track_request_is_empty_rpc_15() {
        let m = request_video_track();
        let r = blob(&m, 21).unwrap();
        assert_eq!(uint(blob(r, 1).unwrap(), 1), 2_000_001);
        assert_eq!(blob(r, 15), Some(&[][..]));
    }

    #[test]
    fn cursor_shapes() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec(); png.resize(40, 0);
        let mut shape = Vec::new();
        int(1, 3, &mut shape); int(2, 4, &mut shape); int(3, 16, &mut shape); int(4, 16, &mut shape); bytes(5, &png, &mut shape);
        let mut change = Vec::new(); bytes(2, &shape, &mut change);
        assert_eq!(incoming(&envelope(5, 15, &change), false), Incoming::Cursor { png: png.clone(), width: 16, height: 16, hot_x: 3, hot_y: 4 });
        let mut empty = Vec::new(); int(3, 16, &mut empty);
        let mut change = Vec::new(); bytes(2, &empty, &mut change);
        assert!(matches!(incoming(&envelope(5, 15, &change), false), Incoming::Cursor { width: 0, .. }));
        let mut bad = Vec::new(); int(1, 20, &mut bad); int(3, 16, &mut bad); int(4, 16, &mut bad); bytes(5, &png, &mut bad);
        let mut change = Vec::new(); bytes(2, &bad, &mut change);
        assert_eq!(incoming(&envelope(5, 15, &change), false), Incoming::Other, "hotspot outside");
    }
}
