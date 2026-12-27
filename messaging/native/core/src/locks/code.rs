//! The codes of an authenticator app (RFC 6238), and base 32, in which it is given its secret.
use crate::crypto::{random, same};
use crate::text::is_gap;
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use zeroize::Zeroizing;

/// How long a code holds, in milliseconds.
const STEP: i64 = 30_000;
const LETTERS: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// The step whose code was typed, of now's and the one either side: a clock may be a little off. None at or before
/// `after`, whose code was used, is taken again.
pub fn step_of(secret: &[u8], typed: &str, now: i64, after: i64) -> Option<i64> {
    let at = now / STEP;
    (at - 1..=at + 1).filter(|step| *step > after).find(|step| same(code(secret, *step).as_bytes(), typed.as_bytes()))
}

pub fn code(secret: &[u8], step: i64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("a key of any length");
    mac.update(&step.to_be_bytes());
    let mac = mac.finalize().into_bytes();
    let at = usize::from(mac[19] & 15);
    let number = u32::from_be_bytes([mac[at] & 127, mac[at + 1], mac[at + 2], mac[at + 3]]);
    format!("{:06}", number % 1_000_000)
}

/// A secret for an authenticator app, in base 32.
pub fn new_secret() -> Zeroizing<String> {
    base32(&*Zeroizing::new(random::<20>()))
}

/// What an authenticator app reads the secret from, as a picture: `who` is the name it lists it under.
pub fn link(secret: &str, who: &str) -> Zeroizing<String> {
    let plain = |c: u8| c.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&c);
    let who: String = who.bytes().map(|c| if plain(c) { char::from(c).to_string() } else { format!("%{c:02X}") }).collect();
    Zeroizing::new(format!("otpauth://totp/Uplink%3A{who}?secret={secret}&issuer=Uplink&algorithm=SHA1&digits=6&period=30"))
}

pub fn base32(bytes: &[u8]) -> Zeroizing<String> {
    let bit = |at: usize| bytes.get(at / 8).map_or(0, |byte| byte >> (7 - at % 8) & 1);
    let letters = (0..bytes.len() * 8).step_by(5).map(|at| (at..at + 5).fold(0, |five, at| five << 1 | bit(at)));
    Zeroizing::new(letters.map(|five| char::from(LETTERS[usize::from(five)])).collect())
}

/// Its gaps, its case and the `=` at its end count for nothing. None for what is no base 32, or nothing.
pub fn read_base32(text: &str) -> Option<Zeroizing<Vec<u8>>> {
    let letters = text.chars().filter(|c| !is_gap(*c) && *c != '=');
    let fives = letters.map(|c| LETTERS.iter().position(|it| char::from(*it) == c.to_ascii_uppercase()));
    let fives = Zeroizing::new(fives.map(|five| Some(five? as u8)).collect::<Option<Vec<u8>>>()?);
    let byte = |at: usize| (at..at + 8).fold(0, |byte, at| byte << 1 | fives[at / 5] >> (4 - at % 5) & 1);
    (!fives.is_empty()).then(|| Zeroizing::new((0..fives.len() * 5 / 8).map(|at| byte(at * 8)).collect()))
}
