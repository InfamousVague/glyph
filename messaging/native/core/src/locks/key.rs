//! A security key's word that it was touched just now (WebAuthn, ES256). The system asks the key; whether what it says
//! holds is found here, against the public key kept when it was added.
use crate::crypto::{sha256, verify};
use crate::json;
use crate::json::Json;
use crate::text::base64;

/// Whom a key signs for: the site the apps are tied to.
const SITE: &str = "satellite.im";
/// How deep a key's own form may lie in itself. A public key is one map of numbers.
const DEEPEST: usize = 8;

/// What the system gives back of a key it asked, each part in base64 as links have it.
#[derive(Clone, Default)]
pub struct Answer {
    pub id: String,
    /// Of a key just made: its public key, or what it is in ([`attested`]).
    pub public: Option<String>,
    /// What the key says of itself: whom it signed for, whether it was touched and how often it has signed.
    pub seen: Option<String>,
    pub signature: Option<String>,
    /// What the system had it sign, where it didn't take the hash it was given ([`client_hash`]).
    pub client: Option<String>,
    /// The system's own refusal.
    pub error: Option<String>,
}

/// The hash a system that takes one is given to have signed.
pub fn client_hash(challenge: &[u8]) -> Vec<u8> {
    let said = json!({"type": "webauthn.get", "challenge": base64::for_link(challenge), "origin": format!("https://{SITE}")});
    sha256(said.to_string().as_bytes())
}

/// Whether the key at `point` signed `challenge` and was touched for it.
pub fn is_signed(point: &[u8; 64], seen: &[u8], signature: &[u8], challenge: &[u8], client: Option<&[u8]>) -> bool {
    let touched = seen.len() >= 37 && seen[..32] == sha256(SITE.as_bytes()) && seen[32] & 1 != 0;
    let hash = match client {
        Some(said) if names(said, challenge) => sha256(said),
        Some(_) => return false,
        None => client_hash(challenge),
    };
    touched && plain(signature).is_some_and(|signature| verify(&[&[4], &point[..]].concat(), &[seen, &hash].concat(), &signature))
}

/// Whether what the system had signed is this challenge.
fn names(client: &[u8], challenge: &[u8]) -> bool {
    let said = std::str::from_utf8(client).ok().and_then(Json::read);
    said.is_some_and(|it| it.get_str("type") == Some("webauthn.get") && it.get_str("challenge") == Some(&*base64::for_link(challenge)))
}

/// How often a key has signed; 0 where it doesn't count.
pub fn count(seen: &[u8]) -> i64 {
    seen.get(33..37).map_or(0, |four| four.iter().fold(0, |all, byte| all << 8 | i64::from(*byte)))
}

/// A signature's two numbers, 32 bytes each, from the form a key writes them in (DER).
fn plain(der: &[u8]) -> Option<[u8; 64]> {
    let [0x30, length, rest @ ..] = der else { return None };
    let (mut rest, mut out) = ((rest.len() == usize::from(*length)).then_some(rest)?, [0; 64]);
    for number in out.chunks_mut(32) {
        let [2, length, after @ ..] = rest else { return None };
        let (digits, after) = after.split_at_checked(usize::from(*length))?;
        let digits = &digits[digits.iter().take_while(|digit| **digit == 0).count()..];
        number.get_mut(32usize.checked_sub(digits.len())?..)?.copy_from_slice(digits);
        rest = after;
    }
    rest.is_empty().then_some(out)
}

/// The public key in what a key said of itself as it was made, after whom it is for, its maker and its id.
pub fn attested(seen: &[u8]) -> Option<[u8; 64]> {
    let is_there = seen.len() >= 55 && seen[32] & 0x40 != 0;
    point(seen.get(55 + (usize::from(*seen.get(53)?) << 8 | usize::from(*seen.get(54)?))..).filter(|_| is_there)?)
}

/// The point of a P-256 public key, in the form keys give theirs (COSE).
pub fn point(cose: &[u8]) -> Option<[u8; 64]> {
    let Cbor::Map(all) = Reader(cose).item(0)? else { return None };
    // Of two under one number the later counts.
    let of = |number: i64| all.iter().rev().find(|(it, _)| *it == number).map(|(_, one)| one);
    let is = |number, what| matches!(of(number), Some(Cbor::Int(it)) if *it == what);
    let half = |number| if let Some(Cbor::Bytes(it)) = of(number) { it.first_chunk::<32>().filter(|_| it.len() == 32) } else { None };
    let (x, y) = half(-2).zip(half(-3)).filter(|_| is(1, 2) && is(3, -7) && is(-1, 1))?;
    [&x[..], y].concat().try_into().ok()
}

/// As much of CBOR as a public key is written in.
enum Cbor<'a> {
    Int(i64),
    Bytes(&'a [u8]),
    Map(Vec<(i64, Self)>),
    Other,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: i64) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(usize::try_from(count).ok()?)?;
        self.0 = rest;
        Some(taken)
    }

    fn item(&mut self, deep: usize) -> Option<Cbor<'a>> {
        let head = self.take(1).filter(|_| deep < DEEPEST)?[0];
        let number = match head & 31 {
            small @ 0..24 => i64::from(small),
            size @ 24..28 => self.take(1 << (size - 24))?.iter().fold(0, |all, byte| all << 8 | i64::from(*byte)),
            _ => return None,
        };
        Some(match head >> 5 {
            0 => Cbor::Int(number),
            1 => Cbor::Int(!number),
            2 => Cbor::Bytes(self.take(number)?),
            3 => std::str::from_utf8(self.take(number)?).ok().map(|_| Cbor::Other)?,
            // Each takes a byte at least, so what is too long ends here.
            4 => (0..number).try_for_each(|_| self.item(deep + 1).map(|_| ())).map(|()| Cbor::Other)?,
            5 => {
                let mut all = Vec::new();
                for _ in 0..number {
                    let (key, one) = (self.item(deep + 1)?, self.item(deep + 1)?);
                    if let Cbor::Int(key) = key {
                        all.push((key, one));
                    }
                }
                Cbor::Map(all)
            }
            _ => return None,
        })
    }
}
