//! A copy owns one outstanding device operation at a time. Downloads can take longer than a minute.
use super::archive::{self, People, Post};
use super::plan::Plan;
use super::{Layout, list, roles, text};
use crate::crypto::random;
use crate::files::{hex, is_hex};
use crate::json::{Json, Map};
use crate::running::{Core, Engine, clone_job};
use crate::text::units;
use crate::{calls, json, names, wire};
use std::collections::{HashMap, VecDeque};

names! {
    pub enum CloneStage { Reading, Making, Messages, Finishing, Done, Cancelled, Failed }
    pub enum CloneState { Waiting, Running, Done, Failed, Cancelled }
    pub enum CloneAction { Layout, Icon, Make, Page, Download, Chunk, Topic, Contents, Publish }
    pub enum CloneFault { Offline, Empty, Make, Publish }
}

wire! {
    pub struct CloneDates { pub after: i64, pub before: i64 }
    pub struct CloneRequest {
        pub server: String,
        pub ready: bool,
        pub picked: Option<Vec<String>>,
        pub files: bool,
        pub threads: bool,
        pub file_most: i64,
        pub after: Option<i64>,
        pub before: Option<i64>,
    }
    pub struct CloneTask {
        pub number: u32,
        pub action: CloneAction,
        pub target: String,
        pub body: String,
        pub mime: String,
    }
    pub struct CloneChannel {
        pub id: String,
        pub name: String,
        pub seed: String,
        pub state: CloneState,
        pub messages: u32,
        pub files: u32,
        pub waiting: Option<f64>,
        pub error: Option<String>,
    }
    pub struct CloneProgress {
        pub stage: CloneStage,
        pub stopped: bool,
        pub over: bool,
        pub channels: Vec<CloneChannel>,
        pub too_big: u32,
        pub failed: u32,
        pub over_store: u32,
        pub missed: u32,
        pub error: Option<String>,
        pub fault: Option<CloneFault>,
    }
}

#[derive(Default)]
pub struct Copies(HashMap<u32, Run>);
impl Engine for Copies {}

#[derive(Default)]
struct Room {
    chats: VecDeque<(String, Option<String>)>,
    threads: Vec<String>,
    chunks: Vec<(i64, Json)>,
    rows: Vec<Json>,
    topic: String,
    started: bool,
}

struct Run {
    choice: CloneRequest,
    status: CloneProgress,
    number: u32,
    action: CloneAction,
    name: String,
    store: String,
    planned: Option<Json>,
    rooms: Vec<Room>,
    room: usize,
    page: VecDeque<Json>,
    cursor: Option<String>,
    next: Option<String>,
    attempts: u8,
    post: Option<Post>,
    people: People,
    stored: u32,
    at: i64,
    topics: VecDeque<(String, String)>,
    final_flush: bool,
}

impl Run {
    fn new(choice: CloneRequest) -> Self {
        let status = CloneProgress {
            stage: CloneStage::Reading,
            stopped: false,
            over: false,
            channels: vec![],
            too_big: 0,
            failed: 0,
            over_store: 0,
            missed: 0,
            error: None,
            fault: None,
        };
        Self {
            choice,
            status,
            number: 0,
            action: CloneAction::Layout,
            name: String::new(),
            store: hex(&random::<32>()),
            planned: None,
            rooms: vec![],
            room: 0,
            page: VecDeque::new(),
            cursor: None,
            next: None,
            attempts: 0,
            post: None,
            people: People::default(),
            stored: 0,
            at: 0,
            topics: VecDeque::new(),
            final_flush: false,
        }
    }

    fn finish(&mut self, fault: Option<CloneFault>, error: Option<String>) -> Option<CloneTask> {
        self.status.over = true;
        self.status.stage = if fault.is_some() || error.is_some() {
            CloneStage::Failed
        } else if self.status.stopped {
            CloneStage::Cancelled
        } else {
            CloneStage::Done
        };
        self.status.error = error;
        self.status.fault = fault;
        None
    }

    fn job(&mut self, action: CloneAction, target: String, body: String) -> Option<CloneTask> {
        self.action = action;
        self.number += 1;
        Some(CloneTask { number: self.number, action, target, body, mime: String::new() })
    }

    fn layout(&mut self, server: Json) -> Option<CloneTask> {
        let plan = Plan::make(&server, self.choice.picked.as_deref(), self.choice.threads);
        if plan.spaces.is_empty() {
            return self.finish(Some(CloneFault::Empty), None);
        }
        if self.status.stopped {
            return self.finish(None, None);
        }
        self.status.stage = CloneStage::Making;
        self.name = plan.name.clone();
        let layout = Layout::read(&server);
        for c in &layout.spaces {
            let Some(seed) = plan.space_of.get(c.id).and_then(Json::str) else { continue };
            let topic = units::trim(&text(c.row, "topic")).to_owned();
            let mut room = Room { topic, ..Room::default() };
            room.chats.push_back((text(c.row, "chat"), None));
            for thread in layout.threads_of(c.id) {
                room.threads.push(thread.id.to_owned());
                if self.choice.threads && thread.row.get("archived") != Some(&Json::Bool(true)) {
                    room.chats.push_back((text(thread.row, "chat"), Some(text(thread.row, "name"))));
                }
            }
            self.rooms.push(room);
            self.status.channels.push(CloneChannel {
                id: c.id.into(),
                name: text(c.row, "name"),
                seed: seed.into(),
                state: CloneState::Waiting,
                messages: 0,
                files: 0,
                waiting: None,
                error: None,
            });
        }
        for (seed, topic) in &plan.topics.0 {
            self.topics.push_back((seed.clone(), topic.str().unwrap_or_default().into()));
        }
        let plugin = json!({"discordcloner": json!({"on": true, "s": self.store.as_str(), "g": self.name.as_str()})});
        let name = if units::trim(&self.name).is_empty() { "Discord" } else { self.name.as_str() };
        let plan = plan.words().and("groups", Some(plan.groupings));
        self.planned = Some(json!({"name": name, "plan": plan, "pl": plugin}));
        let icon = text(&server, "icon");
        if icon.is_empty() { self.make() } else { self.job(CloneAction::Icon, icon, String::new()) }
    }

    fn make(&mut self) -> Option<CloneTask> {
        let body = self.planned.take()?.to_string();
        self.job(CloneAction::Make, self.store.clone(), body)
    }

    fn fetch(&mut self) -> Option<CloneTask> {
        let chat = self.rooms[self.room].chats.front()?.0.clone();
        let data = json!({}).and("after", self.choice.after).and("before", self.choice.before).and("cursor", self.cursor.as_deref());
        self.job(CloneAction::Page, chat, data.to_string())
    }

    fn start_room(&mut self) -> Option<CloneTask> {
        if self.room == self.rooms.len() || self.status.stopped {
            self.status.stage = CloneStage::Finishing;
            return self.finish_files();
        }
        self.status.channels[self.room].state = CloneState::Running;
        self.rooms[self.room].started = true;
        self.fetch()
    }

    fn end_room(&mut self) -> Option<CloneTask> {
        let row = &mut self.status.channels[self.room];
        row.waiting = None;
        if row.state != CloneState::Failed {
            row.state = if self.status.stopped { CloneState::Cancelled } else { CloneState::Done };
        }
        self.room += 1;
        self.cursor = None;
        self.next = None;
        self.page.clear();
        self.attempts = 0;
        self.start_room()
    }

    fn failed(&mut self, why: &str) -> Option<CloneTask> {
        if self.final_flush {
            return self.finish(None, Some(why.into()));
        }
        let channel = &mut self.status.channels[self.room];
        if channel.state == CloneState::Failed {
            return self.end_room();
        }
        channel.state = CloneState::Failed;
        channel.error = Some(why.into());
        if self.rooms[self.room].rows.is_empty() { self.end_room() } else { self.flush() }
    }

    fn flush(&mut self) -> Option<CloneTask> {
        let room = &mut self.rooms[self.room];
        let name = format!("discord-{}.json", room.chunks.len());
        let body = archive::chunk(&mut room.rows);
        self.job(CloneAction::Chunk, name, body)
    }

    fn download(&mut self) -> Option<CloneTask> {
        let post = self.post.as_mut()?;
        while let Some(asset) = post.assets.front() {
            if self.status.stopped {
                post.assets.clear();
                break;
            }
            if let Some(slot) = asset.slot
                && post.files[slot].get("z").and_then(Json::whole).unwrap_or(0) > self.choice.file_most
            {
                self.status.too_big += 1;
            } else if self.stored >= archive::FILES {
                self.status.over_store += 1;
            } else if asset.pointer.map().is_some() {
                self.action = CloneAction::Download;
                self.number += 1;
                return Some(CloneTask {
                    number: self.number,
                    action: self.action,
                    target: asset.name.clone(),
                    body: asset.pointer.to_string(),
                    mime: asset.mime.clone(),
                });
            }
            post.assets.pop_front();
        }
        None
    }

    fn advance(&mut self) -> Option<CloneTask> {
        loop {
            if self.post.is_some() {
                if let Some(job) = self.download() {
                    return Some(job);
                }
                let post = self.post.take().unwrap();
                let channel = &mut self.status.channels[self.room];
                channel.files += post.brought;
                channel.messages += 1;
                let rows = &mut self.rooms[self.room].rows;
                rows.push(post.finish());
                if rows.len() == archive::CHUNK {
                    return self.flush();
                }
            }
            if self.status.stopped {
                return if self.rooms[self.room].rows.is_empty() { self.end_room() } else { self.flush() };
            }
            if let Some(row) = self.page.pop_front() {
                let thread = self.rooms[self.room].chats.front()?.1.as_deref();
                self.post = self.people.read(&row, thread, self.choice.files, self.stored);
                continue;
            }
            self.cursor = self.next.take();
            if self.cursor.is_none() {
                self.rooms[self.room].chats.pop_front();
            }
            if !self.rooms[self.room].chats.is_empty() {
                return self.fetch();
            }
            return if self.rooms[self.room].rows.is_empty() { self.end_room() } else { self.flush() };
        }
    }

    fn finish_files(&mut self) -> Option<CloneTask> {
        if let Some((seed, topic)) = self.topics.pop_front() {
            return self.job(CloneAction::Topic, seed, topic);
        }
        self.final_flush = true;
        if let Some(i) = self.rooms.iter().position(|r| !r.rows.is_empty()) {
            self.room = i;
            return self.flush();
        }
        let mut spaces = Map::default();
        for (room, channel) in self.rooms.iter_mut().zip(&self.status.channels) {
            if !room.started {
                continue;
            }
            room.chunks.sort_by_key(|(at, _)| *at);
            let chunks = room.chunks.drain(..).map(|(_, file)| file).collect::<Vec<_>>();
            let part = json!({"ch": channel.name.as_str(), "n": channel.messages as i64, "c": chunks});
            spaces.set(&channel.seed, part.and("tp", (!room.topic.is_empty()).then_some(room.topic.as_str())));
        }
        let index = self.people.index(&self.name, self.choice.after, self.choice.before, self.at, spaces);
        self.job(CloneAction::Contents, "discord-index.json".into(), index.to_string())
    }

    fn result(&mut self, value: Option<&str>, error: Option<&str>, at: i64) -> Option<CloneTask> {
        let data = || value.and_then(Json::read).unwrap_or_default();
        let why = error.unwrap_or_default();
        match self.action {
            CloneAction::Layout => {
                if let Some(error) = error {
                    return self.finish(None, Some(error.into()));
                }
                self.layout(data())
            }
            CloneAction::Icon => self.make(),
            CloneAction::Make => {
                if let Some(error) = error {
                    return self.finish(None, Some(error.into()));
                }
                if value.is_none() {
                    return self.finish(Some(CloneFault::Make), None);
                }
                self.status.stage = CloneStage::Messages;
                self.at = at;
                self.start_room()
            }
            CloneAction::Page => {
                if error.is_some() {
                    if self.attempts < 2 && why.contains("too long") {
                        self.attempts += 1;
                        return self.fetch();
                    }
                    return self.failed(why);
                }
                self.attempts = 0;
                self.status.channels[self.room].waiting = None;
                let page = data();
                let next = text(&page, "next");
                self.next = (page.get("more") == Some(&Json::Bool(true)) && !next.is_empty() && self.cursor.as_ref() != Some(&next)).then_some(next);
                self.page.extend(list(&page, "messages").iter().cloned());
                self.advance()
            }
            CloneAction::Download => {
                let post = self.post.as_mut()?;
                if value.is_some() {
                    self.stored += 1;
                    self.people.attach(post, data());
                } else if post.assets.front()?.slot.is_some() {
                    self.status.failed += 1;
                }
                post.assets.pop_front();
                self.advance()
            }
            CloneAction::Chunk => {
                if value.is_none() {
                    return self.failed(why);
                }
                let room = &mut self.rooms[self.room];
                room.chunks.push((archive::at(&room.rows[0]), data()));
                room.rows.clear();
                self.stored += 1;
                if self.final_flush {
                    self.finish_files()
                } else if room.chats.is_empty() || self.status.channels[self.room].state == CloneState::Failed {
                    self.end_room()
                } else {
                    self.advance()
                }
            }
            CloneAction::Topic => {
                if value.is_none() {
                    self.status.missed += 1;
                }
                self.finish_files()
            }
            CloneAction::Contents => {
                if value.is_none() {
                    return self.finish(None, Some(why.into()));
                }
                let n = self.status.channels.iter().map(|r| i64::from(r.messages)).sum::<i64>();
                let choices = json!({"s": self.store.as_str(), "g": self.name.as_str(), "ix": data(), "n": n});
                self.job(CloneAction::Publish, "discordcloner".into(), choices.to_string())
            }
            CloneAction::Publish => self.finish((value.is_none() && error.is_none()).then_some(CloneFault::Publish), error.map(str::to_owned)),
        }
    }
}

fn send(core: &mut Core, run: u32, task: Option<CloneTask>) {
    if let Some(task) = task {
        clone_job(core, run, task);
    }
}

calls! {
    now {
        /// A Discord server as the picker shows it.
        pub fn clone_preview(body: &str) -> String {
            let server = Json::read(body).unwrap_or_default();
            Layout::read(&server).preview(&server).to_string()
        }
        /// A fresh plan of the circle a server would become.
        pub fn clone_plan(body: &str, picked: Option<Vec<String>>, threads: bool) -> String {
            let plan = Plan::make(&Json::read(body).unwrap_or_default(), picked.as_deref(), threads);
            plan.words().and("groups", Some(plan.groupings)).to_string()
        }
        pub fn clone_grants(value: &str, role: bool) -> u32 { roles::grants(value, role) }
        pub fn clone_hue(color: i64) -> String { roles::hue(color).into() }
        pub fn clone_archive_seed(seed: &str) -> bool { is_hex(seed, 64) }
        pub fn clone_message(body: &str) -> Option<String> { archive::message(&Json::read(body)?).map(|j| j.to_string()) }
        pub fn clone_index(body: &str) -> Option<String> { archive::read_index(&Json::read(body)?).map(|j| j.to_string()) }
        pub fn clone_holds(at: i64, after: Option<i64>, before: Option<i64>) -> bool {
            after.is_none_or(|a| at >= a) && before.is_none_or(|b| at < b)
        }
        pub fn clone_palette() -> Vec<i64> { roles::COLORS.to_vec() }
        pub fn clone_chunk_size() -> u32 { archive::CHUNK as u32 }
        pub fn clone_dates(a: i64, a_end: i64, b: i64, b_end: i64) -> CloneDates {
            CloneDates { after: a.min(b), before: a_end.max(b_end) }
        }
        pub fn clone_last(now: i64, days: i64) -> i64 { now - days * crate::time::DAY }
        pub fn clone_page(count: u32, page: i64) -> Option<u32> {
            count.checked_sub(u32::try_from(page).ok()?)?.checked_sub(1)
        }
    }
    aside {
        /// A v1 archive page in reading order, ignoring malformed records.
        pub fn clone_chunk(bytes: &[u8]) -> Option<String> {
            let source = Json::read(std::str::from_utf8(bytes).ok()?)?;
            let mut rows = list(&source, "m").iter().filter_map(archive::message).collect::<Vec<_>>();
            Some(archive::chunk(&mut rows))
        }
    }
    turn {
        pub fn clone_begin(core: &mut Core, run: u32, choice: CloneRequest) {
            let mut state = Run::new(choice);
            let task = if state.choice.ready {
                state.job(CloneAction::Layout, state.choice.server.clone(), String::new())
            } else {
                state.finish(Some(CloneFault::Offline), None)
            };
            core.clones.0.insert(run, state);
            send(core, run, task);
        }
        pub fn clone_result(core: &mut Core, run: u32, number: u32, value: Option<&str>, error: Option<&str>, at: i64) {
            let Some(state) = core.clones.0.get_mut(&run) else { return };
            if state.number != number || state.status.over { return; }
            let task = state.result(value, error, at);
            send(core, run, task);
        }
        pub fn clone_wait(core: &mut Core, run: u32, channel: &str, seconds: Option<f64>) {
            let Some(state) = core.clones.0.get_mut(&run) else { return };
            if state.status.stage != CloneStage::Messages { return; }
            let row = &mut state.status.channels[state.room];
            if channel.is_empty() || row.id == channel || state.rooms[state.room].threads.iter().any(|id| id == channel) {
                row.waiting = seconds;
            }
        }
        pub fn clone_cancel(core: &mut Core, run: u32) {
            let Some(state) = core.clones.0.get_mut(&run) else { return };
            if state.status.over { return; }
            state.status.stopped = true;
            for row in &mut state.status.channels {
                if row.state == CloneState::Waiting { row.state = CloneState::Cancelled; }
            }
        }
        pub fn clone_forget(core: &mut Core, run: u32) { core.clones.0.remove(&run); }
    }
    watch {
        pub fn clone_progress(core: &Core, run: u32) -> Option<CloneProgress> {
            core.clones.0.get(&run).map(|state| state.status.clone())
        }
    }
}
