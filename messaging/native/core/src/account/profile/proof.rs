//! Showing elsewhere who one is: an identity's name that other programs understand (a `did:key`), and a few words signed by
//! it, in lines that go wherever text goes and can be held to that name by anyone.
use crate::crypto::verify;
use crate::money::connect::base58;
use crate::text::{base64, units};
use crate::time::{DAY, day};

const BEGIN: &str = "-----BEGIN GHOST PROOF-----";
const END: &str = "-----END GHOST PROOF-----";
/// How long the words may be, and how long a text is read as a proof.
pub const MOST: usize = 280;
const MOST_READ: usize = 8192;

const DID: &str = "did:key:z";
/// What says that a key of the curve P-256 follows.
const P256: [u8; 2] = [0x80, 0x24];

pub fn did(key: &[u8; 33]) -> String {
    format!("{DID}{}", base58(&[&P256[..], key].concat()))
}

/// The key that a name is of; none for one of another kind.
pub fn key_of(did: &str) -> Option<[u8; 33]> {
    let text = units::trim(did).strip_prefix(DID)?;
    // Every compressed key with the two-byte code has this many digits.
    if text.len() != 48 {
        return None;
    }
    let all = unbase58(text)?;
    let key: &[u8; 33] = all.get(2..)?.try_into().ok()?;
    (all[..2] == P256 && matches!(key, [2 | 3, ..]) && base58(&all) == text).then_some(*key)
}

/// Reads the base58btc payload, keeping its leading zero bytes.
pub fn unbase58(text: &str) -> Option<Vec<u8>> {
    let mut bytes: Vec<u8> = Vec::new();
    for letter in text.bytes() {
        let mut carry = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz".iter().position(|it| *it == letter)? as u32;
        for byte in &mut bytes {
            carry += u32::from(*byte) * 58;
            *byte = carry as u8;
            carry >>= 8;
        }
        if carry != 0 {
            bytes.push(carry as u8)
        }
    }
    bytes.extend(text.bytes().take_while(|it| *it == b'1').map(|_| 0));
    bytes.reverse();
    Some(bytes)
}

/// Why words can't be signed so.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Not {
    Empty,
    Long,
    /// They have the line in them that a proof begins or ends with.
    Marked,
}

/// Words, held to a time: what is signed, and then the proof as it is passed on.
pub struct Statement {
    did: String,
    at: String,
    words: String,
}

impl Statement {
    pub fn new(words: &str, key: &[u8; 33], now: i64) -> Result<Self, Not> {
        let words = tidy(words);
        if words.is_empty() {
            return Err(Not::Empty);
        }
        if words.chars().count() > MOST {
            return Err(Not::Long);
        }
        if words.contains(BEGIN) || words.contains(END) {
            return Err(Not::Marked);
        }
        Ok(Self { did: did(key), at: time(now), words })
    }
    /// What the identity's key is to sign.
    pub fn to_sign(&self) -> String {
        format!("ghost-proof v1\n{}\n{}\n{}", self.did, self.at, self.words)
    }
    pub fn proof(&self, signature: &[u8]) -> String {
        let Self { did, at, words } = self;
        format!("{BEGIN}\nAccount: {did}\nSigned: {at}\nSignature: {}\n\n{words}\n{END}", base64::for_link(signature))
    }
}

/// What a proof says, once it was held to the key in it.
#[derive(Debug, PartialEq)]
pub struct Proven {
    pub key: [u8; 33],
    pub words: String,
    pub at: i64,
}

/// Why a text is no proof.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bad {
    NoProof,
    Long,
    /// A part of it is missing, or isn't what it was.
    Changed,
    /// The account isn't one that this version can read.
    Account,
    /// The words, the time or the account are not what was signed.
    Signature,
}

/// Text fields only. A parsed account and statement are never evidence of ownership.
#[derive(Default)]
pub(crate) struct Parsed {
    pub account: String,
    pub words: String,
    pub at: String,
    pub bad_line: Option<String>,
    signature: String,
}

pub(crate) fn parse(text: &str) -> Result<Parsed, Bad> {
    let text = lines(text);
    let after = text.split_once(BEGIN).ok_or(Bad::NoProof)?.1;
    let inside = after.split_once(END).ok_or(Bad::NoProof)?.0;
    if units::length(inside) + BEGIN.len() + END.len() > MOST_READ {
        return Err(Bad::Long);
    }
    let mut lines = inside.split('\n').map(trim).skip_while(|line| line.is_empty());
    let (mut account, mut at, mut signature) = ("", "", "");
    for line in lines.by_ref().take_while(|line| !line.is_empty()) {
        let Some((name, value)) = line.split_once(':') else {
            return Ok(Parsed { bad_line: Some(line.to_owned()), ..Parsed::default() });
        };
        match trim(name).to_lowercase().as_str() {
            "account" => account = trim(value),
            "signed" => at = trim(value),
            "signature" => signature = trim(value),
            _ => {}
        }
    }
    let words = tidy(&lines.collect::<Vec<_>>().join("\n"));
    Ok(Parsed { account: account.into(), words, at: at.into(), signature: signature.into(), bad_line: None })
}

/// Finds a proof in a text and checks it.
pub fn check(text: &str) -> Result<Proven, Bad> {
    let Parsed { account, words, at, signature, bad_line } = parse(text)?;
    if bad_line.is_some() {
        return Err(Bad::Changed);
    }
    let key = key_of(&account).ok_or(Bad::Account)?;
    let signature = base64::from_link(&signature.replace('+', "-").replace('/', "_")).filter(|it| it.len() == 64).ok_or(Bad::Changed)?;
    let signed_at = read_time(&at).ok_or(Bad::Changed)?;
    let it = Statement { did: account, at, words };
    if !verify(&key, it.to_sign().as_bytes(), &signature) {
        return Err(Bad::Signature);
    }
    Ok(Proven { key, words: it.words, at: signed_at })
}

fn lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}
fn trim(line: &str) -> &str {
    line.trim_matches([' ', '\t'])
}
/// Without the gaps around each line, and the empty lines around all: what an app on the way may change.
pub fn tidy(text: &str) -> String {
    let text = lines(text).split('\n').map(trim).collect::<Vec<_>>().join("\n");
    text.trim_matches('\n').into()
}

pub(crate) fn time(at: i64) -> String {
    let seconds = at.rem_euclid(DAY) / 1000;
    format!("{}T{:02}:{:02}:{:02}Z", day(at), seconds / 3600, seconds / 60 % 60, seconds % 60)
}
/// A time as `time` writes it; none for one that is on no calendar.
pub(crate) fn read_time(text: &str) -> Option<i64> {
    let digits = |from: usize, to: usize| text.get(from..to).filter(|it| it.bytes().all(|c| c.is_ascii_digit()))?.parse::<i64>().ok();
    let [year, month, day] = [digits(0, 4)?, digits(5, 7)?, digits(8, 10)?];
    // Months are counted from March, as `day` does.
    let year = year - i64::from(month < 3);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = year * 365 + year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400) + of_year - 719_468;
    let at = days * DAY + (digits(11, 13)? * 3600 + digits(14, 16)? * 60 + digits(17, 19)?) * 1000;
    (time(at) == text).then_some(at)
}
