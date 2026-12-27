//! One chat for each assistant. The host sees the rows once, then only the ones that changed.
use super::Assistant;
use super::dm::{Chat, Draft, Message, Standing, TaskStatus};
use super::local::{self, LocalDesk, LocalJob};
use super::shelf::{Memory, Shelf};
use super::views::{Line, TaskView};
use super::{outside, setup::Setup};
use crate::blocks::Block;
use crate::json::Json;
use crate::running::{Core, Engine};
use crate::{calls, wire};
use std::collections::BTreeSet;

wire! {
    pub struct LocalWord {
        pub role: String,
        pub content: String,
    }
    pub struct LocalToken {
        pub text: String,
        pub done: bool,
    }
    pub struct LocalDownload {
        pub percent: Option<u32>,
        pub done: bool,
    }
    pub struct AssistantDraft<'a> {
        pub text: &'a str,
        pub root: Option<&'a str>,
        pub is_its: bool,
        pub progress: bool,
        pub files: Option<&'a str>,
        pub model: &'a str,
        pub effort: &'a str,
    }
    pub struct AssistantMessage {
        pub text: String,
        pub at: i64,
        pub mine: bool,
        pub root: Option<String>,
        pub progress: bool,
        pub files: Option<String>,
        pub model: String,
        pub effort: String,
    }
    pub struct TaskState {
        pub status: TaskStatus,
        pub at: i64,
        pub runner: String,
        pub session: String,
        pub cost: f64,
        pub doing: String,
        pub heard: i64,
        pub seen: Option<i64>,
    }
    /// A message, the state of its task and whether it was put away. Any of them may arrive first.
    pub struct AssistantRow {
        pub id: String,
        pub message: Option<AssistantMessage>,
        pub removed: bool,
        pub state: Option<TaskState>,
        pub view: TaskView,
    }
    pub struct AssistantRows {
        pub stats: super::models::AssistantStats,
        pub reset: bool,
        pub rows: Vec<AssistantRow>,
        /// Only when the message order changed. State-only updates do not repeat it.
        pub order: Option<Vec<String>>,
        /// Sorted waiting timestamps, for queue positions in the composer.
        pub waiting: Vec<i64>,
        pub unread: u32,
        pub asking: u32,
        pub working: u32,
        pub said: Option<String>,
    }
    pub struct AssistantPresence {
        pub computers: Vec<String>,
        pub last: Option<i64>,
    }
}

impl From<&Message> for AssistantMessage {
    fn from(it: &Message) -> Self {
        Self {
            text: it.text.clone(),
            at: it.at,
            mine: it.is_mine,
            root: it.root.clone(),
            progress: it.progress,
            files: it.files.as_ref().map(|it| Json::Map(it.clone()).to_string()),
            model: it.model.clone(),
            effort: it.effort.clone(),
        }
    }
}

#[derive(Default)]
pub struct Assistants {
    rooms: [Option<Room>; 3],
    blocks: Option<Vec<Block>>,
    pub(super) fixes: super::circle::fixes::Fixes,
    pub(super) pictures: super::painting::Sessions,
}

pub(super) struct Room {
    pub chat: Chat,
    pub generation: u32,
    pub desk: Option<super::jobs::Device>,
    local: LocalDesk,
    job: Option<LocalJob>,
    number: u32,
    ready: Vec<String>,
    durable: bool,
    read: i64,
    marked: bool,
    keep_at: Option<i64>,
}

impl Room {
    /// A failed put-away keeps its timer. A failed timer gets another turn.
    fn copy(&mut self, now: i64, force: bool) -> Option<String> {
        let at = self.keep_at?;
        if !force && at > now {
            return None;
        }
        if self.chat.shelf.flush().is_err() {
            if at <= now {
                self.keep_at = Some(now.saturating_add(30_000));
            }
            return None;
        }
        self.keep_at = None;
        Some(self.chat.old_form())
    }

    fn read_to(&mut self, at: i64) -> bool {
        if at <= self.read {
            return false;
        }
        self.read = at;
        self.marked = true;
        true
    }

    fn row(&self, id: &str, message: Option<&Message>) -> AssistantRow {
        let state = self.chat.states.get(id).map(|it| TaskState {
            status: it.status,
            at: it.at,
            runner: it.runner.clone(),
            session: it.session.clone(),
            cost: it.cost,
            doing: it.doing.clone(),
            heard: it.heard,
            seen: self.chat.seen.get(id).copied(),
        });
        let removed = message.is_none() && self.chat.changed_messages.contains(id);
        let view =
            [TaskView::Archived, TaskView::You, TaskView::Working].into_iter().find(|view| self.chat.is_in(id, *view)).unwrap_or(TaskView::Done);
        AssistantRow { id: id.into(), message: message.map(Into::into), removed, state, view }
    }
}

impl Assistants {
    /// A choice can arrive from another device after the chat has already begun.
    pub(crate) fn read_changed(core: &mut Core, name: &str, value: &str) -> bool {
        let Some(&who) = Assistant::ALL.iter().find(|who| who.read_key() == name) else { return false };
        let Some(it) = room(core, who) else { return false };
        if let Ok(at) = value.parse()
            && it.read_to(at)
        {
            core.keep(name, value.to_owned());
        }
        true
    }

    /// Each open room may own a shelf on the conversations database.
    pub(crate) fn close(&mut self) {
        self.rooms = Default::default();
        self.blocks = None;
    }
}

impl Engine for Assistants {
    fn commit(&mut self) -> Vec<Block> {
        let mut blocks = Vec::new();
        for room in self.rooms.iter_mut().flatten().filter(|room| room.chat.written_rows) {
            let changed = room.chat.commit();
            if room.durable {
                blocks.extend(changed);
            }
        }
        blocks
    }

    fn settle(&mut self) {
        for room in self.rooms.iter_mut().flatten() {
            room.chat.changed.clear();
            room.chat.changed_messages.clear();
            room.chat.written_rows = false;
            room.chat.reset = false;
            room.marked = false;
        }
    }
}

impl Assistant {
    pub(super) fn key(self) -> &'static str {
        ["claude_dm", "codex_dm", "local_dm"][self as usize]
    }

    pub(super) fn read_key(self) -> &'static str {
        ["claude_dm_read", "codex_dm_read", "local_dm_read"][self as usize]
    }

    fn timer(self) -> &'static str {
        ["assistant/claude", "assistant/codex", "assistant/local"][self as usize]
    }
}

pub(super) fn room(core: &mut Core, who: Assistant) -> Option<&mut Room> {
    core.assistants.rooms[who as usize].as_mut()
}

fn shown(core: &Core, who: Assistant) -> Option<&Room> {
    core.assistants.rooms[who as usize].as_ref()
}

pub(super) fn finish(core: &mut Core, who: Assistant) {
    let now = core.now;
    let Some(it) = room(core, who) else { return };
    let (jobs, wake_at) = it.desk.as_mut().map(|desk| desk.look(&mut it.chat, now)).unwrap_or_default();
    let local = it.job.take().or_else(|| it.local.look(&mut it.chat, now)).map(|job| {
        it.number = it.number.wrapping_add(1);
        (
            it.number,
            match job {
                LocalJob::Ask(question) => Some(question.map(|it| it.chat).unwrap_or_default()),
                LocalJob::LetGo => None,
            },
        )
    });
    it.ready = it.chat.ready(now).into_iter().map(str::to_owned).collect();
    if it.chat.written_rows {
        if !it.durable || it.chat.reset {
            it.keep_at = Some(now);
        } else {
            it.keep_at.get_or_insert(now.saturating_add(30_000));
        }
    }
    let old = it.copy(now, false);
    let next = it.chat.wake(now).into_iter().chain(it.keep_at).chain(wake_at).chain(it.local.next()).min();
    let generation = it.generation;
    let sends = std::mem::take(&mut it.chat.sends);
    if let Some(old) = old {
        core.keep(who.key(), old);
    }
    if let Some(at) = next {
        let wake: fn(&mut Core) = match who {
            Assistant::Claude => |core| finish(core, Assistant::Claude),
            Assistant::Codex => |core| finish(core, Assistant::Codex),
            Assistant::Local => |core| finish(core, Assistant::Local),
        };
        core.later(who.timer(), at.saturating_sub(now).max(1), wake);
    } else {
        core.not_later(who.timer());
    }
    if let Some((number, body)) = local {
        crate::running::assistant_local(core, number, body.as_deref());
    }
    outside::send(core, who, generation, sends);
    for job in jobs {
        crate::running::assistant_job(core, who, job);
    }
}

calls! {
    now {
        /// The progress of a model download.
        pub fn local_download(line: &str) -> Option<LocalDownload> {
            match local::pulled(line) {
                local::Pulled::Part(percent) => Some(LocalDownload { percent: percent.map(u32::from), done: false }),
                local::Pulled::All => Some(LocalDownload { percent: None, done: true }),
                local::Pulled::Failed => None,
            }
        }
        /// Words received from the local model.
        pub fn local_token(line: &str) -> Option<LocalToken> {
            let (text, done) = local::token(&Json::read(line)?)?;
            Some(LocalToken { text, done })
        }
        /// A conversation with a model verified by the loopback client.
        pub fn local_chat(tag: &str, messages: Vec<LocalWord>, context: Option<i64>) -> Option<String> {
            let turns: Vec<_> = messages.iter().map(|it| (it.role.as_str(), it.content.as_str())).collect();
            local::Question::new(tag, &turns, context, true).ok().map(|it| it.chat)
        }
        /// A short question without the conversation or any tools.
        pub fn local_summary(system: &str, words: &str, threads: Option<i64>) -> String {
            local::Question::summary(system, words, threads, true).map(|it| it.chat).unwrap_or_default()
        }
        /// Which models in the list are installed here.
        pub fn local_installed(tags: &str) -> Vec<String> {
            local::installed(&Json::read(tags).unwrap_or(Json::Null))
        }
        /// Whether this model runs on the device.
        pub fn local_verified(model: &str) -> bool {
            Json::read(model).is_some_and(|it| it.map().is_some() && local::is_here(&it))
        }
        /// Whether the app knows this local model tag.
        pub fn local_known(tag: &str) -> bool {
            local::MODELS.contains(&tag)
        }
        /// Whether this key is of the right form for this service.
        pub fn assistant_accepts(who: Assistant, key: &str) -> bool {
            who.accepts(key)
        }
        /// What this computer may not do.
        pub fn assistant_refusal(who: Assistant, settings: &str, command: &str) -> Option<String> {
            Setup::read(who, &Json::read(settings).unwrap_or(Json::Null)).refusal(command)
        }
    }
    turn {
        /// Begins or stops taking tasks on this computer alone.
        pub fn assistant_local_start(core: &mut Core, on: bool) {
            let now = core.now;
            if let Some(it) = room(core, Assistant::Local) {
                if on {
                    it.job = it.local.start(&mut it.chat, now);
                } else {
                    it.local.stop(&mut it.chat, now);
                    it.number = it.number.wrapping_add(1);
                }
                finish(core, Assistant::Local);
            }
        }
        /// The local model answered, or the question was cancelled.
        pub fn assistant_local_over(core: &mut Core, number: u32, answer: &str, failed: bool) {
            let now = core.now;
            if let Some(it) = room(core, Assistant::Local)
                && it.number == number
            {
                it.job = it.local.over(answer, failed, &mut it.chat, now);
                finish(core, Assistant::Local);
            }
        }
        /// Takes this browser's rows, alongside those of the regular chats.
        pub fn assistants_store(core: &mut Core) {
            core.assistants.blocks = Some(crate::blocks::take_own(&mut core.blocks, super::shelf::is_own));
        }
        /// Opens one chat. An account's rows belong to that account alone.
        pub fn assistant_begin(core: &mut Core, who: Assistant, owner: &str) {
            let name = format!("{owner}/{}", who.name());
            #[cfg(not(target_family = "wasm"))]
            let shelf = core
                .database
                .as_ref()
                .filter(|_| !owner.is_empty())
                .map(|db| Box::new(super::database::Shelved(db.clone(), name.clone())) as Box<dyn Shelf>);
            #[cfg(target_family = "wasm")]
            let shelf: Option<Box<dyn Shelf>> = None;
            let shelf = shelf.or_else(|| {
                let blocks = core.assistants.blocks.as_mut()?;
                let prefix = format!("assistant/{name}/");
                let rows = crate::blocks::take_own(blocks, |key| key.starts_with(&prefix));
                Some(Box::new(Memory::from(&name, &rows)?) as Box<dyn Shelf>)
            });
            let durable = shelf.is_some();
            let mut chat = Chat::new(who, shelf.unwrap_or_else(|| Box::new(Memory::default())));
            let old = core.kept(who.key());
            if !old.is_empty() {
                chat.read_old(old);
            } else if durable && chat.messages.is_empty() {
                chat.read_old("{}");
            }
            // A watch can outlive a close and reopen on the same core.
            chat.reset = true;
            let read = core.kept(who.read_key()).parse().unwrap_or_default();
            core.assistants.rooms[who as usize] = Some(Room {
                read,
                marked: false,
                chat,
                generation: u32::from_le_bytes(crate::crypto::random()),
                durable,
                desk: None,
                local: LocalDesk::default(),
                job: None,
                number: u32::from_le_bytes(crate::crypto::random()),
                ready: Vec::new(),
                keep_at: None,
            });
            finish(core, who);
        }
        /// Writes a task or a message in its thread, and returns the new message's id.
        pub fn assistant_write(core: &mut Core, who: Assistant, draft: AssistantDraft) -> String {
            let now = core.now;
            let Some(it) = room(core, who) else { return String::new() };
            let id = it.chat.write(
                Draft {
                    text: draft.text,
                    root: draft.root,
                    is_its: draft.is_its,
                    progress: draft.progress,
                    files: draft.files.and_then(Json::read).and_then(|it| it.map().cloned()),
                    model: draft.model,
                    effort: draft.effort,
                },
                now,
            );
            finish(core, who);
            id
        }
        /// A message or a task's state from another of the account's devices.
        pub fn assistant_heard(core: &mut Core, who: Assistant, body: &str) {
            let now = core.now;
            if who != Assistant::Local
                && let Some(body) = Json::read(body)
                && let Some(it) = room(core, who)
            {
                it.chat.heard(&body, now);
                finish(core, who);
            }
        }
        /// A task's state here, or only its live line.
        pub fn assistant_say(core: &mut Core, who: Assistant, state: &str, live: bool) {
            let now = core.now;
            if let Some(standing) = Json::read(state).as_ref().and_then(Standing::read)
                && let Some(it) = room(core, who)
            {
                if live {
                    it.chat.say_live(standing, now);
                } else {
                    it.chat.say(standing, now);
                }
                finish(core, who);
            }
        }
        /// Puts a task away or brings it back.
        pub fn assistant_archive(core: &mut Core, who: Assistant, task: &str, away: bool) {
            let now = core.now;
            if let Some(it) = room(core, who) {
                it.chat.put_away(task, away, now);
                finish(core, who);
            }
        }
        /// Stops a task on every device.
        pub fn assistant_stop(core: &mut Core, who: Assistant, task: &str) {
            let now = core.now;
            if let Some(it) = room(core, who) {
                it.chat.stop(task, now);
                finish(core, who);
            }
        }
        /// Tells other devices whether this computer can take tasks.
        pub fn assistant_here(core: &mut Core, who: Assistant, device: Option<&str>) {
            if let Some(it) = room(core, who) {
                it.chat.set_here(device);
                finish(core, who);
            }
        }
        /// Tells other devices how each running task stands now.
        pub fn assistant_running(core: &mut Core, who: Assistant) {
            if let Some(it) = room(core, who) {
                it.chat.say_running();
                finish(core, who);
            }
        }
        /// Asks the other devices for what they have.
        pub fn assistant_ask(core: &mut Core, who: Assistant) {
            if let Some(it) = room(core, who) {
                it.chat.ask();
                finish(core, who);
            }
        }
        /// Tries what could not go before.
        pub fn assistant_retry(core: &mut Core, who: Assistant) {
            if let Some(it) = room(core, who) {
                it.chat.retry();
                finish(core, who);
            }
        }
        /// The chat is open on this device.
        pub fn assistant_mark(core: &mut Core, who: Assistant) {
            let now = core.now;
            if let Some(it) = room(core, who)
                && it.read_to(now)
            {
                core.keep(who.read_key(), now.to_string());
            }
        }
        /// Replies to a message in a task's thread.
        pub fn assistant_reply(core: &mut Core, who: Assistant, at: &str, text: &str, model: &str, effort: &str) {
            let now = core.now;
            if let Some(it) = room(core, who) {
                if it.chat.reply(at, Draft { text, model, effort, ..Draft::default() }, now) {
                    let task = it.chat.task_of(at).to_owned();
                    it.chat.stop(&task,now);
                }
                finish(core,who);
            }
        }
        /// Clears this device's copy.
        pub fn assistant_clear(core: &mut Core, who: Assistant) {
            if let Some(it) = room(core, who) {
                it.chat.clear();
                finish(core, who);
            }
        }
        /// Keeps the version the previous release can read before the app is put away.
        pub fn assistants_keep(core: &mut Core) {
            let now = core.now;
            for &who in Assistant::ALL {
                if let Some(old) = room(core, who).and_then(|it| it.copy(now, true)) {
                    core.keep(who.key(), old);
                }
            }
        }
    }
    watch {
        /// Which computers can take a task.
        pub fn assistant_presence(core: &Core, who: Assistant) -> AssistantPresence {
            let it = shown(core, who);
            AssistantPresence { computers: it.map(|it| it.ready.clone()).unwrap_or_default(), last: it.and_then(|it| it.chat.last_ready()) }
        }
        /// How many rows still have to go to the other devices.
        pub fn assistant_owed(core: &Core, who: Assistant) -> u32 {
            shown(core, who).map_or(0, |it| it.chat.owed() as u32)
        }
    }
    feed {
        /// The rows of a chat and what changed in them.
        pub fn assistant_rows(core: &Core, first: bool, who: Assistant) -> Option<AssistantRows> {
            let it = shown(core, who)?;
            let chat = &it.chat;
            let reset = first || chat.reset;
            let rows = if reset {
                let mut extra: BTreeSet<_> = chat.states.keys().chain(chat.away.keys()).collect();
                let mut rows = Vec::with_capacity(chat.messages.len());
                for message in &chat.messages {
                    extra.remove(&message.id);
                    rows.push(it.row(&message.id, Some(message)));
                }
                rows.extend(extra.into_iter().map(|id| it.row(id, None)));
                rows
            } else {
                chat.changed.iter().map(|id| {
                    let message = if chat.changed_messages.contains(id) { chat.message(id) } else { None };
                    it.row(id, message)
                }).collect()
            };
            if !reset && !it.marked && rows.is_empty() {
                return None;
            }
            let listed = chat.listed(it.read);
            let (asking, working, said) = match listed.line {
                Line::Asking(n) => (n as u32,0,None),
                Line::Working(n) => (0,n as u32,None),
                Line::Said(text) => (0,0,Some(text)),
                Line::Nothing => (0,0,None),
            };
            let order=(reset||!chat.changed_messages.is_empty()).then(||chat.messages().iter().map(|m|m.id.clone()).collect());
            let waiting=chat.tasks().filter(|m|chat.status(&m.id)==TaskStatus::Waiting).map(|m|m.at).collect();
            Some(AssistantRows { stats:super::models::stats(chat), reset, rows, order, waiting, unread: listed.unread as u32, asking, working, said })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::jobs::{DeskTimes, TaskHistory, TaskJob, TaskStep, assistant_desk, assistant_history};
    use crate::running::{QUESTIONS, tests::Device};
    use crate::wire::{In, Take};

    const CLAUDE: Assistant = Assistant::Claude;

    fn task(core: &mut Core, who: Assistant, text: &str) -> String {
        assistant_write(core, who, AssistantDraft { text, root: None, is_its: false, progress: false, files: None, model: "", effort: "" })
    }

    #[test]
    #[cfg(not(target_family = "wasm"))]
    fn closing_chats_releases_every_assistant_shelf() {
        use crate::chats::{chats_begin, chats_end};
        let path = std::env::temp_dir().join(format!("uplink-assistant-close-{}.db", std::process::id()));
        let file = path.to_str().unwrap();
        let mut it = Device::new([]);
        it.now = 1000;
        let open = |core: &mut Core| chats_begin(core, Some(file), None, 0, None, None, false).unwrap();
        it.turn(open);
        for &who in Assistant::ALL {
            it.turn(|core| assistant_begin(core, who, "owner"));
            it.turn(|core| task(core, who, "before close"));
        }
        it.turn(chats_end);
        assert!(it.core.assistants.rooms.iter().all(Option::is_none));
        // Reopening before unlinking also catches a retained handle on Unix.
        it.turn(open);
        it.turn(|core| assistant_begin(core, CLAUDE, "owner"));
        assert_eq!(shown(&it.core, CLAUDE).unwrap().chat.tasks().next().unwrap().text, "before close");
        it.turn(chats_end);
        std::fs::remove_file(&path).unwrap();
        it.turn(open);
        it.turn(chats_end);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[cfg(not(target_family = "wasm"))]
    fn assistant_copy_waits_for_disk_on_import_and_on_later_exports() {
        use crate::calls::Refusal;
        use crate::chats::{chats_begin, chats_end};
        use crate::database::tests::ROOM;

        let old = r#"{"m":[{"i":"a","at":1,"t":"before"}],"s":[],"a":[]}"#;
        let path = std::env::temp_dir().join(format!("uplink-assistant-{:x}.db", u128::from_le_bytes(crate::crypto::random())));
        let mut it = Device::new([("claude_dm", old)]);
        let open = |core: &mut Core| chats_begin(core, path.to_str(), None, 0, None, None, false).unwrap();
        let begin = |core: &mut Core| assistant_begin(core, CLAUDE, "one");
        it.turn(open);
        ROOM.set(Some(0));
        let result = Refusal::of(|| {
            it.turn(begin);
            Ok(())
        });
        ROOM.set(None);
        assert!(result.is_err());
        assert_eq!(it.kept("claude_dm"), old);
        let file = it.core.database.as_ref().unwrap();
        assert_eq!(file.one("SELECT count(*) FROM assistant_rows WHERE kind='n'", [], |row| row.get::<_, i64>(0)), Some(0));
        it.turn(chats_end);
        it.turn(open);
        it.turn(begin);
        let first = it.kept("claude_dm").to_owned();
        assert!(first.starts_with(r#"{"core":1,"#) && first.contains("before"));

        // Only a received row. No model, runner or transport is attached.
        it.turn(|core| assistant_heard(core, CLAUDE, r#"{"m":{"i":"b","at":2,"t":"later"}}"#));
        ROOM.set(Some(0));
        it.turn(assistants_keep);
        it.wait(30_000, |_| {});
        ROOM.set(None);
        assert_eq!(it.kept("claude_dm"), first);
        assert!(shown(&it.core, CLAUDE).unwrap().keep_at.is_some());
        it.wait(30_000, |_| {});
        assert!(it.kept("claude_dm").contains("later"));
        assert!(shown(&it.core, CLAUDE).unwrap().keep_at.is_none());
        it.turn(chats_end);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn an_earlier_mark_cannot_undo_a_read_on_another_device() {
        use crate::running::{_know, Kept};
        let mut it = Device::new([]);
        it.turn(|core| assistant_begin(core, CLAUDE, ""));
        let mark = |at: i64| Kept { name: CLAUDE.read_key().into(), value: at.to_string() };
        it.turn(|core| _know(core, vec![mark(200)], vec![]));
        it.turn(|core| _know(core, vec![mark(100)], vec![]));
        it.now = 150;
        it.turn(|core| assistant_mark(core, CLAUDE));
        assert_eq!(it.core.kept(CLAUDE.read_key()), "200");
        assert_eq!(shown(&it.core, CLAUDE).unwrap().read, 200);
    }

    #[test]
    fn ready_expires_and_undelivered_rows_are_retried() {
        let mut it = Device::new([]);
        it.turn(|core| assistant_begin(core, CLAUDE, ""));
        it.turn(|core| assistant_heard(core, CLAUDE, r#"{"here":{"w":"Mac"}}"#));
        assert_eq!(assistant_presence(&it.core, CLAUDE).computers, ["Mac"]);
        it.wait(75_000, |_| {});
        assert_eq!(assistant_presence(&it.core, CLAUDE).computers, Vec::<String>::new());
        it.asked.clear();
        it.turn(|core| task(core, CLAUDE, "from a phone"));
        let all = std::mem::take(&mut it.asked);
        for asked in all {
            it.answer(asked.ticket, Some(&[0]));
        }
        let owed = assistant_owed(&it.core, CLAUDE);
        assert!(owed > 0);
        it.turn(|core| assistant_retry(core, CLAUDE));
        while let Some(asked) = it.asked.pop() {
            it.answer(asked.ticket, Some(&[1]));
        }
        assert_eq!(assistant_owed(&it.core, CLAUDE), 0);
    }

    #[test]
    fn browser_keeps_changed_rows_and_can_go_back_to_the_older_release() {
        let mut it = Device::new([]);
        it.turn(assistants_store);
        it.turn(|core| assistant_begin(core, Assistant::Local, "local"));
        it.asked.clear();
        let id = it.turn(|core| task(core, Assistant::Local, "private"));
        assert!(it.asked.is_empty());
        assert!(!it.kept("local_dm").contains("private"));
        assert!(!it.blocks().is_empty());
        it.open_again();
        it.turn(assistants_store);
        it.turn(|core| assistant_begin(core, Assistant::Local, "local"));
        assert_eq!(shown(&it.core, Assistant::Local).unwrap().chat.message(&id).unwrap().text, "private");
        it.turn(|core| task(core, Assistant::Local, "another"));
        it.turn(assistants_keep);
        assert!(it.kept("local_dm").contains("private"));
        assert!(it.kept("local_dm").contains("another"));
    }

    #[test]
    fn the_answer_to_an_abandoned_job_does_not_restart_it() {
        let mut it = Device::new([]);
        it.turn(|core| assistant_begin(core, CLAUDE, ""));
        it.turn(|core| assistant_desk(core, CLAUDE, "computer", "{}", true, DeskTimes { claim: 0, beat: 20_000, doing: 2500, ready: None }));
        let id = it.turn(|core| task(core, CLAUDE, "say hello"));
        let job = it
            .asked
            .iter()
            .find_map(|ask| {
                if QUESTIONS[ask.question as usize].name != "assistant_job" {
                    return None;
                }
                let mut read = In::new(&ask.given);
                assert_eq!(Assistant::take(&mut read), Some(CLAUDE));
                TaskJob::take(&mut read)
            })
            .unwrap();
        assert_eq!(job.step, TaskStep::Begin);
        it.turn(|core| assistant_stop(core, CLAUDE, &id));
        it.asked.clear();
        it.turn(|core| {
            assistant_history(
                core,
                job.id,
                TaskHistory {
                    turns: vec![],
                    system: None,
                    tools: None,
                    folder: "/tmp".into(),
                    notes: String::new(),
                    browser: false,
                    can_send: false,
                },
            )
        });
        assert!(it.asked.is_empty());
        assert_eq!(shown(&it.core, CLAUDE).unwrap().chat.status(&id), TaskStatus::Stopped);
    }
}
