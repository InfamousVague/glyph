//! Files sent to a friend, as the words that go: a line anyone can read, and under it where the files are and their keys.
use super::is_hex;
use crate::crypto::derive;
use crate::files::hex;
use crate::json;
use crate::json::Json;
use crate::text::units;
use crate::wire;

const MOST: usize = 5;
const MARK: &str = "\nGhost file: ";
/// How much the small pictures on one card may weigh together, so that it goes in one packet.
const PICTURES: usize = 18 * 1024;

wire! {
    /// The card of files sent to a friend, as it goes.
    pub struct Card {
        /// What a list and an older version show.
        pub line: String,
        /// The line, and the card under it.
        pub words: String,
        /// The card alone, as JSON.
        pub json: String,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileCard {
    /// What the space the files are kept in is made of: 64 hex digits.
    pub seed: String,
    /// Each file as the files' own rules read and write it.
    pub files: Vec<Json>,
}

impl FileCard {
    /// Keep a card attachment distinct from every nonnegative phone part number.
    pub(crate) fn part_key(message: i64, index: u32) -> i64 {
        message.wrapping_mul(-(MOST as i64)).wrapping_sub(i64::from(index)).wrapping_sub(1)
    }
    pub(crate) const LIMIT: usize = MOST;

    /// The card that some words are. None for any others.
    pub fn read(body: &str) -> Option<Self> {
        let (line, card) = units::trim(body).split_once(MARK)?;
        let fits = line.starts_with("📎 ") && !line.contains('\n');
        if fits { Self::from_json(&Json::read(card)?) } else { None }
    }

    pub fn from_json(json: &Json) -> Option<Self> {
        let (seed, files) = (json.get_str("s")?, json.get("a")?.list()?);
        let fits = is_hex(seed, 64) && (1..=MOST).contains(&files.len()) && files.iter().all(|file| file.map().is_some());
        fits.then(|| Self { seed: seed.into(), files: files.to_vec() })
    }

    /// Without who put each file up and when, which whoever reads it knows from the message.
    fn to_json(&self) -> Json {
        let mut files = self.files.clone();
        for file in &mut files {
            if let Json::Map(file) = file {
                file.0.retain(|(field, _)| field != "u" && field != "at");
            }
        }
        json!({"s": self.seed.as_str(), "a": files})
    }

    pub fn line(&self) -> String {
        match &self.files[..] {
            [file] => {
                let name = file.get("n").and_then(Json::text).unwrap_or_default();
                format!("📎 {name} ({})", size(file.get("z").and_then(Json::int).unwrap_or_default()))
            }
            files => format!("📎 {} files", files.len()),
        }
    }

    pub fn said(&self) -> Card {
        let (line, json) = (self.line(), self.to_json().to_string());
        Card { words: format!("{line}{MARK}{json}"), line, json }
    }
}

/// What a list shows of a message: a card's line, or the message as it is.
pub fn preview(body: &str) -> &str {
    let text = units::trim_start(body);
    text.split_once(MARK).filter(|_| text.starts_with("📎 ")).map_or(body, |(line, _)| line)
}

/// How much each small picture may weigh where so many files go together.
pub fn picture_room(files: usize) -> usize {
    (PICTURES / files.max(1)).clamp(2 * 1024, 8 * 1024)
}

/// The seed of the space an account keeps the files it sends friends in, from the key its devices share.
pub fn seed_of_sent(shared_key: &[u8]) -> String {
    hex(&derive(shared_key, "friend files seed"))
}

/// How large a file is, in words.
pub fn size(bytes: i64) -> String {
    let whole = |unit: i64| bytes.saturating_add(unit / 2) / unit;
    let tenths = |unit: i64| format!("{}.{}", whole(unit / 10) / 10, whole(unit / 10) % 10);
    match bytes {
        1_000_000_000.. => format!("{} GB", tenths(1_000_000_000)),
        10_000_000.. => format!("{} MB", whole(1_000_000)),
        1_000_000.. => format!("{} MB", tenths(1_000_000)),
        1_000.. => format!("{} KB", whole(1_000)),
        _ => format!("{bytes} B"),
    }
}
