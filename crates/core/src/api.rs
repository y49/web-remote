//! Account API: device list (uu-remote-linux `src/viewer/api.rs`, `ui.rs`).
use crate::http::{api_data, Client, HttpRequest, ApiError};
use serde::Serialize;
use serde_json::Value;

pub const DEVICE_LIST: &str = "/api/v1/device/list";

/// Observed platforms: 1 = Windows (also Linux hosts), 4 = Mac.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub platform: i64,
    pub online: bool,
    /// Shared with this account by someone else.
    pub shared: bool,
    /// Desktop wallpaper the host uploaded for device cards (https only).
    pub wallpaper: Option<String>,
}

pub fn device_list(c: &Client, now: u64) -> HttpRequest { c.request("GET", DEVICE_LIST, None, now) }

/// Own and shared devices, without this browser itself.
pub fn parse_device_list(http: u16, body: &Value) -> Result<Vec<Device>, ApiError> {
    let data = api_data(http, body)?;
    let current = data.pointer("/current_device/device_id").and_then(Value::as_str);
    let mut out = Vec::new();
    for (key, shared) in [("my_binded_devices", false), ("others_shared_devices", true)] {
        for d in data.get(key).and_then(Value::as_array).into_iter().flatten() {
            let Some(id) = d.get("device_id").and_then(Value::as_str).filter(|s| !s.is_empty()) else { continue };
            if Some(id) == current { continue }
            out.push(Device {
                id: id.into(),
                name: d.get("alias").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(id).into(),
                platform: d.get("platform").and_then(Value::as_i64).unwrap_or(0),
                online: d.get("status").and_then(Value::as_str) == Some("CONNECTED"),
                shared,
                wallpaper: d.get("wallpaper_url").and_then(Value::as_str).filter(|u| u.starts_with("https://") && u.len() < 2048).map(str::to_owned),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lists_own_and_shared_without_current() {
        let body = json!({"code":0,"data":{
            "current_device":{"device_id":"me"},
            "my_binded_devices":[{"device_id":"me","alias":"this browser"},{"device_id":"m1","alias":"Mac","platform":4,"status":"CONNECTED","wallpaper_url":"https://img.example/w.jpg"},{"alias":"no id"}],
            "others_shared_devices":[{"device_id":"s1","platform":1,"status":"DISCONNECTED"}]}});
        let list = parse_device_list(200, &body).unwrap();
        assert_eq!(list, vec![
            Device { id: "m1".into(), name: "Mac".into(), platform: 4, online: true, shared: false, wallpaper: Some("https://img.example/w.jpg".into()) },
            Device { id: "s1".into(), name: "s1".into(), platform: 1, online: false, shared: true, wallpaper: None },
        ]);
        assert_eq!(parse_device_list(422, &json!({"code":1120})), Err(ApiError::TokenExpired));
    }
}
