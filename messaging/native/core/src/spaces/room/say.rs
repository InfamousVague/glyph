//! What this device says in the room. What is kept for those who come later is signed as its author's, waits its turn on
//! disk, and goes until the relay has it. What is of the moment goes at once or not at all.
use super::outside::{RoomKey, RoomSent, RoomWay};
use super::{At, row};
use crate::json::{Json, Map};
use crate::spaces::kept::{Book, Deletion, Packet as Queued, Reaction, Tip, Vote};
use crate::spaces::message::{Message, Reply};
use crate::spaces::packets::{Packet, What};
use crate::spaces::{polls, seals};

/// How long after a failure the relay is asked again, in milliseconds, twice as long each time up to so many times.
const RETRY: i64 = 3000;
const LONGER: u32 = 6;
/// A message follows one that seems to be from a little later, whoever's clock it was written by.
const AHEAD: i64 = 1000;

pub(in crate::spaces) fn next_time(now: i64, last: i64) -> i64 {
    if last >= now && last.saturating_sub(now) < AHEAD { last.saturating_add(1) } else { now }
}

/// What of a space open to websites pages are told, where it is on nothing that is the circle's alone.
const FOR_PAGES: [&str; 8] = ["msg", "edit", "del", "vote", "react", "roster", "automod", "amok"];
const BLEND: [&str; 4] = ["blend", "blend?", "blend-hi", "blend-bye"];

/// What a person does.
impl At<'_> {
    /// The message a draft is, and what shows pages that its writer is in the circle. None for one that can't be said.
    pub fn drafted(&mut self, draft: &str) -> Option<(Message, Option<Json>)> {
        let Json::Map(mut draft) = Json::read(draft)? else { return None };
        let is_member = draft.remove("im");
        for (key, usual) in [("id", new_id()), ("at", self.next_time().into()), ("n", self.room.hi.name.as_str().into())] {
            if draft.get(key).is_none() {
                draft.set(key, usual);
            }
        }
        let me = self.room.me.clone();
        let mut message = Message::read(&draft.into(), &me)?;
        message.circle = self.room.told.own_tag().filter(|_| self.room.space.blend);
        let root = message.thread.as_ref().filter(|_| message.reply.is_none()).and_then(|root| self.here(root));
        message.reply = message.reply.or(root.map(|it| Reply::to(&it)));
        // As every other device reads it, for that is what its seal covers.
        let message = Message::read(&message.fitted().write().into(), &me)?;

        let in_thread = message.thread.is_some();
        // Whether an agent may was found out by the app, which has its word for it.
        let may = match message.agent {
            Some(_) => self.room.out.is_none() && !self.room.told.out_of_blend && self.room.writes(&me, in_thread),
            None => self.room.may_write(in_thread),
        };
        (may && self.may_say(&message)).then_some((message, is_member))
    }
    pub fn say_message(&mut self, draft: &str) -> bool {
        let Some((message, is_member)) = self.drafted(draft) else { return false };
        self.show_all();
        let what = What::Message(Box::new(message.clone()), is_member);
        let key = self.key_for(&what.said());
        if key == RoomKey::Inside {
            self.keep_inside(&[&message.id]);
        }
        self.add(vec![message]);
        self.say(&what);
        self.room.news.activity = true;
        if self.room.space.is_open() && !self.room.named_on_web {
            self.room.named_on_web = true;
            self.say_hi_on_web(None);
        }
        true
    }
    /// When a message written now is from: after the last that is shown, where that is of the same moment.
    fn next_time(&self) -> i64 {
        let last = self.shelves.page(&self.room.space.room, None, 1).first().map_or(0, |it| it.at);
        next_time(self.now, last)
    }

    pub fn edit(&mut self, id: &str, words: &str, mentions: &str) -> bool {
        let Some(message) = self.here(id).filter(|it| it.editable() && self.room.is_one(&it.from, &self.room.me)) else { return false };
        // Read as a message with these words is.
        let mut as_said = message.write();
        let place = if as_said.get("w").is_some() { "w" } else { "x" };
        as_said.set(place, words);
        as_said.set("mn", Json::read(mentions).unwrap_or(Json::Null));
        let Some(now) = Message::read(&as_said.into(), &message.from) else { return false };
        if now.text == message.text || !self.room.may_write(message.thread.is_some()) || !self.may_say(&now) {
            return false;
        }
        // Later than the last, whatever the clock says: the newest edit counts.
        let at = self.now.max(message.edited.unwrap_or(message.at) + 1);
        let edited = message.edit(&now.text, now.mentions.clone(), at, None, None);
        self.change(&edited);
        self.say(&What::Edit { id: id.into(), text: now.text, mentions: now.mentions, at, seal: None });
        true
    }

    /// Takes a message away, out of the chat or from among those that wait.
    pub fn delete(&mut self, id: &str) -> bool {
        let me = self.room.me.clone();
        let may = self.known(id).is_some_and(|(message, is_held)| match is_held {
            true => self.room.lets_through(&me, &message),
            false => self.room.may_delete(&me, &message) || self.room.runs_for_pages(&me, &message.from),
        });
        if may {
            self.take_away(id, &me, None);
            self.say(&What::Delete { id: id.into(), seal: None });
        }
        may
    }

    pub fn vote(&mut self, poll: &str, choices: &[i64]) -> bool {
        let me = self.room.me.clone();
        let Some(message) = self.here(poll).filter(|_| self.room.may_write(true)) else { return false };
        let Some(asked) = &message.poll else { return false };
        let (now, choices): (_, Vec<_>) = (self.now, asked.allowed(choices).into_iter().map(|it| it as i64).collect());
        let at = self.books(|books| books.next_vote(poll, &me, now));
        if asked.gathering_at(message.at).is_some_and(|(_, until)| at >= until) {
            return false;
        }
        let vote = polls::Vote { choices: choices.clone(), at };
        self.books(|books| books.vote(&Vote { poll: poll.into(), voter: me, choices, at, seal: None }));
        self.room.news.said.insert(poll.into());
        self.say(&What::Vote { poll: poll.into(), vote, seal: None });
        true
    }

    pub fn react(&mut self, id: &str, emoji: &str) -> bool {
        if !self.room.may_react() || self.here(id).is_none() {
            return false;
        }
        let (room, me) = (&*self.room, self.room.me.clone());
        let books = self.shelves.read(&room.space.room);
        let on = !books.reactions(id, |it| room.is_one(it, &me)).iter().any(|it| it.emoji == emoji && it.mine);
        let at = books.next_reaction(id, &me, emoji, self.now);
        let it = Reaction { message: id.into(), person: me, emoji: emoji.into(), on, at, seal: None };
        let went = self.books(|books| books.react(&it));
        if went {
            self.room.news.said.insert(id.into());
            self.say(&What::React { message: it.message, emoji: it.emoji, on, at, seal: None });
        }
        went
    }

    pub fn tip(&mut self, id: &str, tip: &str, amount: i64) {
        let by = self.room.me.clone();
        if self.books(|books| books.tip(id, &Tip { id: tip.into(), by, n: amount })) {
            self.room.news.said.insert(id.into());
            self.say(&What::Tip { message: id.into(), tip: tip.into(), amount, at: Some(self.now) });
        }
    }

    /// Says what another part of the app has to say.
    pub fn tell(&mut self, packet: &str, keep: bool) {
        let Some(Json::Map(what)) = Json::read(packet) else { return };
        if keep {
            self.go(what.into(), false);
        } else {
            let (key, to) = (self.key_for(&what), what.get("to").and_then(Json::str).map(Into::into));
            self.pass_text(Json::Map(what).to_string(), key, to);
        }
    }
}

pub(in crate::spaces) fn message_id() -> String {
    crate::files::hex(&crate::crypto::random::<8>())
}

fn new_id() -> Json {
    message_id().into()
}

impl What {
    fn said(&self) -> Map {
        self.clone().to(None)
    }
    pub fn to(self, to: Option<&str>) -> Map {
        Packet { to: to.map(Into::into), what: self }.write()
    }
}

/// How it goes.
impl At<'_> {
    /// Says something of the moment, to somebody or to all who are there.
    pub fn pass_on(&mut self, what: &What, to: Option<&str>) {
        let key = self.key_for(&what.said());
        self.pass_by(key, what, to);
    }
    pub fn pass_by(&mut self, key: RoomKey, what: &What, to: Option<&str>) {
        self.pass_text(Json::Map(what.clone().to(to)).to_string(), key, to.map(Into::into));
    }
    pub fn pass_text(&mut self, packet: String, key: RoomKey, to: Option<String>) {
        if self.goes(key) {
            self.send(packet, key, to, RoomWay::Passing, |at, went| at.room.missed |= went == RoomSent::Locked);
        }
    }

    /// Whether something goes now. A circle that was taken out of a blend says there only what circles say to one another.
    fn goes(&self, key: RoomKey) -> bool {
        self.room.reached && (key == RoomKey::Seed || !self.room.told.out_of_blend)
    }

    /// The key something goes under. In a space open to websites the circle's own holds all but what is said there for
    /// pages: words on what is the circle's alone are its own too.
    pub fn key_for(&self, what: &Map) -> RoomKey {
        let kind = what.get("t").and_then(Json::str).unwrap_or_default();
        if self.room.space.blend && BLEND.contains(&kind) {
            return RoomKey::Seed;
        }
        if !self.room.space.is_shared() {
            return RoomKey::Space;
        }
        let of =
            [what.get("id"), what.get("p"), what.get("th"), what.get("rp").and_then(|it| it.get("id")), what.get("a").and_then(|it| it.get("m"))];
        let is_inside = |id: &Json| id.str().is_some_and(|id| self.is_marked(Book::Inside, id));
        let is_for_pages = self.room.space.is_open() && FOR_PAGES.contains(&kind) && !of.into_iter().flatten().any(is_inside);
        if is_for_pages { RoomKey::Page } else { RoomKey::Inside }
    }

    /// Says something that is kept for those who come later. It is signed first, where its author is to be known by it.
    pub fn say(&mut self, what: &What) {
        if self.room.told.out_of_blend {
            return;
        }
        self.queue(what.said().into(), matches!(what, What::React { .. }));
    }
    fn queue(&mut self, what: Json, reaction: bool) {
        let is_signed = self.room.key.is_empty() || self.words_of(&what).is_none();
        if is_signed {
            return self.go(what, reaction);
        }
        let (_, first) = self.books(|books| books.queue(Book::Signing, &what, true, reaction));
        // One too many waits to be signed: the first goes without.
        if let Some(it) = first {
            self.go(it.what, it.reaction);
        }
        self.sign_next();
    }
    /// What this person is to sign of a packet; none where that is nothing, or it is signed.
    fn words_of(&self, what: &Json) -> Option<Vec<u8>> {
        let me = &self.room.me;
        Packet::read(what, me).filter(|_| what.get("sl").is_none())?.what.words_to_sign(&self.room.space.room, me)
    }

    /// Has the first that waits for it signed. One at a time, so that they go in the order they were said.
    pub fn sign_next(&mut self) {
        let Some(first) = self.books(|books| books.first(Book::Signing)).filter(|_| !self.room.signing) else { return };
        self.room.signing = true;
        let Some(words) = self.words_of(&first.what) else { return self.is_signed(first) };
        let me = self.room.me.clone();
        self.sign(&me, words, move |at, signature| match signature {
            Some(it) => at.seal(first, &it),
            None => at.is_signed(first),
        });
    }
    /// Puts a signature on a packet, and what the SDK signs beside it where a page has to believe it.
    fn seal(&mut self, mut it: Queued, signature: &[u8]) {
        let seal = seals::pack(&self.room.key, signature);
        self.seal_own(&it.what, &seal);
        let Json::Map(mut what) = it.what else { return };
        what.set("sl", seal);
        let kind = what.get("t").and_then(Json::str).unwrap_or_default().to_owned();
        it.what = what.clone().into();
        if kind != "del" && !(self.room.space.is_open() && matches!(&*kind, "msg" | "edit")) {
            return self.is_signed(it);
        }
        let fields = seals::sdk_fields(&what, &self.room.key);
        let (me, words) = (self.room.me.clone(), seals::sdk_words(&self.room.space.room, &kind, &fields));
        self.sign(&me, words, move |at, signature| {
            if let Some(signature) = signature {
                it.what = seals::sdk_packet(&kind, fields, &signature).into();
            }
            at.is_signed(it);
        });
    }
    /// It goes, unless it went already as one too many.
    fn is_signed(&mut self, it: Queued) {
        self.room.signing = false;
        if self.books(|books| books.sent(Book::Signing, it.place)) {
            self.go(it.what, it.reaction);
        }
        self.sign_next();
    }
    /// Puts this person's seal on what is kept here of their own, for whoever it is handed on to.
    fn seal_own(&mut self, what: &Json, seal: &str) {
        let me = self.room.me.clone();
        let Some(Packet { what, .. }) = Packet::read(what, &me) else { return };
        let mine = |id: &str| self.here(id).filter(|it| it.from == me);
        match what {
            What::Message(said, _) => {
                if let Some(mut it) = mine(&said.id).filter(|it| it.seal.is_none()) {
                    it.seal = Some(seal.into());
                    // Edited since it was said: the seal is on its first words.
                    it.sealed_words = it.edited.map(|_| seals::pack_hash(&seals::words_hash(&said.text, &said.mentions)));
                    self.change(&it);
                }
            }
            What::Edit { id, at, .. } => {
                if let Some(mut it) = self.here(&id).filter(|it| it.edited == Some(at) && it.edit_seal.is_none() && it.seal.is_some()) {
                    it.edit_seal = Some(seal.into());
                    self.change(&it);
                }
            }
            What::Delete { id, .. } => self.books(|books| books.bury(&Deletion { id, by: me, seal: Some(seal.into()), writer: None })),
            What::Vote { poll, vote, .. } => drop(self.books(|books| books.sign_vote(&poll, &me, vote.at, seal))),
            What::React { message, emoji, at, .. } => drop(self.books(|books| books.sign_reaction(&message, &me, &emoji, at, seal))),
            _ => {}
        }
    }

    /// Has a packet wait for the relay, and sends it where it can.
    fn go(&mut self, what: Json, reaction: bool) {
        self.books(|books| books.queue(Book::Unsent, &what, true, reaction));
        self.send_waiting();
    }
    /// Sends what waits, but for what the relay is being asked to take already.
    pub fn send_waiting(&mut self) {
        if !self.room.reached {
            return;
        }
        for it in self.books(|books| books.waiting(Book::Unsent)) {
            let key = it.what.map().map_or(RoomKey::Space, |what| self.key_for(what));
            if !self.goes(key) || !self.room.flying.insert(it.place) {
                continue;
            }
            let way = if it.reaction { RoomWay::Reaction } else { RoomWay::Kept };
            self.send(it.what.to_string(), key, None, way, move |at, went| at.went_out(it.place, went));
        }
    }
    fn went_out(&mut self, place: i64, went: RoomSent) {
        let room = &mut *self.room;
        room.flying.remove(&place);
        match went {
            RoomSent::Gone => {
                room.failures = 0;
                self.books(|books| books.sent(Book::Unsent, place));
            }
            RoomSent::Locked => room.missed = true,
            RoomSent::Away => {
                if room.retry.is_none() {
                    let wait = RETRY << room.failures.min(LONGER);
                    // Not all at once, where a relay that was gone is back.
                    let more = u32::from_le_bytes(crate::crypto::random()) as i64 % wait;
                    room.retry = Some(self.now + wait + more);
                    room.failures += 1;
                }
            }
        }
    }
    /// Has what an earlier version had waiting go the way of the rest.
    pub fn take_up_old(&mut self) {
        for book in [Book::Awaiting, Book::Unsaid] {
            for it in self.books(|books| books.waiting(book)) {
                self.books(|books| books.sent(book, it.place));
                if it.keep || it.reaction {
                    self.queue(it.what, it.reaction);
                }
            }
        }
        self.sign_next();
    }

    /// The newest key is missing, or here.
    pub fn is_locked(&mut self, locked: bool) {
        self.room.locked = locked;
        if self.room.missed && !locked {
            self.room.missed = false;
            self.send_waiting();
            self.say_hi(true, None);
            self.ask();
        }
    }

    /// Keeps a message of the chat as it is now.
    pub fn change(&mut self, message: &Message) {
        self.shelves.change(&self.room.space.room, &row(message));
        self.room.news.messages.insert(message.id.clone());
    }

    /// In a space that is or was open to websites, has messages be the circle's alone.
    pub fn keep_inside(&mut self, ids: &[&str]) {
        if self.room.space.is_shared() {
            self.books(|books| books.mark(Book::Inside, ids.iter().copied()));
            for id in ids {
                self.room.web_posts.remove(*id);
                self.room.news.messages.insert((*id).to_owned());
            }
        }
    }
}
