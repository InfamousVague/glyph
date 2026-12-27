//! What each author signs of what they say in a space, and how many signatures are checked. A seal is the author's public
//! key and their signature in base64, so whoever is handed someone's words can tell they are theirs. What is signed starts
//! with its kind, and names its room and its author, so it passes for nothing said elsewhere or by anyone else.
//! `vectors/space_seals_vectors.json` has the bytes.
use super::is_hex;
use super::message::Mention;
use crate::crypto::{is_key, name_of, sha256, verify};
use crate::files::{hex, unhex};
use crate::json::{Json, Map};
use crate::text::base64;
use std::collections::{HashMap, VecDeque};
use std::fmt::Write;

/// The latest time, and the largest whole number, every device writes the same.
const LATEST: i64 = (1 << 53) - 1;
/// How many answers are remembered.
const KNOWN: usize = 4096;

/// What of a message its seal covers besides its words. The words are hashed apart, so that an edit can stand in for them.
const FRAME: [&str; 13] = ["id", "at", "n", "th", "a", "st", "vo", "pl", "pn", "rp", "cb", "pr", "em"];

/// JSON in the one form every device makes of it: keys in order, nothing between the parts, `1.0` as `1`, and any number
/// that is not whole, or past 2^53, as `f` and the 16 hex digits of its bits.
pub fn canonical(j: &Json) -> String {
    let mut out = String::new();
    write(&j.sorted(), &mut out);
    out
}

fn write(j: &Json, out: &mut String) {
    let small = |it: f64| it.abs() <= (LATEST + 1) as f64;
    match j {
        Json::Int(it) if small(*it as f64) => write!(out, "{it}").expect("room"),
        Json::Real(it) if small(*it) && it.trunc() == *it => write!(out, "{}", *it as i64).expect("room"),
        Json::Int(_) | Json::Real(_) => write!(out, "f{:016x}", j.real().unwrap_or_default().to_bits()).expect("room"),
        Json::Text(_) | Json::Halves(_) => quote(&j.text().unwrap_or_default(), out),
        Json::List(all) => {
            out.push('[');
            for (i, one) in all.iter().enumerate() {
                out.push_str(if i > 0 { "," } else { "" });
                write(one, out);
            }
            out.push(']');
        }
        Json::Map(all) => {
            out.push('{');
            for (i, (key, one)) in all.0.iter().enumerate() {
                out.push_str(if i > 0 { "," } else { "" });
                quote(key, out);
                out.push(':');
                write(one, out);
            }
            out.push('}');
        }
        Json::Null | Json::Bool(_) => j.write(out),
    }
}

fn quote(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\0'..' ' => write!(out, "\\u{:04x}", u32::from(c)).expect("room"),
            _ => out.push(c),
        }
    }
    out.push('"');
}

/// The hash of a message's words and of who they mention: what a message's seal and an edit's both cover.
pub fn words_hash(text: &str, mentions: &[Mention]) -> [u8; 32] {
    let words = crate::json!({"mn": mentions.iter().map(Mention::write).collect::<Vec<_>>(), "w": text});
    hash(canonical(&words).as_bytes())
}

/// What an author signs of a message: `message` is its JSON as said, `words` the hash of the words it had then.
pub fn message_words(room: &str, author: &str, message: &Map, words: &[u8; 32]) -> Option<Vec<u8>> {
    let frame = message.0.iter().filter(|(key, one)| FRAME.contains(&&**key) && !one.is_null()).cloned().collect();
    let mut out = lay("msg", &[room, author])?;
    out.extend(hash(canonical(&Json::Map(Map(frame))).as_bytes()));
    out.extend(words);
    Some(out)
}

pub fn edit_words(room: &str, editor: &str, id: &str, at: i64, words: &[u8; 32]) -> Option<Vec<u8>> {
    let mut out = lay("edit", &[room, editor, id])?;
    out.extend(time(at)?);
    out.extend(words);
    Some(out)
}

pub fn delete_words(room: &str, by: &str, id: &str) -> Option<Vec<u8>> {
    lay("del", &[room, by, id])
}

/// None for a vote that can't be signed: more than 255 choices, or one that no poll has.
pub fn vote_words(room: &str, voter: &str, poll: &str, at: i64, choices: &[i64]) -> Option<Vec<u8>> {
    let mut out = lay("vote", &[room, voter, poll])?;
    out.extend(time(at)?);
    out.push(choices.len().try_into().ok()?);
    for choice in choices {
        out.push((*choice).try_into().ok()?);
    }
    Some(out)
}

pub fn reaction_words(room: &str, who: &str, message: &str, emoji: &str, on: bool, at: i64) -> Option<Vec<u8>> {
    let mut out = lay("react", &[room, who, message, emoji])?;
    out.push(on.into());
    out.extend(time(at)?);
    Some(out)
}

/// The kind, then each text after its length in two bytes. None where one is longer than those can say.
fn lay(kind: &str, texts: &[&str]) -> Option<Vec<u8>> {
    let mut out = format!("uplink-space {kind} v1\n").into_bytes();
    for text in texts {
        out.extend(u16::try_from(text.len()).ok()?.to_be_bytes());
        out.extend(text.as_bytes());
    }
    Some(out)
}

fn time(at: i64) -> Option<[u8; 8]> {
    (0..=LATEST).contains(&at).then(|| at.to_be_bytes())
}

fn hash(bytes: &[u8]) -> [u8; 32] {
    sha256(bytes).try_into().expect("32 bytes")
}

/// A key and what it signed, as a seal.
pub fn pack(key: &[u8], signature: &[u8]) -> String {
    base64::encode(&[key, signature].concat())
}

fn unpack(seal: &str) -> Option<([u8; 33], [u8; 64])> {
    let bytes = base64::exactly::<97>(seal).filter(|it| matches!(it[0], 2 | 3))?;
    Some((bytes[..33].try_into().ok()?, bytes[33..].try_into().ok()?))
}

/// Whose a seal is, by its key; none for what is no seal.
pub fn signer(seal: &str) -> Option<String> {
    name_of(&unpack(seal)?.0)
}

/// A signature to check: whose it says it is, over what.
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub by: [u8; 33],
    pub message: Vec<u8>,
    pub signature: [u8; 64],
}

/// What is to be checked before `seal` counts as `who`'s over `words`. None where it can't be theirs: it is no seal, its key
/// is someone else's, or there are no such words.
pub fn check(seal: &str, who: &str, words: Option<Vec<u8>>) -> Option<Check> {
    let (by, signature) = unpack(seal)?;
    (name_of(&by)? == who).then_some(Check { by, message: words?, signature })
}

/// The newest answers, since the same message comes live and again in every history.
#[derive(Default)]
pub struct Known {
    pub(super) answers: HashMap<[u8; 32], bool>,
    oldest_first: VecDeque<[u8; 32]>,
}

impl Known {
    /// Which of a lot hold, each answered as it is come to: a lot larger than what is remembered is still answered whole.
    pub fn check(&mut self, lot: &[Check]) -> Vec<bool> {
        lot.iter().map(|one| self.holds(one)).collect()
    }

    fn holds(&mut self, one: &Check) -> bool {
        let name = hash(&[&one.by[..], &one.signature, &one.message].concat());
        if let Some(had) = self.answers.get(&name) {
            return *had;
        }
        let holds = verify(&one.by, &one.message, &one.signature);
        if self.oldest_first.len() == KNOWN
            && let Some(oldest) = self.oldest_first.pop_front()
        {
            self.answers.remove(&oldest);
        }
        self.oldest_first.push_back(name);
        self.answers.insert(name, holds);
        holds
    }
}

/// The SDK signs the same packets in its own way, over their text: `sg`, beside a seal of ours where a page has to believe
/// it. These are a packet's fields as they are signed so, with the signer's key last.
pub fn sdk_fields(packet: &Map, key: &[u8]) -> Map {
    let mut out = Map(packet.0.iter().filter(|(name, _)| !matches!(&**name, "t" | "sg" | "k")).cloned().collect());
    out.set("k", hex(key));
    out
}

pub fn sdk_words(room: &str, kind: &str, fields: &Map) -> Vec<u8> {
    format!("ghost-hangout signed v1|{room}|{kind}|{}", Json::Map(fields.clone())).into_bytes()
}

/// The packet as it goes: the SDK reads its text to the letter, `t` and `sg` and then what was signed.
pub fn sdk_packet(kind: &str, fields: Map, signature: &[u8]) -> Map {
    let mut out = Map(vec![("t".into(), kind.into()), ("sg".into(), hex(signature).into())]);
    out.0.extend(fields.0);
    out
}

/// What is to be checked of the SDK's signature on a packet, by its own text and what was read from it. None where `from`
/// did not sign it so.
pub fn sdk_check(text: &str, packet: &Map, room: &str, from: &str) -> Option<Check> {
    let [kind, signature, key] = ["t", "sg", "k"].map(|name| packet.get(name).and_then(Json::str));
    let (kind, signature, key) = (kind?, signature?, key?);
    let rest = text.strip_prefix(&format!("{{\"t\":\"{kind}\",\"sg\":\"{signature}\","))?;
    if !is_hex(signature, 128) || !is_key(key) {
        return None;
    }
    let by: [u8; 33] = unhex(key)?.try_into().ok()?;
    let message = format!("ghost-hangout signed v1|{room}|{kind}|{{{rest}").into_bytes();
    (name_of(&by)? == from).then_some(Check { by, message, signature: unhex(signature)?.try_into().ok()? })
}

/// A hash of words as it is kept, and back.
pub fn pack_hash(hash: &[u8; 32]) -> String {
    base64::encode(hash)
}
pub fn unpack_hash(text: &str) -> Option<[u8; 32]> {
    base64::exactly(text)
}
