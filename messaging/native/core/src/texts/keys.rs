//! What a text says about the other phone, and the public record kept under its number.
//! The identity key and the operation that uses it stay with the phone.
use crate::crypto::{self, p256, sha256};
use crate::json::Json;
use crate::text::base64;
use crate::time::DAY;
use crate::{calls, names, wire};

const KEY: &str = "ghost:k1:";
const SEALED: &str = "ghost:e1:";
const BOUND: &[u8] = b"ghost-e2e-v1";
const HELLO: &str = "\u{200b}\u{200c}\u{200b}";
const BACKGROUND: &str = "ghost:bg1:";

names! {
    pub enum SmsChange { Offer, Receive, Verify, Unverify, Friend, Arrived, Dismiss }
}

wire! {
    /// What replaces a number's peer record, and whether the first plain text just arrived.
    pub struct SmsPeer {
        pub record: String,
        pub on: bool,
        pub warn: bool,
        pub unseen: i32,
    }
    pub struct SmsReading {
        pub words: String,
        pub kind: Option<String>,
        pub preview: String,
    }
}

calls! {
    now {
        /// A key anywhere in a text, in its compressed form.
        pub fn sms_key_in(body: &str) -> Option<Vec<u8>> {
            let value = body.match_indices(KEY).find_map(|(i, _)| {
                let text = body.get(i + KEY.len()..)?.get(..44)?;
                text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')).then_some(text)
            })?;
            let key = base64::decode(value)?;
            p256::public_point(&key)?;
            Some(key)
        }
        /// The phone's public key as it goes by SMS.
        pub fn sms_key_text(key: &[u8], note: bool) -> String {
            let prefix = if note { "Uplink encryption key. With the app (satellite.im) our texts can be end-to-end encrypted.\n" } else { "" };
            format!("{prefix}{KEY}{}", base64::encode(key))
        }
        /// Updates the public record, preserving any fields the phone has added. For Receive, value is a public key in base64.
        pub fn sms_change(record: &str, address: &str, change: SmsChange, value: &str) -> Option<SmsPeer> {
            let mut peer = if record.is_empty() && matches!(change, SmsChange::Offer | SmsChange::Receive) {
                Default::default()
            } else {
                let one = Json::read(record)?;
                one.map()?;
                one.into_map()
            };
            let state = peer.get("state").and_then(Json::str).unwrap_or("none");
            let key = peer.get("pub").and_then(Json::str).unwrap_or("");
            let [mut count, mut seen] = ["plain", "plainSeen"].map(|field| peer.get(field).and_then(Json::int).unwrap_or_default().clamp(0, i32::MAX.into()));
            let mut warn = false;
            match change {
                SmsChange::Offer => {
                    let has_key = !key.is_empty();
                    peer.set("address", address);
                    peer.set("sent", true);
                    peer.set("changed", false);
                    peer.set("state", if has_key { "on" } else { "offered" });
                }
                SmsChange::Receive => {
                    p256::public_point(&base64::exactly::<33>(value)?)?;
                    let same = key == value;
                    let changed = !key.is_empty();
                    let offered = state == "offered";
                    peer.set("address", address);
                    if same {
                        if offered {
                            peer.set("state", "on");
                        }
                    } else {
                        peer.set("pub", value);
                        if changed {
                            peer.set("state", "pending");
                            peer.set("changed", true);
                            peer.set("verified", false);
                            peer.set("sent", false);
                            peer.remove("friend");
                        } else {
                            let sent = peer.get("sent").and_then(Json::bool) == Some(true);
                            peer.set("state", if sent { "on" } else { "pending" });
                        }
                    }
                }
                SmsChange::Verify | SmsChange::Unverify => peer.set("verified", change == SmsChange::Verify),
                SmsChange::Friend => {
                    if value.is_empty() {
                        peer.remove("friend");
                    } else {
                        peer.set("friend", value)
                    }
                }
                SmsChange::Dismiss => {
                    seen = count;
                    peer.set("plainSeen", count);
                }
                SmsChange::Arrived => {
                    if state != "on" {
                        return None;
                    }
                    let before = (count, seen);
                    if value.trim_start().starts_with(SEALED) {
                        (count, seen) = (0, 0);
                    } else if sms_key_in(value).is_none() && sms_background_in(value).is_none() {
                        count = (count + 1).min(i32::MAX.into());
                        warn = count == 1;
                    }
                    if before == (count, seen) {
                        return None;
                    }
                    peer.set("plain", count);
                    peer.set("plainSeen", seen);
                }
            }
            let on = peer.get("state").and_then(Json::str) == Some("on");
            let unseen = if on { (count - seen).max(0) as i32 } else { 0 };
            Some(SmsPeer { record: Json::Map(peer).to_string(), on, warn, unseen })
        }
        /// A public key's short name.
        pub fn sms_fingerprint(key: &[u8]) -> String {
            let digest = crate::files::hex(&sha256(key)[..4]).to_ascii_uppercase();
            format!("{} {}", &digest[..4], &digest[4..])
        }
        /// The thirty digits both phones show for a conversation by number.
        pub fn sms_safety(a: &[u8], b: &[u8]) -> String {
            let (first, second) = if a < b { (a, b) } else { (b, a) };
            let mut digest = sha256(&[&b"ghost-safety-v1"[..], first, second].concat());
            for _ in 0..1000 {
                digest = sha256(&digest)
            }
            digest
                .chunks_exact(5)
                .map(|five| {
                    let number = five.iter().fold(0u64, |n, &c| n * 256 + u64::from(c)) % 100_000;
                    format!("{number:05}")
                })
                .collect::<Vec<_>>()
                .join(" ")
        }
        /// Words under an established conversation key. The carrier's alphabet has no padding requirement.
        pub fn sms_seal(pair: &[u8], words: &str) -> Option<String> {
            if pair.len() != 32 {
                return None;
            }
            Some(format!("{SEALED}{}", base64::encode(&crypto::seal(pair, BOUND, words.as_bytes())).trim_end_matches('=')))
        }
        /// Opens a sealed text. Never substitutes the wire text on failure.
        pub fn sms_open(pair: &[u8], body: &str) -> Option<String> {
            let code = body.trim().strip_prefix(SEALED)?.trim();
            if code.contains(['-', '_']) || (code.contains('=') && !code.len().is_multiple_of(4)) {
                return None;
            }
            let clear = crypto::unseal(pair, BOUND, &base64::from_link(code)?)?;
            Some(String::from_utf8_lossy(&clear).into_owned())
        }
        /// What the message and the list show for the same provider row.
        pub fn sms_read(pair: Option<&[u8]>, body: &str) -> SmsReading {
            let (words, kind, preview) = if body.trim_start().starts_with(SEALED) {
                match pair.and_then(|key| sms_open(key, body)) {
                    Some(words) => (words, Some("encrypted"), None),
                    None => (String::new(), Some("undecryptable"), Some("Encrypted message")),
                }
            } else if sms_key_in(body).is_some() {
                (String::new(), Some("key"), Some("Encryption key"))
            } else {
                (unmarked(body).unwrap_or(body).into(), None, None)
            };
            SmsReading { preview: preview.unwrap_or(&words).into(), words, kind: kind.map(String::from) }
        }
        /// A text carrying the invisible hello. The phone must also compare its segment count before sending.
        pub fn sms_hello(body: &str, detect: bool, declined: bool, state: &str, marked: i64, now: i64) -> Option<String> {
            if !detect || declined || state != "none" || now.saturating_sub(marked) < DAY || body.contains("ghost:") {
                return None;
            }
            if matches!(body.trim_end().chars().next_back()?, '"' | '”' | '“' | '\'' | '’') {
                return None;
            }
            Some(if unmarked(body).is_some() { body.into() } else { format!("{body}{HELLO}") })
        }
        /// Whether this text tells the receiving phone that the sender has Uplink.
        pub fn sms_known(body: &str) -> bool {
            unmarked(body).is_some() || body.trim_start().starts_with(SEALED) || sms_key_in(body).is_some() || sms_background_in(body).is_some()
        }
        /// The background this text names.
        pub fn sms_background_in(body: &str) -> Option<String> {
            let rest = body.match_indices(BACKGROUND).find_map(|(index, _)| {
                let v = &body[index + BACKGROUND.len()..];
                v.as_bytes().first()?.is_ascii_lowercase().then_some(v)
            })?;
            let mut end = rest.bytes().take_while(u8::is_ascii_lowercase).count();
            if let Some(tail) = rest[end..].strip_prefix(':') {
                let n = tail.bytes().take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'#' | b',')).count();
                if n > 0 {
                    end += 1 + n
                }
            }
            let value = &rest[..end];
            valid(value).then(|| value.into())
        }
        /// Writes a shared background where the value can travel in a message.
        pub fn sms_background(value: &str, bare: bool) -> Option<String> {
            let note = if bare { "" } else { "Uplink chat background (satellite.im)\n" };
            valid(value).then(|| format!("{note}{BACKGROUND}{value}"))
        }
        /// Whether this conversation takes the background it was sent.
        pub fn sms_wear(thread: i64, value: &str, accept: bool, picture: bool) -> bool {
            thread >= 0 && accept && valid(value) && (value != "image" || picture)
        }
    }
}

fn unmarked(body: &str) -> Option<&str> {
    body.trim_end_matches([' ', '\r', '\n', '\t']).strip_suffix(HELLO)
}

fn valid(value: &str) -> bool {
    let color = |text: &str| text.strip_prefix('#').is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
    match value.split_once(':') {
        None => matches!(value, "image" | "none"),
        Some(("preset", name)) => (1..=24).contains(&name.len()) && name.bytes().all(|c| c.is_ascii_lowercase()),
        Some(("color", text)) => color(text),
        Some(("wash", text)) => text.split(',').count() == 4 && text.split(',').all(color),
        _ => false,
    }
}
