//! What is asked of a relay over https by someone it has to know: where each of its services is, and the one way a request
//! to any of them is signed. Whoever runs this signs the words with the account's key, or the one the service knows them by,
//! and sends the headers along.
use super::address::canonical;
use crate::text::{base64, units};

/// Where a relay answers for one of its services.
#[derive(Clone, Debug, PartialEq)]
pub struct Base {
    /// Such as `https://satellite.im`.
    pub origin: String,
    /// Such as `/files`, after what the relay's own address has before `/hub`.
    pub path: String,
}

impl Base {
    /// The files of the relay at `hub`; none for what is no hub's address.
    pub fn of(hub: &str) -> Option<Self> {
        Self::service(hub, "files")
    }

    pub fn service(hub: &str, service: &str) -> Option<Self> {
        let hub = canonical(units::trim(hub))?;
        let address = hub.strip_suffix("/hub").unwrap_or(&hub).replacen("ws", "http", 1);
        let host = address.find("://")? + 3;
        let (origin, path) = address.split_at(address[host..].find('/').map_or(address.len(), |at| host + at));
        Some(Self { origin: origin.into(), path: format!("{path}/{service}") })
    }

    /// Where the same relay answers for links to files.
    pub fn links(&self) -> Self {
        let path = self.path.strip_suffix("/files").unwrap_or(&self.path);
        Self { origin: self.origin.clone(), path: format!("{path}/share") }
    }
}

/// What is signed for a request to `service` (such as `files`): `path` with its query, the time, and the SHA-256 of the body
/// in hex. A service that takes each time once is asked with a later one every time.
pub fn words_to_sign(service: &str, method: &str, path: &str, time: i64, sha: &str) -> Vec<u8> {
    format!("ghost-{service} v1\n{method}\n{path}\n{time}\n{sha}").into_bytes()
}

/// The headers that say who asks, when, and that it is them.
pub fn headers(key: &[u8], time: i64, signature: &[u8]) -> [(&'static str, String); 3] {
    [("x-ghost-key", base64::encode(key)), ("x-ghost-time", time.to_string()), ("x-ghost-sig", base64::encode(signature))]
}
