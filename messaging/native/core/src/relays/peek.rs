//! A sleeping phone asks how much is waiting without receiving any of it.
//! Android supplies the socket and the signer, as it does for a paired computer.
use super::address::host_of;
use super::choice::HOME;
use super::wire::Hello;
use crate::files::unhex;
use crate::json::{Json, Map};
use crate::text::base64;
use crate::{calls, names, wire};

names! {
    pub enum PeekStep { Ignore, Close, Sign, Held }
}

wire! {
    pub struct PeekFrame {
        pub step: PeekStep,
        pub sign: Vec<u8>,
        pub host: Option<String>,
        pub held: i32,
        pub here: bool,
    }
}

fn frame(step: PeekStep) -> PeekFrame {
    PeekFrame { step, sign: vec![], host: None, held: 0, here: false }
}

calls! {
    now {
        pub fn peek_hub(saved: &str) -> String {
            let url = saved.trim();
            if url.is_empty() { HOME.into() } else { url.into() }
        }

        pub fn peek_host(url: &str) -> String {
            host_of(url)
        }

        /// A normal sign-in would take delivery. Both the greeting and the
        /// eventual reply must explicitly say this is only a look.
        pub fn peek_frame(url: &str, text: &str) -> PeekFrame {
            let Some(said) = Json::read(text) else { return frame(PeekStep::Ignore) };
            let yes = |key| said.get(key).and_then(Json::bool) == Some(true);
            if let Some(challenge) = said.get("hello") {
                let host = host_of(url);
                if !yes("peek") || host.is_empty() { return frame(PeekStep::Close); }
                let Some(nonce) = challenge.str().filter(|n| (2..=128).contains(&n.len())).and_then(unhex) else {
                    return frame(PeekStep::Close);
                };
                let hello = Hello { nonce, bound: yes("v2"), ..Hello::default() };
                return PeekFrame { sign: hello.to_sign(&host), host: hello.bound.then_some(host), ..frame(PeekStep::Sign) };
            }
            if said.get("ok").is_none() { return frame(PeekStep::Ignore); }
            if !yes("ok") || !yes("peek") { return frame(PeekStep::Close); }
            let held = match said.get("held") {
                None => 0,
                Some(n) => match n.int().and_then(|v| i32::try_from(v).ok()) {
                    Some(count) if count >= 0 => count,
                    _ => return frame(PeekStep::Close),
                },
            };
            PeekFrame { held, here: yes("here"), ..frame(PeekStep::Held) }
        }

        pub fn peek_reply(id: &str, key: &[u8], signature: &[u8], host: Option<&str>) -> String {
            let mut reply = Map::default();
            reply.set("id", id);
            reply.set("key", base64::encode(key));
            reply.set("sig", base64::encode(signature));
            reply.set("peek", true);
            if let Some(host) = host {
                reply.set("v", 2i64);
                reply.set("host", host);
            }
            Json::Map(reply).to_string()
        }

        /// True when the phone has taken the message, false for the generic notice, none to look
        /// again. Sign-in alone tells nothing while the phone is opening its conversations.
        pub fn peek_taken(said: bool, held: Option<i32>, here: bool, chats_open: Option<bool>) -> Option<bool> {
            if said || held == Some(0) { Some(true) }
            else if chats_open == Some(false) { Some(false) }
            else if here && chats_open == Some(true) { Some(true) }
            else { None }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_only() {
        let url = "wss://Relay.test:443/hub";
        assert_eq!(peek_hub(" "), HOME);
        assert_eq!(peek_frame(url, r#"{"hello":"0a0b"}"#).step, PeekStep::Close);
        assert_eq!(peek_frame(url, r#"{"hello":"zzz","peek":true}"#).step, PeekStep::Close);
        let challenge = peek_frame(url, r#"{"hello":"0a0b","peek":true,"v2":true}"#);
        assert_eq!(challenge.sign, b"ghost-hub v2 \x0arelay.test\x0a\x0b");
        let reply = peek_reply("maya", &[1], &[2], challenge.host.as_deref());
        let json = Json::read(&reply).unwrap();
        assert_eq!(json.get_str("host"), Some("relay.test"));
        assert_eq!(json.get("peek"), Some(&Json::Bool(true)));
        assert_eq!(peek_frame(url, r#"{"ok":true,"held":1}"#).step, PeekStep::Close);
        let answer = peek_frame(url, r#"{"ok":true,"peek":true,"held":1,"here":true}"#);
        assert_eq!(answer.step, PeekStep::Held);
        assert_eq!(answer.held, 1);
        assert_eq!(peek_taken(false, Some(answer.held), answer.here, Some(true)), Some(true));
        assert_eq!(peek_taken(false, None, false, Some(true)), None);
    }
}

#[test]
fn a_signed_in_phone_with_closed_chats_has_not_taken_the_message() {
    assert_eq!(peek_taken(false, Some(1), true, Some(false)), Some(false));
    assert_eq!(peek_taken(false, Some(1), true, None), None);
    assert_eq!(peek_taken(false, Some(1), true, Some(true)), Some(true));
    assert_eq!(peek_taken(false, Some(1), false, Some(true)), None);
    assert_eq!(peek_taken(false, Some(0), true, Some(false)), Some(true));
    assert_eq!(peek_taken(true, None, false, Some(false)), Some(true));
    assert_eq!(peek_taken(false, None, false, Some(false)), Some(false));
}
