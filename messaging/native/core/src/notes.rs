//! Importing the old Notes to self conversation and keeping saves that have not reached another device.
#![expect(clippy::too_many_arguments, reason = "note_incoming takes borrowed envelope fields and the independent account and sender checks")]
mod history;
mod lines;

use crate::crypto::sha256;
use crate::files::hex;
use crate::json::{Json, Map};
use crate::text::{is_gap, units};
use crate::time::SECOND;
use crate::{calls, names, wire};
use history::{Heard, History};
use std::collections::{HashMap, VecDeque};

fn paragraphs<'a>(messages: impl Iterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for body in messages {
        let text = units::trim(body);
        if text.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        let file = units::trim_start(body).starts_with("📎 ");
        out.push_str(if file { text.split_once('\n').map_or(text, |(first, _)| first) } else { text });
    }
    out
}

enum Fold {
    Start { id: String, text: String },
    Append(String),
    Keep,
}

#[derive(Default)]
struct Note {
    history: Json,
    folded: Option<i64>,
    waiting: VecDeque<(u64, Json)>,
    next: u64,
    sending: Option<u64>,
    failed: u32,
    later: Option<i64>,
}

impl Note {
    fn open(raw: &str) -> Self {
        let kept = Json::read(raw).unwrap_or_default();
        let mut note = Self { folded: kept.get("folded").and_then(Json::int), ..Self::default() };
        if let Some(waiting) = kept.get("untold").and_then(Json::list) {
            for body in waiting.iter().filter(|item| item.map().is_some()) {
                note.next += 1;
                note.waiting.push_back((note.next, body.clone()));
            }
        }
        note.history = kept.get("history").cloned().unwrap_or(kept);
        note
    }

    fn save(&self) -> String {
        let mut out = Map::default();
        out.set("history", self.history.clone());
        if let Some(at) = self.folded {
            out.set("folded", at);
        }
        if !self.waiting.is_empty() {
            out.set("untold", self.waiting.iter().map(|(_, body)| body.clone()).collect::<Vec<_>>());
        }
        Json::Map(out).to_string()
    }

    /// A note already on another device has already seen the first import.
    fn fold(&mut self, current: Option<&str>, messages: &[(i64, &str)]) -> Fold {
        let since = self.folded;
        self.folded = Some(messages.iter().fold(since.unwrap_or(0), |at, (when, _)| at.max(*when)));
        let Some(current) = current else {
            let text = paragraphs(messages.iter().map(|&(_, body)| body));
            if text.is_empty() {
                return Fold::Keep;
            }
            let id = format!("f{}", &hex(&sha256(text.as_bytes()))[..24]);
            return Fold::Start { id, text };
        };
        let Some(since) = since else { return Fold::Keep };
        let extra = paragraphs(messages.iter().filter(|(at, _)| *at > since).map(|&(_, body)| body));
        if extra.is_empty() {
            Fold::Keep
        } else if units::trim(current).is_empty() {
            Fold::Append(extra)
        } else {
            Fold::Append(format!("{}\n\n{extra}", current.trim_end_matches(is_gap)))
        }
    }

    fn enqueue(&mut self, body: Json) {
        self.next = self.next.wrapping_add(1);
        self.waiting.push_back((self.next, body));
        if self.waiting.len() > 60 {
            self.waiting.pop_front();
        }
    }

    fn send(&mut self) -> Option<(u64, &Json)> {
        if self.sending.is_some() {
            return None;
        }
        let (id, body) = self.waiting.front()?;
        self.sending = Some(*id);
        self.later = None;
        Some((*id, body))
    }

    /// The oldest change may have fallen out of the queue before the answer came.
    fn sent(&mut self, id: u64, went: bool, now: i64) {
        if self.sending != Some(id) {
            return;
        }
        self.sending = None;
        if went {
            self.failed = 0;
            if self.waiting.front().is_some_and(|(first, _)| *first == id) {
                self.waiting.pop_front();
            }
        } else {
            self.later = Some(now.saturating_add(30 * SECOND * (1 << self.failed.min(4))));
            self.failed = self.failed.saturating_add(1);
        }
    }
}

const ASK: i64 = 5 * SECOND;
const GAP: i64 = 30 * SECOND;
const SAVE: i64 = 1500;
const KEEP: i64 = 2 * SECOND;

impl Note {
    fn outbox(&self) -> NoteOutbox {
        NoteOutbox {
            waiting: self.waiting.iter().map(|(id, body)| NoteWaiting { number: *id as i64, body: body.to_string() }).collect(),
            next: self.next as i64,
            sending: self.sending.map(|n| n as i64),
            failed: self.failed,
        }
    }

    fn resume(boxed: NoteOutbox) -> Self {
        Self {
            waiting: boxed.waiting.into_iter().filter_map(|item| Some((item.number as u64, Json::read(&item.body)?))).collect(),
            next: boxed.next as u64,
            sending: boxed.sending.map(|n| n as u64),
            failed: boxed.failed,
            ..Self::default()
        }
    }
}

struct NoteRequest {
    requests: NoteRequests,
    send: Option<String>,
    after: Option<i64>,
}

fn request(requests: NoteRequests, head: Option<&str>, device: &str, went: Option<bool>, now: i64) -> NoteRequest {
    let mut state = requests;
    let mut send = None;
    let mut after = None;
    if let Some(ok) = went {
        if ok {
            state.failed = 0;
        } else {
            state.asked = None;
            state.failed = state.failed.saturating_add(1);
            if state.failed <= 24 {
                after = Some(ASK);
            }
        }
    } else {
        if !device.is_empty() {
            state.greeted.retain(|g| now.saturating_sub(g.at) < GAP);
            if state.greeted.iter().any(|g| g.device == device && g.head.as_deref() == head) {
                return NoteRequest { requests: state, send, after };
            }
            if state.greeted.len() >= 64 {
                state.greeted.remove(0);
            }
            state.greeted.push(NoteGreeting { device: device.into(), head: head.map(str::to_owned), at: now });
            state.waiting = true;
        }
        let gap = if state.waiting { ASK } else { GAP };
        let wait = state.asked.map_or(0, |at| at.saturating_add(gap).saturating_sub(now));
        if wait > 0 {
            after = Some(wait);
        } else {
            state.waiting = false;
            state.asked = Some(now);
            send = Some(crate::json!({"k": "q"}).and("h", head).to_string());
        }
    }
    NoteRequest { requests: state, send, after }
}

names! {
    pub enum NoteClock { Save, Keep, Ask, Tell }
    pub enum NotePostKind { Ask, Answer, Immediate, Queued }
}

wire! {
    pub struct NoteWaiting {
        pub number: i64,
        pub body: String,
    }
    pub struct NoteOutbox {
        pub waiting: Vec<NoteWaiting>,
        pub next: i64,
        pub sending: Option<i64>,
        pub failed: u32,
    }
    pub struct NoteGreeting {
        pub device: String,
        pub head: Option<String>,
        pub at: i64,
    }
    pub struct NoteRequests {
        pub asked: Option<i64>,
        pub failed: u32,
        pub greeted: Vec<NoteGreeting>,
        pub waiting: bool,
    }
    pub struct NoteAnswered {
        pub id: String,
        pub at: i64,
    }
    pub struct NoteSession {
        pub saved: NoteSaved,
        pub editor: NoteEditor,
    }
    pub struct NoteEditor {
        pub draft: Option<String>,
        pub empty: bool,
    }
    pub struct NoteTyping {
        pub editor: NoteEditor,
        pub actions: NoteActions,
    }
    pub struct NoteSaved {
        pub history: String,
        pub head: Option<String>,
        pub text: String,
        pub folded: Option<i64>,
        pub outbox: NoteOutbox,
        pub requests: NoteRequests,
        pub due: Option<i64>,
        pub answered: Vec<NoteAnswered>,
    }
    pub struct NoteEnvelope {
        pub message: bool,
        pub device: String,
    }
    pub struct NoteMessage {
        pub body: String,
        pub at: i64,
    }
    pub struct NotePost {
        pub kind: NotePostKind,
        pub body: String,
        pub keep: bool,
        pub number: Option<i64>,
    }
    pub struct NoteAlarm {
        pub clock: NoteClock,
        pub delay: Option<i64>,
    }
    pub struct NoteWork {
        pub state: NoteSession,
        pub actions: NoteActions,
    }
    pub struct NoteActions {
        pub writes: Vec<String>,
        pub alarms: Vec<NoteAlarm>,
        pub posts: Vec<NotePost>,
        pub notify: u32,
    }
    pub struct NoteDelays {
        pub save: i64,
        pub ask: i64,
        pub answer: i64,
    }
}

#[expect(clippy::derivable_impls, reason = "wire! generates the struct and does not accept derive attributes")]
impl Default for NoteRequests {
    fn default() -> Self {
        Self { asked: None, failed: 0, greeted: vec![], waiting: false }
    }
}

#[expect(clippy::derivable_impls, reason = "wire! generates the struct and does not accept derive attributes")]
impl Default for NoteActions {
    fn default() -> Self {
        Self { writes: vec![], alarms: vec![], posts: vec![], notify: 0 }
    }
}

impl NoteActions {
    fn alarm(&mut self, clock: NoteClock, delay: Option<i64>) {
        self.alarms.push(NoteAlarm { clock, delay });
    }

    fn post(&mut self, kind: NotePostKind, body: String, ticket: Option<u64>) {
        let keep = matches!(kind, NotePostKind::Immediate | NotePostKind::Queued);
        self.posts.push(NotePost { kind, body, keep, number: ticket.map(|n| n as i64) });
    }
}

#[derive(Default)]
struct Document {
    note: Note,
    history: History,
    typed: Option<String>,
    requests: NoteRequests,
    due: Option<i64>,
    answered: HashMap<String, i64>,
    work: NoteActions,
}

impl Document {
    fn open(raw: &str) -> Self {
        let note = Note::open(raw);
        let history = History::read(&note.history);
        Self { note, history, ..Self::default() }
    }

    fn resume(session: NoteSession) -> Self {
        let NoteSession { saved: state, editor } = session;
        let history = Json::read(&state.history).unwrap_or_default();
        Self {
            history: History::read(&history),
            note: Note { folded: state.folded, history, ..Note::resume(state.outbox) },
            typed: editor.draft,
            requests: state.requests,
            due: state.due,
            answered: state.answered.into_iter().map(|row| (row.id, row.at)).collect(),
            work: NoteActions::default(),
        }
    }

    fn state(self) -> NoteSession {
        let editor = NoteEditor { empty: self.empty(), draft: self.typed };
        let saved = NoteSaved {
            history: self.history.kept().to_string(),
            text: self.history.text().into(),
            head: self.history.head,
            folded: self.note.folded,
            outbox: self.note.outbox(),
            requests: self.requests,
            due: self.due,
            answered: self.answered.into_iter().map(|(id, at)| NoteAnswered { id, at }).collect(),
        };
        NoteSession { saved, editor }
    }

    fn empty(&self) -> bool {
        self.typed.is_none() && self.history.head.is_none()
    }

    fn text(&self) -> &str {
        self.typed.as_deref().unwrap_or_else(|| self.history.text())
    }

    fn edit(&mut self, words: String) {
        if let Some(edit) = note_edit(self.text(), words) {
            self.typed = edit.editor.draft;
            self.work.alarms.extend(edit.actions.alarms);
            self.work.notify += edit.actions.notify;
        }
    }

    fn keep(&mut self) {
        self.work.alarm(NoteClock::Keep, None);
        self.note.history = self.history.kept();
        self.work.writes.push(self.note.save());
    }

    fn flush(&mut self, now: i64) {
        self.work.alarm(NoteClock::Save, None);
        if let Some(text) = self.typed.take() {
            let id = format!("s{}", hex(&crate::crypto::random::<9>()));
            self.write(&text, now, &id);
        }
    }

    fn write(&mut self, text: &str, at: i64, id: &str) {
        let tell = self.history.write(text, at, id);
        self.apply(Heard { tell, ..Heard::default() }, at);
        self.keep();
    }

    fn fold(&mut self, messages: Vec<NoteMessage>, now: i64) {
        let messages = messages.iter().map(|m| (m.at, m.body.as_str())).collect::<Vec<_>>();
        let current = (!self.empty()).then(|| self.typed.as_deref().unwrap_or_else(|| self.history.text()));
        match self.note.fold(current, &messages) {
            Fold::Start { text, id } => self.write(&text, 0, &id),
            Fold::Append(text) => {
                self.edit(text);
                self.flush(now);
            }
            Fold::Keep => return self.keep(),
        }
        self.work.notify += 1;
    }

    fn ask(&mut self, device: &str, went: Option<bool>, now: i64) {
        let action = request(std::mem::take(&mut self.requests), self.history.head.as_deref(), device, went, now);
        self.requests = action.requests;
        if let Some(delay) = action.after {
            let due = now.saturating_add(delay);
            if self.due.is_none_or(|at| due < at) {
                self.due = Some(due);
                self.work.alarm(NoteClock::Ask, Some(delay));
            }
        }
        if let Some(body) = action.send {
            self.work.alarm(NoteClock::Ask, None);
            self.due = None;
            self.work.post(NotePostKind::Ask, body, None);
        } else if went == Some(true) {
            self.deliver();
        }
    }

    fn hear(&mut self, input: &str, now: i64) {
        let Some(body) = Json::read(input) else { return };
        if self.typed.is_some() {
            // A malformed message must not commit half-typed work.
            if History::read(&self.history.kept()).hear(&body).is_none() {
                return;
            }
            self.flush(now);
        }
        let before = self.history.head.clone();
        let Some(change) = self.history.hear(&body) else { return };
        self.apply(change, now);
        if self.history.head != before {
            self.work.alarm(NoteClock::Keep, Some(KEEP));
            self.work.notify += 1;
        }
    }

    fn apply(&mut self, change: Heard, now: i64) {
        self.history.trim();
        if let Some(body) = change.tell {
            if self.note.waiting.is_empty() {
                self.work.post(NotePostKind::Immediate, body.to_string(), None);
            } else {
                self.queue(body);
            }
        }
        if let Some(body) = change.answer
            && let Some(id) = body.get_str("i")
        {
            let handover = body.get("n").and_then(Json::bool) == Some(true);
            let key = if handover { format!("n{id}") } else { id.into() };
            self.answered.retain(|_, at| now.saturating_sub(*at) < GAP);
            if let std::collections::hash_map::Entry::Vacant(entry) = self.answered.entry(key) {
                entry.insert(now);
                self.work.post(NotePostKind::Answer, body.to_string(), None);
            }
        }
        if change.ask {
            self.ask("", None, now);
        }
    }

    fn queue(&mut self, body: Json) {
        self.note.enqueue(body);
        self.deliver();
        self.keep();
    }

    fn deliver(&mut self) {
        if let Some((number, body)) = self.note.send() {
            self.work.alarm(NoteClock::Tell, None);
            self.work.post(NotePostKind::Queued, body.to_string(), Some(number));
        }
    }

    fn posted(&mut self, post: NotePost, went: bool, now: i64) {
        match post.kind {
            NotePostKind::Ask => self.ask("", Some(went), now),
            NotePostKind::Immediate if !went => {
                if let Some(body) = Json::read(&post.body) {
                    self.queue(body);
                }
            }
            NotePostKind::Queued => {
                let Some(number) = post.number else { return };
                self.note.sent(number as u64, went, now);
                if went {
                    self.keep();
                }
                if let Some(at) = self.note.later {
                    self.work.alarm(NoteClock::Tell, Some(at.saturating_sub(now)));
                } else {
                    self.deliver();
                }
            }
            _ => {}
        }
    }
}

fn event(state: NoteSession, work: impl FnOnce(&mut Document)) -> NoteWork {
    let mut doc = Document::resume(state);
    work(&mut doc);
    let actions = std::mem::take(&mut doc.work);
    NoteWork { state: doc.state(), actions }
}

calls! {
    now {
        pub fn note_kind() -> String { "note-mine".into() }
        pub fn note_room(started: bool, own: bool, keep: bool) -> Option<String> {
            (started && own).then(|| if keep { "kept".into() } else { "live".into() })
        }
        pub fn note_incoming(sealed: bool, own: bool, me: Option<&str>, peer: &str, kind: &str,
            hello: &str, device: Option<&str>, declared: Option<&str>) -> Option<NoteEnvelope> {
            if !sealed || !own || me != Some(peer) { return None; }
            if kind == note_kind() { return Some(NoteEnvelope { message: true, device: String::new() }); }
            (kind == hello).then(|| NoteEnvelope { message: false, device: device.or(declared).unwrap_or_default().to_owned() })
        }
        pub fn note_delays() -> NoteDelays { NoteDelays { save: SAVE, ask: ASK, answer: GAP } }
        pub fn note_open(raw: &str) -> NoteSession { Document::open(raw).state() }
        pub fn note_paragraphs(messages: Vec<&str>) -> String { paragraphs(messages.into_iter()) }
        /// A keystroke needs only the text and the timer. Never copy the saved history just for typing.
        pub fn note_edit(before: &str, text: String) -> Option<NoteTyping> {
            if before == text { return None; }
            let mut actions = NoteActions::default();
            actions.alarm(NoteClock::Save, Some(SAVE));
            actions.notify = 1;
            Some(NoteTyping { editor: NoteEditor { draft: Some(text), empty: false }, actions })
        }
        pub fn note_flush(state: NoteSession, now: i64) -> NoteWork { event(state, |doc| doc.flush(now)) }
        pub fn note_keep(state: NoteSession) -> NoteWork { event(state, Document::keep) }
        pub fn note_fold(state: NoteSession, messages: Vec<NoteMessage>, now: i64) -> NoteWork {
            event(state, |doc| doc.fold(messages, now))
        }
        pub fn note_receive(state: NoteSession, message: &str, now: i64) -> NoteWork {
            event(state, |doc| doc.hear(message, now))
        }
        pub fn note_ask(state: NoteSession, device: &str, now: i64) -> NoteWork { event(state, |doc| doc.ask(device, None, now)) }
        pub fn note_posted(state: NoteSession, post: NotePost, went: bool, now: i64) -> NoteWork {
            event(state, |doc| doc.posted(post, went, now))
        }
        pub fn note_alarm(state: NoteSession, clock: NoteClock, now: i64) -> NoteWork {
            event(state, |doc| match clock {
                NoteClock::Save => doc.flush(now),
                NoteClock::Keep => doc.keep(),
                NoteClock::Ask => {
                    doc.due = None;
                    doc.ask("", None, now);
                }
                NoteClock::Tell => doc.deliver(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    #[test]
    fn unreadable_input_never_commits_a_draft() {
        let mut session = note_open("");
        let edit = note_edit("", "unsaved".into()).unwrap();
        assert_eq!(edit.actions.alarms[0].delay, Some(SAVE));
        session.editor = edit.editor;
        let step = note_receive(session, r#"{"k":"v"}"#, 100);
        assert!(step.actions.writes.is_empty());
        assert_eq!(step.state.editor.draft.as_deref(), Some("unsaved"));
    }

    #[test]
    fn an_earlier_device_wakeup_replaces_but_never_delays_a_pending_request() {
        let sent = note_ask(note_open(""), "", 100);
        let waiting = note_ask(sent.state, "", 100);
        assert_eq!(waiting.state.saved.due, Some(100 + GAP));
        let sooner = note_ask(waiting.state, "other", 101);
        assert_eq!(sooner.state.saved.due, Some(100 + ASK));
        let repeated = note_ask(sooner.state, "other", 102);
        assert!(repeated.actions.alarms.is_empty());
        assert_eq!(repeated.state.saved.due, Some(100 + ASK));
    }

    #[test]
    fn migration_folds_new_messages_once() {
        let cases = Json::read(include_str!("../vectors/small_v1.json")).unwrap();
        for row in cases.get("paragraphs").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let words = paragraphs(r[0].list().unwrap().iter().map(|m| m.str().unwrap()));
            assert_eq!(words, r[1].str().unwrap());
        }
        let mut note = Note::default();
        let Fold::Start { id, text } = note.fold(None, &[(30, "abc")]) else { panic!() };
        assert_eq!(text, "abc");
        assert_eq!(id, "fba7816bf8f01cfea414140de");
        let mut other = Note::open("{}");
        assert!(matches!(other.fold(Some("abc"), &[(30, "abc")]), Fold::Keep));
        let Fold::Append(text) = other.fold(Some("abc  "), &[(30, "abc"), (31, "d")]) else { panic!() };
        assert_eq!(text, "abc\n\nd");
        assert!(matches!(other.fold(Some(&text), &[(31, "d")]), Fold::Keep));
    }

    #[test]
    fn old_history_and_queued_saves_round_trip() {
        let mut note = Note::open(r#"{"head":"one"}"#);
        note.enqueue(json!({"id": 0}));
        assert_eq!(note.save(), r#"{"history":{"head":"one"},"untold":[{"id":0}]}"#);
        let mut note = Note::open(&note.save());
        let (id, _) = note.send().unwrap();
        for i in 1..=60_i64 {
            note.enqueue(json!({"id": i}));
        }
        assert!(note.send().is_none());
        note.sent(id, true, 0);
        assert_eq!(note.waiting.len(), 60);
        for delay in [30, 60, 120, 240, 480, 480] {
            let (id, first) = note.send().unwrap();
            assert_eq!(first.get("id").and_then(Json::int), Some(1));
            note.sent(id, false, 1000);
            assert_eq!(note.later, Some(1000 + delay * SECOND));
        }
        while let Some((id, _)) = note.send() {
            note.sent(id, true, 1000);
        }
        assert_eq!(note.save(), r#"{"history":{"head":"one"}}"#);
    }
}
