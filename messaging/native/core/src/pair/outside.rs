//! The words and bytes shared by a phone and a computer.
use crate::crypto::{self, hkdf, p256};
use crate::files::hex;
use crate::json::Json;
use crate::text::base64::{decode, encode, for_link, from_link};
use crate::{calls, json};
use zeroize::Zeroizing;

pub const MAX: usize = 1 << 20;
const FRAME: &[u8] = b"ghost-desk-v1";
const REST: &[u8] = b"ghost-desk-rest-v1";
const LINK: &str = "ghostmsg://pair/";
const TAG: &str = "GHOSTPAIR1:";

pub type Secret = Zeroizing<Vec<u8>>;

pub fn mode(text: &str) -> bool {
    matches!(text, "local" | "relay" | "both")
}

pub fn short(text: &str) -> String {
    crate::text::units::cut(text, 60).to_owned()
}

pub fn derive(key: &[u8], label: &str) -> Secret {
    Zeroizing::new(crypto::hmac(key, format!("ghost-desk {label}\x01").as_bytes()))
}

fn expand(secret: &[u8], salt: &[u8], label: &str) -> Secret {
    Zeroizing::new(hkdf(secret, salt, label.as_bytes(), 32))
}

fn named(key: &[u8], label: &str, length: usize) -> String {
    let bytes = if key.len() == 16 { expand(key, b"ghost-desk pairing", label) } else { derive(key, label) };
    hex(&bytes[..length])
}

pub fn id(key: &[u8]) -> String {
    named(key, "id", 8)
}

pub fn code(key: &[u8]) -> String {
    let digits = u32::from_be_bytes(derive(key, "code")[..4].try_into().expect("four bytes")) % 1_000_000;
    format!("{digits:06}")
}

pub fn generation(key: &[u8]) -> String {
    named(key, "gen", 4)
}

pub fn agree(own: &[u8], peer: &[u8], secret: &[u8]) -> Option<Secret> {
    if secret.len() != 16 {
        return None;
    }
    let mine = crypto::public_key(own)?;
    let mut ikm = Zeroizing::new(p256::agree(own, peer)?);
    ikm.extend_from_slice(secret);
    let salt = if mine.as_slice() < peer { [&mine[..], peer] } else { [peer, &mine[..]] }.concat();
    Some(expand(&ikm, &salt, "ghost-messaging desktop v1"))
}

pub struct Offer {
    pub public: Vec<u8>,
    pub secret: Secret,
    pub name: String,
    pub mode: String,
    pub relay: String,
}

impl Offer {
    pub fn read(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.len() > MAX {
            return None;
        }
        let body = text.strip_prefix(TAG).or_else(|| text.get(..LINK.len())?.eq_ignore_ascii_case(LINK).then(|| &text[LINK.len()..]))?;
        let bytes = Zeroizing::new(from_link(body.trim())?);
        let o = Zeroizing::new(Json::read(std::str::from_utf8(&bytes).ok()?)?);
        let public = decode(o.get_str("k")?)?;
        p256::public_point(&public)?;
        let secret = Zeroizing::new(decode(o.get_str("s")?)?);
        let how = o.maybe_str("m")?.unwrap_or_else(|| "both".into());
        if secret.len() != 16 || !mode(&how) {
            return None;
        }
        let name = short(o.get_str("n").unwrap_or_default());
        Some(Self {
            public,
            secret,
            name: if name.trim().is_empty() { "A computer".into() } else { name },
            mode: how,
            relay: o.get_str("r").unwrap_or_default().trim().into(),
        })
    }

    pub fn as_text(&self, link: bool) -> String {
        let words = Zeroizing::new(
            json!({"k":encode(&self.public),"s":encode(&self.secret),"n":self.name.as_str(),"m":self.mode.as_str(),"r":self.relay.as_str()}),
        );
        format!("{}{}", if link { LINK } else { TAG }, for_link(words.secret().as_bytes()))
    }
}

pub struct Channel {
    send: Secret,
    receive: Secret,
    sent: u64,
    got: u64,
}

fn nonce(n: u64) -> [u8; 12] {
    let mut bytes = [0; 12];
    bytes[4..].copy_from_slice(&n.to_be_bytes());
    bytes
}

impl Channel {
    pub fn open(phone: bool, key: &[u8], own: &[u8], peer: &[u8], desk_nonce: &[u8], phone_nonce: &[u8]) -> Option<(Self, Secret)> {
        if key.len() != 32 || desk_nonce.len() != 16 || phone_nonce.len() != 16 {
            return None;
        }
        let shared = Zeroizing::new(p256::agree(own, peer)?);
        let ikm = Zeroizing::new([key, &shared[..]].concat());
        let salt = [desk_nonce, phone_nonce].concat();
        let mut send = expand(&ikm, &salt, "d2p");
        let mut receive = expand(&ikm, &salt, "p2d");
        if phone {
            std::mem::swap(&mut send, &mut receive)
        }
        let next = expand(&expand(&ikm, &salt, "next"), key, "ghost-desk link v2");
        Some((Self { send, receive, sent: 0, got: 0 }, next))
    }

    pub fn seal(&mut self, value: &Json) -> Option<Vec<u8>> {
        let text = value.secret();
        if text.len() > MAX - 17 {
            return None;
        }
        let body = crypto::seal_at(&self.send, &nonce(self.sent), FRAME, text.as_bytes());
        self.sent = self.sent.checked_add(1)?;
        Some([&[2][..], &body].concat())
    }

    pub fn read(&mut self, frame: &[u8]) -> Option<Json> {
        if frame.len() > MAX {
            return None;
        }
        let bytes = Zeroizing::new(crypto::seals::unseal_at(&self.receive, &nonce(self.got), FRAME, frame.strip_prefix(&[2])?)?);
        let m = Json::read(std::str::from_utf8(&bytes).ok()?)?;
        self.got = self.got.checked_add(1)?;
        Some(m)
    }
}

pub fn hello(body: Json) -> Vec<u8> {
    [&[1][..], body.to_string().as_bytes()].concat()
}

pub fn greeting(frame: &[u8]) -> Option<Json> {
    if frame.len() > MAX {
        return None;
    }
    let value = Json::read(std::str::from_utf8(frame.strip_prefix(&[1])?).ok()?)?;
    value.map()?;
    Some(value)
}

pub fn keys(nonce: &[u8], own: &[u8]) -> Option<Json> {
    Some(json!({"v":1,"n":encode(nonce),"e":encode(&crypto::public_key(own)?)}))
}

pub fn request(call: i64, method: &str, args: Option<Json>) -> Json {
    json!({"t":"req","id":call,"m":method}).and("a", args)
}

pub fn reply(call: i64, value: Result<Json, &str>) -> Json {
    let mut answer = match value {
        Ok(v) => json!({"t":"res","id":call,"ok":true,"r":v}),
        Err(e) => json!({"t":"res","id":call,"ok":false,"e":e}),
    };
    if answer.secret().len() > MAX - 1024 {
        answer = json!({"t":"res","id":call,"ok":false,"e":"Too much to send at once"});
    }
    answer
}

pub fn event(name: &str, args: Option<Json>) -> Json {
    json!({"t":"ev","m":name}).and("a", args)
}

calls! {
    now {
        /// The id or relay credential for an offer or a saved key.
        pub fn pair_label(key: &[u8], label: &str) -> Option<String> {
            if !matches!(key.len(), 16 | 32) {
                return None;
            }
            Some(match label {
                "id" => id(key),
                "relay channel" => named(key, label, 16),
                "relay token" => named(key, label, 32),
                "code" if key.len() == 32 => code(key),
                "gen" if key.len() == 32 => generation(key),
                _ => return None,
            })
        }
        /// The cache worker keeps only this derived key.
        pub fn pair_cache_key(key: &[u8]) -> Option<Vec<u8>> {
            (key.len() == 32).then(|| derive(key, "cache").to_vec())
        }
        /// The worker runs on its own thread. Its key is already a cache key.
        pub fn pair_cache_record(key: &[u8], value: &[u8], read: bool) -> Option<Vec<u8>> {
            if key.len() != 32 {
                return None;
            }
            if read { crypto::unseal(key, REST, value) } else { Some(crypto::seal(key, REST, value)) }
        }
        /// The first stable key made from a displayed pairing offer.
        pub fn pair_shared(own: &[u8], peer: &[u8], secret: &[u8]) -> Option<Vec<u8>> {
            Some(agree(own, peer, secret)?.to_vec())
        }
        /// Used by hosts that already made an ephemeral key for their hello.
        pub fn pair_keys(key: &[u8], own: &[u8], peer: &[u8], desk_nonce: &[u8], phone_nonce: &[u8]) -> Option<Vec<Vec<u8>>> {
            let (line, next) = Channel::open(false, key, own, peer, desk_nonce, phone_nonce)?;
            Some(vec![line.send.to_vec(), line.receive.to_vec(), next.to_vec()])
        }
        /// A frame for a host that supplies the directional key and counter.
        pub fn pair_body(key: &[u8], number: i64, value: &[u8], read: bool) -> Option<Vec<u8>> {
            if key.len() != 32 || number < 0 {
                return None;
            }
            let nonce = nonce(number as u64);
            if read { crypto::seals::unseal_at(key, &nonce, FRAME, value) } else { Some(crypto::seal_at(key, &nonce, FRAME, value)) }
        }
        /// What scanning the code would offer, without keeping it.
        pub fn pair_peek(text: &str) -> Option<String> {
            let o = Offer::read(text)?;
            Some(json!({"name":o.name,"mode":o.mode,"relay":o.relay,"k":encode(&o.public),"s":encode(&o.secret)}).to_string())
        }
        /// A pairing as a link or as words.
        pub fn pair_words(public: &[u8], secret: &[u8], name: &str, mode_name: &str, relay: &str, link: bool) -> Option<String> {
            p256::public_point(public)?;
            if secret.len() != 16 || !mode(mode_name) {
                return None;
            }
            Some(
                Offer { public: public.to_vec(), secret: Zeroizing::new(secret.to_vec()), name: name.into(), mode: mode_name.into(), relay: relay.into() }
                    .as_text(link),
            )
        }
        /// A pairing's id, channel and relay greeting. During pairing the secret is sixteen bytes, afterwards the stable key.
        pub fn pair_relay(key: &[u8], phone: bool, base: &str) -> Option<String> {
            if !matches!(key.len(), 16 | 32) {
                return None;
            }
            let channel = named(key, "relay channel", 16);
            let url = format!("{}/{channel}", base.trim().trim_end_matches('/'));
            let auth = json!({"auth":named(key,"relay token",32),"role":if phone{"phone"}else{"desk"}}).and("temp", (key.len() == 16).then_some(true));
            Some(json!({"id":id(key),"channel":channel,"url":url,"hello":auth}).to_string())
        }
        /// A frame with its length for a local connection.
        pub fn pair_tcp(frame: &[u8]) -> Option<Vec<u8>> {
            (1..=MAX).contains(&frame.len()).then(|| [&(frame.len() as u32).to_be_bytes()[..], frame].concat())
        }
        /// The body length, or zero to close the connection.
        pub fn pair_length(head: &[u8]) -> u32 {
            head.try_into().ok().map(u32::from_be_bytes).filter(|&n| n <= MAX as u32).unwrap_or_default()
        }
    }
    aside {
        /// A record for the computer's cache, sealed under the pairing's stable key.
        pub fn pair_cache(key: &[u8], clear: &[u8]) -> Option<Vec<u8>> {
            (key.len() == 32).then(|| crypto::seal(&derive(key, "cache"), REST, clear))
        }
        /// Opens a kept record, including one kept before the connection changed keys.
        pub fn pair_recall(key: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
            if key.len() != 32 {
                return None;
            }
            crypto::unseal(&derive(key, "cache"), REST, sealed)
        }
    }
}
