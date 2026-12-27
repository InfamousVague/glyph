//! Invite words: a short word a circle can be found by, in place of its long link. The relay keeps the link by the word's
//! hash and sealed with a key made from the word, so that it knows neither. The website's page for such a link does the
//! same, so all that is here has to stay as it is there.
use crate::crypto::{pbkdf2, seal, sha256, unseal};
use crate::files::hex;
use crate::json::Json;
use crate::text::{base64, is_gap, units};
use crate::{json, names};

const LABEL: &str = "ghost-invite-word/v1";
const ROUNDS: u32 = 60_000;

/// The names the website goes by and went by. Links are made with the first.
const HOSTS: [&str; 3] = ["uplinkmessenger.com", "satellite.im", "gogho.st"];

/// Words nobody can have: places of the website, and names that would pass for the app's own.
const RESERVED: [&str; 35] = [
    "admin",
    "alpha",
    "api",
    "app",
    "apps",
    "beta",
    "c",
    "docs",
    "download",
    "feedback",
    "files",
    "ghost",
    "ghostmessaging",
    "gogho",
    "gogh",
    "help",
    "hub",
    "join",
    "link",
    "mac",
    "official",
    "pair",
    "privacy",
    "relay",
    "root",
    "satellite",
    "security",
    "staff",
    "support",
    "team",
    "terms",
    "uplink",
    "windows",
    "word",
    "www",
];

names! {
    /// Why a word can't be had.
    pub enum WordProblem {
        /// It is not 3 to 32 letters, digits and hyphens.
        Shape,
        Reserved,
    }
}

/// What someone wrote as a word: "Book Club!" is "book-club", and a word's whole link is the word. None where nothing of 3
/// to 32 characters is left.
pub fn tidy(said: &str) -> Option<String> {
    let said = units::trim(said).to_lowercase();
    let rest = said.strip_prefix("https://").or_else(|| said.strip_prefix("http://")).unwrap_or(&said);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let mut word = String::new();
    for c in HOSTS.iter().find_map(|host| after(rest, host)).unwrap_or(&said).chars() {
        let hyphen = c == '-' || c == '_' || is_gap(c);
        if hyphen && !word.is_empty() && !word.ends_with('-') {
            word.push('-');
        } else if c.is_ascii_lowercase() || c.is_ascii_digit() {
            word.push(c);
        }
    }
    let word = word.trim_end_matches('-');
    (3..=32).contains(&word.len()).then(|| word.into())
}

/// What follows `host` in a word's link that begins with it.
fn after<'a>(link: &'a str, host: &str) -> Option<&'a str> {
    link.strip_prefix(host)?.strip_prefix("/c/")
}

/// Why what someone wrote can't be had as a word; none where the relay can be asked for it.
pub fn problem(said: &str) -> Option<WordProblem> {
    match tidy(said) {
        None => Some(WordProblem::Shape),
        Some(word) => RESERVED.contains(&&*word).then_some(WordProblem::Reserved),
    }
}

#[cfg(test)]
pub fn link(word: &str) -> String {
    format!("https://{}/c/{word}", HOSTS[0])
}

/// The word in a text that has a word's link in it.
pub fn word_in(text: &str) -> Option<String> {
    let word = |at: usize| {
        let rest = HOSTS.iter().find_map(|host| after(&text[at..], host))?;
        let length = rest.bytes().take(32).take_while(|c| c.is_ascii_alphanumeric() || *c == b'-').count();
        (length >= 3).then(|| &rest[..length])
    };
    tidy(text.char_indices().find_map(|(at, _)| word(at))?)
}

/// What the relay keeps a word by.
fn hash(word: &str) -> String {
    hex(&sha256(format!("{LABEL}:{word}").as_bytes()))
}

/// The key a word's link is sealed with. It is slow on purpose, so to be made aside.
pub fn key(word: &str) -> Vec<u8> {
    pbkdf2(word.as_bytes(), LABEL.as_bytes(), ROUNDS)
}

/// What asks the relay to hold `word` for a circle's link, `key` being the word's.
pub fn claim(word: &str, key: &[u8], link: &str) -> Json {
    json!({"dir": "word-set", "h": hash(word), "b": base64::encode(&seal(key, LABEL.as_bytes(), link.as_bytes()))})
}

/// What asks the relay to let `word` go.
pub fn let_go(word: &str) -> Json {
    json!({"dir": "word-drop", "h": hash(word)})
}

/// What asks the relay for the link `word` stands for.
pub fn find(word: &str) -> Json {
    json!({"dir": "word", "h": hash(word)})
}

/// What it answered, opened with the word's key. Anyone can have a word hold anything, so it is a link only once it is
/// read as a circle's.
pub fn found(key: &[u8], said: &Json) -> Option<String> {
    String::from_utf8(unseal(key, LABEL.as_bytes(), &base64::decode(said.get("b")?.str()?)?)?).ok()
}

#[cfg(test)]
mod tests;
