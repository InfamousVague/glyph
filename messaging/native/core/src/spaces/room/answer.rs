//! What those who were away are told. Whoever comes in says what they have, and one who is there hands over what they
//! lack, a packet a turn: messages, votes, reactions, deletions and moderators' words. What the space is run by everyone
//! hands over who has a newer one: it is small, and signed whoever brings it.
use super::At;
use super::here::can_be_told;
use super::outside::RoomKey;
use crate::json::{Json, Map};
use crate::spaces::kept::{Book, Books, FEW, MOST};
use crate::spaces::message::{Message, WIRE_MOST, lots};
use crate::spaces::packets::{Ask, Deleted, What};
use crate::spaces::roster::Kind;
use std::collections::{BTreeSet, HashSet, VecDeque};

/// The most messages named as had, and the most handed over.
const ASKED: usize = 2000;
const ANSWERED: usize = 1000;
/// How much is said at once, before the rest goes a packet a turn, in bytes of JSON.
const AT_ONCE: usize = 16 * 1024;
/// How many messages are read at a time, and how many deletions and moderators' words go in one packet.
const READ: usize = 100;
const DELETED: usize = 200;
const APPROVED: usize = 100;

/// An answer that is being said.
pub struct Answer {
    to: String,
    /// Whether it is for a page, and so holds nothing that is the circle's alone.
    web: bool,
    parts: VecDeque<Part>,
    packets: VecDeque<What>,
}

enum Part {
    /// Messages by id, the oldest first.
    Past(VecDeque<String>),
    Votes,
    Reactions,
    /// Of the messages they have, by [`Ask::mark`].
    Deletions(HashSet<String>),
    Approvals,
}

impl At<'_> {
    /// Says what this device has, for whoever has more.
    pub fn ask(&mut self) {
        let room = &*self.room;
        let rows = self.shelves.page(&room.space.room, None, ASKED);
        let is_full = rows.len() >= FEW;
        let since = rows.first().map_or(0, |it| it.at);
        let held = self.shelves.read(&room.space.room).held();
        let mut had: Vec<_> = rows.iter().chain(&held).map(|it| (it.at, it.id.as_str())).collect();
        had.sort_unstable_by(|a, b| b.cmp(a));
        had.truncate(ASKED);
        had.reverse();
        let version = |kind: Kind| room.notices[kind as usize].held.as_ref().map_or(0, |it| it.version);
        let rules = room.automod.own();
        let ask = Ask {
            since,
            // Who holds less than is kept lacks what is older too.
            from: had.first().map(|it| if is_full { it.0 } else { 0 }),
            have: (!had.is_empty()).then(|| had.iter().map(|it| Ask::mark(it.1)).collect()),
            roster: Some(room.roster.version),
            about: Some(version(Kind::About)),
            pin: Some(version(Kind::Pin)),
            automod: rules.map_or(0, |it| it.version),
            automod_epoch: rules.and_then(|it| it.epoch.as_ref()).map_or(0, |it| it.number),
            epoch: 0,
        };
        self.pass_on(&What::Ask(ask), None);
    }

    /// Whether it is for this device to hand over what someone lacks: of those there who are heard and may write, the lowest id
    /// does.
    fn answers(&self, asker: &str) -> bool {
        let room = &*self.room;
        !room.people.keys().any(|id| id != asker && *id < room.me && room.posts(id) && !room.is_shut(id) && room.is_here_inside(id))
    }

    pub fn answer(&mut self, from: &str, ask: &Ask, web: bool) {
        let mut it = Answer { to: from.into(), web, parts: VecDeque::new(), packets: VecDeque::new() };
        if web {
            let newer = self.room.web.as_ref().filter(|it| (it.epoch, it.version) > (ask.epoch, ask.roster.unwrap_or(0)));
            it.packets.extend(newer.map(|it| What::Roster(it.json.clone().into())));
        } else {
            self.run_by(ask, &mut it.packets);
        }
        let own =
            |rules: &&crate::automod::SignedRules| (rules.epoch.as_ref().map_or(0, |it| it.number), rules.version) > (ask.automod_epoch, ask.automod);
        it.packets.extend(self.room.automod.own().filter(own).map(|it| What::Automod(it.write())));
        if self.answers(from) {
            let deletions = ask.have.iter().flatten().cloned().collect();
            it.parts = [Part::Past(self.lacking(ask, web)), Part::Votes, Part::Reactions, Part::Deletions(deletions), Part::Approvals].into();
            // Which agents may write for nobody any more, the app says.
            if !web {
                self.pass(from, r#"{"t":"sync?"}"#.into());
            }
        }
        // Who asks again says anew what they have.
        self.room.answers.retain(|had| had.to != from || had.web != web);
        if self.say_more(&mut it, AT_ONCE) {
            self.room.answers.push_back(it);
        }
    }
    /// The papers the space is run by that are newer than theirs, each after the one that says who may sign it.
    fn run_by(&self, ask: &Ask, packets: &mut VecDeque<What>) {
        let room = &*self.room;
        if room.roster.signature.is_some() && ask.roster.is_none_or(|had| room.roster.version > had) {
            packets.push_back(What::Roster(room.roster.write().into()));
        }
        for (slot, had) in room.notices.iter().zip([ask.about, ask.pin]) {
            let newer = slot.held.as_ref().filter(|it| had.is_none_or(|had| it.version > had));
            packets.extend(newer.cloned().map(What::Notice));
        }
    }
    /// The messages someone lacks, by id: the newest of them, the oldest first.
    fn lacking(&self, ask: &Ask, web: bool) -> VecDeque<String> {
        let lacks = ask.lacks();
        let rows = self.shelves.page(&self.room.space.room, None, MOST);
        let lacking = rows.iter().filter(|it| lacks(&it.id, it.at) && !(web && self.is_marked(Book::Inside, &it.id)));
        // Whoever gets somebody else's word unsigned passes it over.
        let told = lacking.filter(|it| self.room.is_one(&it.author, &self.room.me) || super::read(it).is_some_and(|it| it.can_be_handed_on()));
        let mut ids: VecDeque<_> = told.take(ANSWERED).map(|it| it.id.clone()).collect();
        ids.make_contiguous().reverse();
        ids
    }

    /// Says the next packets of an answer, at least one and until that is `most` bytes. Whether there is more.
    fn say_more(&mut self, it: &mut Answer, most: usize) -> bool {
        let mut said = 0;
        loop {
            let Some(what) = self.next_of(it) else { return false };
            let what = what.to(Some(&it.to));
            let key = if it.web { RoomKey::Page } else { self.key_for(&what) };
            let text = Json::Map(what).to_string();
            said += text.len();
            self.pass_text(text, key, Some(it.to.clone()));
            if said >= most {
                return true;
            }
        }
    }
    fn next_of(&self, it: &mut Answer) -> Option<What> {
        while it.packets.is_empty() {
            let web = it.web;
            let more = match it.parts.pop_front()? {
                Part::Past(mut ids) => {
                    let packets = self.past(ids.drain(..ids.len().min(READ)), web);
                    if !ids.is_empty() {
                        it.parts.push_front(Part::Past(ids));
                    }
                    packets
                }
                Part::Votes => {
                    let (books, polls) = (self.books_read(), self.said_on(Book::Votes, web));
                    let (votes, seals) = books.votes_said(polls.iter().map(String::as_str), |id, sealed| self.hands_on(id, sealed));
                    cut(votes, &seals).into_iter().map(|(votes, seals)| What::Votes(votes, seals)).collect()
                }
                Part::Reactions => {
                    let messages = self.said_on(Book::Reactions, web);
                    let (said, seals) = self.books_read().reactions_said(|id| messages.contains(id), |id, sealed| self.hands_on(id, sealed));
                    cut(said, &seals).into_iter().map(|(said, seals)| What::Reacts(said, seals)).collect()
                }
                Part::Deletions(had) => {
                    let all = self.books_read().deletions().into_iter().filter(|it| had.contains(&Ask::mark(&it.id)));
                    let all = all.filter(|it| !(web && self.is_marked(Book::Inside, &it.id)));
                    let all: Vec<_> = all.filter_map(|it| Some(Deleted { id: it.id, by: it.by, seal: it.seal? })).collect();
                    all.chunks(DELETED).map(|some| What::Deletes(some.to_vec())).collect()
                }
                // Each names its message, and holds a hash of its words: a page is told those on what it is handed.
                Part::Approvals => {
                    let is_told = |id: &str| !web || (self.here(id).is_some() && !self.is_marked(Book::Inside, id));
                    self.approvals(is_told).chunks(APPROVED).map(|some| What::AllApproved(some.to_vec())).collect()
                }
            };
            it.packets.extend::<Vec<_>>(more);
        }
        it.packets.pop_front()
    }
    /// Whether somebody's word is handed on: this person's own, and what is signed.
    fn hands_on(&self, id: &str, sealed: bool) -> bool {
        sealed || self.room.is_one(id, &self.room.me)
    }
    /// The messages here that a book says something on, but for the circle's alone where that goes to a page.
    fn said_on(&self, book: Book, web: bool) -> BTreeSet<String> {
        let all = self.books_read().all(book).filter(|id| !(web && self.is_marked(Book::Inside, id)));
        all.filter(|id| self.shelves.message(&self.room.space.room, id).is_some()).map(Into::into).collect()
    }
    fn past(&self, ids: impl Iterator<Item = String>, web: bool) -> Vec<What> {
        let messages: Vec<Message> = ids.filter_map(|id| self.here(&id)).map(|it| can_be_told(&it)).collect();
        // Told to the circle, what pages hear too says so, and whether one of the circle wrote it.
        let is_marked = self.room.space.is_open() && !web;
        let mark = |mut one: Json| {
            if let Json::Map(message) = &mut one
                && let Some(id) = message.get("id").and_then(Json::str).map(str::to_owned)
                && is_marked
                && !self.is_marked(Book::Inside, &id)
            {
                message.set("pu", 1);
                if self.is_marked(Book::Proved, &id) || message.get("f").and_then(Json::str) == Some(&self.room.me) {
                    message.set("mb", 1);
                }
            }
            one
        };
        lots(&messages).into_iter().map(|lot| What::History(lot.into_iter().map(mark).collect())).collect()
    }

    fn goes_on(&self, it: &Answer) -> bool {
        self.room.reached && (!it.web || self.room.space.is_open()) && !self.room.is_shut(&it.to)
    }
    /// The next packet of the answer whose turn it is.
    pub fn answer_on(&mut self) {
        if let Some(mut it) = self.room.answers.pop_front()
            && self.goes_on(&it)
            && self.say_more(&mut it, 0)
        {
            self.room.answers.push_back(it);
        }
    }
    /// The rest of them all, while this device is still there.
    pub fn answer_all(&mut self) {
        while let Some(mut it) = self.room.answers.pop_front() {
            while self.goes_on(&it) && self.say_more(&mut it, 0) {}
        }
    }

    fn books_read(&self) -> &Books {
        self.shelves.read(&self.room.space.room)
    }
}

/// Cuts what people said, by what it is on and by person, into lots that each go in one packet with the seals beside it.
fn cut(said: Json, seals: &Json) -> Vec<(Json, Json)> {
    let mut lots: Vec<(Map, Map)> = Vec::new();
    let mut bytes = 0;
    let Json::Map(said) = said else { return Vec::new() };
    for (about, people) in said.0 {
        let Json::Map(people) = people else { continue };
        for (person, word) in people.0 {
            let more = person.len() + word.to_string().len() + 48 + 150 * word.map().map_or(1, |it| it.0.len());
            if lots.is_empty() || bytes + more > WIRE_MOST - 512 {
                lots.push(Default::default());
                bytes = 0;
            }
            bytes += more;
            let lot = lots.last_mut().expect("one was just begun");
            let seal = seals.get(&about).and_then(|it| it.get(&person)).cloned();
            put(&mut lot.0, &about, &person, Some(word));
            put(&mut lot.1, &about, &person, seal);
        }
    }
    lots.into_iter().map(|(said, seals)| (said.into(), seals.into())).collect()
}

/// Puts a person's word under what it is on.
fn put(lot: &mut Map, about: &str, person: &str, word: Option<Json>) {
    let Some(word) = word else { return };
    match lot.0.last_mut() {
        Some((last, Json::Map(people))) if last == about => people.set(person, word),
        _ => lot.set(about, Map(vec![(person.into(), word)])),
    }
}
