//! The phone end of the API link. Each connection and each retry has a new number.
//! Neither a late answer nor a late close from an old socket belongs to the next one.
use crate::crypto::{hkdf, random, seal, unseal};
use crate::files::{hex, is_hex, unhex};
use crate::json::Json;
use crate::relays::choice::HOME;
use crate::running::Core;
use crate::text::units;
use crate::time::SECOND;
use crate::{calls, names, wire};
use zeroize::Zeroizing;

const PREFIX: &str = "ghostapi1:";
const SALT: &[u8] = b"ghost-api v1";
const BOUND: &[u8] = b"ghost-api-v1";

names! {
    pub enum ApiPhase { Off, Connecting, Waiting, Connected, Refused, Retry }
}
wire! {
    pub struct ApiLink {
        pub line: u32,
        pub phase: ApiPhase,
        pub seconds: i64,
        pub why: String,
    }
}

#[derive(Default)]
pub(super) struct Link {
    line: u32,
    base: String,
    secret: Zeroizing<Vec<u8>>,
    tries: u32,
    state: Option<ApiLink>,
}

fn derived(secret: &[u8], label: &[u8]) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(hkdf(secret, SALT, label, 32))
}

calls! {
    now {
        pub fn api_new_secret() -> String { format!("{PREFIX}{}", hex(&random::<32>())) }
        pub fn api_secret(connection: &str) -> Option<Vec<u8>> {
            let raw = units::trim(connection).strip_prefix(PREFIX)?;
            is_hex(raw, 64).then(|| unhex(raw)).flatten()
        }
        pub fn api_key(secret: &[u8]) -> Vec<u8> {
            derived(secret, b"seal key").to_vec()
        }
        pub fn api_connection(kept: &str) -> String {
            if api_secret(kept).is_some() { kept.into() } else { api_new_secret() }
        }
        pub fn api_channel(secret: &[u8]) -> String { hex(&derived(secret, b"relay channel")[..16]) }
        pub fn api_relay_token(secret: &[u8]) -> String { hex(&derived(secret, b"relay token")) }
        pub fn api_seal(secret: &[u8], clear: &[u8]) -> Vec<u8> {
            if secret.len() != 32 { return Vec::new() }
            seal(&derived(secret,b"seal key"), BOUND, clear)
        }
        pub fn api_open(secret: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
            if secret.len() != 32 { return None }
            unseal(&derived(secret,b"seal key"), BOUND, sealed)
        }
        pub fn api_relay_base(hub: &str) -> String {
            let base = hub.strip_suffix("/hub").or_else(|| HOME.strip_suffix("/hub")).unwrap_or_default();
            format!("{base}/relay")
        }
    }
    turn {
        /// Apply the current choice, closing any previous line and cancelling a waiting retry.
        pub fn api_remote(core: &mut Core, base: &str, connection: Option<&str>) {
            let secret = Zeroizing::new(connection.and_then(api_secret).unwrap_or_default());
            let link = &mut core.api.link;
            if link.base == base && *link.secret == *secret && link.live() { return }
            link.base = base.into();
            link.secret = secret;
            link.tries = 0;
            core.not_later("api");
            connect(core);
        }
        /// The URL for this dial and the authentication line to give once open.
        pub fn api_dial(core: &mut Core, line: u32) -> Option<Vec<String>> {
            let link = &core.api.link;
            if link.line != line || !link.live() { return None }
            let url = format!("{}/{}",link.base,api_channel(&link.secret));
            let auth = crate::json!({"auth":api_relay_token(&link.secret), "role":"phone"});
            Some(vec![url,auth.to_string()])
        }
        pub fn api_control(core: &mut Core, line: u32, text: &str) {
            let link = &mut core.api.link;
            if line != link.line || !link.live() { return }
            let Some(said) = Json::read(text) else { return };
            if said.get("ok").and_then(Json::bool) == Some(false) {
                link.set(ApiPhase::Refused, 0, said.get_str("err").unwrap_or("no reason given").into());
            } else if let Some(peer) = said.get("peer") {
                link.tries = 0;
                link.set(if peer.bool() == Some(true) { ApiPhase::Connected } else { ApiPhase::Waiting }, 0, String::new());
            }
        }
        pub fn api_lost(core: &mut Core, line: u32, why: &str) {
            let link = &mut core.api.link;
            if link.line != line || !link.live() { return }
            link.tries = (link.tries + 1).min(5);
            let seconds = (2i64 << link.tries).min(60);
            let why = if units::length(why) > 80 { format!("{}…",units::cut(why,80)) } else { why.to_owned() };
            link.set(ApiPhase::Retry, seconds, why);
            core.later("api",seconds*SECOND,connect);
        }
        pub fn api_received(core: &mut Core, line: u32, sealed: &[u8]) -> Option<String> {
            let link = &core.api.link;
            if line != link.line || !link.live() { return None }
            let clear = Zeroizing::new(api_open(&link.secret,sealed)?);
            Some(std::str::from_utf8(&clear).unwrap_or_default().to_owned())
        }
        pub fn api_reply(core: &mut Core, line: u32, answer: &str) -> Option<Vec<u8>> {
            let link = &core.api.link;
            (line == link.line && link.live()).then(|| api_seal(&link.secret, answer.as_bytes()))
        }
    }
    watch {
        pub fn api_link(core: &Core) -> ApiLink {
            core.api.link.state.clone().unwrap_or(ApiLink { line: 0, phase: ApiPhase::Off, seconds: 0, why: String::new() })
        }
    }
}

impl Link {
    fn live(&self) -> bool {
        self.state.as_ref().is_some_and(|s| !matches!(s.phase, ApiPhase::Retry | ApiPhase::Off))
    }
    fn set(&mut self, phase: ApiPhase, seconds: i64, why: String) {
        self.state = Some(ApiLink { line: self.line, phase, seconds, why });
    }
}
fn connect(core: &mut Core) {
    let link = &mut core.api.link;
    link.line = link.line.wrapping_add(1);
    link.set(if link.secret.is_empty() { ApiPhase::Off } else { ApiPhase::Connecting }, 0, String::new());
}
