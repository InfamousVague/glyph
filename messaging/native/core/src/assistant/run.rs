//! A model at work on a task: it is asked, the tools it calls are run, and it is told what they brought, until it has
//! nothing more to do, or something ends it. The asking and the running are the host's: what it is to do stands in
//! [`Run::dos`], in order, and what came of it is told by [`Run::answered`], [`Run::used`] and the others.
//!
//! The person may write in the thread meanwhile. Then the step under way is cut short ([`Run::poke`]), so that their words
//! are read now and not after a long build.
use super::Assistant;
use super::browser;
use super::setup::Setup;
use super::talk::{Answer, Ask, Problem, Stop, Talk, Turn};
use super::tools::{BASH, EDITOR, SEND_FILES, doing, files_to_send, has_browser, is_restart, output};
use super::turns::{add_to_last, blocks, drop_empty, is_type, leave_out_pictures, result, text, user};
use crate::json;
use crate::json::Json;
use crate::text::units;
use std::collections::VecDeque;

/// The most questions of one turn of a task, whatever they cost.
pub(super) const ROUNDS: u32 = 250;
/// How often in a row a service may not be reached before the task is given up.
const TRIES: u32 = 8;

const WROTE: &str = "The person wrote in the thread:\n\n";
const NOT_IN_TIME: &str = "Not run: the person wrote in the thread first.";
const CUT_OFF: &str = "Not run: your reply was cut off at the length limit, and this call may not be whole. Make it again.";

/// Something the host is to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Ask the service, and tell what comes back.
    Ask(Ask),
    /// Let go of the question that is out.
    LetGo,
    /// Keep the conversation as it stands.
    Save,
    /// What it does now, in a few words, for the devices that show it.
    Doing(String),
    /// Its word on how it is going, for the thread.
    Said(String),
    /// Run a command in the task's shell, or start the shell anew.
    Run(String),
    Restart,
    /// Stop the command that runs, and all it started, but not the shell. What it said until then is its answer.
    Interrupt,
    /// Have the editor do this ([`super::editor::edit`]).
    Edit(Json),
    /// Do this in the task's browser.
    Browse(String, Json),
    /// Put these files in the thread, with a few words. Where one of them isn't there, none goes.
    SendFiles(Vec<String>, String),
    /// Tell what the person wrote since, which may be nothing.
    Hear,
    Over(End),
}

/// How a turn of a task ended.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// With this answer, which may be empty.
    Said(String),
    Stopped,
    /// At the most one answer may cost, or the most steps, after it had said this.
    AtBudget(String),
    AtSteps(String),
    Declined,
    /// There is no key on this computer, or it is one of the other service's.
    NoKey,
    WrongKey,
    KeyRefused,
    NoCredit,
    Unreached,
    Unreadable,
    /// The service refused with this status, and said why.
    Refused(u16, String),
}

pub struct Run {
    /// The conversation. It only grows.
    pub turns: Vec<Json>,
    talk: Talk,
    setup: Setup,
    folder: String,
    can_send: bool,
    pub(super) rounds: u32,
    pub(super) tries: u32,
    /// US dollars it cost so far.
    pub cost: f64,
    pub dos: Vec<Do>,
    state: State,
    round: u32,
    /// The last it said that isn't in the thread.
    last: String,
    /// How often in a row the service was not reached.
    lost: u32,
    /// The person wrote something that it wasn't told.
    is_poked: bool,
    is_stopped: bool,
}

enum State {
    Asking(Option<Answer>),
    /// Asks again then. The person's words end the wait, where the service wasn't reached.
    Waiting(i64, bool),
    Using(Calls),
    /// Waits for what the person wrote, to go in after these results, or after these words.
    Hearing(Vec<Json>, &'static str),
    Over,
}

/// The calls of one turn of the model's, done one after another.
#[derive(Default)]
struct Calls {
    left: VecDeque<Json>,
    results: Vec<Json>,
    /// The person wrote meanwhile: no more of them is begun.
    is_cut: bool,
    /// One of the browser's failed, and those after it stand on it.
    has_failed: bool,
    is_too_long: bool,
    /// The one that is being done was interrupted.
    is_interrupted: bool,
}

impl Calls {
    /// Has the command stopped that runs, if one does.
    fn interrupt(&mut self) -> Option<Do> {
        let runs = self.left.front().is_some_and(is_command) && !std::mem::replace(&mut self.is_interrupted, true);
        runs.then_some(Do::Interrupt)
    }
}

impl Run {
    /// A turn of a task, whose conversation ends with the person's words.
    pub fn new(turns: Vec<Json>, talk: Talk, setup: Setup, folder: &str, can_send: bool) -> Self {
        Self {
            turns,
            talk,
            setup,
            folder: folder.into(),
            can_send,
            rounds: ROUNDS,
            tries: TRIES,
            cost: 0.0,
            dos: Vec::new(),
            state: State::Waiting(i64::MIN, false),
            round: 0,
            last: String::new(),
            lost: 0,
            is_poked: false,
            is_stopped: false,
        }
    }

    // What the host tells it.

    /// It may begin, or a time it waited for has come.
    pub fn wake(&mut self, now: i64) {
        if let State::Waiting(until, is_lost) = self.state
            && until <= now
        {
            if is_lost { self.hear(Vec::new(), WROTE) } else { self.ask() }
        }
    }
    /// When to be woken.
    pub fn next(&self) -> Option<i64> {
        if let State::Waiting(until, _) = self.state { Some(until) } else { None }
    }

    /// The service answers, with this status.
    pub fn answered(&mut self, status: u16) {
        if let State::Asking(answer) = &mut self.state {
            *answer = Some(Answer::new(self.talk.assistant, status));
        }
    }
    /// More of its answer came.
    pub fn read(&mut self, bytes: &[u8]) {
        if let State::Asking(Some(answer)) = &mut self.state {
            answer.read(bytes);
        }
    }
    /// What it says so far, while it says it.
    pub fn saying(&self) -> &str {
        if let State::Asking(Some(answer)) = &self.state { answer.said() } else { "" }
    }
    /// The answer is at its end, or, where it was `lost`, the service was not reached or the connection broke.
    pub fn ended(&mut self, lost: bool, now: i64) {
        let State::Asking(answer) = &mut self.state else { return };
        let Some(answer) = answer.take() else { return self.failed(Problem::Lost, now) };
        let so_far = answer.so_far();
        match answer.end() {
            Ok(turn) => self.turn(turn),
            Err(problem) => {
                self.cost += self.talk.cost(&so_far);
                self.failed(if lost { Problem::Lost } else { problem }, now);
            }
        }
    }

    /// A test may shorten the retry wait.
    pub fn retry_after(&mut self, now: i64, delay: i64) {
        if let State::Waiting(until, true) = &mut self.state {
            *until = now.saturating_add(delay.max(0));
        }
    }

    /// What a tool brought: words, or blocks.
    pub fn used(&mut self, content: Json, is_error: bool) {
        let State::Using(calls) = &mut self.state else { return };
        let Some(call) = calls.left.pop_front() else { return };
        calls.has_failed |= is_error && is_browsers(&call);
        let mut content = content;
        let is_interrupted = std::mem::take(&mut calls.is_interrupted) && !self.is_stopped;
        if is_interrupted {
            const NOTE: &str = "(Interrupted: the person wrote in the thread.)";
            content = match content {
                Json::List(all) => Json::List(all.into_iter().chain([text(NOTE)]).collect()),
                it => format!("{}\n{NOTE}", it.text().unwrap_or_default()).into(),
            };
        }
        calls.results.push(result(&call, content, is_error || is_interrupted));
        self.go_on();
    }
    /// What a command brought.
    pub fn ran(&mut self, code: i64, out: &str) {
        self.used(output(code, out).into(), false);
    }

    /// The shell may already have finished when the instruction to interrupt it arrives.
    /// The remaining calls still give way to the person's words.
    pub(super) fn shell_result(&mut self, code: i64, out: &str, interrupted: bool) {
        if let State::Using(calls) = &mut self.state {
            calls.is_interrupted &= interrupted;
        }
        self.ran(code, out);
    }
    pub fn restarted(&mut self) {
        self.used("The shell was restarted.".into(), false);
    }

    /// The person wrote in the thread.
    pub fn poke(&mut self) {
        self.is_poked = true;
        match &mut self.state {
            State::Asking(answer) => {
                if let Some(answer) = answer.take() {
                    self.cost += self.talk.cost(&answer.so_far());
                }
                self.dos.push(Do::LetGo);
                let words = "The person wrote in the thread, and your step was cut short so you read it now:\n\n";
                self.hear(Vec::new(), words);
            }
            State::Waiting(_, true) => self.hear(Vec::new(), WROTE),
            State::Using(calls) => {
                calls.is_cut = true;
                self.dos.extend(calls.interrupt());
            }
            _ => {}
        }
    }

    /// What the person wrote since it was last told, and the pictures they sent with that.
    pub fn told(&mut self, words: &[String], pictures: Vec<Json>) {
        let State::Hearing(results, before) = &mut self.state else { return };
        let mut results = std::mem::take(results);
        let is_new = !words.is_empty() || !pictures.is_empty();
        let words = format!("{before}{}", words.join("\n\n"));
        if !results.is_empty() {
            results.extend(is_new.then(|| text(&words)));
            results.extend(pictures);
            self.turns.push(user(results));
        } else if is_new {
            add_to_last(&mut self.turns, &words, pictures);
        } else {
            return self.ask();
        }
        self.dos.push(Do::Save);
        self.ask();
    }

    /// It is to end. A tool that is at work ends first.
    pub fn stop(&mut self) {
        self.is_stopped = true;
        match &mut self.state {
            State::Using(calls) => self.dos.extend(calls.interrupt()),
            State::Over => {}
            State::Asking(_) => {
                self.dos.push(Do::LetGo);
                self.over(End::Stopped);
            }
            _ => self.over(End::Stopped),
        }
    }

    // How it goes on.

    fn over(&mut self, end: End) {
        self.state = State::Over;
        self.dos.push(Do::Over(end));
    }

    fn over_saying(&mut self, end: fn(String) -> End) {
        let last = std::mem::take(&mut self.last);
        self.over(end(last));
    }

    fn hear(&mut self, results: Vec<Json>, before: &'static str) {
        self.is_poked = false;
        self.state = State::Hearing(results, before);
        self.dos.push(Do::Hear);
    }

    fn ask(&mut self) {
        if self.is_stopped {
            return self.over(End::Stopped);
        }
        if self.round >= self.rounds {
            return self.over_saying(End::AtSteps);
        }
        if self.cost >= self.setup.budget {
            return self.over_saying(End::AtBudget);
        }
        if self.is_poked {
            return self.hear(Vec::new(), WROTE);
        }
        self.round += 1;
        for changed in [leave_out_pictures(&mut self.turns), drop_empty(&mut self.turns)] {
            self.dos.extend(changed.then_some(Do::Save));
        }
        self.dos.push(Do::Doing("Thinking".into()));
        self.dos.push(Do::Ask(self.talk.ask(&self.turns)));
        self.state = State::Asking(None);
    }

    fn failed(&mut self, problem: Problem, now: i64) {
        let wait = |seconds: u32| now.saturating_add(i64::from(seconds.min(60)) * 1000);
        if problem != Problem::Lost {
            self.lost = 0;
        }
        match problem {
            Problem::Lost => {
                self.lost += 1;
                if self.lost >= self.tries {
                    return self.over(End::Unreached);
                }
                let company = if self.talk.assistant == Assistant::Codex { "OpenAI" } else { "Anthropic" };
                self.dos.push(Do::Doing(format!("Reconnecting to {company}")));
                self.state = State::Waiting(wait(5 << (self.lost - 1).min(4)), true);
            }
            Problem::Busy if self.round < self.rounds => self.state = State::Waiting(wait(5 * self.round), false),
            Problem::Busy => self.over(End::Unreached),
            // It goes without, where it never had one in this conversation.
            Problem::NoBrowser if has_browser(&self.talk.tools) && !self.has_browsed() => {
                self.talk.tools.retain(|it| !is_type(it, browser::TOOLSET));
                self.ask();
            }
            Problem::NoBrowser => self.over(End::Refused(400, String::new())),
            Problem::KeyRefused => self.over(End::KeyRefused),
            Problem::NoCredit => self.over(End::NoCredit),
            Problem::Unreadable => self.over(End::Unreadable),
            Problem::Refused(status, why) => self.over(End::Refused(status, why)),
        }
    }

    fn has_browsed(&self) -> bool {
        self.turns.iter().flat_map(blocks).any(is_browsers)
    }

    /// The model answered.
    fn turn(&mut self, turn: Turn) {
        self.lost = 0;
        self.cost += self.talk.cost(&turn);
        let (said, calls) = (turn.words(), turn.calls().cloned().collect::<VecDeque<_>>());
        self.turns.push(json!({"role": "assistant", "content": turn.content}));
        self.dos.push(Do::Save);
        if turn.stop == Stop::Declined {
            return self.over(End::Declined);
        }
        if !said.is_empty() {
            self.last = said;
            // Words with its calls are how it is going, and are said now.
            if !calls.is_empty() {
                self.dos.push(Do::Said(std::mem::take(&mut self.last)));
            }
        }
        let is_too_long = turn.stop == Stop::TooLong;
        if !calls.is_empty() {
            self.state = State::Using(Calls { left: calls, is_too_long, is_cut: self.is_poked, ..Calls::default() });
            return self.go_on();
        }
        if !is_too_long {
            return self.over_saying(End::Said);
        }
        let more = "Your last reply was cut off at the length limit. Carry on from where it stopped.";
        self.turns.push(json!({"role": "user", "content": more}));
        self.dos.push(Do::Save);
        self.ask();
    }

    /// Has the next call done, or tells the model what all of them brought.
    fn go_on(&mut self) {
        while let State::Using(calls) = &mut self.state {
            let Some(call) = calls.left.front().cloned() else {
                let results = std::mem::take(&mut calls.results);
                if self.is_stopped {
                    self.turns.push(user(results));
                    self.dos.push(Do::Save);
                    return self.over(End::Stopped);
                }
                return self.hear(results, "The person wrote in the thread while you worked:\n\n");
            };
            let input = call.get("input").cloned().unwrap_or(Json::Null);
            let name = call.get_text("name").unwrap_or_default();
            self.dos.push(Do::Doing(doing(&name, &input, is_browsers(&call))));
            let is_codex = self.talk.assistant == Assistant::Codex;
            let no = if self.is_stopped {
                Some("Stopped by the person.".into())
            } else if calls.is_too_long {
                Some(CUT_OFF.into())
            } else if is_codex && self.cost >= self.setup.budget {
                Some("Not run. This reply reached its spending limit.".into())
            } else if calls.is_cut {
                Some(NOT_IN_TIME.into())
            } else if is_browsers(&call) && calls.has_failed {
                Some("Not executed: an earlier action in this turn failed.".into())
            } else {
                match self.begin(&name, input, is_browsers(&call)) {
                    Ok(it) => return self.dos.push(it),
                    Err(no) => Some(no),
                }
            };
            if let (State::Using(calls), Some(no)) = (&mut self.state, no) {
                calls.left.pop_front();
                calls.results.push(result(&call, no, true));
            }
        }
    }

    /// What the host does for a call, or what the model is told instead.
    fn begin(&self, name: &str, input: Json, in_browser: bool) -> Result<Do, String> {
        let of = |key| input.get_text(key).unwrap_or_default();
        match name {
            _ if in_browser && browser::MEMBERS.contains(&name) => Ok(Do::Browse(name.into(), input)),
            _ if in_browser => Err(format!("Error: {name} is not enabled in this environment.")),
            BASH if is_restart(&input) => Ok(Do::Restart),
            BASH if units::trim(&of("command")).is_empty() => Err("No command was given.".into()),
            BASH => match self.setup.refusal(&of("command")) {
                Some(no) => Err(no),
                None => Ok(Do::Run(of("command"))),
            },
            EDITOR => Ok(Do::Edit(input)),
            SEND_FILES if !self.can_send => Err("Files can't be sent to the thread from here.".into()),
            SEND_FILES => Ok(Do::SendFiles(files_to_send(&input, &self.folder)?, units::trim(&of("caption")).into())),
            _ => Err(format!("There is no tool called {name} here.")),
        }
    }
}

fn is_browsers(it: &Json) -> bool {
    it.get_str("toolset_name") == Some(browser::NAME)
}

/// Whether a call runs a command in the shell.
fn is_command(call: &Json) -> bool {
    call.get_str("name") == Some(BASH) && !is_browsers(call) && !call.get("input").is_some_and(is_restart)
}
