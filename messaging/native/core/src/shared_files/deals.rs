//! Links to files of a space, which anyone can open in a browser until they run out or are turned off. A link is
//! `https://uplinkmessenger.com/d/#ID.KEY`, with `@HOST` for a relay that is not Uplink's own. A browser sends nothing of
//! what follows the `#`, so the relay can open neither what the link says nor who has looked at it. The files are the
//! space's own sealed bytes: nothing is sealed or sent again.
//!
//! The page that opens a link (website/public/d/deal.js) goes by the same words and fields.
use super::client::{Base, Request};
use crate::crypto::{seal, unseal};
use crate::json;
use crate::json::{Json, Map};
use crate::relays::choice::is_home;
use crate::spaces::{put, said};
use crate::text::{base64, units};
use crate::time::DAY;

const SITE: &str = "https://uplinkmessenger.com";
/// What a link's description is bound to as it is sealed, and each view of it.
const SAID: &[u8] = b"uplink-share v1";
const SEEN: &[u8] = b"uplink-share view v1";

/// How long a link stays open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Life {
    Day,
    Week,
    Month,
    Never,
}

impl Life {
    /// When it runs out; 0 for never.
    pub fn end(self, now: i64) -> i64 {
        match self {
            Self::Day => now + DAY,
            Self::Week => now + 7 * DAY,
            Self::Month => now + 30 * DAY,
            Self::Never => 0,
        }
    }
}

/// A link passes on the sealed file's description unchanged. Opening a chunk belongs to the viewer.
pub struct ShareFile {
    id: String,
    description: Json,
}

impl ShareFile {
    pub fn read(file: &Json) -> Option<Self> {
        if !crate::files::is_hex(file.get_str("id")?, 32) {
            return None;
        }
        base64::exactly::<32>(file.get_str("k")?)?;
        if !matches!(base64::decode(file.get_str("p")?)?.len(), 4 | 8) {
            return None;
        }
        Self::display(file)
    }

    /// Serializing the local preview is independent of validation for sending a link.
    fn display(file: &Json) -> Option<Self> {
        let id = file.get_text("id")?;
        let name = file.get_str("n")?;
        let mime = file.get_str("m")?;
        let size = file.get("z")?.whole()?;
        let key = file.get_str("k")?;
        let prefix = file.get_str("p")?;
        let chunk = file.get("c").and_then(Json::whole).unwrap_or(256 * 1024);
        let sha = file.get_str("h").unwrap_or_default();
        let description = json!({"n": name, "m": mime, "z": size, "b": &*id, "k": key, "p": prefix, "c": chunk, "h": sha});
        Some(Self { id, description })
    }
}

/// What a link says to whoever opens it.
pub struct Deal<'a> {
    pub title: &'a str,
    pub from: &'a str,
    pub files: &'a [ShareFile],
    /// Whether they are asked for their name and email, which is then drawn across every file.
    pub watermark: bool,
    /// Whether they are offered the files themselves.
    pub downloads: bool,
}

impl Deal<'_> {
    fn write(&self) -> Json {
        let files: Vec<_> = self.files.iter().map(|it| it.description.clone()).collect();
        json!({"v": 1, "t": self.title, "from": self.from, "wm": self.watermark, "dl": self.downloads, "f": files})
    }

    /// Asks the relay for a link to it, sealed with `key`, which is new for every link. The answer's `id` is the link's. It
    /// goes with the token of the space, which is `room` there.
    pub fn make(&self, room: &str, key: &[u8; 32], end: i64) -> Request {
        let files: Vec<_> = self.files.iter().map(|it| &*it.id).collect();
        let sealed = base64::encode(&seal(key, SAID, self.write().to_string().as_bytes()));
        Request::json("POST", "", &json!({"space": room, "blobs": files, "manifest": sealed, "expires": end}))
    }
}

/// This device's links, for [`links`].
pub fn list() -> Request {
    Request { signed: true, ..Request::new("GET", "", super::client::Body::Nothing) }
}

/// Who opened one, for [`views`].
pub fn looks(id: &str) -> Request {
    Request { signed: true, ..Request::new("GET", format!("/{id}/views"), super::client::Body::Nothing) }
}

/// Turns one off or on again, and gives it another end.
pub fn change(id: &str, on: Option<bool>, end: Option<i64>) -> Request {
    let mut said = Map::default();
    put(&mut said, "revoked", on.map(|it| !it));
    put(&mut said, "expires", end);
    Request::json("PATCH", format!("/{id}"), &said.into())
}

pub fn remove(id: &str) -> Request {
    Request::new("DELETE", format!("/{id}"), super::client::Body::Nothing)
}

/// One link, as the relay says it is and as it was sealed.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub id: String,
    pub key: Vec<u8>,
    pub created: i64,
    pub expires: Option<i64>,
    pub last: Option<i64>,
    pub views: i64,
    pub revoked: bool,
    /// Why it can't be opened now, in the relay's word: `expired` or `revoked`.
    pub gone: Option<String>,
    pub title: String,
    /// Each file's name and size.
    pub files: Vec<(String, i64)>,
    pub watermark: bool,
    pub downloads: bool,
}

/// The links the relay lists, those whose key this device keeps: `keys` is each one's in base64, by its id.
pub fn links(answer: &Json, keys: &Map) -> Vec<Link> {
    let all = answer.get("shares").and_then(Json::list).unwrap_or_default();
    all.iter().filter_map(|it| link(it, keys)).collect()
}

fn link(j: &Json, keys: &Map) -> Option<Link> {
    let id = j.get_text("id")?;
    let key = base64::decode(keys.get(&id)?.str()?)?;
    let sealed = j.get("manifest").and_then(Json::str).and_then(base64::decode);
    let said = sealed.and_then(|it| open(&key, SAID, &it)).unwrap_or(Json::Null);
    let number = |key| j.get(key).and_then(Json::whole);
    let is = |of: &Json, key| of.get(key).and_then(Json::bool) == Some(true);
    let files = description(&said).map(|d| d.files).unwrap_or_default();
    Some(Link {
        created: number("created").unwrap_or_default(),
        expires: number("expires").filter(|it| *it != 0),
        last: number("last"),
        views: number("views").unwrap_or_default(),
        revoked: is(j, "revoked"),
        gone: j.get_text("gone"),
        title: words(&said, "t"),
        files: files.into_iter().map(|file| (file.name, file.size)).collect(),
        watermark: is(&said, "wm"),
        downloads: is(&said, "dl"),
        id,
        key,
    })
}

fn open(key: &[u8], bound: &[u8], sealed: &[u8]) -> Option<Json> {
    Json::read(std::str::from_utf8(&unseal(key, bound, sealed)?).ok()?)
}

/// A field as text; empty where there is none.
fn words(j: &Json, key: &str) -> String {
    j.get(key).filter(|it| !it.is_null()).map(said).unwrap_or_default()
}

/// The link to send, for one on the relay that keeps the files at `base`.
pub fn url(id: &str, key: &[u8], base: &Base) -> String {
    let key = base64::for_link(key);
    let host = base.origin.rsplit('/').next().unwrap_or_default();
    let at = if is_home(&base.origin) { String::new() } else { format!("@{host}") };
    format!("{SITE}/d/#{id}.{key}{at}")
}

/// One opening of a link, as the browser that opened it wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub at: i64,
    /// Empty where the link didn't ask.
    pub name: String,
    pub email: String,
    /// Which file; none for the link itself.
    pub file: Option<i64>,
    /// Such as `Safari on iPhone`.
    pub browser: String,
}

/// Who opened a link, newest first. What its key doesn't open is left out.
pub fn views(answer: &Json, key: &[u8]) -> Vec<View> {
    let all = answer.get("views").and_then(Json::list).unwrap_or_default();
    all.iter().rev().filter_map(|it| view(it, key)).collect()
}

fn view(j: &Json, key: &[u8]) -> Option<View> {
    let seen = open(key, SEEN, &base64::decode(j.get("v")?.str()?)?).filter(|it| it.map().is_some())?;
    let shown = |key| units::trim(&words(&seen, key)).to_owned();
    let file = seen.get("f").and_then(Json::whole).filter(|it| *it >= 0);
    Some(View { at: j.get("at")?.whole()?, name: shown("n"), email: shown("e"), file, browser: browser(&words(&seen, "ua")) })
}

/// The long name a browser gives itself, made short.
fn browser(name: &str) -> String {
    let first = |all: &[(&str, &'static str)]| all.iter().find(|(mark, _)| name.contains(mark)).map(|it| it.1);
    let what = first(&[("Edg/", "Edge"), ("Firefox/", "Firefox"), ("Chrome/", "Chrome"), ("Safari/", "Safari")]);
    let on = [
        ("iPhone", "on iPhone"),
        ("iPad", "on iPad"),
        ("Android", "on Android"),
        ("Mac OS X", "on Mac"),
        ("Windows", "on Windows"),
        ("Linux", "on Linux"),
    ];
    [what, first(&on)].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

use super::book::FileRequest;
use super::store::FileHeader;
use crate::{calls, wire};

wire! {
    pub struct DealAnswer {
        pub text: String,
        pub id: Option<String>,
        pub error: Option<String>,
    }
    pub struct DealDescription {
        pub title: String,
        pub files: Vec<LinkFile>,
        pub watermark: bool,
        pub downloads: bool,
    }
    pub struct LinkDetails {
        pub title: String,
        pub from: String,
        pub files: Vec<String>,
        pub watermark: bool,
        pub downloads: bool,
    }
    pub struct LinkFile {
        pub name: String,
        pub size: i64,
    }
    pub struct SharedLink {
        pub id: String,
        pub key: Vec<u8>,
        pub created: i64,
        pub expires: Option<i64>,
        pub last: Option<i64>,
        pub views: i64,
        pub revoked: bool,
        pub gone: Option<String>,
        pub title: String,
        pub files: Vec<LinkFile>,
        pub watermark: bool,
        pub downloads: bool,
    }
    pub struct LinkVisit {
        pub at: i64,
        pub name: String,
        pub email: String,
        pub file: Option<i64>,
        pub browser: String,
    }
}

fn description(said: &Json) -> Option<DealDescription> {
    let text = |row: &Json, field| row.get(field).filter(|it| !it.is_null()).map(Json::displayed).unwrap_or_default();
    let files = said
        .get("f")?
        .list()?
        .iter()
        .filter(|it| it.map().is_some())
        .map(|it| LinkFile { name: text(it, "n"), size: it.get("z").and_then(Json::whole).unwrap_or_default() })
        .collect();
    let enabled = |field| said.get(field).and_then(Json::bool) == Some(true);
    Some(DealDescription { title: text(said, "t"), files, watermark: enabled("wm"), downloads: enabled("dl") })
}

fn share_files(files: &[String]) -> Option<Vec<ShareFile>> {
    files.iter().map(|s| ShareFile::read(&Json::read(s)?)).collect()
}

fn visit(it: View) -> LinkVisit {
    LinkVisit { at: it.at, name: it.name, email: it.email, file: it.file, browser: it.browser }
}

calls! {
    now {
        /// The bytes to give the device that signs a file or link request.
        pub fn file_words(method: &str, path: &str, time: i64, sha: &str) -> Vec<u8> {
            crate::relays::request::words_to_sign("files", method, path, time, sha)
        }
        /// An omitted lifetime leaves an existing expiry alone. Zero explicitly removes it.
        pub fn deal_end(life: Option<&str>, now: i64) -> Option<i64> {
            let life = match life? {
                "day" => Life::Day,
                "week" => Life::Week,
                "month" => Life::Month,
                "never" => Life::Never,
                _ => return None,
            };
            Some(life.end(now))
        }
        /// Host and explicit port as parsed by the device URI library.
        pub fn deal_host(host: &str, port: Option<u32>) -> String {
            if crate::relays::choice::is_site_host(host) { return String::new(); }
            match port {
                Some(p) if p != 443 => format!("{host}:{p}"),
                _ => host.into(),
            }
        }
        pub fn deal_seal(key: &[u8], plain: &[u8], view: bool) -> String {
            base64::encode(&seal(key, if view { SEEN } else { SAID }, plain))
        }
        pub fn deal_open(key: &[u8], sealed: &str, view: bool) -> Option<Vec<u8>> {
            unseal(key, if view { SEEN } else { SAID }, &base64::decode(sealed)?)
        }
        pub fn deal_description(text: &str) -> Option<DealDescription> {
            description(&Json::read(text)?)
        }
        pub fn deal_manifest(details: LinkDetails) -> Option<String> {
            let LinkDetails { title, from, files, watermark, downloads } = details;
            let files = files.iter().map(|s| ShareFile::display(&Json::read(s)?)).collect::<Option<Vec<_>>>()?;
            let deal = Deal { title: &title, from: &from, files: &files, watermark, downloads };
            Some(deal.write().to_string())
        }
        /// The vault contains one ordered map of link ids to base64 keys. A broken vault starts empty.
        pub fn deal_keys(text: Option<&str>) -> String {
            let Some(Json::Map(mut entries)) = text.and_then(Json::read) else { return "{}".into(); };
            for (_, value) in &mut entries.0 {
                if !matches!(value, Json::Text(_) | Json::Halves(_)) { *value = Json::Text(value.displayed()); }
            }
            Json::Map(entries).to_string()
        }
        pub fn deal_key_changed(keys: &str, id: &str, key: Option<&[u8]>) -> String {
            let mut entries = match Json::read(keys) {
                Some(Json::Map(m)) => m,
                _ => Map::default(),
            };
            if let Some(key) = key {
                entries.set(id, base64::encode(key));
            } else {
                entries.remove(id);
            }
            Json::Map(entries).to_string()
        }
        /// A link GET is signed too. Only creation has the space's token.
        pub fn deal_headers(key: &[u8], time: i64, signature: &[u8], token: Option<&str>) -> Vec<FileHeader> {
            let mut headers = crate::relays::request::headers(key, time, signature).to_vec();
            headers.push(("content-type", "application/json".into()));
            if let Some(token) = token { headers.push(("authorization", format!("Ghost {token}"))); }
            headers.into_iter().map(|(name, value)| FileHeader { name: name.into(), value }).collect()
        }
        /// A relay without the share service can answer with plain text. Successful writes may have no body.
        pub fn deal_answer(status: i64, text: &str) -> DealAnswer {
            let data = Json::read(text).filter(|it| it.map().is_some()).unwrap_or_else(|| Json::Map(Map::default()));
            let error = (status >= 300).then(|| match data.get_str("err") {
                Some(reason) => reason.to_owned(),
                None if status == 404 => "This relay doesn't make links yet.".into(),
                None => format!("The relay said {status}."),
            });
            DealAnswer { text: data.to_string(), id: data.get_str("id").map(str::to_owned), error }
        }
        /// A link to the viewer. The key never goes to the relay.
        pub fn deal_url(id: &str, key: &[u8], host: &str) -> String {
            let origin = if host.is_empty() { SITE.into() } else { format!("https://{host}") };
            url(id, key, &Base { origin, path: String::new() })
        }
        /// Make the sealed request for a new link, omitting the file descriptions outside it.
        pub fn deal_make(room: &str, key: &[u8], end: i64, details: LinkDetails) -> Option<FileRequest> {
            let LinkDetails { title, from, files, watermark, downloads } = details;
            let files = share_files(&files)?;
            let deal = Deal { title: &title, from: &from, files: &files, watermark, downloads };
            Some(deal.make(room, key.try_into().ok()?, end).into())
        }
        pub fn deal_list() -> FileRequest {
            list().into()
        }
        pub fn deal_looks(id: &str) -> FileRequest {
            looks(id).into()
        }
        pub fn deal_change(id: &str, on: Option<bool>, end: Option<i64>) -> FileRequest {
            change(id, on, end).into()
        }
        pub fn deal_remove(id: &str) -> FileRequest {
            remove(id).into()
        }
        pub fn deal_visit(record: &str, key: &[u8]) -> Option<LinkVisit> {
            view(&Json::read(record)?, key).map(visit)
        }
    }
    aside {
        /// Only the descriptions the device has a key for.
        pub fn deal_links(answer: &str, keys: &str) -> Vec<SharedLink> {
            let Some(keys) = Json::read(keys) else { return Vec::new() };
            let Some(keys) = keys.map() else { return Vec::new() };
            links(&Json::read(answer).unwrap_or(Json::Null), keys)
                .into_iter()
                .map(|it| SharedLink {
                    id: it.id,
                    key: it.key,
                    created: it.created,
                    expires: it.expires,
                    last: it.last,
                    views: it.views,
                    revoked: it.revoked,
                    gone: it.gone,
                    title: it.title,
                    files: it.files.into_iter().map(|(name, size)| LinkFile { name, size }).collect(),
                    watermark: it.watermark,
                    downloads: it.downloads,
                })
                .collect()
        }
        pub fn deal_views(answer: &str, key: &[u8]) -> Vec<LinkVisit> {
            views(&Json::read(answer).unwrap_or(Json::Null), key).into_iter().map(visit).collect()
        }
    }
}
