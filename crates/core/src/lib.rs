//! Sans-IO protocol core. Builds requests and parses responses; the caller (browser via WASM, or
//! a native program) does all network IO and supplies time and randomness. Protocol facts are
//! taken from the uu-remote-linux project (GPL-3.0), which reverse engineered the official clients.
pub mod api;
pub mod clipboard;
pub mod http;
pub mod session;
pub mod identity;
pub mod input;
pub mod control;
pub mod login;
pub mod sign;
pub mod signal;
pub mod wire;
#[cfg(feature = "wasm")]
mod wasm;

pub use http::{ApiError, Client, HttpRequest};
pub use identity::{DeviceInfo, Identity, Session};
