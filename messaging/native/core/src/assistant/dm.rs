//! One chat with an assistant, the same on each of the person's devices: its messages, where each task stands and which are
//! put away. Of two sayings about one thing the newer stays. What is to go to the other devices is in [`Chat::sends`], and
//! whether it went comes back by [`Chat::sent`]: what could not go is owed, and goes as soon as something else has.
//!
//! What a task is doing right now is only told to the devices that are there, and kept nowhere.
use super::Assistant;
use super::shelf::{AWAY, Kind, MESSAGE, STATE, Shelf};
use crate::blocks::Block;
use crate::json;
use crate::json::{Json, Map};
use crate::names;
use crate::text::units;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The most messages kept. Past it the oldest tasks go, with their threads.
pub(super) const MOST: usize = 600;
/// The longest a message may be, and one with files, whose card needs its room in the packet.
const TEXT: usize = 24_000;
pub(super) const TEXT_WITH_FILES: usize = 8_000;
/// How long the computer at work on a task may say nothing before it is taken for gone.
pub(super) const QUIET: i64 = 90_000;
/// How long a computer that said it is ready for tasks counts as that, and how many computers are known.
pub(super) const READY: i64 = 75_000;
const COMPUTERS: usize = 32;
/// The most that is owed, the oldest going first; and the most messages told to a device that asks.
const OWED: usize = 400;
const TOLD: usize = 200;

names! {
    /// Where a task stands: no computer has it yet, one is at work on it, the person is asked something, or it is over.
    pub enum TaskStatus { Waiting, Running, Asking, Done, Failed, Stopped }
    /// How something goes to the account's other devices.
    pub enum TaskWay {
        /// By the relay, and kept in the account's room for those that are away.
        Kept,
        /// To those that are there, by the relay too, and kept nowhere.
        Now,
        /// By the account's room alone, to those in it. No receipt is asked for.
        Room,
        /// The same, and by the links that are open straight to them. Where this device is not in the room, as `Now`.
        Line,
    }
}
const STATUSES: [&str; 6] = ["waiting", "running", "asking", "done", "failed", "stopped"];

impl TaskStatus {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Waiting | Self::Running)
    }
    fn read(word: Option<&str>) -> Self {
        let at = STATUSES.iter().position(|it| Some(*it) == word);
        at.map_or(Self::Waiting, |at| Self::ALL[at])
    }
}

/// A task, or a message in the thread of one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    pub id: String,
    /// The person wrote it, and not the assistant.
    pub is_mine: bool,
    pub text: String,
    pub at: i64,
    /// The task whose thread it is in. None for a task.
    pub root: Option<String>,
    /// The assistant's word on how it is going, which is no answer.
    pub progress: bool,
    /// The card of the files that go with it.
    pub files: Option<Map>,
    /// The model and the effort the person chose with it, or empty.
    pub model: String,
    pub effort: String,
    /// What a newer version says of it.
    pub(super) more: Map,
}

/// Where a task stands, and what is known of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub task: String,
    pub status: TaskStatus,
    pub at: i64,
    /// The computer that works on it, or did.
    pub runner: String,
    /// The name of its conversation in Claude Code, which older versions ran it with.
    pub session: String,
    /// US dollars spent on it so far.
    pub cost: f64,
    /// What it is doing right now, in a few words.
    pub doing: String,
    /// When the last of the person's messages was written that the assistant was handed. 0 where that was not counted.
    pub heard: i64,
    pub(super) more: Map,
}

fn text_of(from: &mut Map, key: &str) -> String {
    from.remove(key).and_then(|it| Some(it.text()?.into_owned())).unwrap_or_default()
}

/// Puts a text where there is one.
fn put(out: &mut Map, key: &str, text: &str) {
    if !text.is_empty() {
        out.set(key, text);
    }
}

impl Message {
    pub fn read(from: &Json) -> Option<Self> {
        let mut more = from.map()?.clone();
        let (id, text, at) = (from.get("i")?.text()?.into(), from.get("t")?.text()?.into(), from.get("at")?.int()?);
        more.0.retain(|(key, _)| !["i", "t", "at"].contains(&key.as_str()));
        let is_mine = more.remove("b").is_none_or(|it| it.str() != Some("claude"));
        let root = more.remove("r").and_then(|it| Some(it.text()?.into_owned()));
        let progress = more.remove("p").is_some_and(|it| it.is_one());
        let files = if let Some(Json::Map(it)) = more.remove("f") { Some(it) } else { None };
        let (model, effort) = (text_of(&mut more, "mo"), text_of(&mut more, "ef"));
        Some(Self { id, is_mine, text, at, root, progress, files, model, effort, more })
    }

    pub fn json(&self) -> Json {
        let mut out = Map::default();
        out.set("i", self.id.as_str());
        out.set("b", if self.is_mine { "me" } else { "claude" });
        out.set("t", self.text.as_str());
        out.set("at", self.at);
        if let Some(root) = &self.root {
            out.set("r", root.as_str());
        }
        if self.progress {
            out.set("p", 1);
        }
        if let Some(files) = &self.files {
            out.set("f", files.clone());
        }
        put(&mut out, "mo", &self.model);
        put(&mut out, "ef", &self.effort);
        out.0.extend(self.more.0.iter().cloned());
        out.into()
    }
}

impl Standing {
    pub fn read(from: &Json) -> Option<Self> {
        let mut more = from.map()?.clone();
        let (task, at) = (from.get("k")?.text()?.into(), from.get("at")?.int()?);
        more.0.retain(|(key, _)| !["k", "at"].contains(&key.as_str()));
        let status = TaskStatus::read(more.remove("s").as_ref().and_then(Json::str));
        let (runner, session) = (text_of(&mut more, "w"), text_of(&mut more, "x"));
        let cost = more.remove("c").and_then(|it| it.real()).unwrap_or(0.0);
        let doing = text_of(&mut more, "d");
        let heard = more.remove("h").and_then(|it| it.int()).unwrap_or(0);
        Some(Self { task, status, at, runner, session, cost, doing, heard, more })
    }

    pub fn json(&self) -> Json {
        let mut out = Map::default();
        out.set("k", self.task.as_str());
        out.set("s", STATUSES[self.status as usize]);
        out.set("at", self.at);
        put(&mut out, "w", &self.runner);
        put(&mut out, "x", &self.session);
        if self.cost > 0.0 {
            out.set("c", self.cost);
        }
        put(&mut out, "d", &self.doing);
        if self.heard > 0 {
            out.set("h", self.heard);
        }
        out.0.extend(self.more.0.iter().cloned());
        out.into()
    }

    /// Whether the other says no more than this but what the task is doing now, and when.
    fn only_doing(&self, other: &Self) -> bool {
        let rest = |it: &Self| Self { at: 0, doing: String::new(), ..it.clone() };
        !self.doing.is_empty() && !other.doing.is_empty() && rest(self) == rest(other)
    }
}

/// What someone writes.
#[derive(Clone, Default)]
pub struct Draft<'a> {
    pub text: &'a str,
    /// The task whose thread it goes in. None for a new task.
    pub root: Option<&'a str>,
    /// The assistant writes it; and whether it is only its word on how it is going.
    pub is_its: bool,
    pub progress: bool,
    pub files: Option<Map>,
    pub model: &'a str,
    pub effort: &'a str,
}

/// Something to be said to the account's other devices, sealed as a packet of this kind.
#[derive(Clone, Debug, PartialEq)]
pub struct Send {
    pub ticket: i64,
    pub kind: String,
    pub body: Json,
    pub way: TaskWay,
}

pub struct Chat {
    pub assistant: Assistant,
    pub(super) shelf: Box<dyn Shelf>,
    /// Oldest first.
    pub(super) messages: Vec<Message>,
    pub(super) states: BTreeMap<String, Standing>,
    /// Which tasks were put away or taken back, and when.
    pub(super) away: BTreeMap<String, (bool, i64)>,
    /// When each task's state was last said here, or heard of.
    pub(super) seen: HashMap<String, i64>,
    pub(super) changed: BTreeSet<String>,
    pub(super) changed_messages: BTreeSet<String>,
    pub(super) written_rows: bool,
    pub(super) reset: bool,
    /// The other computers that are ready for tasks, and when each last said so.
    ready: BTreeMap<String, i64>,
    /// This one's name, while it is.
    here: Option<String>,
    /// When the last message was written here: the next is later, so that no answer stands before what it answers.
    written: i64,
    /// What is to be said to the other devices, in this order.
    pub sends: Vec<Send>,
    ticket: i64,
    /// What was sent and may still not have gone, by its ticket, with what is owed then.
    going: BTreeMap<i64, Option<Owed>>,
    /// What did not go, oldest first, each with the ticket it last went by.
    owed: Vec<(Owed, i64)>,
    /// The ticket by which the first of it is on its way again.
    again: Option<i64>,
}

/// What is owed is a row, as it stands when it goes.
type Owed = (Kind, String);

impl Chat {
    pub fn new(assistant: Assistant, shelf: Box<dyn Shelf>) -> Self {
        let read = |kind| shelf.all(kind).into_iter().filter_map(|(_, body)| Json::read(&body)).collect::<Vec<_>>();
        let (messages, states, away) = (read(MESSAGE), read(STATE), read(AWAY));
        let mut it = Self {
            assistant,
            shelf,
            messages: Vec::new(),
            states: BTreeMap::new(),
            away: BTreeMap::new(),
            seen: HashMap::new(),
            changed: BTreeSet::new(),
            changed_messages: BTreeSet::new(),
            written_rows: false,
            reset: false,
            ready: BTreeMap::new(),
            here: None,
            written: 0,
            sends: Vec::new(),
            ticket: 0,
            going: BTreeMap::new(),
            owed: Vec::new(),
            again: None,
        };
        it.hold(&messages, &states, &away);
        it
    }

    /// Holds what was kept, in place of nothing.
    pub(super) fn hold(&mut self, messages: &[Json], states: &[Json], away: &[Json]) {
        self.messages = messages.iter().filter_map(Message::read).collect();
        self.messages.sort_by(|a, b| order(a, (b.at, &b.id)));
        self.states = states.iter().filter_map(Standing::read).map(|it| (it.task.clone(), it)).collect();
        self.away = away.iter().filter_map(read_away).collect();
    }

    pub fn commit(&mut self) -> Vec<Block> {
        self.shelf.commit()
    }

    // What is in it.

    pub fn messages(&self) -> &[Message] {
        &self.messages
    }
    pub fn message(&self, id: &str) -> Option<&Message> {
        self.messages.iter().find(|it| it.id == id)
    }
    pub fn tasks(&self) -> impl DoubleEndedIterator<Item = &Message> {
        self.messages.iter().filter(|it| it.root.is_none())
    }
    pub fn thread<'a>(&'a self, task: &'a str) -> impl DoubleEndedIterator<Item = &'a Message> {
        self.messages.iter().filter(move |it| it.root.as_deref() == Some(task))
    }
    /// The task a message is about, itself where it is one.
    pub fn task_of<'a>(&'a self, id: &'a str) -> &'a str {
        self.message(id).and_then(|it| it.root.as_deref()).unwrap_or(id)
    }

    /// Where a task stands: waiting, where nothing was said of it.
    pub fn state(&self, task: &str) -> Standing {
        self.states.get(task).cloned().unwrap_or_else(|| Standing {
            task: task.into(),
            status: TaskStatus::Waiting,
            at: self.message(task).map_or(0, |it| it.at),
            runner: String::new(),
            session: String::new(),
            cost: 0.0,
            doing: String::new(),
            heard: 0,
            more: Map::default(),
        })
    }
    pub fn status(&self, task: &str) -> TaskStatus {
        self.states.get(task).map_or(TaskStatus::Waiting, |it| it.status)
    }
    pub fn count(&self, status: TaskStatus) -> usize {
        self.tasks().filter(|it| self.status(&it.id) == status).count()
    }

    /// The model and the effort a task is worked on with: the last the person chose in it. Empty for the computer's own.
    pub fn picks<'a>(&'a self, task: &'a str) -> (&'a str, &'a str) {
        let of = |pick: fn(&'a Message) -> &'a str| {
            let mut said = self.message(task).into_iter().chain(self.thread(task)).filter(|it| it.is_mine).map(pick);
            said.rfind(|it| !it.is_empty()).unwrap_or_default()
        };
        (of(|it| &it.model), of(|it| &it.effort))
    }

    /// How long nothing was heard of a task that runs, where that is too long.
    pub fn quiet(&self, task: &str, now: i64) -> Option<i64> {
        let quiet = now.saturating_sub(*self.seen.get(task)?);
        (self.status(task) == TaskStatus::Running && quiet > QUIET).then_some(quiet)
    }

    /// How many tasks from before this one wait too.
    pub fn ahead(&self, task: &str) -> usize {
        let at = self.message(task).map_or(0, |it| it.at);
        self.tasks().filter(|it| it.id != task && it.at <= at && self.status(&it.id) == TaskStatus::Waiting).count()
    }

    pub fn is_away(&self, task: &str) -> bool {
        self.away.get(task).is_some_and(|it| it.0)
    }

    /// The computers that are ready for tasks, this one first.
    pub fn ready(&self, now: i64) -> Vec<&str> {
        let others = self.ready.iter().filter(|(who, at)| **at > now.saturating_sub(READY) && Some(*who) != self.here.as_ref());
        self.here.iter().chain(others.map(|it| it.0)).map(String::as_str).collect()
    }
    /// When another computer last said that it is.
    pub fn last_ready(&self) -> Option<i64> {
        self.ready.values().max().copied()
    }
    /// When the next computer expires, unless it says it is ready again.
    pub fn wake(&self, now: i64) -> Option<i64> {
        self.ready.values().map(|at| at.saturating_add(READY)).filter(|at| *at > now).min()
    }

    // What happens in it.

    /// Writes a message, and answers with its id. The person's words in the thread of a task that is over, or whose
    /// computer is gone, have it wait for a computer again.
    pub fn write(&mut self, it: Draft, now: i64) -> String {
        let most = if it.files.is_some() { TEXT_WITH_FILES } else { TEXT };
        let text = if units::length(it.text) > most { format!("{}…", units::cut(it.text, most - 1)) } else { it.text.into() };
        self.written = now.max(self.written.saturating_add(1));
        let id = new_id(now);
        self.take(Message {
            id: id.clone(),
            is_mine: !it.is_its,
            text,
            at: self.written,
            root: it.root.map(Into::into),
            progress: it.progress,
            files: it.files,
            model: it.model.into(),
            effort: it.effort.into(),
            more: Map::default(),
        });
        self.send_row((MESSAGE, id.clone()));
        if let Some(task) = it.root.filter(|_| !it.is_its) {
            let mut state = self.state(task);
            if !state.status.is_open() || self.quiet(task, now).is_some() {
                (state.status, state.doing) = (TaskStatus::Waiting, String::new());
                self.say(state, now);
            }
        }
        id
    }

    /// Says where a task stands.
    pub fn say(&mut self, it: Standing, now: i64) {
        let task = it.task.clone();
        self.set(it, now);
        self.keep(STATE, &task);
        self.send_row((STATE, task));
    }

    /// Tells the devices that are there what a task is doing now.
    pub fn say_live(&mut self, it: Standing, now: i64) {
        let task = it.task.clone();
        self.set(it, now);
        self.send(json!({"s": self.states[&task].json()}), TaskWay::Line, None);
    }

    fn set(&mut self, mut it: Standing, now: i64) {
        it.at = self.states.get(&it.task).map_or(now, |had| now.max(had.at.saturating_add(1)));
        self.changed.insert(it.task.clone());
        self.seen.insert(it.task.clone(), now);
        self.states.insert(it.task.clone(), it);
    }

    /// Puts a task away with its thread, or takes it back.
    pub fn put_away(&mut self, task: &str, away: bool, now: i64) {
        if self.message(task).is_some() && self.is_away(task) != away {
            let at = self.away.get(task).map_or(0, |it| it.1).saturating_add(1);
            self.away.insert(task.into(), (away, now.max(at)));
            self.keep(AWAY, task);
            self.send_row((AWAY, task.into()));
        }
    }

    /// This computer is ready for tasks, by this name, or no longer is. It says so again and again.
    pub fn set_here(&mut self, device: Option<&str>) {
        let was = std::mem::replace(&mut self.here, device.map(Into::into));
        match (device, was) {
            (Some(device), _) => self.send(json!({"here": json!({"w": device})}), TaskWay::Room, None),
            (None, Some(was)) => self.send(json!({"here": json!({"w": was, "off": 1})}), TaskWay::Room, None),
            (None, None) => {}
        }
    }

    /// Tells the devices that are there how the tasks stand that this computer works on: one of them came back.
    pub fn say_running(&mut self) {
        let is_here = |it: &&Standing| it.status == TaskStatus::Running && Some(&it.runner) == self.here.as_ref();
        let bodies: Vec<_> = self.states.values().filter(is_here).map(|it| json!({"s": it.json()})).collect();
        bodies.into_iter().for_each(|body| self.send(body, TaskWay::Line, None));
    }

    /// Asks the other devices for all they have.
    pub fn ask(&mut self) {
        self.push(json!({"ask": 1}), TaskWay::Now);
    }

    /// What another of the account's devices said. Whether anything reads otherwise now.
    pub fn heard(&mut self, body: &Json, now: i64) -> bool {
        let mut changed = false;
        if let Some(it) = body.get("m").and_then(Message::read).filter(|it| self.message(&it.id).is_none()) {
            self.take(it);
            changed = true;
        }
        if let Some(it) = body.get("s").and_then(Standing::read) {
            let had = self.states.get(&it.task);
            if had.is_none_or(|had| it.at > had.at) {
                let is_kept = !had.is_some_and(|had| had.only_doing(&it));
                let task = it.task.clone();
                self.changed.insert(task.clone());
                self.seen.insert(task.clone(), now);
                self.states.insert(task.clone(), it);
                if is_kept {
                    self.keep(STATE, &task);
                }
                changed = true;
            }
        }
        if let Some(who) = body.get("here").and_then(|it| it.get_str("w")) {
            let was = !self.ready(now).is_empty();
            if body.get("here").and_then(|it| it.get("off")).is_some_and(Json::is_one) {
                self.ready.remove(who);
            } else {
                self.ready.insert(who.into(), now);
                if self.ready.len() > COMPUTERS {
                    drop_oldest(&mut self.ready, |at| *at);
                }
            }
            changed |= was == self.ready(now).is_empty();
        }
        if let Some((task, it)) = body.get("a").and_then(read_away).filter(|(task, it)| it.1 > self.away.get(task).map_or(0, |had| had.1)) {
            self.away.insert(task.clone(), it);
            self.keep(AWAY, &task);
            changed = true;
        }
        if body.get("ask").is_some_and(Json::is_one) {
            self.hand_over();
        }
        self.let_go_of_strays();
        changed
    }

    /// Tells a device that asked what there is: the newest messages, oldest first, and all else.
    fn hand_over(&mut self) {
        // Two devices that ask at once are told once.
        if self.sends.iter().any(|it| it.way == TaskWay::Now && it.body.get("ask").is_none()) {
            return;
        }
        if let Some(here) = &self.here {
            self.push(json!({"here": json!({"w": here.as_str()})}), TaskWay::Room);
        }
        let newest = &self.messages[self.messages.len().saturating_sub(TOLD)..];
        // A task without a status reads as waiting. Hand over its status first.
        let mut rows = Vec::new();
        let mut sent = HashSet::new();
        for it in newest {
            if self.states.contains_key(&it.id) {
                rows.push((STATE, it.id.clone()));
                sent.insert(&it.id);
            }
            rows.push((MESSAGE, it.id.clone()));
        }
        rows.extend(self.states.keys().filter(|id| !sent.contains(id)).map(|it| (STATE, it.clone())));
        rows.extend(self.away.keys().map(|it| (AWAY, it.clone())));
        for body in rows.iter().filter_map(|row| self.packet(row)).collect::<Vec<_>>() {
            self.push(body, TaskWay::Now);
        }
    }

    /// Lets go of everything, on this device alone.
    pub fn clear(&mut self) {
        for (kind, ids) in [
            (MESSAGE, self.messages.drain(..).map(|it| it.id).collect::<Vec<_>>()),
            (STATE, std::mem::take(&mut self.states).into_keys().collect()),
            (AWAY, std::mem::take(&mut self.away).into_keys().collect()),
        ] {
            ids.iter().for_each(|id| self.shelf.remove(kind, id));
        }
        self.reset = true;
        self.written_rows = true;
        self.changed.clear();
        self.changed_messages.clear();
        self.going.clear();
        self.again = None;
        self.seen.clear();
        self.owed.clear();
    }

    fn take(&mut self, it: Message) {
        let id = it.id.clone();
        let at = self.messages.partition_point(|other| order(other, (it.at, &it.id)).is_lt());
        self.messages.insert(at, it);
        self.keep(MESSAGE, &id);
        if self.messages.len() > MOST {
            let old: Vec<_> = self.tasks().take((self.messages.len() - MOST) / 4 + 1).map(|it| it.id.clone()).collect();
            old.iter().for_each(|task| self.let_go(task));
            // What is said of tasks that are not here goes the same way.
            while self.messages.len() > MOST {
                let it = self.messages.remove(0);
                self.changed_messages.insert(it.id.clone());
                self.changed.insert(it.id.clone());
                self.shelf.remove(MESSAGE, &it.id);
            }
        }
    }

    fn let_go(&mut self, task: &str) {
        for gone in self.messages.extract_if(.., |it| it.id == task || it.root.as_deref() == Some(task)) {
            self.changed_messages.insert(gone.id.clone());
            self.changed.insert(gone.id.clone());
            self.shelf.remove(MESSAGE, &gone.id);
        }
        self.forget(STATE, task);
        self.forget(AWAY, task);
    }

    fn forget(&mut self, kind: Kind, task: &str) {
        let had = if kind == STATE { self.states.remove(task).is_some() } else { self.away.remove(task).is_some() };
        if had {
            self.changed.insert(task.into());
            self.shelf.remove(kind, task);
        }
        self.seen.remove(task);
    }

    /// What is said of a task may come before the task. It isn't kept for ever where the task never comes.
    fn let_go_of_strays(&mut self) {
        if self.states.len().max(self.away.len()) <= 2 * MOST {
            return;
        }
        let known: HashSet<_> = self.messages.iter().map(|it| &it.id).collect();
        let strays = |held: Vec<(i64, &String)>| {
            let over = held.len().saturating_sub(2 * MOST);
            let mut strays: Vec<_> = held.into_iter().filter(|it| !known.contains(it.1)).collect();
            strays.sort_unstable();
            strays.into_iter().take(over).map(|it| it.1.clone()).collect::<Vec<_>>()
        };
        let states = strays(self.states.values().map(|it| (it.at, &it.task)).collect());
        let away = strays(self.away.iter().map(|(task, it)| (it.1, task)).collect());
        states.iter().for_each(|task| self.forget(STATE, task));
        away.iter().for_each(|task| self.forget(AWAY, task));
    }

    // How it goes to the other devices.

    /// A row as it is kept, and as it is said.
    pub(super) fn row(&self, kind: Kind, id: &str) -> Option<Json> {
        match kind {
            MESSAGE => self.message(id).map(Message::json),
            STATE => self.states.get(id).map(Standing::json),
            _ => self.away.get(id).map(|(away, at)| json!({"k": id, "on": i64::from(*away), "at": *at})),
        }
    }
    fn packet(&self, row: &Owed) -> Option<Json> {
        Some(Json::Map(Map(vec![(row.0.into(), self.row(row.0, &row.1)?)])))
    }

    pub(super) fn keep(&mut self, kind: Kind, id: &str) {
        if let Some(row) = self.row(kind, id) {
            if kind == MESSAGE {
                self.changed_messages.insert(id.into());
            }
            self.changed.insert(id.into());
            self.written_rows = true;
            self.shelf.put(kind, id, &row.to_string());
        }
    }

    fn send_row(&mut self, row: Owed) {
        if let Some(body) = self.packet(&row) {
            self.send(body, TaskWay::Kept, Some(row));
        }
    }

    fn send(&mut self, body: Json, way: TaskWay, owes: Option<Owed>) {
        self.ticket += 1;
        // A chat with a model on this computer never leaves it.
        if self.assistant != Assistant::Local {
            self.going.insert(self.ticket, owes);
            self.push(body, way);
            self.sends.last_mut().expect("it was just put there").ticket = self.ticket;
        }
    }

    fn push(&mut self, body: Json, way: TaskWay) {
        if self.assistant != Assistant::Local {
            let is_line = body.get("s").is_some() && way != TaskWay::Kept;
            let kind = format!("{}-dm{}", self.assistant.name(), if is_line { "-live" } else { "" });
            self.sends.push(Send { ticket: 0, kind, body, way });
        }
    }

    /// Whether what had this ticket went.
    pub fn sent(&mut self, ticket: i64, went: bool) {
        let Some(owes) = self.going.remove(&ticket) else { return };
        if self.again == Some(ticket) {
            self.again = None;
        } else if let Some(row) = &owes {
            // Either the newest of it has gone, or it is owed after all the others.
            self.owed.retain(|it| it.0 != *row);
            if !went {
                self.owed.push((row.clone(), ticket));
            }
        }
        if went {
            self.owed.retain(|it| it.1 != ticket);
            self.retry();
        }
        if self.owed.len() > OWED {
            self.owed.remove(0);
        }
    }

    /// Has the first of what is owed go again. What is sent, or heard of another device, is a sign that it may.
    pub fn retry(&mut self) {
        while self.again.is_none() && !self.owed.is_empty() {
            let row = self.owed[0].0.clone();
            let Some(body) = self.packet(&row) else {
                self.owed.remove(0);
                continue;
            };
            self.send(body, TaskWay::Kept, None);
            self.owed[0].1 = self.ticket;
            self.again = Some(self.ticket);
        }
    }
    pub fn owed(&self) -> usize {
        self.owed.len()
    }
}

fn order(a: &Message, b: (i64, &str)) -> std::cmp::Ordering {
    a.at.cmp(&b.0).then_with(|| units::order(&a.id, b.1))
}

pub(super) fn read_away(from: &Json) -> Option<(String, (bool, i64))> {
    Some((from.get_text("k")?, (from.get("on").is_some_and(Json::is_one), from.get("at")?.int()?)))
}

fn drop_oldest<T>(all: &mut BTreeMap<String, T>, at: impl Fn(&T) -> i64) {
    if let Some(oldest) = all.iter().min_by_key(|it| at(it.1)).map(|it| it.0.clone()) {
        all.remove(&oldest);
    }
}

/// An id no other message has: the time, and six letters by chance.
fn new_id(now: i64) -> String {
    let digit = |n: u64| char::from(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize]);
    let mut left = now.unsigned_abs();
    let mut id = Vec::new();
    while left > 0 {
        id.push(digit(left));
        left /= 36;
    }
    id.into_iter().rev().chain(crate::crypto::random::<6>().map(|it| digit(it.into()))).collect()
}
