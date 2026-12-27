//! What waits for its time: messages that go at a time that was set, and chats and messages put away until one. The core
//! wakes for the next of them, whichever that is.
//!
//! Both are kept under the names and in the forms the app always had, which its other devices read too.
use super::next_revision;
use crate::json;
use crate::json::{Json, Map};
use crate::running::{Core, Engine, planned_due, snooze_over};
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

pub const PLANNED: &str = "scheduled_messages";
pub const SNOOZED: &str = "snoozed";

/// How often a message is tried by itself before it waits for the person, and how long after each time.
const TRIES: i64 = 3;
const TRIED_AGAIN: i64 = 15_000;
/// How often it is looked what is due, while anything waits.
const LOOKS: i64 = 30_000;

names! {
    pub enum SnoozeLength {
        Hour,
        ThreeHours,
        Evening,
        Tomorrow,
        Monday,
    }
}

wire! {
    pub struct SnoozeChoice {
        pub length: SnoozeLength,
        /// Time in microseconds, preserving the precision of a relative choice.
        pub at: i64,
    }
    pub struct SnoozeId {
        pub chat: String,
        pub id: String,
    }
    pub struct SnoozeReminder {
        pub chat: String,
        pub id: String,
        pub words: String,
        pub at: i64,
    }
    /// A message that was written to go later.
    pub struct ScheduledMessage {
        pub id: String,
        /// Session-only identity of the row that opened a time picker. Never kept on disk.
        pub revision: u32,
        /// Where it goes, as whoever sends it reads that: a kind of chat, and which.
        pub kind: String,
        pub target: String,
        pub text: String,
        /// When it goes, in milliseconds since 1970.
        pub at: i64,
        /// Who or where that is, as the chat was called when it was written.
        pub who: String,
        /// It failed as often as it is tried by itself, and waits for the person.
        pub stuck: bool,
        /// Why it did not go when it was last tried.
        pub problem: Option<String>,
    }
    /// A chat, or a message of one, that is put away or back, by its key: `text:` and the thread, or `space:` and the room, and
    /// for a message `#` and its id behind that.
    pub struct PutAway {
        pub key: String,
        /// Until when, or since when it is back.
        pub at: i64,
        /// The words of a message.
        pub words: String,
    }
    pub struct Away {
        pub chats: Vec<PutAway>,
        pub messages: Vec<PutAway>,
        /// Messages that are back, and stand at the top of their chat until they are shown or put away. The first to come back
        /// is before the others.
        pub back: Vec<PutAway>,
        /// Chats that are back and were not opened since.
        pub woken: Vec<String>,
        /// What another device of the account put away, which tells the person itself.
        pub mirrored: Vec<String>,
        /// The only reminders that may be shared across devices, without words.
        pub spaces: Vec<PutAway>,
        pub follow_ups: Vec<SnoozeId>,
        pub reminders: Vec<SnoozeReminder>,
    }
}

calls! {
    now {
        /// Device-supplied midnight, hour and weekday are local. Durations advance
        /// in elapsed hours even on a day the local clock changes.
        pub fn snooze_choices(now: i64, midnight: i64, hour: u32, weekday: u32) -> Vec<SnoozeChoice> {
            use SnoozeLength::*;
            let after = |length, from: i64, hours: i64| SnoozeChoice { length, at: from.saturating_add(hours * crate::time::HOUR * 1000) };
            let mut choices = vec![after(Hour, now, 1), after(ThreeHours, now, 3)];
            if hour < 17 {
                choices.push(after(Evening, midnight, 18));
            }
            choices.push(after(Tomorrow, midnight, 33));
            choices.push(after(Monday, midnight, (8 - i64::from(weekday.clamp(1, 7))) * 24 + 9));
            choices
        }
        pub fn snooze_chat(key: &str) -> String {
            chat_of(key).into()
        }
        /// What is put away, read from the text it is kept in.
        pub fn snoozed_in(kept: &str) -> Away {
            Snoozed::read(kept).shown()
        }
    }
    turn {
        /// Begins with what was kept, and does what became due meanwhile.
        pub fn later_begin(core: &mut Core) {
            *core.waits = Later::new(core.kept(PLANNED), core.kept(SNOOZED));
            look(core);
        }

        /// Keeps a message to go at a time, and answers what it is known by.
        pub fn schedule(core: &mut Core, kind: &str, target: &str, who: &str, text: &str, at: i64) -> String {
            let now = core.now;
            does(core, |waits| waits.plan((kind, target, who), text, at, now))
        }
        pub fn schedule_cancel(core: &mut Core, id: &str) {
            does(core, |waits| waits.cancel(id));
        }
        /// Only change the exact entry that opened the picker. A failed send replaces the entry even
        /// if it fails with the same reason and the same number of tries.
        pub fn schedule_move(core: &mut Core, id: &str, revision: u32, at: i64) -> bool {
            let now = core.now;
            does(core, |waits| waits.move_if_current(id, revision, at, now))
        }
        /// Sends one now, however often it failed, where it is still there and not on its way.
        pub fn schedule_now(core: &mut Core, id: &str) {
            does(core, |waits| waits.send_now(id));
        }
        /// One that was asked to be sent ([`planned_due`]) went, or `failed` says why it did not.
        pub fn schedule_went(core: &mut Core, id: &str, failed: Option<&str>) {
            let now = core.now;
            does(core, |waits| waits.went(id, failed, now));
        }

        /// Puts a chat away until a time, or one of its messages with its words. `title` is what the chat is called.
        pub fn snooze(core: &mut Core, key: &str, until: i64, title: &str, words: &str) {
            does(core, |waits| waits.snooze(key, until, title, words));
        }
        /// Brings one back now, and nobody is told.
        pub fn unsnooze(core: &mut Core, key: &str) {
            does(core, |waits| waits.unsnooze(key));
        }
        /// A chat was opened: it goes back to its place.
        pub fn snooze_opened(core: &mut Core, chat: &str) {
            does(core, |waits| waits.opened(chat));
        }
        /// A message that is back was shown, or put away for good.
        pub fn snooze_dismiss(core: &mut Core, key: &str) {
            does(core, |waits| waits.dismiss(key));
        }
        /// Takes over what another device of the account has put away in spaces, and until when: all of it, so what it had before
        /// and no longer has is back.
        pub fn snooze_mirror(core: &mut Core, away: Vec<PutAway>) {
            let now = core.now;
            does(core, |waits| waits.mirror(&away, now));
        }
    }
    feed {
        /// The messages that wait, the soonest first.
        pub fn scheduled(core: &Core, first: bool) -> Option<Vec<ScheduledMessage>> {
            (first || core.waits.news.0).then(|| core.waits.planned.iter().map(|one| core.waits.message(one)).collect())
        }
        pub fn snoozed(core: &Core, first: bool) -> Option<Away> {
            (first || core.waits.news.1).then(|| core.waits.snoozed.shown())
        }
    }
}

/// When the next of all that waits is due.
const DUE: &str = "waits";

fn does<T>(core: &mut Core, what: impl FnOnce(&mut Later) -> T) -> T {
    let said = what(&mut core.waits);
    carry_out(core);
    said
}

/// Does all that is due.
fn look(core: &mut Core) {
    let now = core.now;
    does(core, |waits| waits.tick(now));
}

fn carry_out(core: &mut Core) {
    for one in core.waits.todo() {
        match one {
            Do::Keep(name, text) => core.keep(name, text),
            Do::Send(message) => planned_due(core, message),
            Do::Woke { chat, message, title } => {
                let (id, words) = message.unzip();
                snooze_over(core, &chat, id.as_deref(), &title, &words.unwrap_or_default());
            }
        }
    }
    match core.waits.wake() {
        // A device that sleeps stops its timers too, so it never waits for long at once.
        Some(at) => core.later(DUE, at.saturating_sub(core.now).clamp(0, LOOKS), look),
        None => core.not_later(DUE),
    }
}

/// What is to be done, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Keep this text under this name.
    Keep(&'static str, String),
    /// Send a message whose time came, as one of [`super::going::Asks::Later`]. [`Later::went`] is told how it ended.
    Send(ScheduledMessage),
    /// A chat that was put away is back, or a message of it, by its id and words: the person is told.
    Woke { chat: String, message: Option<(String, String)>, title: String },
}

#[derive(Default)]
pub struct Later {
    /// The messages that wait, the soonest first, each as it is kept.
    pub(super) planned: Vec<Map>,
    /// Those on their way, and how often each had failed.
    sending: HashMap<String, i64>,
    /// The one of them whose time came. Such ones go one after another.
    due: Option<String>,
    /// When those that failed are tried again.
    again: HashMap<String, i64>,
    /// Newly loaded rows share a starting revision. New entries and retries get their own.
    initial: u32,
    revisions: HashMap<String, u32>,
    made: u64,
    pub(super) snoozed: Snoozed,
    /// Whether the messages that wait, and what is put away, are others than was told.
    news: (bool, bool),
    out: Vec<Do>,
}

#[derive(Default)]
pub(super) struct Snoozed {
    chats: Map,
    messages: Map,
    /// Messages that are back, and stand at the top of their chat until they are shown or put away.
    reminders: Map,
    /// Chats that are back and were not opened since.
    pub(super) woken: Vec<String>,
    /// What another device of the account put away, which tells the person itself.
    mirrored: Vec<String>,
}

impl Engine for Later {
    fn settle(&mut self) {
        self.news = (false, false);
    }
}

fn text(of: &Map, key: &str) -> String {
    of.get(key).and_then(Json::text).unwrap_or_default().into_owned()
}
fn number(of: &Map, key: &str) -> i64 {
    of.get(key).and_then(Json::int).unwrap_or(0)
}
fn time(of: &Json) -> i64 {
    of.get("at").and_then(Json::int).unwrap_or(0)
}

/// The chat of a message's key; of a chat's, the key itself.
pub fn chat_of(key: &str) -> &str {
    key.split('#').next().unwrap_or(key)
}

impl Later {
    /// Out of what was kept under each name. What can't be read is left out.
    pub fn new(planned: &str, snoozed: &str) -> Self {
        let whole = |it: &Map| {
            ["id", "k", "t", "x"].iter().all(|key| it.get(key).is_some_and(|it| it.text().is_some()))
                && it.get("at").is_some_and(|it| it.int().is_some())
        };
        let list = Json::read(planned).and_then(|it| Some(it.list()?.to_vec())).unwrap_or_default();
        let mut planned: Vec<Map> = list.into_iter().map(Json::into_map).filter(whole).collect();
        planned.sort_by_key(|it| number(it, "at"));
        Self { planned, initial: next_revision(), snoozed: Snoozed::read(snoozed), ..Self::default() }
    }

    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }

    /// When [`Later::tick`] is next of use.
    pub fn wake(&self) -> Option<i64> {
        let planned = self.waiting().map(|it| self.due_at(it)).min().filter(|_| self.due.is_none());
        planned.into_iter().chain(self.snoozed.away().map(|it| time(&it.1))).min()
    }

    /// Does all that is due.
    pub fn tick(&mut self, now: i64) {
        if self.snoozed.wake(now, &mut self.out) {
            self.keep_snoozed();
        }
        self.send_due(now);
    }

    // --- messages that go later

    /// Keeps a message to go at a time, and answers what it is known by.
    pub fn plan(&mut self, (kind, target, who): (&str, &str, &str), words: &str, at: i64, now: i64) -> String {
        let id = self.name(now);
        self.revisions.insert(id.clone(), next_revision());
        let mut one = json!({"id": id.as_str(), "k": kind, "t": target, "x": words, "at": at}).into_map();
        if !who.is_empty() {
            one.set("w", who);
        }
        self.planned.push(one);
        self.keep_planned();
        id
    }

    pub fn cancel(&mut self, id: &str) {
        self.planned.retain(|it| text(it, "id") != id);
        self.again.remove(id);
        self.revisions.remove(id);
        self.keep_planned();
    }

    fn revision(&self, id: &str) -> u32 {
        self.revisions.get(id).copied().unwrap_or(self.initial)
    }

    fn move_if_current(&mut self, id: &str, revision: u32, at: i64, now: i64) -> bool {
        revision == self.revision(id) && self.move_to(id, at, now)
    }

    /// Sets another time for one, under another name, so that nothing under way with the old one touches it. False where it is
    /// being sent, or is no longer there.
    pub fn move_to(&mut self, id: &str, at: i64, now: i64) -> bool {
        let Some(found) = self.planned.iter().position(|it| text(it, "id") == id).filter(|_| !self.sending.contains_key(id)) else {
            return false;
        };
        let name = self.name(now);
        let mut one = self.planned.remove(found);
        self.again.remove(id);
        self.revisions.remove(id);
        self.revisions.insert(name.clone(), next_revision());
        one.set("id", name);
        one.set("at", at);
        one.remove("n");
        one.remove("p");
        self.planned.push(one);
        self.keep_planned();
        true
    }

    /// Sends one now, however often it failed, where it is still there and not on its way.
    pub fn send_now(&mut self, id: &str) {
        if let Some(one) = self.planned.iter().find(|it| text(it, "id") == id).filter(|_| !self.sending.contains_key(id)) {
            self.out.push(Do::Send(self.message(one)));
            self.sending.insert(id.into(), 0);
        }
    }

    /// One that was being sent went, or did not, and why. Where it was cancelled meanwhile it stays gone. One that went may
    /// have been asked for by a core that failed since.
    pub fn went(&mut self, id: &str, failed: Option<&str>, now: i64) {
        let tries = self.sending.remove(id);
        if tries.is_none() && failed.is_some() {
            return;
        }
        if self.due.as_deref() == Some(id) {
            self.due = None;
        }
        self.again.remove(id);
        if let Some(at) = self.planned.iter().position(|it| text(it, "id") == id) {
            match failed {
                None => {
                    self.planned.remove(at);
                    self.revisions.remove(id);
                }
                Some(why) => {
                    self.planned[at].set("n", tries.unwrap_or(0) + 1);
                    self.planned[at].set("p", why);
                    self.revisions.insert(id.into(), next_revision());
                    self.again.insert(id.into(), now.saturating_add(TRIED_AGAIN));
                }
            }
            self.keep_planned();
        }
        self.send_due(now);
    }

    fn name(&mut self, now: i64) -> String {
        // A restart can share a clock tick with a saved message.
        loop {
            self.made += 1;
            let id = format!("{}-{}", now.saturating_mul(1000), self.made);
            if !self.sending.contains_key(&id) && !self.planned.iter().any(|it| it.get("id").and_then(Json::str) == Some(id.as_str())) {
                return id;
            }
        }
    }

    /// Those that go by themselves when their time comes.
    fn waiting(&self) -> impl Iterator<Item = &Map> {
        self.planned.iter().filter(|it| number(it, "n") < TRIES && !self.sending.contains_key(&text(it, "id")))
    }

    fn due_at(&self, one: &Map) -> i64 {
        number(one, "at").max(self.again.get(&text(one, "id")).copied().unwrap_or(i64::MIN))
    }

    fn send_due(&mut self, now: i64) {
        if self.due.is_some() {
            return;
        }
        let Some(one) = self.waiting().find(|it| self.due_at(it) <= now) else { return };
        let (id, tries, send) = (text(one, "id"), number(one, "n"), Do::Send(self.message(one)));
        self.sending.insert(id.clone(), tries);
        self.due = Some(id);
        self.out.push(send);
    }

    fn keep_planned(&mut self) {
        self.planned.sort_by_key(|it| number(it, "at"));
        self.news.0 = true;
        self.out.push(Do::Keep(PLANNED, Json::from(self.planned.clone()).to_string()));
    }

    // --- what is put away

    /// Puts a chat away until a time, or by the key of one of its messages, that message with its words.
    pub fn snooze(&mut self, key: &str, until: i64, title: &str, words: &str) {
        let it = &mut self.snoozed;
        it.mirrored.retain(|one| one != key);
        it.put(key, until, title, words);
        self.keep_snoozed();
    }

    /// Brings one back now, and nobody is told.
    pub fn unsnooze(&mut self, key: &str) {
        let it = &mut self.snoozed;
        it.mirrored.retain(|one| one != key);
        if it.chats.remove(key).or(it.messages.remove(key)).is_some() {
            self.keep_snoozed();
        }
    }

    /// A chat was opened: it goes back to its place.
    pub fn opened(&mut self, chat: &str) {
        let before = self.snoozed.woken.len();
        self.snoozed.woken.retain(|it| it != chat);
        if self.snoozed.woken.len() < before {
            self.keep_snoozed();
        }
    }

    /// A message that is back was shown, or put away for good.
    pub fn dismiss(&mut self, key: &str) {
        if self.snoozed.reminders.remove(key).is_some() {
            self.keep_snoozed();
        }
    }

    /// Takes over what another device of the account has put away in spaces, and until when: all of it, so what it had before
    /// and no longer has is back.
    pub fn mirror(&mut self, away: &[PutAway], now: i64) {
        let it = &mut self.snoozed;
        let gone: Vec<String> = it.mirrored.extract_if(.., |key| away.iter().all(|one| one.key != *key)).collect();
        for key in &gone {
            it.chats.remove(key);
            it.messages.remove(key);
        }
        let mut changed = !gone.is_empty();
        for PutAway { key, at: until, .. } in away {
            let had = it.chats.get(key).or(it.messages.get(key)).map(time);
            let same = had == Some(*until) && it.mirrored.contains(key);
            if !key.starts_with("space:") || *until <= now || same {
                continue;
            }
            if !it.mirrored.contains(key) {
                it.mirrored.push(key.clone());
            }
            it.put(key, *until, "", "");
            it.woken.retain(|one| one != chat_of(key));
            changed = true;
        }
        if changed {
            self.keep_snoozed();
        }
    }

    fn keep_snoozed(&mut self) {
        self.news.1 = true;
        self.out.push(Do::Keep(SNOOZED, self.snoozed.kept().to_string()));
    }

    fn message(&self, one: &Map) -> ScheduledMessage {
        let id = text(one, "id");
        ScheduledMessage {
            revision: self.revision(&id),
            id,
            kind: text(one, "k"),
            target: text(one, "t"),
            text: text(one, "x"),
            at: number(one, "at"),
            who: text(one, "w"),
            stuck: number(one, "n") >= TRIES,
            problem: one.get("p").and_then(Json::text).map(|it| it.into_owned()),
        }
    }
}

impl Snoozed {
    fn read(kept: &str) -> Self {
        let kept = Json::read(kept).unwrap_or(Json::Null);
        let timed = |key| {
            let all = kept.get(key).map_or(&[][..], Json::members).iter();
            Map(all.filter(|it| it.1.get("at").is_some_and(|it| it.int().is_some())).cloned().collect())
        };
        let names = |key| {
            let mut all: Vec<String> =
                kept.get(key).and_then(Json::list).unwrap_or_default().iter().filter_map(|it| Some(it.str()?.into())).collect();
            let mut seen = HashSet::new();
            all.retain(|it| seen.insert(it.clone()));
            all
        };
        Self { chats: timed("u"), messages: timed("m"), reminders: timed("r"), woken: names("w"), mirrored: names("mirrored") }
    }

    fn kept(&self) -> Json {
        let mut all = json!({"u": self.chats.clone(), "w": self.woken.clone()}).into_map();
        if !self.mirrored.is_empty() {
            all.set("mirrored", self.mirrored.clone());
        }
        for (key, one) in [("m", &self.messages), ("r", &self.reminders)] {
            if !one.0.is_empty() {
                all.set(key, one.clone());
            }
        }
        Json::Map(all)
    }

    pub(super) fn shown(&self) -> Away {
        let all = |of: &Map| -> Vec<PutAway> {
            of.0.iter().map(|(key, it)| PutAway { key: key.clone(), at: time(it), words: it.get_text("x").unwrap_or_default() }).collect()
        };
        let mut back = all(&self.reminders);
        back.sort_by_key(|it| it.at);
        let chats = all(&self.chats);
        let messages = all(&self.messages);
        let spaces = chats
            .iter()
            .chain(&messages)
            .filter(|it| it.key.starts_with("space:"))
            .map(|it| PutAway { key: it.key.clone(), at: it.at, words: String::new() })
            .collect();
        let split = |it: &PutAway| {
            let (chat, id) = it.key.split_once('#')?;
            Some(SnoozeId { chat: chat.into(), id: id.into() })
        };
        let follow_ups = messages.iter().chain(&back).filter_map(split).collect();
        let reminders = back
            .iter()
            .filter_map(|it| {
                let SnoozeId { chat, id } = split(it)?;
                Some(SnoozeReminder { chat, id, at: it.at, words: it.words.clone() })
            })
            .collect();
        Away { chats, messages, back, woken: self.woken.clone(), mirrored: self.mirrored.clone(), spaces, follow_ups, reminders }
    }

    /// All that is put away, chats before messages.
    fn away(&self) -> impl Iterator<Item = &(String, Json)> {
        self.chats.0.iter().chain(&self.messages.0)
    }

    fn put(&mut self, key: &str, until: i64, title: &str, words: &str) {
        let chat = chat_of(key);
        if chat == key {
            self.chats.set(key, json!({"at": until, "t": title}));
            self.woken.retain(|it| it != key);
        } else {
            self.messages.set(key, json!({"at": until, "t": title, "x": words}));
            self.reminders.remove(key);
        }
    }

    /// Ends what is over, and answers whether anything was. A message comes back to the top of its chat, and that to the top of
    /// the list.
    fn wake(&mut self, now: i64, out: &mut Vec<Do>) -> bool {
        let chats: Vec<_> = self.chats.0.extract_if(.., |it| time(&it.1) <= now).collect();
        let messages: Vec<_> = self.messages.0.extract_if(.., |it| time(&it.1) <= now).collect();
        let any = !chats.is_empty() || !messages.is_empty();
        for (key, it) in chats.into_iter().chain(messages) {
            let chat = chat_of(&key).to_string();
            let message = key.get(chat.len() + 1..).map(|id| (id.to_string(), it.get_text("x").unwrap_or_default()));
            let title = it.get_text("t").unwrap_or_default();
            if message.is_some() {
                let mut back = it.into_map();
                back.set("at", now);
                self.reminders.set(&key, back);
            }
            if !self.woken.contains(&chat) {
                self.woken.push(chat.clone());
            }
            let mirrored = self.mirrored.iter().position(|it| *it == key).map(|at| self.mirrored.remove(at));
            if mirrored.is_none() {
                out.push(Do::Woke { chat, message, title });
            }
        }
        any
    }
}

#[cfg(test)]
mod choices {
    use super::*;
    #[test]
    fn picker_only_replaces_the_entry_it_opened() {
        let fixtures = Json::read(include_str!("../../vectors/chat_picker.json")).unwrap();
        for row in fixtures.get("cases").unwrap().list().unwrap() {
            let action = row.get_str("action").unwrap();
            let mut later = Later::new("", "");
            let id = later.plan(("text", "A", ""), "Hello", 360_000, 0);
            if matches!(action, "failedAgain" | "latest") {
                later.send_now(&id);
                later.went(&id, Some("offline"), 0);
            }
            let opened = later.message(&later.planned[0]);
            match action {
                "unchanged" | "latest" => {}
                "cancelled" => later.cancel(&id),
                "sending" => later.send_now(&id),
                "failed" | "failedAgain" | "delivered" => {
                    later.send_now(&id);
                    later.went(&id, (action != "delivered").then_some("offline"), 0);
                }
                "changed" => assert!(later.move_if_current(&id, opened.revision, 360_000, 0)),
                "unrelated" => {
                    later.plan(("text", "A", ""), "Two", 360_000, 0);
                }
                "reloaded" => later = Later::new(&Json::from(later.planned.clone()).to_string(), ""),
                _ => panic!("{action}"),
            }
            let moved = later.move_if_current(&id, opened.revision, 420_000, 0);
            assert_eq!(Some(moved), row.get("move").unwrap().bool(), "{action}");
            if matches!(action, "failed" | "failedAgain") {
                let old = &later.planned[0];
                assert_eq!((number(old, "at"), number(old, "n")), (360_000, 1));
                assert!(old.get("revision").is_none());
                assert_eq!(later.wake(), Some(360_000));
            }
        }
    }

    #[test]
    fn a_restart_on_the_same_tick_cannot_reuse_a_saved_id() {
        let mut later = Later::new(r#"[{"id":"1000-1","k":"text","t":"A","x":"Hello","at":2}]"#, "");
        let other = later.plan(("text", "B", ""), "Goodbye", 3, 1);
        assert_ne!(other, "1000-1");
        later.cancel(&other);
        assert_eq!(later.planned.len(), 1);
        assert_eq!(text(&later.planned[0], "t"), "A");
    }

    #[test]
    fn immediate_undo_removes_a_chat_and_a_message_without_a_wake() {
        let book = Json::read(include_str!("../../vectors/chat_handoff.json")).unwrap();
        let mut later = Later::new("", "");
        later.snooze("text:3", 9000, "", "");
        later.snooze("text:3#a", 9000, "", "");
        later.unsnooze("text:3");
        later.unsnooze("text:3#a");
        let shown = later.snoozed.shown();
        assert_eq!(json!([shown.chats.is_empty(), shown.messages.is_empty()]), *book.get("undo").unwrap());
        assert_eq!(later.wake(), None);
    }

    #[test]
    fn old_times() {
        let fixture = Json::read(include_str!("../../vectors/chat_decisions_v1.json")).unwrap();
        for case in fixture.get("choices").unwrap().list().unwrap() {
            let number = |key| case.get(key).unwrap().int().unwrap();
            let choices = snooze_choices(number("since"), 0, number("hour") as u32, number("weekday") as u32);
            let expected = case.get("choices").unwrap().list().unwrap();
            assert_eq!(choices.len(), expected.len());
            for (choice, old) in choices.iter().zip(expected) {
                use SnoozeLength::*;
                let label = match choice.length {
                    Hour => "For an hour",
                    ThreeHours => "For 3 hours",
                    Evening => "Until this evening (6 PM)",
                    Tomorrow => "Until tomorrow (9 AM)",
                    Monday => "Until next week (Monday, 9 AM)",
                };
                assert_eq!(*old, json!([label, choice.at]));
            }
        }
    }
}
