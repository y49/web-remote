//! Input as the host expects it: JSON on CONTROL (`kbd_press`, `mouse_move_absolute`, ...).
//! Keys follow the physical position: `KeyboardEvent.code` → USB HID usage → Mac virtual keycode
//! or Windows VK (tables from uu-remote-linux `src/viewer/input.rs`, verified on a Mac host).
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// `KeyboardEvent.code` → USB HID usage (as SDL scancodes).
pub fn hid(code: &str) -> Option<i32> {
    let letter = |s: &str| s.strip_prefix("Key").filter(|l| l.len() == 1).and_then(|l| l.bytes().next()).filter(u8::is_ascii_uppercase);
    if let Some(c) = letter(code) { return Some(4 + i32::from(c - b'A')) }
    if let Some(d) = code.strip_prefix("Digit").and_then(|d| d.parse::<i32>().ok()).filter(|d| (0..=9).contains(d)) { return Some(if d == 0 { 39 } else { 29 + d }) }
    if let Some(n) = code.strip_prefix("Numpad").and_then(|d| d.parse::<i32>().ok()).filter(|d| (0..=9).contains(d)) { return Some(if n == 0 { 98 } else { 88 + n }) }
    if let Some(f) = code.strip_prefix('F').and_then(|d| d.parse::<i32>().ok()) {
        return match f { 1..=12 => Some(57 + f), 13..=24 => Some(91 + f), _ => None };
    }
    Some(match code {
        "Enter" => 40, "Escape" => 41, "Backspace" => 42, "Tab" => 43, "Space" => 44, "Minus" => 45, "Equal" => 46,
        "BracketLeft" => 47, "BracketRight" => 48, "Backslash" => 49, "Semicolon" => 51, "Quote" => 52, "Backquote" => 53,
        "Comma" => 54, "Period" => 55, "Slash" => 56, "CapsLock" => 57, "PrintScreen" => 70, "ScrollLock" => 71, "Pause" => 72,
        "Insert" => 73, "Home" => 74, "PageUp" => 75, "Delete" => 76, "End" => 77, "PageDown" => 78,
        "ArrowRight" => 79, "ArrowLeft" => 80, "ArrowDown" => 81, "ArrowUp" => 82, "NumLock" => 83,
        "NumpadDivide" => 84, "NumpadMultiply" => 85, "NumpadSubtract" => 86, "NumpadAdd" => 87, "NumpadEnter" => 88,
        "NumpadDecimal" => 99, "IntlBackslash" => 100, "ContextMenu" => 101, "NumpadEqual" => 103,
        "ControlLeft" => 224, "ShiftLeft" => 225, "AltLeft" => 226, "MetaLeft" => 227,
        "ControlRight" => 228, "ShiftRight" => 229, "AltRight" => 230, "MetaRight" => 231,
        _ => return None,
    })
}

pub fn windows_vk(scan: i32) -> Option<i32> {
    Some(match scan {
        4..=29 => 0x41 + scan - 4, 30..=38 => 0x31 + scan - 30, 39 => 0x30,
        40 => 0x0d, 41 => 0x1b, 42 => 8, 43 => 9, 44 => 0x20,
        45 => 0xbd, 46 => 0xbb, 47 => 0xdb, 48 => 0xdd, 49 => 0xdc, 51 => 0xba, 52 => 0xde, 53 => 0xc0, 54 => 0xbc, 55 => 0xbe, 56 => 0xbf,
        57 => 0x14, 58..=69 => 0x70 + scan - 58, 70 => 0x2c, 71 => 0x91, 72 => 0x13,
        73 => 0x2d, 74 => 0x24, 75 => 0x21, 76 => 0x2e, 77 => 0x23, 78 => 0x22,
        79 => 0x27, 80 => 0x25, 81 => 0x28, 82 => 0x26, 83 => 0x90,
        84 => 0x6f, 85 => 0x6a, 86 => 0x6d, 87 => 0x6b, 88 => 0x0d,
        89..=97 => 0x61 + scan - 89, 98 => 0x60, 99 => 0x6e, 101 => 0x5d,
        104..=115 => 0x7c + scan - 104,
        224 => 0xa2, 225 => 0xa0, 226 => 0xa4, 227 => 0x5b, 228 => 0xa3, 229 => 0xa1, 230 => 0xa5, 231 => 0x5c,
        _ => return None,
    })
}

/// Inverted SDL Darwin table. Live Mac host evidence: Windows VK 49 becomes Space, VK 8 becomes C.
pub fn mac_keycode(scan: i32) -> Option<i32> {
    Some(match scan {
        4 => 0, 22 => 1, 7 => 2, 9 => 3, 11 => 4, 10 => 5, 29 => 6, 27 => 7, 6 => 8, 25 => 9, 100 => 10, 5 => 11,
        20 => 12, 26 => 13, 8 => 14, 21 => 15, 28 => 16, 23 => 17, 30 => 18, 31 => 19, 32 => 20, 33 => 21,
        35 => 22, 34 => 23, 46 => 24, 38 => 25, 36 => 26, 45 => 27, 37 => 28, 39 => 29, 48 => 30, 18 => 31,
        24 => 32, 47 => 33, 12 => 34, 19 => 35, 40 => 36, 15 => 37, 13 => 38, 52 => 39, 14 => 40, 51 => 41,
        49 => 42, 54 => 43, 56 => 44, 17 => 45, 16 => 46, 55 => 47, 43 => 48, 44 => 49, 53 => 50, 42 => 51,
        41 => 53, 231 => 54, 227 => 55, 225 => 56, 57 => 57, 226 => 58, 224 => 59, 229 => 60, 230 => 61, 228 => 62,
        108 => 64, 99 => 65, 85 => 67, 87 => 69, 83 => 71, 84 => 75, 88 => 76, 86 => 78, 109 => 79, 110 => 80,
        103 => 81, 98 => 82, 89 => 83, 90 => 84, 91 => 85, 92 => 86, 93 => 87, 94 => 88, 95 => 89, 96 => 91, 97 => 92,
        62 => 96, 63 => 97, 64 => 98, 60 => 99, 65 => 100, 66 => 101, 68 => 103, 104 => 105, 107 => 106, 105 => 107,
        70 => 105, 71 => 107, 72 => 113,
        67 => 109, 101 => 110, 69 => 111, 106 => 113, 73 => 114, 74 => 115, 75 => 116, 76 => 117, 61 => 118,
        77 => 119, 59 => 120, 78 => 121, 58 => 122, 80 => 123, 79 => 124, 81 => 125, 82 => 126,
        _ => return None,
    })
}

/// Per-session input state: which keys/buttons the host believes are down.
#[derive(Default)]
pub struct Input {
    mac: bool,
    /// Swap Ctrl and Meta for a Mac target, so Ctrl+C on a PC keyboard is Cmd+C on the Mac.
    pub ctrl_as_cmd: bool,
    keys: BTreeMap<String, i32>,
    buttons: BTreeSet<i32>,
    wheel: (f64, f64),
}

impl Input {
    pub fn new(mac: bool) -> Self { Self { mac, ctrl_as_cmd: mac, ..Default::default() } }

    fn keycode(&self, code: &str) -> Option<i32> {
        let mut scan = hid(code)?;
        if self.mac && self.ctrl_as_cmd {
            scan = match scan { 224 => 227, 227 => 224, 228 => 231, 231 => 228, s => s };
        }
        if self.mac { mac_keycode(scan) } else { windows_vk(scan) }
    }

    /// `code` is `KeyboardEvent.code`. Auto-repeat and keys the host already has are dropped.
    pub fn key(&mut self, code: &str, down: bool) -> Option<Value> {
        let key = if down {
            if self.keys.contains_key(code) { return None }
            let key = self.keycode(code)?;
            self.keys.insert(code.into(), key);
            key
        } else {
            self.keys.remove(code)?
        };
        // Left and right variants never share a code, so press/release always pair up.
        Some(json!({"action": if down { "kbd_press" } else { "kbd_release" }, "key": key}))
    }

    /// Browser auto-repeat of a held key (`KeyboardEvent.repeat`), forwarded as a further press:
    /// the official Windows viewer does this (trace 2026-11-26: `kbd_press` again about every
    /// 40 ms while a key is held), and the official Mac host does not repeat injected keys itself.
    pub fn key_repeat(&mut self, code: &str) -> Option<Value> {
        let key = *self.keys.get(code)?;
        Some(json!({"action": "kbd_press", "key": key}))
    }

    /// `button` is `MouseEvent.button`: 0 left, 1 middle, 2 right.
    pub fn button(&mut self, button: i16, down: bool) -> Option<Value> {
        let b = match button { 0 => 1, 2 => 2, 1 => 16, _ => return None };
        let changed = if down { self.buttons.insert(b) } else { self.buttons.remove(&b) };
        changed.then(|| json!({"action": if down { "mouse_press" } else { "mouse_release" }, "button": b}))
    }

    /// Normalized position inside the remote picture.
    pub fn motion(&self, x: f64, y: f64) -> Option<Value> {
        (x.is_finite() && y.is_finite()).then(|| json!({"action": "mouse_move_absolute", "abs_x": x.clamp(0.0, 1.0), "abs_y": y.clamp(0.0, 1.0)}))
    }

    /// `WheelEvent` deltas. One notch is 120 on the wire, positive y = wheel up; 100 px ≈ one notch.
    /// Fractions accumulate so slow trackpad scrolls are not lost.
    pub fn wheel(&mut self, dx: f64, dy: f64, mode: u32) -> Option<Value> {
        let px = match mode { 1 => 40.0, 2 => 800.0, _ => 1.0 };
        self.wheel.0 += dx * px * 1.2;
        self.wheel.1 += -dy * px * 1.2;
        let (x, y) = (self.wheel.0.trunc(), self.wheel.1.trunc());
        self.wheel = (self.wheel.0 - x, self.wheel.1 - y);
        (x != 0.0 || y != 0.0).then(|| json!({"action": "mouse_scroll", "delta_x": x as i64, "delta_y": y as i64}))
    }

    /// Everything still down, released (focus loss, tab hidden, disconnect).
    pub fn release_all(&mut self) -> Vec<Value> {
        let keys: BTreeSet<i32> = std::mem::take(&mut self.keys).into_values().collect();
        let mut out: Vec<Value> = keys.into_iter().map(|k| json!({"action": "kbd_release", "key": k})).collect();
        out.extend(std::mem::take(&mut self.buttons).into_iter().map(|b| json!({"action": "mouse_release", "button": b})));
        out
    }

    /// True while any key is down: the only time the heartbeat is sent.
    pub fn keys_held(&self) -> bool { !self.keys.is_empty() }

    /// "Keys still held" keep-alive. The official viewer sends it only while a key is down, about
    /// every 15 ms, and never otherwise (trace 2026-11-26). Sent while idle or during a mouse drag,
    /// the official Mac host released the held mouse button.
    pub fn heartbeat() -> Value { json!({"heartbeat": "kbd_heartbeat"}) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_to_hid() {
        for (code, hid_) in [("KeyA", 4), ("KeyZ", 29), ("Digit1", 30), ("Digit0", 39), ("Numpad1", 89), ("Numpad0", 98),
            ("F1", 58), ("F12", 69), ("F13", 104), ("Space", 44), ("MetaLeft", 227)] {
            assert_eq!(hid(code), Some(hid_), "{code}");
        }
        assert_eq!(hid("Keya"), None);
        assert_eq!(hid("F25"), None);
        assert_eq!(hid("Fn"), None);
    }

    #[test]
    fn mac_keys_and_ctrl_as_cmd() {
        let mut i = Input::new(true);
        // Values verified on the official Mac host (uu-remote-linux tests).
        for (code, key) in [("Digit1", 18), ("Digit0", 29), ("Backspace", 51), ("Space", 49), ("KeyC", 8), ("KeyA", 0), ("ArrowUp", 126)] {
            assert_eq!(i.key(code, true).unwrap()["key"], key, "{code}");
            assert_eq!(i.key(code, false).unwrap()["key"], key);
        }
        assert_eq!(i.key("ControlLeft", true).unwrap()["key"], 55, "Ctrl sent as Cmd");
        i.ctrl_as_cmd = false;
        assert_eq!(i.key("ControlLeft", false).unwrap()["key"], 55, "release matches the press");
        assert_eq!(i.key("ControlLeft", true).unwrap()["key"], 59);
        assert_eq!(Input::new(false).key("Digit1", true).unwrap()["key"], 0x31);
    }

    #[test]
    fn repeat_and_release_all() {
        let mut i = Input::new(true);
        assert!(i.key("KeyA", true).is_some());
        assert!(i.key("KeyA", true).is_none(), "auto-repeat");
        assert!(i.key("KeyB", false).is_none(), "never pressed");
        assert!(i.button(0, true).is_some());
        assert!(i.button(0, true).is_none());
        assert!(i.button(3, true).is_none());
        let out = i.release_all();
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0}), json!({"action":"mouse_release","button":1})]);
        assert!(i.release_all().is_empty());
    }

    #[test]
    fn repeats_forwarded_while_held() {
        let mut mac = Input::new(true);
        assert!(mac.key_repeat("Backspace").is_none(), "not held");
        mac.key("Backspace", true);
        assert_eq!(mac.key_repeat("Backspace").unwrap(), json!({"action":"kbd_press","key":51}));
        mac.key("Backspace", false);
        assert!(mac.key_repeat("Backspace").is_none());
        let mut win = Input::new(false);
        win.key("Backspace", true);
        assert_eq!(win.key_repeat("Backspace").unwrap(), json!({"action":"kbd_press","key":8}));
        assert!(win.keys_held());
        win.release_all();
        assert!(!win.keys_held());
    }

    #[test]
    fn wheel_and_motion() {
        let mut i = Input::new(false);
        assert_eq!(i.wheel(0.0, -100.0, 0).unwrap(), json!({"action":"mouse_scroll","delta_x":0,"delta_y":120}));
        assert_eq!(i.wheel(0.0, 3.0, 1).unwrap()["delta_y"], -144);
        assert!(i.wheel(0.0, 0.4, 0).is_none());
        assert_eq!(i.wheel(0.0, 0.5, 0).unwrap()["delta_y"], -1, "fractions accumulate");
        assert_eq!(i.motion(1.5, -0.1).unwrap(), json!({"action":"mouse_move_absolute","abs_x":1.0,"abs_y":0.0}));
        assert!(i.motion(f64::NAN, 0.0).is_none());
    }
}
