//! What the screens show of a chat with an assistant, and what the person does there. The words for it are the app's.
use super::dm::{Chat, Draft, TaskStatus};
use crate::names;
use crate::signed::FileCard;
use crate::text::units;
use crate::time::MINUTE;

names! {
    /// Which tasks are shown. Those put away are in a view of their own, and in no other.
    pub enum TaskView { All, You, Working, Done, Archived }
}

/// What the list of chats says of one, under its name.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// So many tasks wait for the person's answer.
    Asking(usize),
    /// So many are open.
    Working(usize),
    /// Nothing was ever written.
    Nothing,
    Said(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub at: i64,
    pub line: Line,
    /// The assistant's answers since the chat was last read.
    pub unread: usize,
    pub last_is_mine: bool,
}

/// What is said over the box of a chat, or of a task's thread, while something goes on there.
#[derive(Clone, Debug, PartialEq)]
pub enum Busy {
    /// So many tasks run.
    Tasks(usize),
    /// Nothing was heard of the computer at work for so many minutes. Its name, which may be empty.
    Quiet(String, i64),
    Working,
    Thinking,
    On(String),
    /// It waits for a computer, behind so many others.
    Waiting(usize),
}

impl Busy {
    pub(super) fn of(status: Option<TaskStatus>, doing: &str, runner: &str, quiet: Option<i64>, ahead: usize, running: usize) -> Option<Self> {
        match status {
            None => (running > 0).then_some(Self::Tasks(running)),
            Some(TaskStatus::Running) => Some(match (quiet, units::trim(doing)) {
                (Some(time), _) => Self::Quiet(runner.to_owned(), (time / MINUTE).clamp(1, 9999)),
                (_, "") => Self::Working,
                (_, "Thinking" | "Starting") => Self::Thinking,
                (_, doing) => Self::On(doing.into()),
            }),
            Some(TaskStatus::Waiting) => Some(Self::Waiting(ahead + running)),
            _ => None,
        }
    }
    /// Whether it is drawn as something that moves.
    pub fn is_live(&self) -> bool {
        !matches!(self, Self::Quiet(..) | Self::Waiting(_))
    }
}

impl Chat {
    pub fn is_in(&self, task: &str, view: TaskView) -> bool {
        let status = self.status(task);
        match view {
            TaskView::Archived => self.is_away(task),
            _ if self.is_away(task) => false,
            TaskView::All => true,
            TaskView::You => status == TaskStatus::Asking,
            TaskView::Working => status.is_open(),
            TaskView::Done => matches!(status, TaskStatus::Done | TaskStatus::Failed | TaskStatus::Stopped),
        }
    }

    /// How the chat stands in the list, where it was read last at `read`.
    pub fn listed(&self, read: i64) -> Row {
        let last = self.messages().last();
        let open = self.tasks().filter(|it| self.status(&it.id).is_open()).count();
        let line = match (self.count(TaskStatus::Asking), open, last) {
            (0, 0, None) => Line::Nothing,
            (0, 0, Some(it)) if units::trim(&it.text).is_empty() => {
                let card = it.files.clone().and_then(|it| FileCard::from_json(&it.into()));
                Line::Said(card.map(|it| it.line()).unwrap_or_default())
            }
            (0, 0, Some(it)) => Line::Said(it.text.split('\n').next().unwrap_or_default().into()),
            (0, open, _) => Line::Working(open),
            (asking, ..) => Line::Asking(asking),
        };
        let unread = self.messages().iter().filter(|it| !it.is_mine && !it.progress && it.at > read).count();
        Row { at: last.map_or(0, |it| it.at), line, unread, last_is_mine: last.is_some_and(|it| it.is_mine) }
    }

    /// What goes on in the chat, or in the thread of one of its tasks.
    pub fn busy(&self, thread: Option<&str>, now: i64) -> Option<Busy> {
        let running = self.count(TaskStatus::Running);
        let Some(task) = thread.map(|it| self.task_of(it)) else {
            return Busy::of(None, "", "", None, 0, running);
        };
        let state = self.state(task);
        let ahead = if state.status == TaskStatus::Waiting { self.ahead(task) } else { 0 };
        Busy::of(Some(state.status), &state.doing, &state.runner, self.quiet(task, now), ahead, running)
    }

    /// The person writes in the thread that `at` is in. That brings a task back that was put away. True where the words are
    /// "stop": the task is to be stopped.
    pub fn reply(&mut self, at: &str, it: Draft, now: i64) -> bool {
        let task = self.task_of(at).to_owned();
        let is_stop = units::trim(it.text).to_lowercase() == "stop";
        self.write(Draft { root: Some(&task), ..it }, now);
        self.put_away(&task, false, now);
        is_stop
    }

    /// Has a task stopped, wherever it runs.
    pub fn stop(&mut self, task: &str, now: i64) {
        let mut state = self.state(task);
        if state.status.is_open() {
            (state.status, state.doing) = (TaskStatus::Stopped, String::new());
            self.say(state, now);
        }
    }
}
