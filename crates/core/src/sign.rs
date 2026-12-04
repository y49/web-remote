//! NRD request signature: HMAC-SHA256 over METHOD + path + sorted `x-param-*` pairs + body.
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::collections::BTreeMap;

/// Public client signing key shipped in the official clients (same value as uu-remote-linux `src/auth.rs`).
pub const DEFAULT_SIGN_KEY: &str = "alWiSzXZTLu3WfFnw13uBru3";

/// `params` keys must already be lowercase; `x-param-sign` itself is excluded.
pub fn sign(key: &str, method: &str, path: &str, params: &BTreeMap<String, String>, body: &str) -> String {
    let pairs = params
        .iter()
        .filter(|(k, _)| k.starts_with("x-param-") && k.as_str() != "x-param-sign")
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts any key length");
    mac.update(format!("{}{path}{pairs}{body}", method.to_uppercase()).as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_independent_vector() {
        // Expected value computed with Python's hmac module, not with this code.
        let params: BTreeMap<String, String> = [("x-param-ts", "1700000000"), ("x-param-client-id", "c1"), ("x-param-chn", "gwqd"),
            ("x-param-sign", "ignored"), ("content-type", "ignored")]
            .into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
        assert_eq!(sign(DEFAULT_SIGN_KEY, "post", "/api/v1/qrcode/gen/login", &params, r#"{"a":1}"#),
            "480732fcfbbda6820018a1ab7a5f40871a210d339783600dd3175bdfdcd54518");
    }
}
