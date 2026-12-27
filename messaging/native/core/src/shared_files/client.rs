//! What is asked of the relay that keeps a space's files, and what it answers. A request is a value: whoever runs this signs
//! it with the space's key, sends it and hands back the answer. Every request says the space's token, and one that writes is
//! signed over its method, its path, the time and the hash of its body.
use crate::crypto::sha256;
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
pub use crate::relays::request::Base;
use crate::relays::request::{headers, words_to_sign};
use crate::spaces::put;
use crate::text::{base64, units};

/// How long a silent relay is waited for, and how many bytes on their way to it are worth a second more.
const PATIENCE: i64 = 45_000;
const BYTES_A_SECOND: i64 = 16_384;
/// The most of an answer that is read: a page of the log, and any other that says something.
const PAGE_MOST: i64 = 32 << 20;
const WORDS_MOST: i64 = 1 << 20;

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Nothing,
    Bytes(Vec<u8>),
    /// Sealed bytes that whoever runs this holds under a number. Their hash is said ahead of them, so that the relay checks
    /// the signature before it reads them.
    Piece {
        number: u64,
        sha: String,
        length: i64,
    },
}

/// One thing to ask, under a base and a room.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub method: &'static str,
    /// What follows the room, with its query.
    pub path: String,
    pub body: Body,
    pub signed: bool,
    /// The first byte wanted, and the last where the rest is not.
    pub range: Option<(i64, Option<i64>)>,
}

impl Request {
    pub fn new(method: &'static str, path: impl Into<String>, body: Body) -> Self {
        Self { method, path: path.into(), body, signed: method != "GET", range: None }
    }

    pub fn json(method: &'static str, path: impl Into<String>, body: &Json) -> Self {
        Self::new(method, path, Body::Bytes(body.to_string().into_bytes()))
    }

    /// Makes the room on the relay, or finds it. `owner` is the space's owner's public key in hex. An admin's device says the
    /// newest roster's revision with it, so that the relay refuses an older one later; and the owner's which circle the space
    /// is in, by the hash of its room, so that its relays may lend it theirs.
    pub fn open(owner: &str, roster: Option<Json>, circle: Option<&str>) -> Self {
        let mut said = Map::default();
        said.set("owner", owner);
        put(&mut said, "rv", roster);
        put(&mut said, "circle", circle);
        Self::json("PUT", "", &said.into())
    }

    pub fn info() -> Self {
        Self::new("GET", "", Body::Nothing)
    }

    /// The entries after this one, a page of them.
    pub fn log(after: i64) -> Self {
        Self::new("GET", format!("/log?after={after}&info=1"), Body::Nothing)
    }

    /// Puts a sealed entry right after this one or not at all.
    pub fn write(sealed: Vec<u8>, after: i64) -> Self {
        Self::new("POST", format!("/log?after={after}"), Body::Bytes(sealed))
    }

    /// Room for a file of so many sealed bytes. `pre` promises that each piece's hash is said ahead of it.
    pub fn room_for(size: i64) -> Self {
        Self::json("POST", "/blobs", &json!({"size": size, "pre": true}))
    }

    pub fn state(id: &str) -> Self {
        Self::new("GET", format!("/blobs/{id}/state"), Body::Nothing)
    }

    pub fn piece(id: &str, offset: i64, piece: Body) -> Self {
        Self::new("PUT", format!("/blobs/{id}?offset={offset}"), piece)
    }

    pub fn done(id: &str) -> Self {
        Self::new("POST", format!("/blobs/{id}/done"), Body::Nothing)
    }

    /// Lets a file go. Someone who neither added it nor owns the space shows the roster by which they may.
    pub fn remove(id: &str, roster: Option<Json>) -> Self {
        let path = format!("/blobs/{id}");
        roster.map_or_else(|| Self::new("DELETE", &*path, Body::Nothing), |it| Self::json("DELETE", &*path, &json!({"roster": it})))
    }

    pub fn read(id: &str, from: i64, last: Option<i64>) -> Self {
        let range = (from > 0 || last.is_some()).then_some((from, last));
        Self { range, ..Self::new("GET", format!("/blobs/{id}"), Body::Nothing) }
    }

    /// What is signed for it to go to `room` at a time.
    pub fn words_to_sign(&self, base: &Base, room: &str, time: i64) -> Vec<u8> {
        let sha = match &self.body {
            Body::Nothing => hex(&sha256(&[])),
            Body::Bytes(it) => hex(&sha256(it)),
            Body::Piece { sha, .. } => sha.clone(),
        };
        words_to_sign("files", self.method, &self.full_path(base, room), time, &sha)
    }

    /// With no room, for a link to files, right under the base.
    pub fn full_path(&self, base: &Base, room: &str) -> String {
        format!("{}{}{room}{}", base.path, if room.is_empty() { "" } else { "/" }, self.path)
    }

    /// Its headers, with the signature where it takes one: the key, the time and the signature.
    pub fn headers(&self, token: Option<&str>, signature: Option<(&[u8], i64, &[u8])>) -> Vec<(&'static str, String)> {
        let mut out: Vec<_> = token.map(|it| ("authorization", format!("Ghost {it}"))).into_iter().collect();
        if let Some((key, time, signature)) = signature {
            out.extend(headers(key, time, signature));
            if let Body::Piece { sha, length, .. } = &self.body {
                out.extend([("x-ghost-body-sha256", sha.clone()), ("x-ghost-body-length", length.to_string())]);
            }
        }
        if let Some((from, last)) = self.range {
            out.push(("range", format!("bytes={from}-{}", last.map_or_else(String::new, |it| it.to_string()))));
        }
        out
    }

    /// How long its answer may take to begin, in milliseconds. After that no gap in it may be longer than for a request with
    /// no body.
    pub fn patience(&self) -> i64 {
        let length = match &self.body {
            Body::Nothing => 0,
            Body::Bytes(it) => it.len() as i64,
            Body::Piece { length, .. } => *length,
        };
        PATIENCE + length / BYTES_A_SECOND * 1000
    }

    /// The most bytes of its answer to read.
    pub fn most(&self) -> i64 {
        match self.range {
            Some((from, Some(last))) => last.saturating_sub(from).saturating_add(1).max(0),
            _ if self.path.starts_with("/log") => PAGE_MOST,
            _ => WORDS_MOST,
        }
    }

    /// How much of an answer to pass over: a server that reads no ranges gives the whole.
    pub fn passed_over(&self, status: i64) -> i64 {
        self.range.filter(|_| status == 200).map_or(0, |it| it.0)
    }
}

/// What came back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    /// 0 where the relay wasn't reached, or went silent.
    pub status: i64,
    pub body: Vec<u8>,
    /// How many seconds the relay asks to be left alone, where it says so (`Retry-After`).
    pub pause: Option<i64>,
}

/// Why it wasn't done.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Unreached,
    /// The relay has another entry last than this one was to follow, or has got to another place in a file.
    Moved,
    /// It has no such room, or no such file.
    NoRoom,
    NoFile,
    TooBig,
    /// The space may hold no more.
    SpaceFull,
    /// The relay itself may hold no more, or can't be written to.
    RelayFull,
    /// It asks to be asked less often.
    Slow,
    /// It is in trouble of its own.
    Failing,
    /// In the relay's words, where it had any.
    Refused(String),
    /// An answer that no relay gives.
    Strange,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub why: Why,
    /// How much of a file the relay has, and the number of its log's last entry, where it said.
    pub have: Option<i64>,
    pub seq: Option<i64>,
    pub pause: Option<i64>,
}

impl From<Why> for Refusal {
    fn from(why: Why) -> Self {
        Self { why, have: None, seq: None, pause: None }
    }
}

impl Refusal {
    /// Whether the same may go better in a while, with nobody doing anything.
    pub fn passes(&self) -> bool {
        matches!(self.why, Why::Unreached | Why::Slow | Why::Failing)
    }
}

impl Answer {
    /// What it says, or why not.
    pub fn read(&self) -> Result<Json, Refusal> {
        let said = std::str::from_utf8(&self.body).ok().and_then(Json::read).unwrap_or(Json::Null);
        if (200..300).contains(&self.status) {
            return Ok(said);
        }
        let words = said.get_text("err").unwrap_or_default();
        let why = match self.status {
            0 => Why::Unreached,
            404 if words == "No such space." => Why::NoRoom,
            404 => Why::NoFile,
            409 => Why::Moved,
            413 => Why::TooBig,
            429 => Why::Slow,
            507 if words.contains("This space") => Why::SpaceFull,
            507 => Why::RelayFull,
            500.. => Why::Failing,
            _ => Why::Refused(units::cut(&words, 200).into()),
        };
        let number = |key| said.get(key).and_then(Json::whole);
        Err(Refusal { why, have: number("have"), seq: number("seq"), pause: self.pause })
    }
}

/// A number the relay's answer must have.
pub fn number(said: &Json, key: &str) -> Result<i64, Refusal> {
    said.get(key).and_then(Json::whole).filter(|it| *it >= 0).ok_or_else(|| Why::Strange.into())
}

/// A file the relay has only a part of. It holds its room until it is finished, removed, or let go a day after it last moved.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub id: String,
    pub by: String,
    pub size: i64,
    pub have: i64,
    pub at: i64,
}

/// What a relay says of a space: how much it holds and may hold, the largest file it takes, and the number of its last entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub seq: i64,
    pub used: i64,
    pub quota: i64,
    pub largest: i64,
    pub files: i64,
    pub owner: String,
    /// The newest revision of the roster that it believed.
    pub revision: i64,
    /// Whether it puts an entry right where its author says or nowhere.
    pub exact: bool,
    pub parts: Vec<Part>,
}

impl Info {
    pub fn read(j: &Json) -> Self {
        let number = |of: &Json, key| of.get(key).and_then(Json::whole).unwrap_or_default();
        let part = |j: &Json| {
            Some(Part { id: j.get_text("id")?, by: j.get_text("by")?, size: j.get("z")?.whole()?, have: number(j, "h"), at: number(j, "at") })
        };
        Self {
            seq: number(j, "seq"),
            used: number(j, "used"),
            quota: number(j, "quota"),
            largest: number(j, "maxFile"),
            files: number(j, "files"),
            owner: j.get_text("owner").unwrap_or_default(),
            revision: number(j, "rv"),
            exact: j.get("cas").is_some_and(Json::is_one),
            parts: j.get("parts").and_then(Json::list).unwrap_or_default().iter().filter_map(part).collect(),
        }
    }

    /// As it is kept, which is as the relay says it.
    pub fn write(&self) -> Json {
        let part = |it: &Part| json!({"id": &*it.id, "by": &*it.by, "z": it.size, "h": it.have, "at": it.at});
        let mut out = Map::default();
        for (key, number) in [("seq", self.seq), ("used", self.used), ("quota", self.quota), ("maxFile", self.largest), ("files", self.files)] {
            out.set(key, number);
        }
        put(&mut out, "owner", (!self.owner.is_empty()).then_some(&*self.owner));
        put(&mut out, "rv", (self.revision != 0).then_some(self.revision));
        put(&mut out, "cas", self.exact.then_some(1_i64));
        put(&mut out, "parts", (!self.parts.is_empty()).then(|| self.parts.iter().map(part).collect::<Vec<_>>()));
        out.into()
    }
}

/// A page of a log.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// Each a line of the relay's, with the sealed entry in it.
    pub lines: Vec<Json>,
    /// The number of the last entry there is.
    pub seq: i64,
    pub more: bool,
    pub info: Option<Info>,
}

impl Page {
    pub fn read(said: &Json) -> Result<Self, Refusal> {
        let lines = said.get("ops").and_then(Json::list).ok_or(Why::Strange)?.to_vec();
        let info = said.get("info").filter(|it| it.map().is_some()).map(Info::read);
        Ok(Self { lines, seq: number(said, "seq")?, more: said.get("more").and_then(Json::bool) == Some(true), info })
    }

    /// The sealed entry in a line, empty where it has none.
    pub fn sealed(line: &Json) -> Vec<u8> {
        line.get("o").and_then(Json::str).and_then(base64::decode).unwrap_or_default()
    }
}
