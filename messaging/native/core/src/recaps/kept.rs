//! All that a model on this device is asked goes through one queue, and all it answered is kept in one place, by the hash of
//! what was asked. One thing is asked at a time, what the person waits for first, with rests between. A computer may
//! share its answers with the account's phones, which wait a little for them before they ask a model of their own. What goes
//! from one to the other names no chat and quotes nobody: only one who has the same messages can find the answer to them.
use super::asked::{self, Kind, picks};
use super::sections;
use crate::files::is_hex;
use crate::json;
use crate::json::Json;
use crate::text::units;
use crate::time::{DAY, MINUTE};
use std::collections::{HashMap, HashSet};

/// Both the synchronous account adapter and the work queue use this gate.
pub(super) fn sharing(account: &str, summaries: bool, shared: bool) -> bool {
    !account.is_empty() && summaries && shared
}

/// The models that are told apart, the lesser first. Any other is the system's.
const MODELS: [&str; 5] = ["qwen25", "qwen35Two", "qwen35Four", "qwen35Nine", "qwen35TwentySeven"];
const SYSTEM: &str = "system";

/// How many answers are kept: the oldest go first.
const MOST: usize = 2000;
/// The longest that is kept, and that is shared.
const LONGEST: usize = 2048;
const SHARED: usize = 600;
/// How many wait to be shared, and go at once.
const WAITING: usize = 160;
/// A queued local answer has no send date yet. Distinguish that from a
/// private answer that was never offered for sharing, also after a restart.
const QUEUED: i64 = i64::MIN;
const LOT: usize = 8;
/// How long an answer from another device is good for, and how far ahead its clock may be.
const GOOD: i64 = 7 * DAY;
const AHEAD: i64 = 5 * MINUTE;
/// How long after an answer it is shared, with those that come meanwhile.
const GATHER: i64 = 3_000;
/// Maximum pause between two background requests, in milliseconds.
pub(super) const BACKGROUND_REST: i64 = 20_000;
/// How long a phone waits for the computer. Requests that come closer together than a pause share one wait.
pub(super) const HEAD_START: i64 = 10_000;
const PAUSE: i64 = 30_000;
/// How long until something is asked again that was not answered: longer each time.
const AGAIN: i64 = 30_000;
const AGAIN_MOST: i64 = 300_000;
const FAILED: usize = 256;

/// Why something is asked, the most pressing first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// The person pressed for it, and waits.
    Pressed,
    /// A requested benchmark run still waits for the preceding break.
    Trial,
    /// The map of the chat they read.
    Reading,
    /// The list of conversations.
    Unread,
    Day,
    /// The map of a chat they may read next.
    Ahead,
    Week,
}

impl Why {
    fn requested(self) -> bool {
        matches!(self, Self::Pressed | Self::Trial)
    }
}

/// What is to be done.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Ask the model. What it says goes to [`Kept::answered`], and [`Kept::put_off`] is for a computer that is too busy.
    Ask { ticket: u64, kind: Kind, text: String, told: Option<String>, language: String, pressed: bool },
    /// Stop asking this at once: nobody waits for it any more.
    Stop(u64),
    /// What was asked under this name was answered, or will not be.
    Said(String),
    /// Send this to the person's own devices, as a `summary-batch`. [`Kept::sent`] is told how that went.
    Send(Json),
    /// Keep this answer under its name, or none.
    Keep(String, Option<Sentence>),
}

/// What the person chose.
#[derive(Clone, Debug, PartialEq)]
pub struct Choices {
    pub summaries: bool,
    pub maps: bool,
    /// On a computer: share answers with the account's phones. On a phone: use them.
    pub shared: bool,
    /// Rest between answers.
    pub rests: bool,
    /// The language answers are in: its code, and its own name for itself. Both empty for that of the messages.
    pub language: (String, String),
}

/// An answer. An empty one was given, and is not to be shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Sentence {
    pub kind: Kind,
    pub text: String,
    pub model: String,
    pub at: i64,
    /// From another device.
    pub came: bool,
    /// When it was shared.
    pub sent: Option<i64>,
}

struct Want {
    owner: String,
    why: Why,
    kind: Kind,
    name: String,
    text: String,
}

struct Asking {
    ticket: u64,
    name: String,
    why: Why,
    began: i64,
}

pub struct Kept {
    desktop: bool,
    /// Whose answers these are, and are shared with; empty while nobody is signed in.
    account: String,
    choices: Choices,
    /// The model there is, and whether it can be asked.
    model: String,
    ready: bool,
    /// On a phone nothing is asked while the app is put away, but what the person pressed for.
    front: bool,
    pub(super) said: HashMap<String, Sentence>,
    /// What is wanted, in the order it is asked in within each reason.
    wants: Vec<Want>,
    asking: Option<Asking>,
    tickets: u64,
    /// Until when the model rests, or the computer is too busy.
    rest: i64,
    busy: i64,
    /// The first and last time something was wanted that the computer may have answered.
    missed: Option<(i64, i64)>,
    /// When something may be asked again, and how long that was after the last time.
    failed: HashMap<String, (i64, i64)>,
    unshared: Vec<String>,
    /// What is on its way, and when each was made.
    sending: Vec<(String, Sentence)>,
    // 0.16.6 kept only fingerprints for delivered answers, never their text.
    delivered: HashMap<String, i64>,
    share_at: Option<i64>,
    refused: u32,
    todo: Vec<Do>,
}

impl Kept {
    /// With the answers that were kept for this account. Those of another are none of its business.
    pub fn new(desktop: bool, account: &str, choices: Choices, said: Vec<(String, Sentence)>) -> Self {
        Self {
            desktop,
            account: account.into(),
            choices,
            model: SYSTEM.into(),
            ready: false,
            front: true,
            said: said.into_iter().collect(),
            wants: Vec::new(),
            asking: None,
            tickets: 0,
            rest: 0,
            busy: 0,
            missed: None,
            failed: HashMap::new(),
            unshared: Vec::new(),
            sending: Vec::new(),
            delivered: HashMap::new(),
            share_at: None,
            refused: 0,
            todo: Vec::new(),
        }
    }

    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.todo)
    }

    /// Move the current account's old mailbox into the queue. Only legacy
    /// delivery fingerprints outlive this import, until their original expiry.
    pub fn take_over(&mut self, inbox: &str, now: i64) -> String {
        let Some(data) = Json::read(inbox) else { return String::new() };
        let rows = data.get("rows").and_then(Json::list).unwrap_or_default();
        if !self.desktop {
            self.take(rows, WAITING, now);
            return String::new();
        }
        if !self.shares() {
            return String::new();
        }
        let mut sent = crate::json::Map::default();
        if let Some(found) = data.get("sent").and_then(Json::map).filter(|m| m.0.len() <= WAITING * 2) {
            for (hash, value) in &found.0 {
                if let Some(at) = value.int().filter(|&at| is_hex(hash, 64) && fresh(at, now)) {
                    self.delivered.insert(hash.clone(), at);
                    sent.set(hash, at);
                }
            }
        }
        if rows.len() <= WAITING {
            for row in rows {
                let Some((name, mut item)) = self.read_row(row, now) else { continue };
                if self.said.get(name).is_some_and(|old| old.at >= item.at) {
                    continue;
                }
                // A newer replacement moves to the end of the 0.16.6 outbox.
                item.came = false;
                item.sent = Some(QUEUED);
                self.unshared.retain(|other| other != name);
                self.put(name, item);
                self.share(name, now);
            }
        }
        if sent.0.is_empty() { String::new() } else { json!({"rows": Json::List(vec![]), "sent": Json::Map(sent)}).to_string() }
    }

    /// What is asked under other choices is not wanted any more: whoever wants something has to say so again.
    pub fn choose(&mut self, choices: Choices, now: i64) {
        self.configure(choices, self.front, now);
    }

    // Visibility and sharing can change together. Do not dispatch either
    // a model request or a batch against a half-applied configuration.
    pub(super) fn configure(&mut self, choices: Choices, front: bool, now: i64) {
        self.front = front;
        let language = self.choices.language != choices.language;
        self.choices = choices;
        self.expire(now);
        if !self.shares() {
            self.delivered.clear();
        }
        self.prune_posts(now);
        if self.unshared.is_empty() {
            self.share_at = None;
        }
        self.wants.retain(|want| !language && allowed(&self.choices, want.kind, want.why));
        self.go_on(now);
    }

    /// The model that is there now, by name, and whether it can be asked. What another said is not shown.
    pub fn set_model(&mut self, model: &str, ready: bool, now: i64) {
        self.model = if MODELS.contains(&model) { model } else { SYSTEM }.into();
        self.ready = ready;
        self.failed.clear();
        self.go_on(now);
    }

    /// Whether the app is in front, on a phone.
    pub fn set_front(&mut self, front: bool, now: i64) {
        self.front = front;
        self.go_on(now);
    }

    pub fn name(&self, kind: Kind, text: &str) -> String {
        asked::name(kind, text, &self.choices.language.0)
    }

    /// The answer under a name, where there is one that may be shown for this reason.
    pub fn said(&self, why: Why, name: &str, now: i64) -> Option<&str> {
        let it = self.said.get(name).filter(|it| !it.text.is_empty() && self.holds(it, now) && allowed(&self.choices, it.kind, why))?;
        Some(&it.text)
    }

    /// A displayed inbox can stay open beyond the lifetime of its oldest row.
    pub(super) fn next_expiry(&self) -> Option<i64> {
        if !self.receives() {
            return None;
        }
        self.said.values().filter(|row| row.came).map(|row| row.at.saturating_add(GOOD)).min()
    }

    pub(super) fn expire(&mut self, now: i64) {
        if !self.desktop {
            let (receives, maps) = (self.receives(), self.choices.maps);
            self.forget_where(|row| row.came && (!receives || !maps && row.kind == Kind::Section || !fresh(row.at, now)));
        }
    }

    /// Whether an answer is still to come.
    pub fn waits(&self, name: &str) -> bool {
        self.wants.iter().any(|want| want.name == name)
    }

    /// The name of what is being asked, and how many more are wanted.
    pub fn progress(&self) -> (Option<&str>, usize) {
        let asking = self.asking.as_ref().map(|it| it.name.as_str());
        let names: HashSet<_> = self.wants.iter().map(|want| want.name.as_str()).filter(|name| Some(*name) != asking).collect();
        (asking, names.len())
    }

    /// Lets go of answers, for others to be made.
    pub fn forget(&mut self, names: &[String]) {
        for name in names {
            self.failed.remove(name);
            if self.said.remove(name).is_some() {
                self.todo.push(Do::Keep(name.clone(), None));
            }
        }
    }

    fn forget_where(&mut self, gone: impl Fn(&Sentence) -> bool) {
        let names: Vec<_> = self.said.iter().filter(|(_, it)| gone(it)).map(|(name, _)| name.clone()).collect();
        self.forget(&names);
    }

    /// What `owner` wants, the first of it first, in place of what it wanted before: nothing, where it is gone. What is known
    /// already is not asked, nor what says nothing, nor for a while what was not answered.
    pub fn want(&mut self, owner: &str, why: Why, all: Vec<(Kind, String)>, now: i64) {
        let mut wants = Vec::new();
        for (kind, text) in all {
            let recap = kind.is_recap();
            if !allowed(&self.choices, kind, why) || units::trim(&text).is_empty() || recap && !asked::has_content(&text) {
                continue;
            }
            let name = self.name(kind, &text);
            if self.said.get(&name).is_some_and(|it| self.holds(it, now)) {
                self.share(&name, now);
            } else if why.requested() || self.failed.get(&name).is_none_or(|(after, _)| now >= *after) {
                wants.push(Want { owner: owner.into(), why, kind, name, text });
            }
        }
        if !why.requested() && wants.iter().any(|want| !self.waits(&want.name)) {
            let first = self.missed.filter(|(_, last)| (0..PAUSE).contains(&(now - last))).map_or(now, |(first, _)| first);
            self.missed = Some((first, now));
        }
        // It keeps its place. What the person came to last is before what they left.
        let last = if why.requested() || why == Why::Reading { 0 } else { self.wants.len() };
        let at = self.wants.iter().position(|want| want.owner == owner).unwrap_or(last);
        self.wants.retain(|want| want.owner != owner);
        let at = at.min(self.wants.len());
        self.wants.splice(at..at, wants);
        self.go_on(now);
    }

    /// What the model said, or nothing where it failed. One that is no longer asked is not heard.
    pub fn answered(&mut self, ticket: u64, answer: Option<&str>, now: i64) {
        let Some(asked) = self.asking.take_if(|it| it.ticket == ticket) else { return };
        if self.choices.rests {
            // Time spent on a manual request was work, not part of the interrupted break.
            let carried = self.rest.saturating_sub(asked.began).max(0);
            let worked = now.saturating_sub(asked.began);
            let next = rest(worked, matches!(asked.why, Why::Day | Why::Ahead | Why::Week));
            self.rest = now.saturating_add(carried.max(next));
        }
        if let Some(at) = self.wants.iter().position(|want| want.name == asked.name) {
            let Want { kind, name, text, .. } = self.wants.swap_remove(at);
            self.wants.retain(|want| want.name != name);
            match answer.and_then(|answer| taken(kind, answer, &text)) {
                Some(text) => {
                    self.failed.remove(&name);
                    self.put(&name, Sentence { kind, text, model: self.model.clone(), at: now, came: false, sent: None });
                    self.share(&name, now);
                }
                None => self.fail(name.clone(), now),
            }
            self.todo.push(Do::Said(name));
        }
        self.go_on(now);
    }

    /// The computer is too busy to ask this now. It is asked again at `until`, or something that presses more.
    pub fn put_off(&mut self, ticket: u64, until: i64, now: i64) {
        if self.asking.take_if(|it| it.ticket == ticket).is_some() {
            self.busy = until.clamp(now, now + MINUTE);
        }
        self.go_on(now);
    }

    fn fail(&mut self, name: String, now: i64) {
        let pause = self.failed.get(&name).map_or(AGAIN, |(_, pause)| (pause * 2).min(AGAIN_MOST));
        self.failed.insert(name, (now + pause, pause));
        if self.failed.len() > FAILED {
            let first = self.failed.iter().min_by_key(|(_, (after, _))| *after).map(|(name, _)| name.clone());
            first.map(|name| self.failed.remove(&name));
        }
    }

    fn put(&mut self, name: &str, it: Sentence) {
        // One message is summed up for whoever pressed for it, and is on no disk.
        if it.kind != Kind::Message {
            self.todo.push(Do::Keep(name.into(), Some(it.clone())));
        }
        self.said.insert(name.into(), it);
        while self.said.len() > MOST {
            let oldest = self.said.iter().min_by_key(|(name, it)| (it.at, *name)).map(|(name, _)| name.clone());
            self.forget(&Vec::from_iter(oldest));
        }
    }

    /// Whether an answer still is one: this model's own, or another device's that is no lesser one's and not too old.
    fn holds(&self, it: &Sentence, now: i64) -> bool {
        let rank = |model: &str| MODELS.iter().position(|one| *one == model);
        if it.came { self.receives() && fresh(it.at, now) && !outranks(rank(&self.model), rank(&it.model)) } else { it.model == self.model }
    }

    fn receives(&self) -> bool {
        !self.desktop && sharing(&self.account, self.choices.summaries, self.choices.shared)
    }

    fn shares(&self) -> bool {
        self.desktop && sharing(&self.account, self.choices.summaries, self.choices.shared)
    }

    /// When the next one may be asked that nobody pressed for.
    fn from(&self) -> i64 {
        let head_start = self.missed.filter(|_| self.receives()).map_or(0, |(first, _)| first + HEAD_START);
        self.rest.max(self.busy).max(head_start)
    }

    /// A phone giving the computer a head start has no local work to report yet.
    /// A manual request during that interval still runs and appears immediately.
    pub(super) fn local_progress(&self, now: i64) -> (Option<&str>, usize) {
        let (active, queue) = self.progress();
        if self.head_start(now) { (active, 0) } else { (active, queue) }
    }

    fn head_start(&self, now: i64) -> bool {
        self.receives() && self.missed.is_some_and(|(first, _)| now < first.saturating_add(HEAD_START))
    }

    pub(super) fn waiting_for_cpu(&self, now: i64) -> bool {
        self.asking.is_none() && !self.wants.is_empty() && self.busy > now
    }

    pub(super) fn waiting_for_desktop(&self, why: Why, name: &str, now: i64) -> bool {
        !why.requested() && self.head_start(now) && self.waits(name)
    }

    /// The person can ask for a summary or a benchmark while automatic work is asleep.
    /// A trial measures normal pacing, so it waits for a rest even then.
    fn due(&self, why: Why) -> Option<i64> {
        match why {
            Why::Pressed => Some(0),
            Why::Trial => Some(if self.choices.rests { self.rest } else { 0 }),
            _ => self.front.then(|| self.from()),
        }
    }

    /// When there is something to do again.
    pub fn wake(&self) -> Option<i64> {
        let share = self.share_at.filter(|_| self.sending.is_empty());
        if !self.ready || self.asking.is_some() {
            return share;
        }
        self.wants.iter().filter_map(|want| self.due(want.why)).chain(share).min()
    }

    /// Goes on with whatever its time has come for.
    pub fn go_on(&mut self, now: i64) {
        // One that is answered elsewhere is wanted no more, and one that nobody wants is asked no longer.
        let mut wants = std::mem::take(&mut self.wants);
        wants.retain(|want| self.said.get(&want.name).is_none_or(|it| !self.holds(it, now)));
        self.wants = wants;
        if let Some(it) = self.asking.take_if(|it| !self.wants.iter().any(|want| want.name == it.name)) {
            self.todo.push(Do::Stop(it.ticket));
        }
        if self.ready && self.asking.is_none() {
            let may = |want: &&Want| self.due(want.why).is_some_and(|due| now >= due);
            if let Some(want) = self.wants.iter().filter(may).min_by_key(|want| want.why) {
                self.tickets += 1;
                self.asking = Some(Asking { ticket: self.tickets, name: want.name.clone(), why: want.why, began: now });
                self.todo.push(self.ask(want));
            }
        }
        self.send(now);
    }

    fn ask(&self, want: &Want) -> Do {
        let (code, name) = &self.choices.language;
        let language = (!code.is_empty()).then_some((code.as_str(), name.as_str()));
        // The least of them makes up tasks where it is asked for them.
        let small = want.kind == Kind::Day && self.model == MODELS[0];
        let told = if small { Some(asked::in_brief(language)) } else { asked::instructions(want.kind, &want.text, language) };
        let code = if want.kind.localized() { code.as_str() } else { "" };
        Do::Ask { ticket: self.tickets, kind: want.kind, text: want.text.clone(), told, language: code.into(), pressed: want.why.requested() }
    }

    /// Has an answer of this computer's shared, if it was not lately.
    pub(super) fn save(&mut self, name: &str, kind: Kind, text: &str, now: i64) {
        if !is_hex(name, 64)
            || kind == Kind::Message
            || units::trim(text).is_empty()
            || units::length(text) > LONGEST
            || !allowed(&self.choices, kind, Why::Ahead)
        {
            return;
        }
        if self.said.get(name).is_none_or(|it| it.text != text || it.model != self.model && !it.came) {
            self.put(name, Sentence { kind, text: text.into(), model: self.model.clone(), at: now, came: false, sent: None });
        }
        self.share(name, now);
        self.go_on(now);
    }

    pub(super) fn pending_posts(&self) -> bool {
        !self.unshared.is_empty()
    }

    pub(super) fn flush(&mut self, now: i64) {
        if !self.unshared.is_empty() {
            self.share_at = Some(now);
        }
        self.send(now);
    }

    fn unqueue(&mut self, name: &str) {
        if let Some(row) = self.said.get_mut(name).filter(|row| row.sent == Some(QUEUED)) {
            row.sent = None;
            self.todo.push(Do::Keep(name.into(), Some(row.clone())));
        }
    }

    /// Resume only the answers already queued by this account while opted in.
    pub(super) fn resume_posts(&mut self, now: i64) {
        let mut rows: Vec<_> =
            self.said.iter().filter(|(_, row)| row.sent == Some(QUEUED)).map(|(name, row)| (row.at, name.clone(), row.kind)).collect();
        rows.sort_by_key(|(at, _, _)| *at);
        for (at, name, kind) in rows {
            if self.shares() && fresh(at, now) && allowed(&self.choices, kind, Why::Ahead) {
                self.share(&name, now);
            }
            if !self.unshared.contains(&name) {
                self.unqueue(&name);
            }
        }
    }

    fn share(&mut self, name: &str, now: i64) {
        let Some(it) = self.said.get(name) else { return };
        if !self.shares() || !self.shareable(it) || it.sent.is_some_and(|at| fresh(at, now)) {
            return;
        }
        if it.sent != Some(QUEUED) {
            if !self.delivered.is_empty() {
                let model = if it.model == SYSTEM { "null" } else { &it.model };
                let signature = crate::files::hex(&crate::crypto::sha256(format!("{name}:{model}:{}", it.text).as_bytes()));
                if self.delivered.get(&signature).is_some_and(|&at| fresh(at, now)) {
                    return;
                }
            }
            // A fresh offer of a cached answer gets today's date. A retry
            // or a restart keeps the time the original offer was made.
            let row = self.said.get_mut(name).unwrap();
            row.at = now;
            row.sent = Some(QUEUED);
            self.todo.push(Do::Keep(name.into(), Some(row.clone())));
            self.unshared.retain(|other| other != name);
        }
        if !self.unshared.iter().any(|one| one == name) {
            self.unshared.push(name.into());
            if self.unshared.len() > WAITING {
                let oldest = self.unshared.remove(0);
                self.unqueue(&oldest);
            }
            self.share_at.get_or_insert(now.saturating_add(GATHER));
        }
    }

    fn shareable(&self, it: &Sentence) -> bool {
        !it.came
            && it.kind != Kind::Message
            && allowed(&self.choices, it.kind, Why::Ahead)
            && !units::trim(&it.text).is_empty()
            && units::length(&it.text) <= SHARED
    }

    fn prune_posts(&mut self, now: i64) {
        for name in std::mem::take(&mut self.unshared) {
            if self.shares() && self.said.get(&name).is_some_and(|it| it.sent == Some(QUEUED) && fresh(it.at, now) && self.shareable(it)) {
                self.unshared.push(name);
            } else {
                self.unqueue(&name);
            }
        }
    }

    fn send(&mut self, now: i64) {
        if !self.sending.is_empty() || self.share_at.is_none_or(|at| now < at) {
            return;
        }
        self.share_at = None;
        self.prune_posts(now);
        let lot: Vec<_> = self.unshared.iter().take(LOT).map(|name| (name, &self.said[name])).collect();
        let rows: Vec<Json> =
            lot.iter().map(|(name, it)| json!([it.kind.word(), name.as_str(), it.text.as_str(), it.model.as_str(), it.at])).collect();
        self.sending = lot.iter().map(|(name, it)| (name.to_string(), (*it).clone())).collect();
        if !rows.is_empty() {
            self.todo.push(Do::Send(json!({"v": 1, "rows": rows})));
        }
    }

    /// Whether what was handed out to be sent went.
    pub fn sent(&mut self, went: bool, now: i64) {
        let sent = std::mem::take(&mut self.sending);
        if went {
            self.refused = 0;
            for (name, made) in sent {
                if let Some(it) = self.said.get_mut(&name).filter(|it| **it == made) {
                    self.unshared.retain(|one| *one != name);
                    it.sent = Some(made.at);
                    self.todo.push(Do::Keep(name, Some(it.clone())));
                }
            }
        } else {
            self.refused = (self.refused + 1).min(6);
        }
        let wait = if went { GATHER } else { 5_000 << self.refused };
        self.share_at = (!self.unshared.is_empty()).then_some(now + wait);
    }

    /// Another device of the account's is there, so what did not go may go now.
    pub fn hello(&mut self, now: i64) {
        self.share_at = (!self.unshared.is_empty()).then_some(now + GATHER);
    }

    /// Answers of another device, `from` being the account whose seal was on them.
    pub fn heard(&mut self, from: &str, body: &Json, now: i64) {
        if from == self.account && body.get("v").and_then(Json::int) == Some(1) {
            self.take(body.get("rows").and_then(Json::list).unwrap_or(&[]), LOT, now);
            self.go_on(now);
        }
    }

    fn read_row<'a>(&self, row: &'a Json, now: i64) -> Option<(&'a str, Sentence)> {
        let [kind, name, text, model, at] = row.list()? else { return None };
        let (kind, name, text, model, at) = (Kind::of(kind.str()?)?, name.str()?, text.str()?, model.str()?, at.int()?);
        if !(model == SYSTEM || MODELS.contains(&model))
            || !is_hex(name, 64)
            || units::length(text) > SHARED
            || units::trim(text).is_empty()
            || !fresh(at, now)
            || kind == Kind::Message
            || !allowed(&self.choices, kind, Why::Ahead)
        {
            return None;
        }
        Some((name, Sentence { kind, text: text.into(), model: model.into(), at, came: true, sent: None }))
    }

    fn take(&mut self, rows: &[Json], most: usize, now: i64) {
        if !self.receives() || rows.len() > most {
            return;
        }
        for row in rows {
            let Some((name, it)) = self.read_row(row, now) else { continue };
            // It is no news, or this device has as good a one.
            let better = |had: &Sentence| if had.came { had.at >= it.at } else { self.holds(had, now) && !self.holds(&it, now) };
            if self.said.get(name).is_some_and(better) {
                continue;
            }
            self.put(name, it);
            self.todo.push(Do::Said(name.into()));
        }
    }
}

fn allowed(choices: &Choices, kind: Kind, why: Why) -> bool {
    why.requested() || choices.summaries && (choices.maps || kind != Kind::Section)
}

fn outranks(mine: Option<usize>, theirs: Option<usize>) -> bool {
    matches!((mine, theirs), (Some(mine), Some(theirs)) if mine > theirs)
}

fn fresh(at: i64, now: i64) -> bool {
    (-AHEAD..GOOD).contains(&now.saturating_sub(at))
}

/// How long a model rests after so much work: half of it, and twice as long for what nobody waits for.
pub(super) fn rest(work: i64, unseen: bool) -> i64 {
    let work = work.clamp(0, DAY);
    match work {
        ..32 => 0,
        _ if unseen => (work * 2).clamp(1_000, BACKGROUND_REST),
        _ => (work / 2).clamp(50, 2_000),
    }
}

/// What is kept of an answer: empty where it is one that is not to be shown, none where it is no answer.
fn taken(kind: Kind, answer: &str, text: &str) -> Option<String> {
    let answer = match kind {
        Kind::Unread | Kind::Message => units::trim(answer).to_owned(),
        _ => asked::clean(answer)?,
    };
    let shown = match kind {
        _ if answer.is_empty() => return None,
        _ if units::length(&answer) > LONGEST => None,
        Kind::Section => sections::check(&answer, text),
        Kind::Actions => picks(&answer, asked::MOST).map(|_| answer),
        _ => Some(answer),
    };
    Some(shown.unwrap_or_default())
}
