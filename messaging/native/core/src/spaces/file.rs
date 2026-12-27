//! What a message says of a file with it: its name, its size, and what it is found and opened by. Any member may have
//! written it, so a field that can't hold makes it no file at all, as on every other device.
use super::{filled, is_hex, put, start};
use crate::json::{Json, Map};
use crate::text::{base64, units};

/// The largest file believed: a tebibyte.
const MOST: i64 = 1 << 40;
/// The largest small picture kept, in bytes.
pub(super) const THUMB_MOST: usize = 18 * 1024;
/// What a sealed chunk holds where nothing else is said.
const CHUNK: i64 = 256 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    /// Its name on the relay, 32 hex digits.
    pub id: String,
    pub name: String,
    pub size: i64,
    pub mime: String,
    /// The plain file's SHA-256 in hex; empty where nobody said.
    pub sha: String,
    pub key: [u8; 32],
    /// What each chunk's nonce begins with.
    pub prefix: [u8; 8],
    pub chunk: i64,
    pub folder: Option<String>,
    /// A small picture of it.
    pub thumb: Option<Vec<u8>>,
    /// In pixels, and 0 where nobody said.
    pub width: i64,
    pub height: i64,
}

impl File {
    pub fn read(j: &Json) -> Option<Self> {
        // A number where one is said; none at all for anything else that is there.
        let number = |key, unsaid| j.get(key).filter(|it| !it.is_null()).map_or(Some(unsaid), Json::whole);
        let name = clean_name(&j.get_text("n")?);
        number("at", 0)?;
        let sides = [number("w", 0)?, number("ht", 0)?].map(|it| if (0..=16384).contains(&it) { it } else { 0 });
        let thumb = match j.get_text("th") {
            Some(it) => Some(base64::decode(&it)?),
            None => None,
        };
        Some(Self {
            id: j.get_text("id").filter(|it| is_hex(it, 32))?,
            size: j.get("z")?.whole().filter(|it| (0..=MOST).contains(it))?,
            mime: j.get_text("m").unwrap_or_else(|| mime_of(&name).into()),
            sha: Some(j.get_text("h").unwrap_or_default()).filter(|it| it.is_empty() || is_hex(it, 64))?,
            key: base64::exactly(&j.get_text("k")?)?,
            prefix: base64::exactly(&j.get_text("p")?)?,
            chunk: number("c", CHUNK)?.try_into().ok().filter(|it: &u32| it.is_power_of_two() && (4096..=4 << 20).contains(it))?.into(),
            folder: j.get_text("d").and_then(|it| clean_folder(&it)),
            thumb: thumb.filter(|it| it.len() <= THUMB_MOST),
            width: sides[0],
            height: sides[1],
            name,
        })
    }

    pub fn write(&self) -> Json {
        let mut out = Map::default();
        out.set("id", &*self.id);
        out.set("n", &*self.name);
        out.set("z", self.size);
        out.set("m", &*self.mime);
        out.set("h", &*self.sha);
        out.set("k", base64::encode(&self.key));
        out.set("p", base64::encode(&self.prefix));
        put(&mut out, "c", (self.chunk != CHUNK).then_some(self.chunk));
        put(&mut out, "d", self.folder.as_deref());
        put(&mut out, "th", self.thumb.as_deref().map(base64::encode));
        put(&mut out, "w", (self.width > 0).then_some(self.width));
        put(&mut out, "ht", (self.height > 0).then_some(self.height));
        out.into()
    }
}

/// A name a file may have on every system: no slashes, nothing Windows refuses, no letters that don't show (one of them
/// writes the rest from right to left, and an ending is read where there is none), no dots or spaces at its end.
pub fn clean_name(name: &str) -> String {
    let shown: String = name.chars().filter(|&c| !is_unseen(c)).map(|c| if r#"/\:<>"|?*"#.contains(c) { '_' } else { c }).collect();
    let name = units::trim(&shown).trim_end_matches(['.', ' ']);
    if name.is_empty() {
        return "file".into();
    }
    start(&if is_device(name) { format!("_{name}") } else { name.into() }, 200)
}

/// A folder's path from the top down, at most eight deep; none for the top.
pub fn clean_folder(path: &str) -> Option<String> {
    let names = path.split('/').filter(|part| !units::trim(part).trim_matches(['.', ' ']).is_empty());
    let names: Vec<_> = names.take(8).map(|part| start(&clean_name(part), 80)).collect();
    filled(&names).map(|all| all.join("/"))
}

/// Whether Windows would open a device by this name: CON, COM1 and the like, whatever follows the first dot.
fn is_device(name: &str) -> bool {
    let name = name.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let numbered = name.strip_prefix("COM").or_else(|| name.strip_prefix("LPT"));
    matches!(&*name, "CON" | "PRN" | "AUX" | "NUL") || numbered.is_some_and(|it| it.len() == 1 && it.as_bytes()[0].is_ascii_digit())
}

/// The control and the format characters (Unicode's Cc and Cf).
fn is_unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{180e}')
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}')
        || matches!(c, '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}')
        || matches!(c, '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}')
}

/// A file's type by its name, for one that came without.
pub fn mime_of(name: &str) -> &'static str {
    let ending = name.rsplit_once('.').filter(|(before, _)| !before.is_empty()).map_or_else(String::new, |(_, it)| it.to_lowercase());
    match &*ending {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "apng" => "image/apng",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "m4v" => "video/x-m4v",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "ogg" | "oga" => "audio/ogg",
        "opus" => "audio/opus",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "json" => "application/json",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "html" => "text/html",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}
