//! The last seven days, summed up only where the person asks for it, a chat at a time. It is read from what is held, and
//! where a service keeps more, from what that gives for the asking, a page at a time. Nothing is marked as read by it.
use super::asked::{self, Batch, Kind};
use super::day::{Card, Chat, Line, Said};
use crate::json;
use crate::json::{Json, Map};
use crate::time::DAY;
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashSet};

pub const SPAN: i64 = 7 * DAY;
/// How many pages a service is asked for of one list. One that has more yet is given up.
const PAGES: usize = 500;

/// One chat's week, or one thread's, and what a model is asked about it.
pub struct Read {
    pub card: Card,
    pub parts: Vec<Batch>,
}

impl Read {
    /// How many of its messages have a sentence. `said` is whether there is one for what was asked.
    pub fn summed_up(&self, said: impl Fn(&str) -> bool) -> usize {
        covered(self.card.lines.len(), self.parts.iter().filter(|part| !said(&part.text)).map(|part| (part.first, part.last)))
    }
}

/// Ranges of missing answers are in order. They can meet within a long message.
pub(super) fn covered(count: usize, missing: impl Iterator<Item = (usize, usize)>) -> usize {
    let (mut open, mut last) = (0usize, None);
    for (start, end) in missing {
        open = open.saturating_add(end.saturating_sub(start) + usize::from(last != Some(start)));
        last = Some(end);
    }
    count.saturating_sub(open)
}

pub struct Week {
    pub from: i64,
    pub until: i64,
    /// The newest first.
    pub chats: Vec<Read>,
    /// What could not be read, by name.
    pub missing: BTreeSet<String>,
}

impl Week {
    pub fn new(now: i64) -> Self {
        Self { from: now - SPAN, until: now, chats: Vec::new(), missing: BTreeSet::new() }
    }

    /// All that was read of a chat, in any order. What came twice is in it once, and each thread is by itself.
    pub fn add(&mut self, chat: &Chat, said: Vec<Said>) {
        let mut ids = HashSet::new();
        let inside = |it: &Said| (self.from..=self.until).contains(&it.line.at) && !it.blocked && !it.line.text.is_empty();
        let mut lines: Vec<Line> = said.into_iter().filter(inside).map(|it| it.line).collect();
        lines.retain(|it| it.id.as_ref().is_none_or(|id| ids.insert(id.clone())));
        lines.sort_by(|a, b| (&a.thread, a.at, &a.id).cmp(&(&b.thread, b.at, &b.id)));
        for lines in lines.chunk_by(|a, b| a.thread == b.thread) {
            let rows: Vec<_> = lines.iter().map(|it| asked::Line { mine: it.mine, who: &it.who, text: &it.text, file: it.bare }).collect();
            let last = &lines[lines.len() - 1];
            let card = Card {
                thread: last.thread.clone(),
                count: lines.len(),
                last: last.at,
                newest: last.id.clone(),
                lines: lines.to_vec(),
                ..Card::quiet(chat.clone())
            };
            self.chats.push(Read { card, parts: asked::week(&rows) });
        }
        self.chats.sort_by_key(|it| Reverse(it.card.last));
    }

    /// What a model is to be asked, in order: nothing of a part that has only files and reactions in it.
    pub fn asks(&self) -> Vec<(Kind, String)> {
        let parts = self.chats.iter().flat_map(|it| &it.parts).filter(|part| part.worth);
        parts.map(|part| (Kind::Day, part.text.clone())).collect()
    }
}

/// Whether a service is asked for a chat's week. Discord says when a private chat was last written in, and an account that
/// reads what nobody opened stands out there: one that is older is not asked for.
pub fn may_ask(network: &str, chat: &str, last: i64, held: bool, from: i64) -> bool {
    network != "discord" || chat.starts_with("guild:") || last <= 0 || last >= from || held
}

/// A list that a service gives a page at a time, each with the place that the next goes on from.
pub struct Pages {
    of: &'static str,
    args: Map,
    /// What that place is called in a question, and the ones that were asked for.
    key: &'static str,
    seen: HashSet<String>,
    more: bool,
    /// The service went round in a circle, or stopped before the end: what was read is not all there is.
    pub broken: bool,
}

impl Pages {
    fn new(of: &'static str, args: Json, key: &'static str) -> Self {
        let args = args.map().cloned().unwrap_or_default();
        Self { of, args, key, seen: HashSet::new(), more: true, broken: false }
    }

    /// The chats of a workspace, or the private ones of an account that has them outside of any.
    pub fn chats(team: Option<&str>) -> Self {
        Self::new("recap_chats", team.map_or(json!({}), |team| json!({ "team": team })), "cursor")
    }

    /// The threads of a workspace that began before a time and had a reply since.
    pub fn threads(team: &str, from: i64) -> Self {
        Self::new("recap_roots", json!({ "team": team, "before_ts": from }), "cursor")
    }

    /// What to ask next. None when there is no more to read.
    pub fn next(&self) -> Option<(&'static str, Json)> {
        self.more.then(|| (self.of, self.args.clone().into()))
    }

    /// Takes in a page that says for itself where the next one begins.
    pub fn turn(&mut self, page: &Json) {
        let place = page.get_str("next").unwrap_or_default();
        self.go_on(place, !place.is_empty() || page.get("more") == Some(&Json::Bool(true)));
    }

    fn go_on(&mut self, place: &str, more: bool) {
        self.broken = more && (place.is_empty() || self.seen.len() >= PAGES || !self.seen.insert(place.into()));
        self.more = more && !self.broken;
        self.args.set(self.key, place);
    }
}

/// Reads what a service keeps of a chat back to a time, from the newest page on: the chat first, then the threads in it that
/// were alive since, where the service keeps those apart.
pub struct History {
    chat: String,
    from: i64,
    threads: bool,
    /// The threads to read, each once, and how many were begun.
    roots: Vec<String>,
    known: HashSet<String>,
    begun: usize,
    pub pages: Pages,
}

impl History {
    /// `roots` are the threads known to have had a reply since, where the service keeps threads apart.
    pub fn new(chat: &str, from: i64, roots: Option<Vec<String>>) -> Self {
        // The service is not to think that anyone has opened it.
        let pages = Pages::new("history", json!({ "chat": chat, "quiet": true, "paged": true }), "before");
        let threads = roots.is_some();
        let mut roots = roots.unwrap_or_default();
        let mut known = HashSet::new();
        roots.retain(|it| known.insert(it.clone()));
        Self { chat: chat.into(), from, threads, roots, known, begun: 0, pages }
    }

    /// The messages of a page that are in the time, each as the service says it.
    pub fn page<'a>(&mut self, page: &'a Json) -> Vec<&'a Map> {
        let Some(rows) = page.get("messages").and_then(Json::list) else {
            self.pages.go_on("", true);
            return Vec::new();
        };
        let here = |it: &&Map| it.get("chat").is_none_or(|chat| chat.is_null() || chat.str() == Some(&self.chat)) && !id(it).is_empty();
        let mut rows: Vec<&Map> = rows.iter().filter_map(Json::map).filter(here).collect();
        if let Some(root) = self.begun.checked_sub(1).map(|at| &self.roots[at]) {
            rows.retain(|it| thread(it) == Some(root));
            self.pages.turn(page);
        } else {
            self.own(&rows, page);
        }
        rows.retain(|it| at(it) >= self.from);
        if let Some(root) = self.roots.get(self.begun).filter(|_| !self.pages.more && !self.pages.broken) {
            let around = format!("{}.{:03}000", self.from.div_euclid(1000), self.from.rem_euclid(1000));
            let args = json!({ "to": self.chat.as_str(), "target": root.as_str(), "paged": true, "around": around });
            self.pages = Pages::new("thread", args, "cursor");
            self.begun += 1;
        }
        rows
    }

    /// A page of the chat itself: which threads in it are alive, and whether it reaches back far enough.
    fn own(&mut self, rows: &[&Map], page: &Json) {
        let own = || rows.iter().filter(|it| thread(it).is_none());
        for it in own().filter(|_| self.threads) {
            let (last, count) = (it.get("last_reply").and_then(Json::int), it.get("replies").and_then(Json::int));
            // One that says only how many replies it has may have had one since.
            let alive = (last.is_some() || count > Some(0)) && last.is_none_or(|at| at >= self.from);
            if alive && self.known.insert(id(it).into()) {
                self.roots.push(id(it).into());
            }
        }
        let oldest = own().min_by_key(|it| at(it));
        let place = page.get_str("before").or(oldest.map(|it| id(it))).unwrap_or_default();
        let more = page.get("more") == Some(&Json::Bool(true)) && oldest.is_none_or(|it| at(it) >= self.from);
        self.pages.go_on(place, more);
    }
}

fn id(it: &Map) -> &str {
    it.get("id").and_then(Json::str).unwrap_or_default()
}

fn at(it: &Map) -> i64 {
    it.get("ts").and_then(Json::int).unwrap_or(0)
}

/// The first message of the thread it is in. That one itself is in none.
fn thread(it: &Map) -> Option<&str> {
    it.get("thread").and_then(Json::str).filter(|root| !root.is_empty() && *root != id(it))
}
