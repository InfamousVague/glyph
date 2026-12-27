//! A computer that takes the tasks written in a chat, a few at a time, and has a model work on each ([`super::run`]). What
//! the host is to do for a task stands in [`Desk::jobs`], in order. It tells what came of it by the functions here, or
//! through [`Desk::run`], and has the desk look again after that, whenever the chat changed, and when it asked to be woken.
//!
//! One task is worked on by one computer. Each waits a while by chance before it takes one, and lets go of one that another
//! has taken as well.
use super::dm::{Chat, Draft, Message, Standing, TaskStatus};
use super::run::{Do, End, Run};
use super::setup::Setup;
use super::talk::Talk;
use super::told::system;
use super::tools::{asks, tools};
use super::turns::add_words;
use crate::json::Json;
use crate::signed::FileCard;
use crate::text::units;
use std::collections::BTreeMap;

/// The longest a computer waits before it takes a task.
pub(super) const CLAIM: i64 = 1500;
/// How long a new task can wait for a computer without a word about its status.
const RECENT: i64 = 5 * crate::time::MINUTE;
/// How often it says that it works on a task still, how often at most it says what it does, and how often that it is ready.
pub(super) const BEAT: i64 = 20_000;
pub(super) const DOING: i64 = 2_500;
pub(super) const READY: i64 = 30_000;

/// Something the host is to do for a task.
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// Read what is kept of it, and answer by [`Desk::begin`].
    Begin,
    /// Bring the files of these messages to this computer, and answer by [`Desk::brought`].
    Bring(Vec<String>),
    /// Keep what the model is told and which tools it has, for all of its later turns.
    Keep(String, Vec<Json>),
    /// End the shell and the browser: it is stopped, or another computer has it.
    Close,
    /// What its run asks for. After [`Do::Over`] the host ends the shell and the browser, keeps the conversation, and answers
    /// by [`Desk::over`], with the words for the thread.
    Do(Do),
}

/// What is kept of a task on this computer, and what there is on it.
#[derive(Clone, Debug, Default)]
pub struct Kept {
    /// The conversation: none for a task that wasn't worked on here.
    pub turns: Vec<Json>,
    pub system: Option<String>,
    pub tools: Option<Vec<Json>>,
    pub folder: String,
    /// The person's own notes ([`super::told::notes`]).
    pub notes: String,
    pub has_browser: bool,
    /// Whether files can be put in the thread from here.
    pub can_send: bool,
}

/// A file of the person's: where it is on this computer now, if it could be brought, and what the model is shown of it.
#[derive(Clone, Debug, Default)]
pub struct Brought {
    pub path: Option<String>,
    pub shown: Option<Json>,
}

pub struct Desk {
    /// This computer's name among the account's devices.
    device: String,
    pub setup: Setup,
    /// Whether there is a key to the service here.
    pub has_key: bool,
    pub(super) is_on: bool,
    work: BTreeMap<String, Work>,
    /// The tasks it is about to take: when, and how old the state is that it saw.
    claims: BTreeMap<String, (i64, i64)>,
    ready_at: i64,
    pub(super) claim_wait: i64,
    pub(super) beat: i64,
    pub(super) doing_every: i64,
    pub(super) ready_every: Option<i64>,
    pub jobs: Vec<(String, Job)>,
}

#[derive(Default)]
struct Work {
    kept: Option<Kept>,
    run: Option<Run>,
    end: Option<End>,
    /// What the person wrote that is being brought.
    words: Vec<Message>,
    doing: String,
    said_at: i64,
    /// What it does has changed since it was said.
    is_new: bool,
    is_stopped: bool,
    /// Another computer has it: it ends without a word.
    is_yielded: bool,
}

/// The start of this wait. In the history of a chat the status can come after the task.
fn waiting_since(chat: &Chat, task: &Message, now: i64) -> Option<i64> {
    match chat.states.get(&task.id) {
        Some(state) => (state.status == TaskStatus::Waiting).then_some(state.at),
        None => (now.saturating_sub(task.at) <= RECENT).then_some(task.at),
    }
}

impl Desk {
    pub fn new(device: &str, setup: Setup) -> Self {
        let (work, claims) = (BTreeMap::new(), BTreeMap::new());
        Self {
            device: device.into(),
            setup,
            has_key: false,
            is_on: false,
            work,
            claims,
            ready_at: 0,
            claim_wait: CLAIM,
            beat: BEAT,
            doing_every: DOING,
            ready_every: Some(READY),
            jobs: Vec::new(),
        }
    }

    /// Whether this computer has a key, just checked by the host.
    pub fn ready(&mut self, has_key: bool, now: i64) {
        self.has_key = has_key;
        self.ready_at = now;
    }

    /// The tasks that are worked on here.
    pub fn at_work(&self) -> impl Iterator<Item = &str> {
        self.work.keys().map(String::as_str)
    }

    pub fn start(&mut self, chat: &mut Chat, now: i64) {
        self.is_on = true;
        self.ready_at = now;
        // What it worked on when it was last ended waits for a computer again. Nothing else would ever take it up.
        for task in self.tasks(chat, TaskStatus::Running) {
            let mut state = chat.state(&task);
            if state.runner == self.device && !self.work.contains_key(&task) {
                (state.status, state.doing) = (TaskStatus::Waiting, String::new());
                chat.say(state, now);
            }
        }
        self.look(chat, now);
    }

    /// The app closes, or no more is to be done here. What is under way waits for a computer again.
    pub fn stop(&mut self, chat: &mut Chat, now: i64) {
        self.is_on = false;
        self.claims.clear();
        chat.set_here(None);
        self.at_work().map(str::to_owned).collect::<Vec<_>>().iter().for_each(|task| self.kill(task));
        self.settle(chat, now);
    }

    /// Sees to all there is to do now. Whatever happened, this is called after it.
    pub fn look(&mut self, chat: &mut Chat, now: i64) {
        if !self.is_on {
            return self.settle(chat, now);
        }
        if self.ready_at <= now {
            self.ready_at = self.ready_every.map_or(i64::MAX, |ms| now.saturating_add(ms));
            let is_ready = self.has_key && self.setup.runs_here;
            chat.set_here(is_ready.then_some(self.device.as_str()));
            chat.retry();
        }
        for task in self.at_work().map(str::to_owned).collect::<Vec<_>>() {
            self.look_at(&task, chat, now);
        }
        self.claim(chat, now);
        for task in chat.tasks() {
            let Some(at) = waiting_since(chat, task, now) else { continue };
            let is_full = self.work.len() + self.claims.len() >= self.setup.most;
            // A task goes to a computer that has a key, where there is one. Else it is taken, to say what is missing.
            let is_for_another = !self.has_key && chat.ready(now).iter().any(|it| *it != self.device);
            if self.setup.runs_here && !is_full && !is_for_another && !self.work.contains_key(&task.id) {
                let wait = i64::from(u16::from_le_bytes(crate::crypto::random())) * self.claim_wait / 65_536;
                self.claims.entry(task.id.clone()).or_insert((now.saturating_add(wait), at));
            }
        }
        if self.claim_wait == 0 {
            self.claim(chat, now);
        }
        self.settle(chat, now);
    }

    /// When to look again, whatever happens.
    pub fn next(&self, chat: &Chat, now: i64) -> Option<i64> {
        let work = self.work.values().filter(|it| !it.is_stopped);
        let work = work.map(|it| {
            let says = it.said_at.saturating_add(if it.is_new { self.doing_every } else { self.beat });
            it.run.as_ref().and_then(Run::next).map_or(says, |at| at.min(says))
        });
        let all = work.chain(self.claims.values().map(|it| it.0)).chain(self.ready_every.map(|_| self.ready_at)).chain(chat.wake(now));
        all.min().filter(|_| self.is_on)
    }

    fn tasks(&self, chat: &Chat, status: TaskStatus) -> Vec<String> {
        chat.tasks().filter(|it| chat.status(&it.id) == status).map(|it| it.id.clone()).collect()
    }

    /// How a task that is worked on here stands in the chat, which another device may have changed.
    fn look_at(&mut self, task: &str, chat: &mut Chat, now: i64) {
        let state = chat.state(task);
        let Some(work) = self.work.get_mut(task).filter(|it| !it.is_stopped) else { return };
        // A cleared chat must stay empty when its last question finishes.
        if chat.message(task).is_none() {
            work.is_yielded = true;
            return self.kill(task);
        }
        match state.status {
            TaskStatus::Stopped => return self.kill(task),
            TaskStatus::Running if !state.runner.is_empty() && state.runner != self.device => {
                work.is_yielded = true;
                return self.kill(task);
            }
            // Another device heard nothing of it for a while, and has it wait for a computer.
            TaskStatus::Waiting => self.say(task, state, chat, now),
            _ => {}
        }
        let Some(work) = self.work.get_mut(task) else { return };
        if now >= work.said_at.saturating_add(if work.is_new { self.doing_every } else { self.beat }) {
            self.tell(task, chat, now);
        }
        if let Some(run) = self.work.get_mut(task).and_then(|it| it.run.as_mut()) {
            if !unheard(chat, task).is_empty() {
                run.poke();
            }
            run.wake(now);
        }
    }

    /// Says for all to keep that this computer works on it.
    fn say(&mut self, task: &str, mut state: Standing, chat: &mut Chat, now: i64) {
        let doing = self.work.get(task).map(|it| it.doing.as_str()).filter(|it| !it.is_empty());
        state.doing = doing.unwrap_or("Working").into();
        (state.status, state.runner) = (TaskStatus::Running, self.device.clone());
        chat.say(state, now);
    }

    /// Tells the devices that are there what it does now.
    fn tell(&mut self, task: &str, chat: &mut Chat, now: i64) {
        let Some(work) = self.work.get_mut(task) else { return };
        (work.said_at, work.is_new) = (now, false);
        let mut state = chat.state(task);
        if state.status == TaskStatus::Running {
            if !work.doing.is_empty() {
                state.doing.clone_from(&work.doing);
            }
            chat.say_live(state, now);
        }
    }

    fn kill(&mut self, task: &str) {
        if let Some(work) = self.work.get_mut(task).filter(|it| !it.is_stopped) {
            work.is_stopped = true;
            self.jobs.push((task.into(), Job::Close));
            match &mut work.run {
                Some(run) => run.stop(),
                None => work.end = Some(End::Stopped),
            }
        }
    }

    /// Takes the tasks whose time has come.
    fn claim(&mut self, chat: &mut Chat, now: i64) {
        let due: Vec<_> = self.claims.extract_if(.., |_, it| it.0 <= now).collect();
        for (task, (_, at)) in due {
            // Another computer took it meanwhile, or it was stopped.
            if self.setup.runs_here
                && chat.message(&task).and_then(|it| waiting_since(chat, it, now)) == Some(at)
                && (self.has_key || !chat.ready(now).iter().any(|it| *it != self.device))
            {
                let mut state = chat.state(&task);
                (state.status, state.runner, state.doing) = (TaskStatus::Running, self.device.clone(), "Starting".into());
                chat.say(state, now);
                let mut work = Work { said_at: now, ..Work::default() };
                if self.has_key {
                    self.jobs.push((task.clone(), Job::Begin));
                } else {
                    work.end = Some(End::NoKey);
                }
                self.work.insert(task, work);
            }
        }
    }

    /// What is kept of a task that it is to begin with.
    pub fn begin(&mut self, task: &str, kept: Kept, chat: &mut Chat, now: i64) {
        if let Some(work) = self.work.get_mut(task) {
            work.kept = Some(kept);
            self.hear(task, chat, now);
        }
        self.look(chat, now);
    }

    /// Hands over what the person wrote since. Where files came with it, those are brought first.
    fn hear(&mut self, task: &str, chat: &mut Chat, now: i64) {
        let words: Vec<_> = unheard(chat, task).into_iter().cloned().collect();
        if let Some(last) = words.iter().map(|it| it.at).max() {
            let mut state = chat.state(task);
            if last > state.heard {
                state.heard = last;
                chat.say(state, now);
            }
        }
        let with_files: Vec<_> = words.iter().filter(|it| card(it).is_some()).map(|it| it.id.clone()).collect();
        if let Some(work) = self.work.get_mut(task) {
            work.words = words;
        }
        if with_files.is_empty() { self.hand(task, &[], chat, now) } else { self.jobs.push((task.into(), Job::Bring(with_files))) }
    }

    /// The files of each message that they were asked of, in the order of its card.
    pub fn brought(&mut self, task: &str, files: &[Vec<Brought>], chat: &mut Chat, now: i64) {
        self.hand(task, files, chat, now);
        self.look(chat, now);
    }

    fn hand(&mut self, task: &str, files: &[Vec<Brought>], chat: &Chat, now: i64) {
        let Some(work) = self.work.get_mut(task) else { return };
        let mut files = files.iter();
        let (mut words, mut pictures) = (Vec::new(), Vec::new());
        let messages = std::mem::take(&mut work.words);
        for it in &messages {
            let brought = if card(it).is_some() { files.next().map_or(&[][..], Vec::as_slice) } else { &[] };
            words.push(told(it, brought));
            pictures.extend(brought.iter().filter_map(|it| it.shown.clone()));
        }
        if let Some(run) = &mut work.run {
            return run.told(&words, pictures);
        }
        let Some(mut kept) = work.kept.take() else { return };
        let mut ask = words.join("\n\n");
        let is_old = !kept.turns.is_empty();
        if !is_old && chat.thread(task).any(|it| !it.is_mine) {
            ask = format!("{}\n\n{ask}", story(chat, task, &messages));
        }
        add_words(&mut kept.turns, &ask, pictures);
        let is_new = kept.system.is_none() || kept.tools.is_none();
        let tools = kept.tools.unwrap_or_else(|| tools(is_old, kept.has_browser));
        let told = kept.system.unwrap_or_else(|| {
            let request = chat.message(task).map_or("", |it| it.text.as_str());
            let told = system(&self.setup, &kept.folder, task, &tools, request);
            if kept.notes.is_empty() { told } else { format!("{told}\n\n{}", kept.notes) }
        });
        if is_new {
            self.jobs.push((task.into(), Job::Keep(told.clone(), tools.clone())));
        }
        let (model, effort) = chat.picks(task);
        let talk = Talk::new(&self.setup, model, effort, told, tools);
        let mut run = Run::new(kept.turns, talk, self.setup.clone(), &kept.folder, kept.can_send);
        run.wake(now);
        work.run = Some(run);
    }

    /// The run of a task, to be told what came of what it asked for.
    pub fn run(&mut self, task: &str) -> Option<&mut Run> {
        self.work.get_mut(task)?.run.as_mut()
    }

    /// Does what the runs ask that is the chat's to do, and hands the rest to the host.
    fn settle(&mut self, chat: &mut Chat, now: i64) {
        for task in self.at_work().map(str::to_owned).collect::<Vec<_>>() {
            while let Some(work) = self.work.get_mut(&task) {
                if let Some(end) = work.end.take() {
                    self.jobs.push((task.clone(), Job::Do(Do::Over(end))));
                }
                let dos = work.run.as_mut().map(|it| std::mem::take(&mut it.dos)).unwrap_or_default();
                if dos.is_empty() {
                    break;
                }
                for it in dos {
                    self.settle_one(&task, it, chat, now);
                }
            }
        }
    }

    fn settle_one(&mut self, task: &str, it: Do, chat: &mut Chat, now: i64) {
        let Some(work) = self.work.get_mut(task) else { return };
        match it {
            Do::Doing(_) | Do::Said(_) if work.is_stopped => {}
            Do::Doing(doing) => {
                (work.doing, work.is_new) = (doing, true);
                if work.doing == "Thinking" && chat.state(task).doing == "Starting" || now >= work.said_at.saturating_add(self.doing_every) {
                    self.tell(task, chat, now);
                }
            }
            Do::Said(words) => {
                chat.write(Draft { text: &words, root: Some(task), is_its: true, progress: true, ..Draft::default() }, now);
            }
            Do::Hear => self.hear(task, chat, now),
            it => self.jobs.push((task.into(), Job::Do(it))),
        }
    }

    /// A task's turn is over, and all it had is closed. `end` is how, and `words` what the thread is told of it.
    pub fn over(&mut self, task: &str, end: &End, words: &str, chat: &mut Chat, now: i64) {
        let Some(work) = self.work.remove(task) else { return };
        let mut state = chat.state(task);
        if !work.is_yielded {
            state.cost += work.run.map_or(0.0, |it| it.cost);
            state.doing = String::new();
            let is_cut_short = !self.is_on && state.status == TaskStatus::Running;
            if is_cut_short {
                state.status = TaskStatus::Waiting;
            } else {
                chat.write(Draft { text: words, root: Some(task), is_its: true, ..Draft::default() }, now);
                state.status = match end {
                    _ if work.is_stopped || state.status == TaskStatus::Stopped => TaskStatus::Stopped,
                    // The person wrote after the last it was told.
                    End::Said(_) | End::AtBudget(_) | End::AtSteps(_) if !unheard(chat, task).is_empty() => TaskStatus::Waiting,
                    End::AtBudget(_) | End::AtSteps(_) => TaskStatus::Asking,
                    End::Said(answer) if asks(answer) => TaskStatus::Asking,
                    End::Said(_) => TaskStatus::Done,
                    _ => TaskStatus::Failed,
                };
            }
            chat.say(state, now);
        }
        self.look(chat, now);
    }
}

/// What the person wrote in a task that the model wasn't handed, the task itself first.
fn unheard<'a>(chat: &'a Chat, task: &'a str) -> Vec<&'a Message> {
    let heard = chat.state(task).heard;
    // An older version counted nothing. There it is what came after the last answer.
    let answered = chat.thread(task).rev().find(|it| !it.is_mine && !it.progress).map_or(i64::MIN, |it| it.at);
    let after = if heard > 0 { heard } else { answered };
    chat.message(task).into_iter().chain(chat.thread(task)).filter(|it| it.is_mine && it.at > after).collect()
}

fn card(it: &Message) -> Option<FileCard> {
    FileCard::from_json(&it.files.clone()?.into())
}

fn names(card: &FileCard) -> Vec<String> {
    card.files.iter().map(|it| it.get_text("n").unwrap_or_default()).collect()
}

/// A message as the model is told it: the words, and where the files are that came with them.
fn told(it: &Message, brought: &[Brought]) -> String {
    let Some(card) = card(it) else { return it.text.clone() };
    let mut brought = brought.iter();
    let file = |name: String| match brought.next() {
        Some(Brought { path: Some(path), shown }) => {
            format!("{name}, saved at {path}{}", if shown.is_some() { " (shown below)" } else { "" })
        }
        _ => format!("{name} (it could not be brought to this computer)"),
    };
    let files: Vec<_> = names(&card).into_iter().map(file).collect();
    let many = if files.len() == 1 { "a file".into() } else { format!("{} files", files.len()) };
    let sent = format!("The person sent {many} with this: {}.", files.join("; "));
    if units::trim(&it.text).is_empty() { sent } else { format!("{}\n\n{sent}", it.text) }
}

/// The thread so far, for a computer that goes on with a task that another began: the conversation is there.
fn story(chat: &Chat, task: &str, new: &[Message]) -> String {
    let words = |it: &Message| {
        let Some(card) = card(it) else { return it.text.clone() };
        let names = names(&card).join(", ");
        if units::trim(&it.text).is_empty() { format!("({names})") } else { format!("{} ({names})", it.text) }
    };
    let first = "This task was begun on another of the person's computers; its work there may be in a branch or worktree you can find. The \
                 thread so far:";
    let mut out = vec![first.to_owned()];
    let old = chat.message(task).into_iter().chain(chat.thread(task).filter(|it| new.iter().all(|new| new.id != it.id)));
    out.extend(old.map(|it| format!("{}: {}", if it.is_mine { "The person" } else { "You" }, words(it))));
    out.extend([String::new(), "Now the person says:".into()]);
    out.join("\n\n")
}

/// The name a file of the person's is kept by on this computer, where so many have it already.
pub fn kept_name(name: &str, others: usize) -> String {
    let clean: String = name.chars().map(|c| if "/\\:".contains(c) || c < ' ' { '_' } else { c }).collect();
    let clean = Some(clean.trim_start_matches('.')).filter(|it| !it.is_empty()).unwrap_or("file");
    let (stem, ending) = clean.rfind('.').filter(|at| *at > 0).map_or((clean, ""), |at| clean.split_at(at));
    if others == 0 { clean.into() } else { format!("{stem}-{}{ending}", others + 1) }
}

/// The name of a task's files on this computer, whatever is in the id it was given.
pub fn log_name(task: &str) -> String {
    let safe = |c: char| if c.is_ascii_alphanumeric() || "_-".contains(c) { c.to_string() } else { "_".repeat(c.len_utf16()) };
    task.chars().map(safe).collect()
}

#[cfg(test)]
mod tests {
    use super::super::dm::TaskWay;
    use super::super::shelf::Memory;
    use super::super::tests::chat;
    use super::super::turns::{blocks, is_type, shown, text};
    use super::super::*;
    use super::*;
    use crate::json;

    /// A computer with its chat, and the time it is there.
    struct Bench {
        chat: Chat,
        desk: Desk,
        now: i64,
    }

    impl Bench {
        fn with(setup: &Json) -> Self {
            let mut it = Self { chat: chat(), desk: Desk::new("desk", Setup::read(Assistant::Claude, setup)), now: 1_000_000 };
            it.desk.has_key = true;
            it.desk.start(&mut it.chat, it.now);
            it
        }
        fn new() -> Self {
            Self::with(&Json::Null)
        }
        fn write(&mut self, words: &str, root: Option<&str>) -> String {
            self.now += 10;
            let id = self.chat.write(Draft { text: words, root, ..Draft::default() }, self.now);
            self.desk.look(&mut self.chat, self.now);
            id
        }
        /// Lets so much time go by, with the desk woken when it asks to be.
        fn wait(&mut self, time: i64) {
            let end = self.now + time;
            while let Some(at) = self.desk.next(&self.chat, self.now).filter(|at| *at <= end) {
                self.now = at.max(self.now);
                self.desk.look(&mut self.chat, self.now);
            }
            self.now = end;
        }
        /// The jobs there are for a task.
        fn jobs(&mut self, task: &str) -> Vec<Job> {
            self.desk.jobs.extract_if(.., |it| it.0 == task).map(|it| it.1).collect()
        }
        /// Has a written task begun, and answers with what is asked of the service.
        fn begin(&mut self, task: &str, kept: Kept) -> Vec<Job> {
            self.wait(CLAIM);
            assert_eq!(self.jobs(task), [Job::Begin]);
            self.desk.begin(task, kept, &mut self.chat, self.now);
            self.jobs(task)
        }
        /// The service answers with these words and calls, and the host closes what is over.
        fn answer(&mut self, task: &str, words: &str, calls: &[Json]) -> Vec<Job> {
            let said = [text(words)].into_iter().filter(|_| !words.is_empty()).chain(calls.iter().cloned());
            let usage = json!({"input_tokens": 1000, "output_tokens": 1000});
            let body = json!({"content": said.collect::<Vec<_>>(), "stop_reason": "end_turn", "usage": usage}).to_string();
            let run = self.desk.run(task).unwrap();
            run.answered(200);
            run.read(body.as_bytes());
            run.ended(false, self.now);
            self.done(task)
        }
        fn done(&mut self, task: &str) -> Vec<Job> {
            self.desk.look(&mut self.chat, self.now);
            let jobs = self.jobs(task);
            if let Some(Job::Do(Do::Over(end))) = jobs.last() {
                let words = if let End::Said(it) = end { it.clone() } else { format!("{end:?}") };
                self.desk.over(task, end, &words, &mut self.chat, self.now);
            }
            jobs
        }
        fn status(&self, task: &str) -> TaskStatus {
            self.chat.status(task)
        }
        fn thread<'a>(&'a self, task: &'a str) -> Vec<&'a str> {
            self.chat.thread(task).map(|it| it.text.as_str()).collect()
        }
        fn hears(&mut self, body: &Json) {
            self.chat.heard(body, self.now);
            self.desk.look(&mut self.chat, self.now);
        }
    }

    fn call(command: &str) -> Json {
        json!({"type": "tool_use", "id": "1", "name": "bash", "input": json!({"command": command})})
    }
    /// The turns in the question that is among these jobs.
    fn asked(jobs: &[Job]) -> Vec<Json> {
        let ask = jobs.iter().find_map(|it| if let Job::Do(Do::Ask(it)) = it { Some(it) } else { None });
        Json::read(&ask.unwrap().body).unwrap().part("messages").rows().to_vec()
    }
    fn state(task: &str, status: &str, runner: &str, at: i64) -> Json {
        json!({"s": json!({"k": task, "s": status, "w": runner, "at": at})})
    }

    #[test]
    fn a_task_is_worked_on_and_answered_in_its_thread() {
        let mut it = Bench::new();
        let task = it.write("Do it", None);
        let jobs = it.begin(&task, Kept { folder: "/code".into(), notes: "Mind this.".into(), ..Kept::default() });
        assert!(matches!(&jobs[0], Job::Keep(told, tools) if told.contains("/code") && told.ends_with("\n\nMind this.") && tools.len() == 3));
        assert_eq!(asked(&jobs), [json!({"role": "user", "content": vec![text("Do it")]})]);
        let standing = it.chat.state(&task);
        assert_eq!((standing.status, standing.runner.as_str(), standing.heard), (TaskStatus::Running, "desk", it.chat.message(&task).unwrap().at));
        // What it says with its calls is posted as it goes, and is no answer.
        let jobs = it.answer(&task, "Looking.", &[call("ls")]);
        assert_eq!(jobs, [Job::Do(Do::Save), Job::Do(Do::Run("ls".into()))]);
        assert!(it.chat.thread(&task).all(|it| it.progress && !it.is_mine));
        it.desk.run(&task).unwrap().ran(0, "a");
        assert_eq!(asked(&it.done(&task)).len(), 3);
        it.answer(&task, "Done.", &[]);
        assert_eq!((it.status(&task), it.thread(&task)), (TaskStatus::Done, vec!["Looking.", "Done."]));
        assert_eq!(it.chat.listed(0).unread, 1);
        assert_eq!(it.chat.state(&task).cost, 0.048);
        assert_eq!(it.desk.at_work().count(), 0);
    }

    #[test]
    fn an_answer_to_its_question_goes_on_with_the_same_conversation() {
        let mut it = Bench::new();
        let task = it.write("Do it", None);
        let first = it.begin(&task, Kept::default());
        let Job::Keep(told, tools) = first[0].clone() else { panic!() };
        it.answer(&task, "Question: which one?", &[]);
        assert_eq!(it.status(&task), TaskStatus::Asking);
        it.write("The first", Some(&task));
        assert_eq!(it.status(&task), TaskStatus::Waiting);
        let mut turns = asked(&first);
        turns.push(json!({"role": "assistant", "content": vec![text("Question: which one?")]}));
        // Other settings since then change nothing of what it was told.
        it.desk.setup.push = false;
        let kept = Kept { turns: turns.clone(), system: Some(told), tools: Some(tools), ..Kept::default() };
        let next = it.begin(&task, kept);
        turns.push(json!({"role": "user", "content": vec![text("The first")]}));
        assert_eq!(asked(&next), turns);
        assert!(next.iter().all(|it| !matches!(it, Job::Keep(..))), "it is kept already");
        let body = |jobs: &[Job]| jobs.iter().find_map(|it| if let Job::Do(Do::Ask(it)) = it { Some(it.body.clone()) } else { None }).unwrap();
        let same = body(&first);
        let (start, _) = same.split_once("\"messages\":[").unwrap();
        assert!(body(&next).starts_with(start), "the service finds all it was told where it was");
    }

    #[test]
    fn what_the_person_writes_meanwhile_is_handed_over_once() {
        let mut it = Bench::new();
        let task = it.write("Do it", None);
        it.begin(&task, Kept::default());
        it.answer(&task, "", &[call("make")]);
        it.write("Wait", Some(&task));
        assert_eq!(it.jobs(&task), [Job::Do(Do::Interrupt)]);
        it.desk.look(&mut it.chat, it.now);
        assert_eq!(it.jobs(&task), []);
        it.desk.run(&task).unwrap().ran(143, "half");
        let turns = asked(&it.done(&task));
        let last = blocks(turns.last().unwrap());
        assert_eq!(last[0].get_text("content").unwrap(), "half\n(exit code 143)\n(Interrupted: the person wrote in the thread.)");
        assert_eq!(last[1], text("The person wrote in the thread while you worked:\n\nWait"));
        // Written while the last step was being answered: it is asked anew, with that.
        it.write("And this", Some(&task));
        let jobs = it.jobs(&task);
        assert_eq!(jobs[0], Job::Do(Do::LetGo));
        let turns = asked(&jobs);
        assert_eq!(blocks(turns.last().unwrap()).len(), 3);
        // Written just before it was over: the task isn't done, but waits.
        it.now += 10;
        let run = it.desk.run(&task).unwrap();
        run.answered(200);
        run.read(b"{\"content\":[{\"type\":\"text\",\"text\":\"Done.\"}]}");
        run.ended(false, it.now);
        it.chat.write(Draft { text: "One more", root: Some(&task), ..Draft::default() }, it.now);
        it.done(&task);
        assert_eq!(it.status(&task), TaskStatus::Waiting);
    }

    #[test]
    fn so_many_tasks_are_worked_on_at_once() {
        let mut it = Bench::with(&json!({"most": 2}));
        let tasks: Vec<_> = ["a", "b", "c"].iter().map(|words| it.write(words, None)).collect();
        it.wait(3 * CLAIM);
        assert_eq!(it.desk.at_work().count(), 2);
        assert_eq!(it.status(&tasks[2]), TaskStatus::Waiting);
        it.desk.begin(&tasks[0], Kept::default(), &mut it.chat, it.now);
        it.jobs(&tasks[0]);
        it.answer(&tasks[0], "Done.", &[]);
        it.wait(CLAIM);
        assert_eq!(it.status(&tasks[2]), TaskStatus::Running);
    }

    #[test]
    fn what_it_does_now_is_told_live_and_not_too_often() {
        let mut it = Bench::new();
        let task = it.write("Do it", None);
        it.begin(&task, Kept::default());
        it.chat.sends.clear();
        let told = |it: &mut Bench| {
            let said = std::mem::take(&mut it.chat.sends).into_iter().filter(|it| it.body.get("s").is_some());
            said.map(|it| (it.way, it.body.part("s").get_text("d").unwrap_or_default())).collect::<Vec<_>>()
        };
        it.answer(&task, "", &[call("one")]);
        it.desk.run(&task).unwrap().ran(0, "");
        it.done(&task);
        it.answer(&task, "", &[call("two")]);
        assert_eq!(told(&mut it), []);
        it.wait(DOING);
        assert_eq!(told(&mut it), [(TaskWay::Line, "Running two".into())], "the newest, once its turn comes");
        it.wait(BEAT);
        assert_eq!(told(&mut it), [(TaskWay::Line, "Running two".into())], "and again on a beat");
        assert!(it.chat.commit().iter().all(|it| !it.read::<String>().unwrap_or_default().contains("Running two")), "it is kept nowhere");
    }

    fn message(task: &str, at: i64) -> Json {
        json!({"m": json!({"i": task, "b": "me", "t": "Read my notes", "at": at})})
    }

    #[test]
    fn a_completed_task_arrives_with_its_status_first() {
        let mut it = Bench::new();
        let at = it.now - 10 * crate::time::MINUTE;
        it.hears(&state("notes", "done", "other", at + 1));
        it.wait(2 * CLAIM);
        it.hears(&message("notes", at));
        it.wait(2 * CLAIM);
        assert!(it.chat.message("notes").is_some());
        assert_eq!(it.status("notes"), TaskStatus::Done);
        assert!(it.jobs("notes").is_empty());
    }

    #[test]
    fn a_completed_task_arrives_with_its_message_first() {
        let mut it = Bench::new();
        let at = it.now - 10 * crate::time::MINUTE;
        it.hears(&message("notes", at));
        it.wait(2 * CLAIM);
        assert!(it.chat.message("notes").is_some());
        assert!(it.jobs("notes").is_empty());
        it.hears(&state("notes", "done", "other", at + 1));
        it.wait(2 * CLAIM);
        assert_eq!(it.status("notes"), TaskStatus::Done);
        assert!(it.jobs("notes").is_empty());
    }

    #[test]
    fn a_recent_task_can_begin_on_arrival() {
        let mut it = Bench::new();
        it.hears(&message("notes", it.now - crate::time::SECOND));
        it.wait(2 * CLAIM);
        assert_eq!(it.jobs("notes"), [Job::Begin]);
        assert_eq!(it.status("notes"), TaskStatus::Running);
    }

    #[test]
    fn a_waiting_task_can_begin_after_a_long_break() {
        for status_first in [true, false] {
            let mut it = Bench::new();
            let at = it.now - 10 * crate::time::MINUTE;
            let words = message("notes", at);
            let waiting = state("notes", "waiting", "", at);
            let (first, second) = if status_first { (&waiting, &words) } else { (&words, &waiting) };
            it.hears(first);
            it.wait(2 * CLAIM);
            assert!(it.jobs("notes").is_empty());
            it.hears(second);
            it.wait(2 * CLAIM);
            assert_eq!(it.jobs("notes"), [Job::Begin]);
            assert_eq!(it.status("notes"), TaskStatus::Running);
        }
    }

    #[test]
    fn a_task_is_worked_on_by_one_computer() {
        let mut it = Bench::new();
        // Another takes it before this one's time has come.
        let first = it.write("a", None);
        let at = it.chat.state(&first).at;
        it.hears(&state(&first, "running", "other", at + 1));
        it.wait(3 * CLAIM);
        assert_eq!((it.jobs(&first), it.status(&first)), (vec![], TaskStatus::Running));
        // It was taken, stopped and written in again meanwhile: every computer waits anew, so that one is the first.
        let again = it.write("a", None);
        let at = it.chat.state(&again).at;
        it.hears(&state(&again, "waiting", "", at + 1));
        it.now = it.desk.claims[&again].0;
        it.desk.look(&mut it.chat, it.now);
        assert_eq!((it.jobs(&again), it.desk.claims[&again].1), (vec![], at + 1));
        it.hears(&state(&again, "done", "other", at + 2));
        // Another has taken it as well: this one ends without a word.
        let second = it.write("b", None);
        it.begin(&second, Kept::default());
        it.hears(&state(&second, "running", "other", it.now + 5));
        assert_eq!(it.done(&second), [Job::Close, Job::Do(Do::LetGo), Job::Do(Do::Over(End::Stopped))]);
        assert_eq!((it.thread(&second), it.chat.state(&second).runner), (vec![], "other".into()));
        // Another device thinks it is gone, and has it wait: it says that it works on it still.
        let third = it.write("c", None);
        it.begin(&third, Kept::default());
        it.hears(&state(&third, "waiting", "", it.now + 5));
        assert_eq!((it.status(&third), it.chat.state(&third).runner), (TaskStatus::Running, "desk".into()));
        assert_eq!(it.desk.at_work().collect::<Vec<_>>(), [&third]);
    }

    #[test]
    fn clearing_a_chat_while_a_task_runs_drops_its_answer() {
        let mut it = Bench::new();
        let task = it.write("Do it", None);
        it.begin(&task, Kept::default());
        it.chat.clear();
        assert_eq!(it.done(&task), [Job::Close, Job::Do(Do::LetGo), Job::Do(Do::Over(End::Stopped))]);
        assert!(it.chat.messages().is_empty());
        assert!(it.chat.states.is_empty());
        assert_eq!(it.desk.at_work().count(), 0);
    }

    #[test]
    fn a_stopped_task_ends_at_once_and_a_reply_goes_on_with_it() {
        let mut it = Bench::new();
        let task = it.write("Do it", None);
        let mut turns = asked(&it.begin(&task, Kept::default()));
        it.answer(&task, "", &[call("make"), call("test")]);
        it.now += 5;
        it.chat.stop(&task, it.now);
        it.desk.look(&mut it.chat, it.now);
        assert_eq!(it.jobs(&task), [Job::Close, Job::Do(Do::Interrupt)]);
        it.desk.run(&task).unwrap().ran(130, "half");
        it.done(&task);
        assert_eq!(it.status(&task), TaskStatus::Stopped);
        assert_eq!(it.desk.at_work().count(), 0);
        // It was closed in the middle of a call, which is answered first.
        turns.push(json!({"role": "assistant", "content": vec![call("make")]}));
        it.write("Go on", Some(&task));
        let turns = asked(&it.begin(&task, Kept { turns, ..Kept::default() }));
        let last = blocks(turns.last().unwrap());
        assert!(is_type(&last[0], "tool_result") && last[1] == text("Go on"));
    }

    #[test]
    fn a_task_is_never_left_running_with_nobody_at_work_on_it() {
        let mut it = Bench::new();
        let task = it.write("Do it", None);
        it.begin(&task, Kept::default());
        it.desk.stop(&mut it.chat, it.now);
        assert_eq!(it.done(&task).last(), Some(&Job::Do(Do::Over(End::Stopped))));
        assert_eq!((it.status(&task), it.thread(&task)), (TaskStatus::Waiting, vec![]));
        assert_eq!(it.desk.next(&it.chat, it.now), None);
        // The app was gone in the middle of it.
        it.hears(&state(&task, "running", "desk", it.now + 5));
        it.desk.start(&mut it.chat, it.now);
        assert_eq!(it.status(&task), TaskStatus::Waiting);
        it.wait(CLAIM);
        assert_eq!(it.jobs(&task), [Job::Begin]);
        // One that fails is over too.
        it.desk.begin(&task, Kept::default(), &mut it.chat, it.now);
        it.jobs(&task);
        it.desk.run(&task).unwrap().answered(401);
        it.desk.run(&task).unwrap().ended(false, it.now);
        assert_eq!(it.done(&task), [Job::Do(Do::Over(End::KeyRefused))]);
        assert_eq!(it.status(&task), TaskStatus::Failed);
    }

    #[test]
    fn a_computer_without_a_key_leaves_a_task_to_one_that_has_one() {
        let mut it = Bench::new();
        it.desk.has_key = false;
        it.hears(&json!({"here": json!({"w": "other"})}));
        let task = it.write("Do it", None);
        it.wait(3 * CLAIM);
        assert_eq!((it.jobs(&task), it.status(&task)), (vec![], TaskStatus::Waiting));
        // No other is there any more: it is said what is missing.
        it.wait(80_000);
        assert_eq!(it.done(&task), [Job::Do(Do::Over(End::NoKey))]);
        assert_eq!(it.status(&task), TaskStatus::Failed);
    }

    #[test]
    fn a_computer_that_takes_no_tasks_takes_none_and_says_so() {
        let mut it = Bench::with(&json!({"run": false}));
        let task = it.write("Do it", None);
        it.wait(3 * CLAIM);
        assert_eq!((it.desk.at_work().count(), it.status(&task)), (0, TaskStatus::Waiting));
        assert_eq!(it.chat.ready(it.now), Vec::<&str>::new());
        it.desk.setup.runs_here = true;
        it.wait(READY);
        assert_eq!(it.chat.ready(it.now), ["desk"]);
    }

    #[test]
    fn a_task_is_worked_on_with_the_model_that_was_chosen_for_it() {
        let mut it = Bench::with(&json!({"model": "sonnet", "effort": "low"}));
        let model = |jobs: &[Job]| {
            let ask = jobs.iter().find_map(|it| if let Job::Do(Do::Ask(it)) = it { Json::read(&it.body) } else { None }).unwrap();
            (ask.get_text("model").unwrap(), ask.part("output_config").get_text("effort").unwrap())
        };
        let plain = it.write("Do it", None);
        assert_eq!(model(&it.begin(&plain, Kept::default())), ("claude-sonnet-5-5".into(), "low".into()));
        let chosen = it.chat.write(Draft { text: "This", model: "haiku", effort: "max", ..Draft::default() }, it.now);
        it.desk.look(&mut it.chat, it.now);
        assert_eq!(model(&it.begin(&chosen, Kept::default())), ("claude-haiku-5-5".into(), "max".into()));
    }

    #[test]
    fn files_go_to_the_model_with_where_they_are() {
        let mut it = Bench::new();
        let files = json!({"s": "ab".repeat(32), "a": ["a.png", "b.txt", "c.txt"].map(|name| json!({"n": name, "z": 5})).to_vec()});
        let task = it.chat.write(Draft { text: "See", files: Some(files.into_map()), ..Draft::default() }, it.now);
        it.desk.look(&mut it.chat, it.now);
        assert_eq!(it.begin(&task, Kept::default()), [Job::Bring(vec![task.clone()])]);
        let picture = shown("image", "image/png", b"x");
        let brought = [
            Brought { path: Some("/f/a.png".into()), shown: Some(picture.clone()) },
            Brought { path: Some("/f/b.txt".into()), shown: None },
            Brought::default(),
        ];
        it.desk.brought(&task, &[brought.to_vec()], &mut it.chat, it.now);
        let words = "See\n\nThe person sent 3 files with this: a.png, saved at /f/a.png (shown below); b.txt, saved at /f/b.txt; c.txt (it could not \
                     be brought to this computer).";
        assert_eq!(blocks(&asked(&it.jobs(&task))[0]), [text(words), picture]);
    }

    #[test]
    fn a_task_begun_on_another_computer_is_told_from_its_beginning() {
        let mut it = Bench::new();
        let task = it.write("Do it", None);
        it.now += 10;
        it.chat.write(Draft { text: "Half done", root: Some(&task), is_its: true, ..Draft::default() }, it.now);
        it.hears(&state(&task, "done", "other", it.now + 1));
        it.write("Go on", Some(&task));
        it.wait(CLAIM);
        let turns = asked(&it.begin(&task, Kept::default()));
        let words = blocks(&turns[0])[0].get_text("text").unwrap();
        assert!(words.ends_with("The thread so far:\n\nThe person: Do it\n\nYou: Half done\n\n\n\nNow the person says:\n\nGo on"), "{words}");
    }

    #[test]
    fn a_file_is_kept_under_a_name_that_leads_nowhere() {
        for (name, others, kept) in [
            ("a.txt", 0, "a.txt"),
            ("a.txt", 2, "a-3.txt"),
            ("../../a", 0, "_.._a"),
            ("...", 1, "file-2"),
            ("a\\b:c\n", 0, "a_b_c_"),
            ("noending", 1, "noending-2"),
        ] {
            assert_eq!(kept_name(name, others), kept);
        }
        assert_eq!(log_name("a/../é\u{1f600}-_1"), "a_____ __-_1".replace(' ', ""));
    }

    #[test]
    fn a_chat_with_a_local_model_never_leaves_the_computer() {
        let mut it = Chat::new(Assistant::Local, Box::new(Memory::from("local", &[]).unwrap()));
        let task = it.write(Draft { text: "Hi", ..Draft::default() }, 5);
        it.say(it.state(&task), 6);
        it.say_live(it.state(&task), 7);
        it.put_away(&task, true, 8);
        it.set_here(Some("desk"));
        it.ask();
        it.heard(&json!({"ask": 1}), 9);
        it.retry();
        assert!(it.sends.is_empty() && it.owed() == 0);
    }
}
