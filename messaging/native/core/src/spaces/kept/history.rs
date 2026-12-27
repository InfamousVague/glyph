//! A room's messages as a device keeps them: each once, by when it was written, a month of them and never too many.
use super::books::{Deletion, LONGEST};
use super::shelf::{Message, Shelves};
use crate::time::DAY;

/// The most messages kept of a room, and the most a browser keeps. The newest `FEW` stay however old they are, so that a
/// quiet room still shows what was said last.
pub const MOST: usize = 5000;
pub const FEW: usize = 300;
const MONTH: i64 = 30 * DAY;

/// What became of messages that came.
#[derive(Debug, Default, PartialEq)]
pub struct Added {
    /// The ids of those that were not here.
    pub new: Vec<String>,
    /// The ids of those let go of, being too old or too many. One that is new may be among them.
    pub gone: Vec<String>,
}

impl Shelves {
    /// Keeps what of these is not here yet and was not deleted. One with an id so long that the books could not note its
    /// deletion is none of the app's.
    pub fn add(&mut self, room: &str, mut messages: Vec<Message>, now: i64) -> Added {
        self.books(room, |books| messages.retain(|it| it.id.len() <= LONGEST && !books.took_away(it)));
        let mut new = Vec::new();
        for it in messages {
            if self.shelf.message(room, &it.id).is_none() {
                self.put(room, &it);
                new.push(it.id);
            }
        }
        if new.is_empty() {
            return Added::default();
        }
        // What is among the messages waits for no moderator.
        self.books(room, |books| new.iter().for_each(|id| drop(books.let_go(id))));
        let mut left = self.counts.get(room).map_or_else(|| self.shelf.count(room), |it| it + new.len());
        let mut gone = Vec::new();
        while left > FEW {
            let Some((at, id)) = self.shelf.first(room) else { break };
            if left <= self.most && at >= now.saturating_sub(MONTH) {
                break;
            }
            self.drop_message(room, &id);
            gone.push(id);
            left -= 1;
        }
        self.counts.insert(room.into(), left);
        Added { new, gone }
    }

    /// Has a message say something else: it was edited, or signed. Whether it is here.
    pub fn change(&mut self, room: &str, message: &Message) -> bool {
        let here = self.shelf.message(room, &message.id).is_some();
        if here {
            self.put(room, message);
        }
        here
    }

    /// Takes a message out, wherever it is, as one that is not its writer's, or that a moderator is to see first.
    pub fn take_out(&mut self, room: &str, id: &str) -> Option<Message> {
        let held = self.books(room, |books| books.let_go(id));
        let here = self.shelf.message(room, id);
        if here.is_some() {
            self.let_go(room, id);
        }
        here.or(held)
    }

    /// Takes a message out for good, by the word of `by`: it is not taken again, whoever hands it over.
    pub fn delete(&mut self, room: &str, id: &str, by: &str, seal: Option<&str>) -> Option<Message> {
        let it = self.take_out(room, id)?;
        let deletion = Deletion { id: id.into(), by: by.into(), seal: seal.map(Into::into), writer: Some(it.author.clone()) };
        self.books(room, |books| books.bury(&deletion));
        Some(it)
    }

    pub fn message(&self, room: &str, id: &str) -> Option<Message> {
        self.shelf.message(room, id)
    }

    /// The newest `most`, or the newest before the one at this time with this id. The newest first.
    pub fn page(&self, room: &str, before: Option<(i64, &str)>, most: usize) -> Vec<Message> {
        self.shelf.before(room, before, most)
    }
}

/// How long the first of a room's messages may take to come, how long a pause says that these were all, and how long
/// that is waited for at most, in milliseconds.
const FIRST: i64 = 800;
const PAUSE: i64 = 250;
const AT_MOST: i64 = 4000;

/// A room's messages coming in where there was nothing to show, or where all of them were asked for again. The relay lets
/// a device in, then hands over what it keeps, and never says that this was all; other devices answer in parts too. So
/// what is there is shown at the first pause, and soon enough whatever still comes.
pub struct Arriving {
    pause: Option<i64>,
    end: i64,
    /// How many batches are being checked. What is being checked is still coming.
    checking: usize,
}

impl Arriving {
    pub fn begin(now: i64) -> Self {
        Self { pause: Some(now + FIRST), end: now + AT_MOST, checking: 0 }
    }
    fn wait(&mut self, until: i64) {
        self.pause = (self.checking == 0).then_some(until);
    }
    pub fn came(&mut self, now: i64) {
        self.wait(now + PAUSE);
    }
    /// A batch is being checked, or the relay is being asked for the room again.
    pub fn check(&mut self) {
        self.checking += 1;
        self.pause = None;
    }
    pub fn checked(&mut self, now: i64) {
        self.checking = self.checking.saturating_sub(1);
        self.wait(now + PAUSE);
    }
    /// The relay was asked, and let this device in: the first of it is yet to come.
    pub fn joined(&mut self, now: i64) {
        self.checked(now);
        self.wait(now + FIRST);
    }

    /// When it is over, where nothing more is heard.
    pub fn over_at(&self) -> i64 {
        self.pause.unwrap_or(self.end).min(self.end)
    }
    /// Whether everything that came was checked by then.
    pub fn is_whole(&self) -> bool {
        self.checking == 0
    }
}
