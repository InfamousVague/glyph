//! One message of a linked account, and what is made of what its service says of it.
use super::shown::*;
use super::{flag, put, said, whole, word};
use crate::json;
use crate::json::{Json, Map};
pub(super) use crate::shared_files::kept_ending as ending;
use crate::text::{is_gap, units};

/// A message as it is held: what the helper said of it (`{"from", "mine", "text", "media", …}`), with where it stands on
/// its way (`state`).
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub id: String,
    pub at: i64,
    pub is: Map,
    /// Which one it was to come here. Two of one moment stand by it, and it is kept under it.
    pub place: i64,
    /// Whether it has yet to be kept as it is now.
    pub changed: bool,
}

/// Where Signal has someone's name in a message's words.
const PLACE: u16 = 0xfffc;
pub const PLACE_IN_TEXT: char = '\u{fffc}';

/// What is said of a message by the service and may come to be other than it was.
pub const TOLD: [&str; 15] = [
    "thread",
    "replies",
    "reply_users",
    "last_reply",
    "broadcast",
    "mentions",
    "entities",
    "edited",
    "pinned",
    "bot",
    "event",
    "locked",
    "durable_text",
    "versions",
    "for_all",
];

impl Message {
    /// One as it was kept: the same as it was written.
    pub fn kept(id: String, at: i64, place: i64, is: Map) -> Self {
        Self { id, at, is, place, changed: false }
    }
    pub fn written(&self) -> String {
        Json::Map(self.is.clone()).to_string()
    }

    /// Where it stands among the others of its chat: by its time, and by its number where its service counts them, as some
    /// say only the second a message was written in. The rest of one moment stand as they came.
    pub fn stands(&self) -> (i64, u64, i64) {
        (self.at, self.id.parse().unwrap_or(u64::MAX), self.place)
    }
    pub fn mine(&self) -> bool {
        flag(self.is.get("mine"))
    }
    pub fn from(&self) -> &str {
        self.is.get("from").and_then(Json::str).unwrap_or_default()
    }
    pub fn state(&self) -> &str {
        self.is.get("state").and_then(Json::str).unwrap_or_default()
    }
    /// One that was on its way has nobody waiting for its answer any more.
    pub fn give_up(&mut self) {
        if self.state() == "sending" {
            self.set("state", "failed");
        }
    }
    pub fn text(&self) -> String {
        word(self.is.get("text"))
    }
    pub fn set(&mut self, key: &str, one: impl Into<Json>) {
        self.is.set(key, one);
        self.changed = true;
    }
    pub fn remove(&mut self, key: &str) {
        self.changed |= self.is.remove(key).is_some();
    }
    /// What the service said of a file before it answered does not have to say that it was sent as a sticker.
    pub fn sent_as_sticker(&mut self) {
        let Some(Json::List(mut media)) = self.is.remove("media") else { return };
        for it in &mut media {
            if let Json::Map(it) = it {
                it.set("sticker", true);
            }
        }
        self.set("media", media);
    }

    /// Its words before each time it was edited, the oldest first.
    pub fn versions(&self) -> &[Json] {
        self.is.get("versions").and_then(Json::list).unwrap_or_default()
    }
    /// It is said again in whole, as `now`. Whether that is another than it was. Its earlier words, and which row it is,
    /// nobody says again.
    pub fn becomes(&mut self, mut now: Map) -> bool {
        put(&mut now, "local_id", self.is.get("local_id").cloned());
        if !self.versions().is_empty() {
            now.set("versions", self.versions().to_vec());
            now.set("edited", true);
        }
        let is_news = self.is != now;
        self.changed |= is_news;
        self.is = now;
        is_news
    }

    /// Whether the service itself gave it its id.
    pub fn is_named(&self) -> bool {
        !self.id.starts_with("local-") && !self.id.starts_with("in-")
    }

    /// The first of what is in it.
    fn media(&self) -> Option<&Json> {
        self.is.get("media")?.list()?.first()
    }

    /// It as one line: its words, or what it has in place of them.
    pub fn line(&self, name: &dyn Fn(&str) -> String) -> (String, Option<MediaKind>) {
        if flag(self.is.get("locked")) {
            return (String::new(), Some(MediaKind::Locked));
        }
        let text = units::trim(&self.words(name).0).to_owned();
        let kind = self.media().filter(|_| text.is_empty()).map(|it| MediaKind::of(&word(it.get("mime")), false));
        (text, kind)
    }

    /// Whether it names someone.
    pub fn names(&self, who: &str) -> bool {
        let list = |key| self.is.get(key).and_then(Json::list).unwrap_or_default();
        list("mentions").iter().any(|it| it.str() == Some(who)) || list("entities").iter().any(|it| it.get("user").and_then(Json::str) == Some(who))
    }

    /// Its words, and those they name in order. A place that is not of an `@` or a `#` in them, or lies over the one before,
    /// is left out, unless the service `named` someone there in other words. Signal leaves the place of a name to be filled
    /// in (U+FFFC), with what `name` has them called now.
    pub fn words(&self, name: &dyn Fn(&str) -> String) -> (String, Vec<LinkedMention>) {
        let text = self.text();
        let Some(all) = self.is.get("entities").and_then(Json::list).filter(|it| !it.is_empty()) else { return (text, Vec::new()) };
        let units: Vec<u16> = text.encode_utf16().collect();
        let (mut out, mut mentions, mut end) = (Vec::with_capacity(units.len()), Vec::new(), 0);
        for it in all {
            let number = |key: &str| usize::try_from(whole(it.get(key))?).ok();
            let (Some(start), Some(length)) = (number("start"), number("length")) else { continue };
            let Some(over) = start.checked_add(length).and_then(|past| units.get(start..past)).filter(|_| length > 0 && start >= end) else {
                continue;
            };
            let is_place = over.iter().all(|it| *it == PLACE);
            let is_marked = length >= 2 && [u16::from(b'@'), u16::from(b'#')].contains(&over[0]);
            let Some(user) = it.get("user").and_then(Json::str).filter(|it| !it.is_empty()) else { continue };
            if !(is_place || is_marked || flag(it.get("named"))) {
                continue;
            }
            out.extend_from_slice(&units[end..start]);
            let at = out.len();
            if is_place {
                out.extend(format!("@{}", name(user)).encode_utf16());
            } else {
                out.extend_from_slice(over);
            }
            mentions.push(LinkedMention { start: at as u32, length: (out.len() - at) as u32, user: user.into() });
            end = start + length;
        }
        out.extend_from_slice(&units[end..]);
        (String::from_utf16_lossy(&out), mentions)
    }
}

/// The message that `of` hangs from, by its own thread or else by what it quotes. None where that is itself.
pub fn root<'a>(id: &str, of: &'a Map) -> Option<&'a str> {
    let root = of.get("thread").and_then(Json::str).or_else(|| of.get("quote")?.get("id")?.str())?;
    (!root.is_empty() && root != id).then_some(root)
}

impl Message {
    /// The message its thread hangs from; none where that is itself.
    pub fn root(&self) -> Option<&str> {
        root(&self.id, &self.is)
    }
    /// Whether it is a reply that was said in the chat too.
    pub fn is_broadcast(&self) -> bool {
        flag(self.is.get("broadcast"))
    }
}

/// A count; nought for anything else.
pub fn count(of: Option<&Json>) -> u32 {
    whole(of).unwrap_or(0).clamp(0, i64::from(u32::MAX)) as u32
}

/// An emoji without the mark that asks for it in colour. With it or without, it is one reaction, and services differ in
/// how they write it.
pub fn bare(emoji: &str) -> String {
    emoji.replace('\u{fe0f}', "")
}

/// The reactions on a message as a list of who gave what (`{"from", "emoji", "key", "count"}`). Where one person can give
/// but one, they are kept as who → what, with nobody's name for the account's own while that isn't known.
fn given(raw: Option<&Json>) -> Vec<Map> {
    let one = |(who, emoji): &(String, Json)| {
        let mut it = Map(vec![("from".into(), who.as_str().into()), ("emoji".into(), emoji.clone())]);
        if who.is_empty() {
            it.set("count", 1);
            it.set("mine", true);
        }
        it
    };
    match raw {
        Some(Json::Map(all)) => all.0.iter().map(one).collect(),
        Some(Json::List(all)) => all.iter().filter_map(|it| it.map().cloned()).collect(),
        _ => Vec::new(),
    }
}

/// The reactions as they are kept, from how a page of history has them.
pub fn reactions_kept(raw: &Json, is_many: bool) -> Option<Json> {
    match raw {
        Json::Map(_) => Some(raw.clone()),
        Json::List(_) if is_many => Some(raw.clone()),
        Json::List(_) => {
            let mut all = Map::default();
            for it in given(Some(raw)).iter().filter(|it| !word(it.get("emoji")).is_empty()) {
                all.set(&word(it.get("from")), word(it.get("emoji")));
            }
            Some(all.into())
        }
        _ => None,
    }
}

/// The kinds of reaction on a message, as they first came. A service may give a number beside the people it names, or in
/// place of them.
pub fn reactions(raw: Option<&Json>, me: Option<&str>) -> Vec<LinkedReaction> {
    let mut all: Vec<(String, LinkedReaction, i64)> = Vec::new();
    for it in given(raw) {
        let (emoji, who) = (word(it.get("emoji")), word(it.get("from")));
        if emoji.is_empty() {
            continue;
        }
        let same = bare(&emoji);
        let at = all.iter().position(|had| had.0 == same).unwrap_or_else(|| {
            all.push((same, LinkedReaction { key: emoji.clone(), emoji, count: 0, mine: false, who: Vec::new() }, 0));
            all.len() - 1
        });
        let (_, kind, unnamed) = &mut all[at];
        if let Some(key) = it.get("key").and_then(Json::str) {
            kind.key = key.into();
        }
        let more = it.get("count").and_then(Json::int).map(|count| count.saturating_sub(i64::from(!who.is_empty())));
        *unnamed = unnamed.saturating_add(more.unwrap_or(0));
        kind.mine |= me == Some(who.as_str()) || flag(it.get("mine"));
        if !who.is_empty() && !kind.who.contains(&who) {
            kind.who.push(who);
        }
    }
    let counted = |(_, kind, unnamed): (String, LinkedReaction, i64)| {
        let count = unnamed.saturating_add(kind.who.len() as i64).clamp(0, i64::from(u32::MAX)) as u32;
        LinkedReaction { count, ..kind }
    };
    all.into_iter().map(counted).collect()
}

/// The reactions once someone gave one or took it back. None where that changes nothing.
pub fn react(raw: Option<&Json>, event: &Map, is_many: bool, me: Option<&str>) -> Option<Json> {
    let (who, emoji) = (word(event.get("from")), word(event.get("emoji")));
    let takes = flag(event.get("remove"));
    if !is_many {
        let mut all = raw.and_then(Json::map).cloned().unwrap_or_default();
        if takes || emoji.is_empty() {
            all.remove(&who);
        } else {
            all.set(&who, emoji);
        }
        return Some(all.into());
    }
    if emoji.is_empty() || who.is_empty() {
        return None;
    }
    let same = |it: &Map| bare(&word(it.get("emoji"))) == bare(&emoji);
    let theirs = |it: &Map| it.get("from").and_then(Json::str) == Some(who.as_str()) && same(it);
    let mut all = given(raw);
    let at = all.iter().position(theirs);
    if takes {
        // What is taken back here comes back from the service, when it is gone already.
        if at.is_none() && me == Some(who.as_str()) {
            return None;
        }
        // It may be one of those a page of history only counted.
        let counted = |it: &Map| same(it) && whole(it.get("count")).unwrap_or(0) > i64::from(!word(it.get("from")).is_empty());
        let one = at.or_else(|| all.iter().position(counted))?;
        let left = whole(all[one].get("count")).unwrap_or(1) - 1;
        if left > 0 {
            all[one].set("count", left);
            if at.is_some() {
                all[one].set("from", "");
            }
        } else {
            all.remove(one);
        }
        all.retain(|it| !theirs(it));
    } else if at.is_none() {
        let mut one = Map(vec![("from".into(), who.into()), ("emoji".into(), emoji.into())]);
        put(&mut one, "key", event.get("key").filter(|it| !it.is_null()).cloned());
        all.push(one);
    }
    Some(all.into())
}

/// An address a card may open: a web page, with no name or password in it that could make it look like another's.
fn page(url: Option<&Json>) -> Option<String> {
    let url = units::trim(url?.str()?);
    let (scheme, rest) = url.split_once("://")?;
    let place = rest.split(['/', '?', '#']).next()?;
    let is_web = scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http");
    let is_place = !place.is_empty() && !place.starts_with(':') && !place.contains(|c: char| matches!(c, '@' | '\\') || is_gap(c) || c.is_control());
    (is_web && is_place).then(|| url.into())
}

pub fn cards(of: &Map) -> Vec<LinkedCard> {
    let list = |of: Option<&Json>| of.and_then(Json::list).unwrap_or_default().to_vec();
    let text = |of: Option<&Json>| units::trim(&word(of)).to_owned();
    let card = |it: &Json| {
        it.map()?;
        let color = word(it.get("color")).replacen('#', "", 1);
        let is_color = color.len() == 6 && color.bytes().all(|c| c.is_ascii_hexdigit());
        let field =
            |it: &Json| it.map().map(|it| LinkedField { title: text(it.get("title")), value: text(it.get("value")), short: flag(it.get("short")) });
        let image = |it: &Json| Some(LinkedPage { url: page(it.get("url"))?, text: text(it.get("alt")) });
        let button = |it: &Json| {
            let url = page(it.get("url"))?;
            let text = it.get("text").filter(|it| !it.is_null()).map_or_else(|| url.clone(), said);
            Some(LinkedPage { url, text })
        };
        Some(LinkedCard {
            color: u32::from_str_radix(&color, 16).ok().filter(|_| is_color),
            pretext: text(it.get("pretext")),
            author: text(it.get("author")),
            title: text(it.get("title")),
            link: page(it.get("link")),
            source: page(it.get("source")),
            images: list(it.get("images")).iter().filter_map(image).collect(),
            text: text(it.get("text")),
            fields: list(it.get("fields")).iter().filter_map(field).collect(),
            footer: text(it.get("footer")),
            at: whole(it.get("ts")).filter(|at| *at > 0),
            buttons: list(it.get("buttons")).iter().filter_map(button).collect(),
        })
    };
    list(of.get("cards")).iter().filter_map(card).collect()
}

/// The number a file is known by, which its name on this device is made of: what Dart's own hash of the pointer's text
/// gives, in 30 bits. Files brought down by every version there was are found by it. On Matrix it is of the address alone.
pub fn file_number(pointer: &Json) -> u32 {
    let mix = |hash: u32, unit: u16| {
        let hash = hash.wrapping_add(u32::from(unit));
        let hash = hash.wrapping_add(hash << 10);
        hash ^ (hash >> 6)
    };
    let text = pointer.get_str("mxc").map_or_else(|| pointer.to_string(), Into::into);
    let hash = text.encode_utf16().fold(0, mix);
    let hash = hash.wrapping_add(hash << 3);
    let hash = hash ^ (hash >> 11);
    (hash.wrapping_add(hash << 15) & 0x3fff_ffff).max(1)
}

/// Both the helper and the saved bubble use the service's type. Voice changer
/// outputs MP3 even when this is sent as a voice note.
pub fn mime_of(service: LinkedService, file: &LinkedFile) -> &'static str {
    use LinkedService::*;
    match file.path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase().as_str() {
        "mp3" => "audio/mpeg",
        _ if file.voice && service == WhatsApp => "audio/ogg; codecs=opus",
        _ if file.voice && matches!(service, Matrix | Signal) => "audio/mp4",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "m4a" => "audio/mp4",
        "ogg" if !matches!(service, Matrix | Signal) => "audio/ogg",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// The name a file is kept under: its number, and an ending that says what it is. That comes from what the service calls
/// it where it is no kind of ours, and is letters and digits alone, as whoever sent it wrote the name.
/// Signal's and Matrix's files were always kept by what they are called alone.
pub fn file_name(service: LinkedService, number: u32, media: &Json) -> String {
    let mime = word(media.get("mime"));
    let goes_by_name = matches!(service, LinkedService::Signal | LinkedService::Matrix);
    let ending = match mime.split(';').next().filter(|_| !goes_by_name).unwrap_or_default() {
        "image/jpeg" => ".jpg",
        "image/png" => ".png",
        "image/webp" => ".webp",
        "image/gif" if service != LinkedService::WhatsApp => ".gif",
        "video/mp4" => ".mp4",
        "audio/ogg" => ".ogg",
        "audio/mp4" => ".m4a",
        "application/pdf" => ".pdf",
        _ => return format!("{number}{}", ending(&word(media.get("name")))),
    };
    format!("{number}{ending}")
}

/// What a quote has for the words of its message: those that came along with it, or else what the message itself has.
pub fn quoted_line(quote: &Map, held: Option<&Message>, name: &dyn Fn(&str) -> String) -> (String, Option<MediaKind>) {
    let text = units::trim(&word(quote.get("text"))).to_owned();
    if !text.is_empty() {
        return (text, None);
    }
    let mime = Some(word(quote.get("mime"))).filter(|it| !it.is_empty());
    let theirs = || (String::new(), mime.map(|it| MediaKind::of(&it, false)));
    held.map(|it| it.line(name)).filter(|(text, kind)| !text.is_empty() || kind.is_some()).unwrap_or_else(theirs)
}

/// A quote that says a message's words, to be sent with an answer to it.
pub fn quote_of(message: &Message, me: Option<&str>) -> Json {
    let author = if message.mine() { me.map_or(Json::Null, Into::into) } else { message.from().into() };
    json!({"id": message.id.clone(), "text": message.text(), "author": author, "ts": message.at})
}
