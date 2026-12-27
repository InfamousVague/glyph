//! A model that runs on this computer, in Ollama. It is asked over the loopback address alone and only answers with words:
//! it has no tools, no files and no key. The models are those of a list, and none that Ollama would pass on to a server is
//! ever asked.
use super::desk::BEAT;
use super::dm::{Chat, Draft, TaskStatus};
use super::talk::Lines;
use super::told::{is_about_uplink, uplink_guide};
use crate::json;
use crate::json::Json;
use crate::text::units;

/// The models there are to choose, by their names in Ollama's own library.
pub const MODELS: [&str; 15] = [
    "qwen3:0.6b",
    "gemma3:1b",
    "deepseek-r1:1.5b",
    "llama3.2:3b",
    "qwen3.5:4b",
    "qwen3.5:9b",
    "deepseek-r1:14b",
    "gpt-oss:20b",
    "qwen3.5:27b",
    "qwen3-coder:30b",
    "glm-4.7-flash:latest",
    "qwen3.5:35b",
    "deepseek-r1:70b",
    "qwen3.5:122b",
    "deepseek-r1:671b",
];

/// The one that sums up a chat.
const SUMMARY: &str = "qwen3.5:27b";
/// The words a model has room for where the guide to Uplink goes with the question.
const ROOM_WITH_GUIDE: i64 = 8192;

/// Why there is no answer.
#[derive(Clone, Debug, PartialEq)]
pub enum LocalProblem {
    /// The model isn't one of the list, or isn't on this computer.
    NotInstalled,
    /// Ollama would ask a server for it.
    IsElsewhere,
    /// Ollama's own words on what is wrong, or the status it gave.
    Refused(String),
    /// What came makes no sense, or ended before the answer did.
    Unreadable,
}

/// A question to a model, which begins with whether it is on this computer, and stays there.
pub struct Question {
    tag: String,
    pub(super) chat: String,
    step: Step,
    lines: Lines,
    said: String,
    answer: Option<Result<String, LocalProblem>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Installed,
    Shown,
    Asked,
}

impl Question {
    /// For the turns of a conversation, each `user`, `assistant` or `system` and its words. `is_known`: it was seen a moment
    /// ago that the model is here.
    pub fn new(tag: &str, turns: &[(&str, &str)], room: Option<i64>, is_known: bool) -> Result<Self, LocalProblem> {
        Self::with(tag, turns, room.map(|room| json!({"num_ctx": room}).into_map()), false, is_known)
    }

    /// To sum something up, in few words.
    pub fn summary(system: &str, words: &str, threads: Option<i64>, is_known: bool) -> Result<Self, LocalProblem> {
        let mut options = json!({"num_ctx": 2048, "num_predict": 160, "temperature": 0}).into_map();
        if let Some(threads) = threads {
            options.set("num_thread", threads);
            options.set("num_batch", 256);
        }
        Self::with(SUMMARY, &[("system", system), ("user", words)], Some(options), true, is_known)
    }

    fn with(tag: &str, turns: &[(&str, &str)], options: Option<json::Map>, is_summary: bool, is_known: bool) -> Result<Self, LocalProblem> {
        if !MODELS.contains(&tag) {
            return Err(LocalProblem::NotInstalled);
        }
        let turns: Vec<_> = turns.iter().map(|(role, words)| json!({"role": *role, "content": *words})).collect();
        let mut chat = json!({"model": tag, "messages": turns, "stream": true}).into_map();
        if is_summary {
            chat.set("think", false);
            chat.set("keep_alive", "3m");
        }
        if let Some(options) = options {
            chat.set("options", options);
        }
        let step = if is_known { Step::Asked } else { Step::Installed };
        let chat = Json::Map(chat).to_string();
        Ok(Self { tag: tag.into(), chat, step, lines: Lines::default(), said: String::new(), answer: None })
    }

    /// What to ask of Ollama now, on this computer alone: the path, and what to post there, if anything.
    pub fn ask(&self) -> (&'static str, Option<String>) {
        match self.step {
            Step::Installed => ("/api/tags", None),
            Step::Shown => ("/api/show", Some(json!({"model": self.tag.as_str()}).to_string())),
            Step::Asked => ("/api/chat", Some(self.chat.clone())),
        }
    }

    /// Some of what it answers, with this status.
    pub fn read(&mut self, status: u16, bytes: &[u8]) {
        match self.lines.read(bytes) {
            Some(lines) => lines.iter().for_each(|line| self.line(status, line)),
            None => self.done(Err(LocalProblem::Unreadable)),
        }
    }

    /// It has answered. None where the next is to be asked ([`Self::ask`]).
    pub fn end(&mut self, status: u16) -> Option<Result<String, LocalProblem>> {
        let step = self.step;
        let last = std::mem::take(&mut self.lines).end();
        self.line(status, last.as_deref().unwrap_or("?"));
        if status != 200 {
            self.done(Err(LocalProblem::Refused(format!("HTTP {status}"))));
        }
        if self.step == step {
            self.done(Err(LocalProblem::Unreadable));
        }
        self.answer.clone()
    }

    /// What it said so far.
    pub fn said(&self) -> &str {
        &self.said
    }
    /// Whether there is an answer, so that no more need be read.
    pub fn is_done(&self) -> bool {
        self.answer.is_some()
    }

    fn done(&mut self, answer: Result<String, LocalProblem>) {
        self.answer.get_or_insert(answer);
    }

    fn line(&mut self, status: u16, line: &str) {
        if units::trim(line).is_empty() || self.is_done() {
            return;
        }
        let Some(it) = Json::read(line).filter(|it| it.map().is_some()) else { return self.done(Err(LocalProblem::Unreadable)) };
        if let Some(error) = it.get("error").filter(|it| !it.is_null()) {
            let words = error.text().unwrap_or_default();
            return self.done(Err(LocalProblem::Refused(units::cut(&words, 300).into())));
        }
        if status != 200 {
            return self.done(Err(LocalProblem::Refused(format!("HTTP {status}"))));
        }
        match self.step {
            Step::Installed if installed(&it).contains(&self.tag) => self.step = Step::Shown,
            Step::Installed => self.done(Err(LocalProblem::NotInstalled)),
            Step::Shown if is_here(&it) => self.step = Step::Asked,
            Step::Shown => self.done(Err(LocalProblem::IsElsewhere)),
            Step::Asked => {
                let Some((words, done)) = token(&it) else { return self.done(Err(LocalProblem::Unreadable)) };
                self.said.push_str(&words);
                let said = units::trim(&self.said);
                if done && !said.is_empty() {
                    let said = said.to_owned();
                    self.done(Ok(said));
                }
            }
        }
    }
}

/// The words in one streamed line.
pub(super) fn token(it: &Json) -> Option<(String, bool)> {
    it.map()?;
    let message = it.get("message").filter(|it| !it.is_null());
    if message.is_some_and(|it| it.map().is_none()) {
        return None;
    }
    let words = message.and_then(|it| it.get_text("content")).unwrap_or_default();
    Some((words, it.get("done") == Some(&Json::Bool(true))))
}

/// Whether Ollama runs it itself, and doesn't pass it on.
pub(super) fn is_here(model: &Json) -> bool {
    ["remote_host", "remote_model"].iter().all(|key| model.get(key).is_none_or(Json::is_null))
}

/// The models on this computer, out of the list Ollama gives.
pub fn installed(tags: &Json) -> Vec<String> {
    let all = tags.get("models").and_then(Json::list).unwrap_or_default();
    all.iter().filter(|it| is_here(it)).filter_map(|it| it.get_text("name")).collect()
}

/// How far a download is: a hundred parts of it, or none where that isn't known; or that it is over.
#[derive(Debug, PartialEq)]
pub enum Pulled {
    Part(Option<u8>),
    All,
    Failed,
}

pub fn pulled(line: &str) -> Pulled {
    let it = Json::read(line).unwrap_or(Json::Null);
    if it.map().is_none() || it.get("error").is_some_and(|it| !it.is_null()) {
        return Pulled::Failed;
    }
    if it.get_str("status") == Some("success") {
        return Pulled::All;
    }
    let of = |key| it.get(key).and_then(Json::real).filter(|it| *it >= 0.0);
    let part = of("completed").zip(of("total").filter(|it| *it > 0.0)).map(|(done, total)| (100.0 * done / total).min(100.0) as u8);
    Pulled::Part(part)
}

/// Takes the tasks of the chat with a local model, one at a time: a second one would push a large model out of memory while
/// it answers.
#[derive(Default)]
pub struct LocalDesk {
    is_on: bool,
    /// The task it works on, how many turns the question had, and when it says so again.
    at_work: Option<(String, usize, i64)>,
}

/// What the host is to do.
pub enum LocalJob {
    Ask(Result<Question, LocalProblem>),
    /// Let go of the question that is out, and tell [`LocalDesk::over`].
    LetGo,
}

impl LocalDesk {
    pub fn start(&mut self, chat: &mut Chat, now: i64) -> Option<LocalJob> {
        self.is_on = true;
        let left: Vec<_> = chat.tasks().map(|it| it.id.clone()).filter(|it| chat.status(it) == TaskStatus::Running).collect();
        left.iter().for_each(|task| set(chat, task, TaskStatus::Waiting, "", now));
        self.look(chat, now)
    }

    pub fn stop(&mut self, chat: &mut Chat, now: i64) {
        self.is_on = false;
        if let Some((task, ..)) = self.at_work.take() {
            set(chat, &task, TaskStatus::Stopped, "", now);
        }
    }

    /// Called whenever the chat changed, and at [`Self::next`].
    pub fn look(&mut self, chat: &mut Chat, now: i64) -> Option<LocalJob> {
        if let Some((task, _, beat)) = &mut self.at_work {
            if chat.status(task) != TaskStatus::Running {
                return Some(LocalJob::LetGo);
            }
            if *beat <= now {
                *beat = now.saturating_add(BEAT);
                chat.say_live(chat.state(task), now);
            }
            return None;
        }
        let root = chat.tasks().find(|it| chat.status(&it.id) == TaskStatus::Waiting).filter(|_| self.is_on)?.clone();
        let tag = chat.picks(&root.id).0.to_owned();
        set(chat, &root.id, TaskStatus::Running, &tag, now);
        let guide = is_about_uplink(&root.text).then(|| uplink_guide(false, false));
        let thread: Vec<_> = [&root].into_iter().chain(answered(chat, &root.id)).collect();
        let turns = thread.iter().map(|it| (if it.is_mine { "user" } else { "assistant" }, it.text.as_str()));
        let turns: Vec<_> = guide.iter().map(|it| ("system", it.as_str())).chain(turns).collect();
        let room = guide.is_some().then_some(ROOM_WITH_GUIDE);
        self.at_work = Some((root.id.clone(), thread.len(), now.saturating_add(BEAT)));
        Some(LocalJob::Ask(Question::new(&tag, &turns, room, false)))
    }
    pub fn next(&self) -> Option<i64> {
        self.at_work.as_ref().map(|it| it.2)
    }

    /// The model answered, or `failed`, with these words for the thread.
    pub fn over(&mut self, words: &str, failed: bool, chat: &mut Chat, now: i64) -> Option<LocalJob> {
        let (task, turns, _) = self.at_work.take()?;
        if self.is_on && chat.status(&task) == TaskStatus::Running {
            // The person wrote more meanwhile: it is asked anew, with that.
            let is_late = answered(chat, &task).count() >= turns;
            if !is_late {
                // A failure is no part of the conversation.
                chat.write(Draft { text: words, root: Some(&task), is_its: true, progress: failed, ..Draft::default() }, now);
            }
            let status = if failed { TaskStatus::Failed } else { TaskStatus::Done };
            set(chat, &task, if is_late { TaskStatus::Waiting } else { status }, "", now);
        }
        self.look(chat, now)
    }
}

/// What was said in a task that is part of its conversation.
fn answered<'a>(chat: &'a Chat, task: &'a str) -> impl Iterator<Item = &'a super::dm::Message> {
    chat.thread(task).filter(|it| !it.progress)
}

fn set(chat: &mut Chat, task: &str, status: TaskStatus, doing: &str, now: i64) {
    let mut state = chat.state(task);
    (state.status, state.doing) = (status, doing.into());
    chat.say(state, now);
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Dice, chat, recorded};
    use super::*;

    const TAGS: &str = r#"{"models":[{"name":"qwen3:0.6b"},{"name":"qwen3.5:27b"},{"name":"gemma3:1b","remote_host":"x"}]}"#;

    /// Asks an Ollama that has these models, and writes down what it was asked.
    fn ask(mut it: Question, status: u16, answer: &str, asked: &mut Vec<Json>) -> Result<String, LocalProblem> {
        loop {
            let (path, body) = it.ask();
            asked.push(vec![path, body.as_deref().unwrap_or_default()].into());
            let (status, answer) = match path {
                "/api/tags" => (200, TAGS),
                "/api/show" => (200, r#"{"details":{}}"#),
                _ => (status, answer),
            };
            answer.as_bytes().chunks(5).for_each(|bytes| it.read(status, bytes));
            if let Some(end) = it.end(status) {
                return end;
            }
        }
    }

    #[test]
    fn a_local_model_is_asked_and_answers_as_it_did() {
        for row in recorded("local").rows() {
            let question = Question::new("qwen3:0.6b", &[("user", "Hi")], None, false).unwrap();
            let mut asked = Vec::new();
            let got = ask(question, u16::try_from(row.nth(0).int().unwrap()).unwrap(), row.word_at(1), &mut asked);
            assert_eq!(got.ok().as_deref(), row.nth(2).str(), "{row}");
            assert_eq!(asked, row.nth(3).rows());
        }
        let mut asked = Vec::new();
        for question in [
            Question::summary("S", "U", Some(4), false),
            Question::summary("S", "U", None, false),
            Question::new("qwen3:0.6b", &[("user", "Hi")], Some(8192), false),
        ] {
            assert!(ask(question.unwrap(), 200, "", &mut asked).is_err());
        }
        assert_eq!(asked, recorded("local asks").rows()[..asked.len()]);
        assert_eq!(Json::from(MODELS.to_vec()), recorded("local tags"));
        assert_eq!(Json::from(installed(&Json::read(TAGS).unwrap())), recorded("local installed"));
    }

    #[test]
    fn a_model_that_is_not_on_this_computer_is_never_asked() {
        let of = |tag| Question::new(tag, &[("user", "Hi")], None, false).and_then(|it| ask(it, 200, "", &mut Vec::new()));
        assert_eq!(of("someones:latest"), Err(LocalProblem::NotInstalled));
        assert_eq!(of("gemma3:1b"), Err(LocalProblem::NotInstalled));
        let mut it = Question::new("qwen3:0.6b", &[], None, false).unwrap();
        it.read(200, TAGS.as_bytes());
        assert_eq!(it.end(200), None);
        it.read(200, br#"{"remote_model":"qwen3"}"#);
        assert_eq!(it.end(200), Some(Err(LocalProblem::IsElsewhere)));
    }

    #[test]
    fn whatever_it_answers_nothing_breaks() {
        let mut dice = Dice(3);
        let words = ["models", "name", "qwen3:0.6b", "message", "content", "done", "error", "status", "completed", "total", "remote_host"];
        for _ in 0..3000 {
            let mut it = Question::new("qwen3:0.6b", &[("user", "Hi")], None, dice.roll(2) == 0).unwrap();
            for _ in 0..4 {
                let mut line = dice.json(&words, 3).to_string().into_bytes();
                pulled(&String::from_utf8_lossy(&line));
                line.push([b'\n', b'x', 255][dice.roll(3)]);
                it.read(200, &line);
                if dice.roll(3) == 0 && it.end(200).is_some() {
                    break;
                }
            }
            assert!(units::length(it.said()) < 1000);
        }
    }

    #[test]
    fn a_download_says_how_far_it_is() {
        for (line, is) in [
            (r#"{"status":"pulling"}"#, Pulled::Part(None)),
            (r#"{"completed":50,"total":200}"#, Pulled::Part(Some(25))),
            (r#"{"completed":500,"total":200}"#, Pulled::Part(Some(100))),
            (r#"{"completed":5,"total":0}"#, Pulled::Part(None)),
            (r#"{"status":"success"}"#, Pulled::All),
            (r#"{"error":"no"}"#, Pulled::Failed),
            ("x", Pulled::Failed),
        ] {
            assert_eq!(pulled(line), is, "{line}");
        }
    }

    #[test]
    fn one_task_at_a_time_is_answered_with_what_was_said_in_it_alone() {
        let (mut chat, mut desk) = (chat(), LocalDesk::default());
        let write = |chat: &mut Chat, text, root, now| chat.write(Draft { text, root, model: "qwen3:0.6b", ..Draft::default() }, now);
        let asked = |job: Option<LocalJob>| {
            let Some(LocalJob::Ask(Ok(mut it))) = job else { panic!() };
            it.step = Step::Asked;
            Json::read(&it.ask().1.unwrap()).unwrap()
        };
        let words = |chat: &Json| chat.part("messages").rows().iter().map(|it| it.get_text("content").unwrap()).collect::<Vec<_>>();
        assert!(desk.start(&mut chat, 1).is_none());
        let first = write(&mut chat, "One", None, 2);
        let second = write(&mut chat, "Fix Uplink", None, 3);
        assert_eq!(words(&asked(desk.look(&mut chat, 4))), ["One"]);
        assert!(desk.look(&mut chat, 5).is_none(), "one at a time");
        // More was written while it answered: that answer is for another question.
        write(&mut chat, "And two", Some(&first), 6);
        assert_eq!(words(&asked(desk.over("1", false, &mut chat, 7))), ["One", "And two"]);
        assert_eq!(chat.thread(&first).count(), 1);
        // Then the other, which is about Uplink, and is told of it.
        let next = asked(desk.over("1 and 2", false, &mut chat, 8));
        assert_eq!((words(&next).len(), next.part("options").get("num_ctx")), (2, Some(&Json::Int(8192))));
        assert_eq!((chat.status(&first), chat.status(&second)), (TaskStatus::Done, TaskStatus::Running));
        // A failure is said, and is no part of what is asked after it.
        assert!(desk.over("It isn't there", true, &mut chat, 9).is_none());
        assert_eq!(chat.status(&second), TaskStatus::Failed);
        write(&mut chat, "Again", Some(&second), 10);
        assert_eq!(words(&asked(desk.look(&mut chat, 11)))[1..], ["Fix Uplink", "Again"]);
        // Stopped, no late answer is taken.
        chat.stop(&second, 12);
        assert!(matches!(desk.look(&mut chat, 13), Some(LocalJob::LetGo)));
        assert!(desk.over("late", false, &mut chat, 14).is_none());
        assert!(chat.thread(&second).all(|it| it.text != "late"));
    }
}
