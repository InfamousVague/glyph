//! The form conversations were kept in before they had rows of their own: one JSON text with all of them. It is read
//! once, and still written now and then, so that the version before this one finds them where it looks.
use super::shelf::{self, ChatState, Head, on_a_calendar};
use crate::json::Json;
use serde::{Deserialize, Serialize};

/// The whole of it.
#[derive(Serialize)]
pub struct All {
    /// Written by the core, and nobody has written over it since: 1. The first thing in it ([`is_ours`]).
    core: i64,
    pub next: i64,
    pub threads: Vec<Thread>,
}

impl All {
    /// None where it is no such text. What makes no sense in it is left out alone, as other people chose some of what is
    /// in it.
    pub fn read(text: &[u8]) -> Option<Self> {
        let all = Json::read(str::from_utf8(text).ok()?)?;
        let threads = match all.map()?.get("threads") {
            Some(threads) => threads.list()?.iter().filter_map(Thread::read).collect(),
            None => Vec::new(),
        };
        Some(Self { core: 0, next: all.get("next").and_then(Json::whole).unwrap_or(0), threads })
    }
    pub fn of(next: i64, threads: Vec<Thread>) -> Self {
        Self { core: 1, next, threads }
    }
}

/// Whether no other version has written `text` since the core did, by how it begins.
pub fn is_ours(text: &[u8]) -> bool {
    text.starts_with(OURS)
}
pub const OURS: &[u8] = b"{\"core\":1,";

#[derive(Serialize, Deserialize)]
pub struct Thread {
    id: i64,
    a: String,
    m: Option<i64>,
    #[serde(default)]
    u: bool,
    ra: Option<i64>,
    #[serde(default)]
    ar: bool,
    #[serde(default)]
    p: bool,
    #[serde(default)]
    mu: bool,
    d: Option<String>,
    /// [`Head::jumbled`], which only a browser's blocks have.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    j: bool,
    #[serde(default)]
    pub rows: Vec<Row>,
}

impl Thread {
    fn read(it: &Json) -> Option<Self> {
        Some(Self {
            id: it.get("id")?.whole()?,
            a: it.get_text("a")?,
            m: it.get("m").and_then(Json::whole),
            u: flag(it, "u"),
            ra: it.get("ra").and_then(Json::whole).map(on_a_calendar),
            ar: flag(it, "ar"),
            p: flag(it, "p"),
            mu: flag(it, "mu"),
            d: it.get_text("d"),
            j: false,
            rows: it.get("rows").and_then(Json::list).unwrap_or_default().iter().filter_map(Row::read).collect(),
        })
    }
    pub fn of(head: &Head, rows: Vec<Row>) -> Self {
        let it = head.clone();
        Self {
            id: it.id,
            a: it.address,
            m: Some(it.made),
            u: it.unread,
            ra: Some(it.read_at),
            ar: it.archived,
            p: it.pinned,
            mu: it.muted,
            d: it.draft,
            j: it.jumbled,
            rows,
        }
    }
    /// What it says beside its rows; made at `now` where it doesn't say when.
    pub fn head(&self, now: i64) -> Head {
        Head {
            id: self.id,
            address: self.a.clone(),
            made: self.m.unwrap_or(now),
            unread: self.u,
            read_at: self.ra.unwrap_or(0),
            archived: self.ar,
            pinned: self.p,
            muted: self.mu,
            draft: self.d.clone(),
            jumbled: self.j,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Row {
    i: i64,
    b: String,
    t: i64,
    #[serde(default)]
    o: bool,
    #[serde(default)]
    s: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    n: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    m: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    k: Option<i64>,
}

impl Row {
    fn read(it: &Json) -> Option<Self> {
        Some(Self {
            i: it.get("i")?.whole()?,
            b: it.get_text("b")?,
            t: it.get("t")?.whole()?,
            o: flag(it, "o"),
            s: it.get_text("s").unwrap_or_default(),
            n: it.get_text("n"),
            m: it.get_text("m"),
            k: it.get("k").and_then(Json::whole).map(on_a_calendar),
        })
    }
}

fn flag(it: &Json, key: &str) -> bool {
    it.get(key).and_then(Json::bool).unwrap_or(false)
}

impl From<Row> for shelf::Row {
    fn from(it: Row) -> Self {
        let state = ChatState::named(&it.s).unwrap_or(ChatState::Received);
        Self { id: it.i, body: it.b, at: on_a_calendar(it.t), out: it.o, state, notice: it.n, mid: it.m, kept: it.k }
    }
}

impl From<&shelf::Row> for Row {
    fn from(it: &shelf::Row) -> Self {
        let state = format!("{:?}", it.state).to_lowercase();
        Self { i: it.id, b: it.body.clone(), t: it.at, o: it.out, s: state, n: it.notice.clone(), m: it.mid.clone(), k: it.kept }
    }
}
