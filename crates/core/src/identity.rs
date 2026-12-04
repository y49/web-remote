//! A browser is one UU device, like each official client install. The identity is long-lived
//! (kept in browser storage); the session (login token) is separate and may be short-lived.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Identity {
    pub client_id: String,
    /// Upper-case UUID, as the official Windows client sends it.
    pub system_id: String,
    pub machine_guid: String,
    /// Empty until the device is registered.
    #[serde(default)]
    pub device_id: String,
}

impl Identity {
    /// Randomness comes from the caller (`crypto.randomUUID()` in the browser).
    pub fn from_uuids(client_id: &str, system_id: &str, machine_guid: &str) -> Result<Self, String> {
        for value in [client_id, system_id, machine_guid] {
            if !is_uuid(value) { return Err("identity values must be UUIDs".into()) }
        }
        Ok(Self { client_id: client_id.to_lowercase(), system_id: system_id.to_uppercase(), machine_guid: machine_guid.to_lowercase(), device_id: String::new() })
    }
    /// Stable locally administered MAC derived from the machine GUID (device init wants one).
    pub fn pseudo_mac(&self) -> String {
        use sha2::{Digest, Sha256};
        let h = Sha256::digest(self.machine_guid.as_bytes());
        format!("02:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", h[0], h[1], h[2], h[3], h[4])
    }
}

/// Login session. The token is a credential: never log it.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Session {
    pub user_id: String,
    pub token: String,
    pub csrf: String,
    #[serde(default)]
    pub nickname: String,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session").field("user_id", &self.user_id).field("nickname", &self.nickname).finish_non_exhaustive()
    }
}

/// What the browser can tell about itself for device registration.
#[derive(Clone, Debug, Deserialize)]
pub struct DeviceInfo {
    /// Shown in the UU device list, e.g. "Chrome · macOS".
    pub name: String,
    pub os: String,
    #[serde(default)]
    pub cpu: String,
    /// "WIDTHxHEIGHT"
    pub screen: String,
    #[serde(default)]
    pub memory_mb: u64,
}

fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { *c == b'-' } else { c.is_ascii_hexdigit() })
}

#[cfg(test)]
mod tests {
    use super::*;
    const U: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

    #[test]
    fn normalizes_case_and_rejects_non_uuids() {
        let id = Identity::from_uuids(&U.to_uppercase(), U, U).unwrap();
        assert_eq!(id.client_id, U);
        assert_eq!(id.system_id, U.to_uppercase());
        assert!(Identity::from_uuids("x", U, U).is_err());
    }

    #[test]
    fn pseudo_mac_is_stable_and_locally_administered() {
        let id = Identity::from_uuids(U, U, U).unwrap();
        assert_eq!(id.pseudo_mac(), id.pseudo_mac());
        assert!(id.pseudo_mac().starts_with("02:"));
        assert_eq!(id.pseudo_mac().len(), 17);
    }

    #[test]
    fn session_debug_hides_token() {
        let s = Session { user_id: "u".into(), token: "secret-token".into(), csrf: "secret-csrf".into(), nickname: String::new() };
        let text = format!("{s:?}");
        assert!(!text.contains("secret"));
    }
}
