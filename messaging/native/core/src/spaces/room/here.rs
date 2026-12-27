//! Being in the room: coming in and leaving, who else is there, and what everybody says of themselves.
use super::outside::RoomKey;
use super::shown::RoomOut;
use super::{At, Room};
use crate::circles::Tag;
use crate::json::Json;
use crate::spaces::kept::{Arriving, Book};
use crate::spaces::message::Message;
use crate::spaces::packets::{Hi, What};
use crate::spaces::roster::Perm;
use crate::time::DAY;
use std::mem;

/// How soon someone is greeted again, in milliseconds: everybody there greets them.
const GREETED: i64 = 10_000;
/// How much of what this person said is said again where the others had another key, and from when on.
const AGAIN_MOST: usize = 100;
const MONTH: i64 = 30 * DAY;

/// Someone who is in the room.
#[derive(Clone, Debug, Default)]
pub struct Person {
    /// What they last said of themselves; none since they came.
    pub hi: Option<Hi>,
    /// In a space open to websites, whether they spoke as one of the circle.
    pub inside: bool,
}

impl At<'_> {
    pub fn open(&mut self) {
        let room = &mut *self.room;
        if mem::replace(&mut room.opened, true) {
            return;
        }
        room.opening += 1;
        room.dropped = false;
        room.out = room.roster.banned.contains(&room.me).then_some(RoomOut::Banned);
        let is_empty = self.shelves.page(&room.space.room, None, 1).is_empty();
        // One that was seen to be empty is not waited for again.
        room.arrived |= !is_empty;
        let opening = room.opening;
        // Where nothing is kept of it, all is asked for, and not only what came since this device was last there.
        self.join(is_empty, move |at, there| {
            if at.room.opened && at.room.opening == opening {
                match there {
                    Some(there) => at.joined(there),
                    None => at.dropped(),
                }
            }
        });
    }

    pub fn joined(&mut self, there: Vec<String>) {
        let room = &mut *self.room;
        if !room.opened {
            return;
        }
        room.news.people.extend(there.iter().cloned());
        for id in there {
            room.people.entry(id).or_default();
        }
        if mem::replace(&mut room.reached, true) {
            return;
        }
        room.dropped = false;
        if !room.arrived && room.arriving.is_none() {
            room.arriving = Some(Arriving::begin(self.now));
        }
        self.say_hi(true, None);
        self.ask();
        self.send_waiting();
        self.mirror();
    }

    pub fn dropped(&mut self) {
        self.room.dropped = self.room.opened;
        self.is_away();
        self.room.arrived |= !self.shelves.page(&self.room.space.room, None, 1).is_empty();
    }
    pub fn close(&mut self) {
        if !self.room.opened {
            return;
        }
        self.answer_all();
        self.is_away();
        (self.room.opened, self.room.dropped, self.room.retry) = (false, false, None);
        self.leave();
    }
    fn is_away(&mut self) {
        let room = &mut *self.room;
        (room.reached, room.arriving, room.unjudged) = (false, None, false);
        room.answers.clear();
        room.typing.clear();
        room.news.people.extend(mem::take(&mut room.people).into_keys());
        self.again_is_over(false);
    }

    /// Asks for everything again, of the relay and of those who are there.
    pub fn again(&mut self, task: u32) {
        let room = &mut *self.room;
        if !room.reached || room.receives() || room.out.is_some() || room.told.out_of_blend {
            return self.done(task, false);
        }
        let mut arriving = Arriving::begin(self.now);
        arriving.check();
        (room.arriving, room.again, room.arrived) = (Some(arriving), Some(task), false);
        self.join(true, move |at, there| {
            let Some(arriving) = at.room.arriving.as_mut().filter(|_| at.room.again == Some(task)) else { return };
            if there.is_some() {
                arriving.joined(at.now);
                at.ask();
            } else {
                at.show_all();
            }
        });
    }
    fn again_is_over(&mut self, went: bool) {
        if let Some(task) = self.room.again.take() {
            self.done(task, went);
        }
    }

    /// Some of the messages are here: more may follow.
    pub fn came_some(&mut self) {
        if let Some(arriving) = &mut self.room.arriving {
            arriving.came(self.now);
        }
    }
    /// Nothing more came for a while.
    pub fn all_came(&mut self) {
        let is_whole = self.room.arriving.take().is_some_and(|it| it.is_whole());
        self.room.arrived = true;
        self.again_is_over(is_whole);
    }
    /// Has what is here shown, whatever is still to come.
    pub fn show_all(&mut self) {
        (self.room.arriving, self.room.arrived) = (None, true);
        self.again_is_over(false);
    }

    pub fn came(&mut self, id: &str) {
        self.room.people.insert(id.into(), Person::default());
        self.room.news.people.insert(id.into());
        self.greet(id);
        if self.room.roster.can(&self.room.me, Perm::MuteOthers) {
            let mutes: Vec<_> = self.room.mutes.iter().filter(|it| self.room.roster.outranks(&self.room.me, it)).cloned().collect();
            mutes.into_iter().for_each(|who| self.pass_on(&What::Mute { who, on: true }, Some(id)));
        }
    }
    pub fn went(&mut self, id: &str) {
        self.room.people.remove(id);
        self.room.typing.remove(id);
        self.room.mutes.remove(id);
        self.room.news.people.insert(id.into());
    }

    /// Tells someone who came who this is: them alone, or everybody's coming would cost the square of the room.
    fn greet(&mut self, id: &str) {
        let (now, greeted) = (self.now, &mut self.room.greeted);
        greeted.retain(|_, at| now.saturating_sub(*at) < GREETED);
        if let std::collections::btree_map::Entry::Vacant(slot) = greeted.entry(id.into()) {
            slot.insert(now);
            self.say_hi(false, Some(id));
            self.say_hi_on_web(Some(id));
        }
    }
    pub fn say_hi(&mut self, asks: bool, to: Option<&str>) {
        let circle = self.room.told.own_tag().filter(|_| self.room.space.blend);
        self.pass_on(&What::Hi(Box::new(Hi { asks, circle, ..self.room.hi.clone() })), to);
    }
    /// Names this person to those on websites, where they wrote what these read, and nothing else of them.
    pub fn say_hi_on_web(&mut self, to: Option<&str>) {
        if self.room.opened && self.room.space.is_open() && !self.room.web_posts.is_empty() {
            let hi = What::Hi(Box::new(Hi { name: self.room.hi.name.clone(), ..Hi::default() }));
            self.pass_by(RoomKey::Page, &hi, to);
        }
    }
    /// This device's person is somebody else now, or does something else.
    pub fn is_now(&mut self, hi: Hi) {
        if hi.username != self.room.hi.username {
            self.room.news.everyone = true;
            let polls: Vec<_> = self.shelves.read(&self.room.space.room).all(Book::Votes).map(str::to_owned).collect();
            self.room.news.said.extend(polls);
        }
        self.room.news.people.insert(self.room.me.clone());
        self.room.hi = hi;
        self.say_hi(false, None);
    }

    pub fn heard_hi(&mut self, from: &str, hi: Hi, inside: bool) {
        let had = self.room.people.get(from).is_some_and(|it| it.inside);
        // What one of the circle tells websites of themself is less than they told the circle.
        if had && !inside {
            return;
        }
        self.is_from_circle(from, hi.circle.as_ref());
        let (username, worn) = (hi.username.clone().unwrap_or_default(), hi.worn.as_ref().filter(|it| it.map().is_some()).map(Json::to_string));
        let polls = self.books(|books| {
            books.wear(from, worn.as_deref().unwrap_or("{}"));
            let is_new = books.name(from, &username);
            let polls = books.all(Book::Votes).filter(|poll| is_new && books.line(Book::Votes, poll, from).is_some());
            polls.map(Into::into).collect::<Vec<String>>()
        });
        // Whose the votes are goes by their names.
        self.room.news.said.extend(polls);
        self.room.news.people.insert(from.into());
        let asks = hi.asks;
        self.room.people.insert(from.into(), Person { hi: Some(hi), inside });
        // They ask who is here: another device of somebody's, whom the relay names to nobody.
        if asks {
            self.greet(from);
        }
    }

    /// In a blend, somebody writes from this circle now.
    pub fn is_from_circle(&mut self, id: &str, tag: Option<&Tag>) {
        if let Some(tag) = tag.filter(|it| self.room.space.blend && self.room.tags.get(id) != Some(it)) {
            self.room.tags.insert(id.into(), tag.clone());
            self.room.news.people.insert(id.into());
        }
    }

    /// What this person said in the last month is said again, whether the others could read it or not.
    pub fn say_again(&mut self) -> bool {
        if !self.room.reached {
            return false;
        }
        let since = self.now - MONTH;
        let rows = self.shelves.page(&self.room.space.room, None, usize::MAX);
        let own: Vec<_> = rows.iter().filter(|it| it.author == self.room.me && it.at >= since).take(AGAIN_MOST).filter_map(super::read).collect();
        for it in own.iter().rev() {
            self.say(&What::Message(Box::new(can_be_told(it)), None));
        }
        self.ask();
        true
    }
}

/// A message of this person's as it is handed on: without its seal, where an edit came with none.
pub fn can_be_told(message: &Message) -> Message {
    if message.can_be_handed_on() { message.clone() } else { message.unsealed() }
}

impl Room {
    /// Whether they are there, and in a space open to websites, as one of the circle.
    pub fn is_here_inside(&self, id: &str) -> bool {
        self.people.get(id).is_some_and(|it| it.inside || !self.space.is_shared())
    }
}
