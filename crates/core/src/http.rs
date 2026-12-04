//! Signed request construction and API envelope parsing.
//!
//! Browsers may not set `User-Agent` or `Cookie`, so those travel as `X-Relay-UA` /
//! `X-Relay-Cookie` and the relay renames them. Everything else is the official header set
//! (uu-remote-linux `UUAuthClient::build_headers`).
use crate::identity::{Identity, Session};
use crate::sign::{sign, DEFAULT_SIGN_KEY};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

pub const RELAY_UA: &str = "x-relay-ua";
pub const DEFAULT_VERSION_NAME: &str = "4.48.0.4800";
pub const DEFAULT_VERSION_CODE: &str = "4800";
pub const RELAY_COOKIE: &str = "x-relay-cookie";

/// API code: login token invalid or expired (HTTP 422).
pub const TOKEN_INVALID: i64 = 1120;
/// API code: login QR code expired.
pub const QR_EXPIRED: i64 = 1190;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct HttpRequest {
    pub method: String,
    /// Path under the API base, e.g. `/api/v1/device/list`.
    pub path: String,
    pub headers: Vec<(String, String)>,
    /// Must be sent byte for byte: it is part of the signature.
    pub body: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApiError {
    /// Sign in again.
    TokenExpired,
    QrExpired,
    /// Other API failure. Server messages are not kept: they may echo credentials.
    Api {
        http: u16,
        code: i64,
        /// Only set where the server message is user-facing and credential-free (room join).
        #[serde(skip_serializing_if = "String::is_empty")]
        msg: String,
    },
    /// The response did not have the expected shape.
    Malformed { what: String },
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::TokenExpired => f.write_str("login expired"),
            ApiError::QrExpired => f.write_str("QR code expired"),
            ApiError::Api { http, code, msg } if msg.is_empty() => write!(f, "API error (http {http}, code {code})"),
            ApiError::Api { http, code, msg } => write!(f, "{msg} (http {http}, code {code})"),
            ApiError::Malformed { what } => write!(f, "malformed response: {what}"),
        }
    }
}

/// `data` of a `{code: 0, data}` envelope.
pub fn api_data(http: u16, body: &Value) -> Result<&Value, ApiError> {
    let code = body.get("code").and_then(Value::as_i64).unwrap_or(-1);
    match code {
        0 if http == 200 => Ok(body.get("data").unwrap_or(&Value::Null)),
        TOKEN_INVALID => Err(ApiError::TokenExpired),
        QR_EXPIRED => Err(ApiError::QrExpired),
        _ => Err(ApiError::Api { http, code, msg: String::new() }),
    }
}

pub(crate) fn malformed(what: &str) -> ApiError { ApiError::Malformed { what: what.into() } }

#[derive(Clone, Debug)]
pub struct Client {
    pub identity: Identity,
    pub session: Option<Session>,
    pub sign_key: String,
    /// Reported client version. The cloud compares major.minor of `x-param-vn` and rejects older
    /// controllers with code 2007 (2026-11-26: 4.47 rejected, 4.48 accepted; the code is not checked).
    pub version_name: String,
    pub version_code: String,
}

impl Client {
    pub fn new(identity: Identity) -> Self {
        Self { identity, session: None, sign_key: DEFAULT_SIGN_KEY.into(), version_name: DEFAULT_VERSION_NAME.into(), version_code: DEFAULT_VERSION_CODE.into() }
    }

    /// `now` is Unix seconds from the caller.
    pub fn request(&self, method: &str, path: &str, body: Option<&Value>, now: u64) -> HttpRequest {
        let body = body.map(|b| b.to_string()).unwrap_or_default();
        let mut params: BTreeMap<String, String> = [
            ("x-param-plat", "1"), ("x-param-pkgn", "com.netease.gameviewer"), ("x-param-chn", "gwqd"),
            ("x-param-lang", "zh-CN"), ("x-param-cnt", "CN"),
        ].into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
        params.insert("x-param-vn".into(), self.version_name.clone());
        params.insert("x-param-vc".into(), self.version_code.clone());
        params.insert("x-param-ts".into(), now.to_string());
        let user = self.session.as_ref().map(|s| s.user_id.as_str()).unwrap_or("");
        // Identifiers that do not exist yet are neither sent nor signed.
        for (key, value) in [("x-param-client-id", self.identity.client_id.as_str()), ("x-param-device-id", self.identity.device_id.as_str()),
            ("x-param-system-id", self.identity.system_id.as_str()), ("x-param-user-id", user)] {
            if !value.is_empty() { params.insert(key.into(), value.into()); }
        }
        let signature = sign(&self.sign_key, method, path, &params, &body);

        let short_version = self.version_name.split('.').take(3).collect::<Vec<_>>().join(".");
        let mut headers = vec![
            ("content-type".to_owned(), "application/json".to_owned()),
            ("accept".to_owned(), "application/json".to_owned()),
            (RELAY_UA.to_owned(), format!("UURemote/{short_version} (Windows NT 10.0; Win64; x64)")),
        ];
        if let Some(s) = self.session.as_ref().filter(|s| !s.token.is_empty()) {
            headers.push(("authorization".into(), format!("Bearer {}", s.token)));
            headers.push((RELAY_COOKIE.into(), format!("nrd_access_token={}; nrd_csrf_access_token={}", s.token, s.csrf)));
            headers.push(("x-csrf-token".into(), s.csrf.clone()));
        }
        headers.extend(params);
        headers.push(("x-param-sign".into(), signature));
        HttpRequest { method: method.to_uppercase(), path: path.into(), headers, body }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn client() -> Client {
        let mut id = Identity::from_uuids("0f8fad5b-d9cb-469f-a165-70867728950e", "0f8fad5b-d9cb-469f-a165-70867728950e", "0f8fad5b-d9cb-469f-a165-70867728950e").unwrap();
        id.device_id = "dev1".into();
        Client::new(id)
    }
    fn header<'a>(r: &'a HttpRequest, name: &str) -> Option<&'a str> {
        r.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    #[test]
    fn signature_covers_sent_params_and_exact_body() {
        let c = client();
        let r = c.request("post", "/api/v1/x", Some(&json!({"b":1,"a":2})), 1_700_000_000);
        let params: BTreeMap<String, String> = r.headers.iter().filter(|(k, _)| k.starts_with("x-param-")).cloned().collect();
        assert_eq!(header(&r, "x-param-sign"), Some(sign(DEFAULT_SIGN_KEY, "POST", "/api/v1/x", &params, &r.body).as_str()));
        assert_eq!(header(&r, "x-param-device-id"), Some("dev1"));
        assert_eq!(header(&r, "x-param-ts"), Some("1700000000"));
        assert!(header(&r, "x-param-user-id").is_none());
        assert!(header(&r, "authorization").is_none());
        assert_eq!(header(&r, RELAY_UA), Some("UURemote/4.48.0 (Windows NT 10.0; Win64; x64)"));
    }

    #[test]
    fn session_adds_auth_headers_and_user_id() {
        let mut c = client();
        c.session = Some(Session { user_id: "u1".into(), token: "t".into(), csrf: "c".into(), nickname: String::new() });
        let r = c.request("GET", "/api/v1/device/list", None, 1);
        assert_eq!(r.body, "");
        assert_eq!(header(&r, "authorization"), Some("Bearer t"));
        assert_eq!(header(&r, RELAY_COOKIE), Some("nrd_access_token=t; nrd_csrf_access_token=c"));
        assert_eq!(header(&r, "x-csrf-token"), Some("c"));
        assert_eq!(header(&r, "x-param-user-id"), Some("u1"));
    }

    #[test]
    fn envelope_codes() {
        assert_eq!(api_data(200, &json!({"code":0,"data":{"a":1}})).unwrap(), &json!({"a":1}));
        assert_eq!(api_data(422, &json!({"code":1120})), Err(ApiError::TokenExpired));
        assert_eq!(api_data(400, &json!({"code":1190})), Err(ApiError::QrExpired));
        assert_eq!(api_data(500, &json!({})), Err(ApiError::Api { http: 500, code: -1, msg: String::new() }));
        assert_eq!(api_data(500, &json!({"code":0})), Err(ApiError::Api { http: 500, code: 0, msg: String::new() }));
    }
}
