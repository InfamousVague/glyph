//! One chat of a linked account, and the people in all of them.
use super::message::{Message, count};
use super::shown::*;
use super::{flag, whole, word};
use crate::json;
use crate::json::{Json, Map};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

/// A chat as it is held.
#[derive(Default)]
pub struct Chat {
    /// What its service said of it and how far it was read here, as it is kept. What isn't known here stays in it.
    pub is: Map,
    /// Whether it has yet to be kept as it is now.
    pub changed: bool,
    /// Whether it came in this run, and nothing was kept of it before.
    pub is_new: bool,
    pub tail: Tail,
    /// Its messages, oldest first, once something needed them.
    pub messages: Option<Vec<Message>>,
    /// The places of messages that went and may be kept still.
    pub gone: Vec<i64>,
    /// Whether nothing is older than what is held.
    pub is_whole: bool,
    /// The newest message that was counted as unread, for the alert of it.
    pub news: Option<String>,
    /// Whether something came while it was on screen, which its service hasn't been told is read.
    pub came_open: bool,
    /// How far it was read when its service was told again that it is.
    pub told_again: Option<i64>,
    /// Messages of the account's that came while others are on their way: they may be those, and aren't shown until it
    /// is known.
    pub echoes: HashSet<String>,
    /// Those that were deleted, which a page asked for before may bring again.
    pub deleted: HashSet<String>,
    /// Who writes in it now, and when that was last said.
    pub typing: Vec<(String, i64)>,
}

/// What a chat's row needs of its messages. It is kept with the chat, so the list needs none of them read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tail {
    /// The time of its newest message, and whether that is the account's own. Nought where it has none.
    pub at: i64,
    pub mine: bool,
    pub said: String,
    pub kind: Option<MediaKind>,
    /// The newest one that its service gave an id.
    pub named: Option<(String, i64)>,
    /// The replies in threads that weren't read, and how many of them name the account.
    pub unread: u32,
    pub mentions: u32,
    /// Whether an app or a bot wrote in it.
    pub bot: bool,
}

impl Tail {
    fn of(all: &[Message], service: LinkedService, me: Option<&str>, name: &dyn Fn(&str) -> String) -> Self {
        let own = || all.iter().rev().filter(|it| !in_thread(service, it));
        let last = own().next();
        let (said, kind) = last.map(|it| it.line(name)).unwrap_or_default();
        let unread = || all.iter().filter(|it| flag(it.is.get("unread_reply")));
        Self {
            at: last.map_or(0, |it| it.at),
            mine: last.is_some_and(Message::mine),
            said,
            kind,
            named: own().find(|it| it.is_named()).map(|it| (it.id.clone(), it.at)),
            unread: unread().count() as u32,
            mentions: unread().filter(|it| me.is_some_and(|me| it.names(me))).count() as u32,
            bot: all.iter().any(|it| !it.mine() && flag(it.is.get("bot"))),
        }
    }

    fn read(from: &Map) -> Self {
        let named = || Some((from.get("id")?.str()?.to_owned(), whole(from.get("named"))?));
        Self {
            at: whole(from.get("at")).unwrap_or(0),
            mine: flag(from.get("mine")),
            said: word(from.get("said")),
            kind: from.get("kind").and_then(Json::str).and_then(MediaKind::named),
            named: named(),
            unread: count(from.get("unread")),
            mentions: count(from.get("mentions")),
            bot: flag(from.get("bot")),
        }
    }
    fn written(&self) -> String {
        let (id, named) = self.named.clone().unzip();
        let kind = self.kind.map(|it| format!("{it:?}"));
        let or_null = |one: Option<Json>| one.unwrap_or(Json::Null);
        json!({
            "at": self.at, "mine": self.mine, "said": self.said.clone(), "kind": or_null(kind.map(Into::into)),
            "id": or_null(id.map(Into::into)), "named": or_null(named.map(Into::into)),
            "unread": i64::from(self.unread), "mentions": i64::from(self.mentions), "bot": self.bot,
        })
        .to_string()
    }
}

/// Whether a message is in a thread that its service keeps apart: it leaves its chat's place in the list and its line as
/// they were.
pub fn in_thread(service: LinkedService, it: &Message) -> bool {
    service.has_threads() && !it.is_broadcast() && it.root().is_some()
}

impl Chat {
    /// One that nothing is known of yet.
    pub fn fresh() -> Self {
        Self {
            is: Map(vec![("unread".into(), Json::Int(0)), ("last".into(), Json::Int(0))]),
            changed: true,
            is_new: true,
            messages: Some(Vec::new()),
            ..Self::default()
        }
    }
    /// One as it was kept: the same as it was written.
    pub fn kept(is: Map, tail: &Map) -> Self {
        Self { is, tail: Tail::read(tail), ..Self::default() }
    }
    pub fn written(&self) -> (String, String) {
        (Json::Map(self.is.clone()).to_string(), self.tail.written())
    }

    pub fn number(&self, key: &str) -> i64 {
        whole(self.is.get(key)).unwrap_or(0)
    }
    pub fn flag(&self, key: &str) -> bool {
        flag(self.is.get(key))
    }
    /// Whether its service said that something is not so, which is more than saying nothing.
    pub fn denies(&self, key: &str) -> bool {
        self.is.get(key) == Some(&Json::Bool(false))
    }
    pub fn word(&self, key: &str) -> String {
        word(self.is.get(key))
    }
    pub fn set(&mut self, key: &str, one: impl Into<Json>) {
        self.is.set(key, one);
        self.changed = true;
    }

    /// The person it is with, where it is a chat of two whose service names who is in it.
    pub fn other(&self) -> Option<&str> {
        match self.is.get("members").and_then(Json::list) {
            Some([one]) if !self.flag("group") => one.get("id")?.str(),
            _ => None,
        }
    }

    /// Its messages, where they were read.
    pub fn all(&self) -> &[Message] {
        self.messages.as_deref().unwrap_or_default()
    }
    pub fn find(&mut self, id: &str) -> Option<&mut Message> {
        self.messages.as_mut()?.iter_mut().find(|it| it.id == id)
    }
    /// Puts a message where its time has it.
    pub fn place(&mut self, it: Message) {
        let all = self.messages.get_or_insert_default();
        let at = all.partition_point(|had| had.stands() < it.stands());
        all.insert(at, it);
    }
    /// Takes a message out, to be put back as it has become.
    pub fn lift(&mut self, is_it: impl Fn(&Message) -> bool) -> Option<Message> {
        let all = self.messages.as_mut()?;
        let at = all.iter().position(is_it)?;
        Some(all.remove(at))
    }
    /// Lets go of a message.
    pub fn take_out(&mut self, id: &str) -> Option<Message> {
        let it = self.lift(|it| it.id == id)?;
        self.gone.push(it.place);
        Some(it)
    }

    /// Works out anew what its row shows of its messages.
    pub fn settle(&mut self, service: LinkedService, me: Option<&str>, name: &dyn Fn(&str) -> String) {
        let tail = Tail::of(self.all(), service, me, name);
        self.changed |= tail != self.tail;
        self.tail = tail;
    }

    /// Notes how far it is read here, in the service's own time: the newest it named for the chat, or for a message in
    /// it. This device's clock may run ahead of that, and what came between would never be unread.
    pub fn read_all(&mut self) {
        let named = self.tail.named.as_ref().map_or(0, |it| it.1);
        let at = self.number("read_at").max(self.number("listed_at")).max(named);
        self.set("unread", 0);
        self.set("mentions", 0);
        self.set("read_at", at);
    }
}

/// Someone in a chat, by what their service says of them. Empty for what it does not.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Person {
    pub name: String,
    /// With its `@`, or their number with its `+` on a network that knows people by that.
    pub handle: String,
    /// The file of their picture.
    pub face: String,
}

/// Everyone the service named, by its id for them.
#[derive(Default)]
pub struct People {
    pub all: HashMap<String, Person>,
    /// Those yet to be kept as they are now.
    pub changed: BTreeSet<String>,
}

impl People {
    /// What someone is called: a number stands in for a name.
    pub fn name(&self, who: &str) -> &str {
        self.all.get(who).map_or("", |it| if it.name.is_empty() && it.handle.starts_with('+') { &it.handle } else { &it.name })
    }
    /// What a line of theirs is headed by. A number is only where it is their id on the service, as on WhatsApp.
    pub fn heads(&self, who: &str) -> &str {
        let name = self.name(who);
        let digits = who.split_once('@').map_or("", |it| it.0);
        if self.all.get(who).is_none_or(|it| it.name.is_empty()) && name.strip_prefix('+') != Some(digits) { "" } else { name }
    }
    pub fn face(&self, who: &str) -> Option<&str> {
        self.all.get(who).map(|it| it.face.as_str()).filter(|it| !it.is_empty())
    }
    /// Takes what is said of someone. An empty word says nothing. Whether it is news.
    pub fn learn(&mut self, who: &str, name: &str, handle: &str, face: &str) -> bool {
        if who.is_empty() || (name.is_empty() && handle.is_empty() && face.is_empty()) {
            return false;
        }
        let it = self.all.entry(who.into()).or_default();
        let mut is_news = false;
        for (had, said) in [(&mut it.name, name), (&mut it.handle, handle), (&mut it.face, face)] {
            if !said.is_empty() && had != said {
                *had = said.into();
                is_news = true;
            }
        }
        if is_news {
            self.changed.insert(who.into());
        }
        is_news
    }
    /// Someone took their picture away.
    pub fn lose_face(&mut self, who: &str) -> bool {
        let Some(it) = self.all.get_mut(who).filter(|it| !it.face.is_empty()) else { return false };
        it.face.clear();
        self.changed.insert(who.into())
    }
    /// Takes a name for someone who has none. A message says it as it was then.
    pub fn learn_first(&mut self, who: &str, name: &str) -> bool {
        self.all.get(who).is_none_or(|it| it.name.is_empty()) && self.learn(who, name, "", "")
    }
}

/// Someone's username with its `@`, or their number; empty for none.
pub fn handle(of: Option<&Json>) -> String {
    let handle = of.and_then(Json::text).map(|it| crate::text::units::trim(&it).to_owned()).unwrap_or_default();
    if handle.is_empty() || handle.starts_with(['@', '+']) { handle } else { format!("@{handle}") }
}

/// The workspace a chat is of: the one it is said to be of, or else the one its id begins with (`T…-C…` on Slack,
/// `guild:<server>:<channel>` on Discord). Discord's direct messages are of none.
pub fn team_of(service: LinkedService, id: &str, said: &str) -> Option<String> {
    if !service.has_workspaces() {
        return None;
    }
    if !said.is_empty() {
        return Some(said.into());
    }
    if let Some(rest) = id.strip_prefix("guild:") {
        let mut parts = rest.split(':');
        return parts.next().filter(|team| !team.is_empty() && parts.next().is_some() && parts.next().is_none()).map(Into::into);
    }
    let team = id.split_once('-').filter(|_| service == LinkedService::Slack)?.0;
    (!team.is_empty()).then(|| team.into())
}
