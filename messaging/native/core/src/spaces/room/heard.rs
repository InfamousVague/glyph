//! What is heard in the room. Anyone who has the space's link can say anything there, so each word is taken for what its
//! sender may say, once the seal on it is found to be theirs, and what is here already is passed over before that. What
//! the relay kept comes again each time this device comes in, and what others hand over may be about anybody.
use super::outside::{RoomKey, RoomPacket};
use super::shown::RoomOut;
use super::{At, row};
use crate::json::{Json, Map};
use crate::spaces::kept::{Book, Deletion, Reaction, Tip, Vote, reactions_in, votes_in};
use crate::spaces::message::{Mention, Message};
use crate::spaces::packets::{Deleted, Hi, Packet, What};
use crate::spaces::roster::Perm;
use crate::spaces::seals::{self, sdk_check};
use std::mem;

/// The most edits, and deletions, that are kept for messages not here yet.
const EARLY: usize = 200;

/// Other words for a message, by one of its writer's devices.
#[derive(Clone)]
pub struct Edit {
    from: String,
    words: String,
    mentions: Vec<Mention>,
    at: i64,
    seal: Option<String>,
    /// The hash of the words it had first, where it was handed over with these.
    first: Option<String>,
}

impl At<'_> {
    pub fn heard(&mut self, it: &RoomPacket) {
        let (space, from) = (&self.room.space, it.from);
        let Some(json) = Json::read(it.said) else { return };
        let Some(Packet { to, what }) = Packet::read(&json, from) else { return };
        let is_for_blend = matches!(&what, What::Other(kind, _) if kind.starts_with("blend"));
        let is_own_way =
            (it.key == RoomKey::Seed) == is_for_blend && (space.blend || !is_for_blend) && (!it.reaction || matches!(what, What::React { .. }));
        let by_page = space.is_shared() && it.key != RoomKey::Inside;
        if !is_own_way || (by_page && !space.is_open()) {
            return;
        }
        if let Some(to) = to.filter(|to| *to != self.room.me) {
            // Somebody else is told to leave.
            if matches!(what, What::Kick) && !by_page && self.room.may_remove(from, &to) {
                self.room.people.remove(&to);
                self.room.news.people.insert(to);
            }
            return;
        }
        if self.room.is_shut(from) {
            return;
        }
        let what = if by_page { self.by_page(it, &json, what) } else { Some(what) };
        if !by_page && let Some(person) = self.room.people.get_mut(from).filter(|_| self.room.space.is_shared()) {
            person.inside = true;
        }
        if let Some(what) = what {
            self.act(it, &json, what, !by_page);
        }
    }

    /// What is left of a word on a page. Who runs the space is the circle's to say, a username there is a claim nobody
    /// checked, and files are the circle's to share. What the SDK signed is heard once that is found to be its writer's.
    fn by_page(&mut self, it: &RoomPacket, json: &Json, what: What) -> Option<What> {
        let what = match what {
            What::Notice(_) | What::Mute { .. } | What::Kick => return None,
            What::Hi(hi) => What::Hi(Box::new(Hi { name: hi.name, asks: hi.asks, ..Hi::default() })),
            What::History(all) => {
                What::History(all.into_iter().filter(|it| ["a", "st"].iter().all(|key| it.get(key).is_none_or(Json::is_null))).collect())
            }
            what => what,
        };
        let said = json.map().filter(|_| json.get("sg").is_some() && json.get("sl").is_none());
        let is_theirs = |at: &mut Self, said: &Map| {
            let check = sdk_check(it.said, said, &at.room.space.room, it.from);
            at.hold(check.map(|it| vec![it]))
        };
        said.is_none_or(|said| is_theirs(self, said)).then_some(what)
    }

    fn act(&mut self, it: &RoomPacket, json: &Json, what: What, inside: bool) {
        let from = it.from;
        let is_me = from == self.room.me;
        match what {
            What::Typing(on) if !is_me => {
                let was = if on { !self.room.typing.insert(from.into()) } else { self.room.typing.remove(from) };
                if on || was {
                    self.pass(from, it.said.into());
                }
            }
            What::Hi(hi) if !is_me => self.heard_hi(from, *hi, inside),
            What::Typing(_) | What::Hi(_) => {}
            What::Message(message, _) => self.heard_message(it, json, *message, inside),
            What::Vote { poll, vote, seal } => {
                self.heard_votes(from, vec![Vote { poll, voter: from.into(), choices: vote.choices, at: vote.at, seal }]);
            }
            What::Votes(votes, seals) => self.heard_votes(from, votes_in(&votes, &seals)),
            What::React { message, emoji, on, at, seal } => {
                self.heard_reactions(from, vec![Reaction { message, person: from.into(), emoji, on, at, seal }]);
            }
            What::Reacts(reactions, seals) => self.heard_reactions(from, reactions_in(&reactions, &seals)),
            What::Tip { message, tip, amount, .. } => {
                let tip = Tip { id: tip, by: from.into(), n: amount };
                if self.room.writes(from, true) && self.books(|books| books.tip(&message, &tip)) {
                    self.room.news.said.insert(message);
                }
            }
            What::Edit { ref id, ref text, ref mentions, at, ref seal } => {
                let is_here = self.known(id).is_some_and(|(message, _)| message.edited.unwrap_or(0) >= at);
                if !is_here && self.is_sealed(from, json, &what) {
                    let edit = Edit { from: from.into(), words: text.clone(), mentions: mentions.clone(), at, seal: seal.clone(), first: None };
                    self.heard_edit(id, edit);
                }
            }
            What::Delete { ref id, ref seal } => {
                let is_here = seal.is_some() && self.deletion(id).is_some_and(|it| it.seal.is_some());
                if !is_here && self.is_sealed(from, json, &what) {
                    self.heard_deletion(id, from, seal.as_deref());
                }
            }
            What::Deletes(all) => all.iter().for_each(|it| self.heard_deleted(it)),
            What::Ask(ask) => self.answer(from, &ask, self.room.space.is_open() && !inside),
            What::History(all) => self.heard_past(from, &all, inside),
            What::Roster(roster) if self.room.space.is_shared() => self.heard_web(&roster),
            What::Roster(roster) => self.heard_roster(&roster),
            What::Notice(notice) => self.heard_notice(notice),
            What::Mute { who, on } => {
                if self.room.may_mute(from, &who) {
                    self.hold_mute(&who, on);
                }
            }
            What::Kick => {
                let (room, me) = (&self.room, &self.room.me);
                let own_tag = room.told.own_tag();
                if (room.roster.can(from, Perm::RemoveMembers) && room.roster.outranks(from, me)) || room.moderates(from, me, own_tag.as_ref()) {
                    self.room.out = Some(if self.room.roster.banned.contains(me) { RoomOut::Banned } else { RoomOut::Removed });
                }
            }
            What::Automod(rules) => self.heard_rules(&rules),
            What::Approved(one) => self.heard_approval(&one),
            What::AllApproved(all) => all.iter().for_each(|it| self.heard_approval(it)),
            What::AskPicture | What::Picture(..) | What::Revoked(_) | What::AllRevoked(_) | What::Other(..) => self.pass(from, it.said.into()),
        }
    }

    /// Whether a word is its sender's: by its seal, or by the relay's word where it came with none.
    fn is_sealed(&mut self, from: &str, json: &Json, what: &What) -> bool {
        let room = &*self.room;
        let checks = what.checks(json, &room.space.room, from, |a, b| room.is_one(a, b));
        self.hold(checks)
    }

    /// A message that is here, and whether it waits for a moderator.
    pub fn known(&self, id: &str) -> Option<(Message, bool)> {
        self.here(id).map(|it| (it, false)).or_else(|| Some((self.held(id)?, true)))
    }
    fn deletion(&self, id: &str) -> Option<Deletion> {
        self.shelves.read(&self.room.space.room).deletion(id)
    }
}

/// Messages.
impl At<'_> {
    fn heard_message(&mut self, it: &RoomPacket, json: &Json, message: Message, inside: bool) {
        self.came_some();
        // Their words are here: they are not typing them any more.
        if self.room.typing.remove(it.from) {
            self.pass(it.from, r#"{"t":"typing","on":false}"#.into());
        }
        if self.room.space.is_shared() {
            if inside {
                self.keep_inside(&[&message.id]);
            } else if it.member {
                self.books(|books| books.mark(Book::Proved, [message.id.as_str()]));
            } else if !message.files.is_empty() || message.sticker.is_some() {
                // A page's visitor writes words.
                return;
            }
        }
        if !self.room.writes(it.from, message.thread.is_some()) || !self.is_news(&message) {
            return;
        }
        let room = &*self.room;
        let checks = message.checks(json, &room.space.room, |a, b| room.is_one(a, b));
        if self.hold(checks) {
            self.is_from_circle(it.from, message.circle.as_ref());
            self.came_in(message, false);
        }
    }

    /// Whether a message says anything that is not known here.
    fn is_news(&self, message: &Message) -> bool {
        let is_gone = self.deletion(&message.id).is_some_and(|it| it.writer.as_ref() == Some(&message.from));
        let is_other = |had: &Message| message.edited.unwrap_or(0) > had.edited.unwrap_or(0) || message.is_seal_of(had);
        !is_gone && self.known(&message.id).is_none_or(|(had, _)| is_other(&had))
    }

    /// Messages that someone hands on. Somebody else's is taken by its seal alone.
    fn heard_past(&mut self, from: &str, all: &[Json], inside: bool) {
        self.came_some();
        if inside && self.room.space.is_shared() {
            // An app that knows of no pages marks nothing, and all it hands on is the circle's alone.
            let is = |it: &Json, key| it.get(key).is_some_and(Json::is_one);
            let id = |it: &&Json| it.get_str("id").map(str::to_owned);
            let own: Vec<_> = all.iter().filter(|it| !is(it, "pu")).filter_map(|it| id(&it)).filter(|id| self.here(id).is_none()).collect();
            self.keep_inside(&own.iter().map(String::as_str).collect::<Vec<_>>());
            let theirs: Vec<_> = all.iter().filter(|it| is(it, "mb")).filter_map(|it| id(&it)).collect();
            self.books(|books| books.mark(Book::Proved, theirs.iter().map(String::as_str)));
        }
        for json in all {
            let Some(message) = Message::read_stored(json) else { continue };
            if !self.room.writes(&message.from, message.thread.is_some()) || !self.is_news(&message) {
                continue;
            }
            let room = &*self.room;
            let checks = message.checks(json, &room.space.room, |a, b| room.is_one(a, b));
            let is_theirs = checks.as_ref().is_some_and(|it| !it.is_empty()) || room.is_one(&message.from, from);
            if is_theirs && self.hold(checks) {
                self.came_in(message, true);
            }
        }
    }

    /// Takes a message in, or has the app asked first: about an agent's word, a plugin's card, and everything where posts are
    /// paid for.
    fn came_in(&mut self, message: Message, past: bool) {
        if self.room.told.paid || message.agent.is_some() || message.note.is_some() {
            self.to_judge[usize::from(past)].push(message);
        } else if self.room.posts(&message.from) {
            self.admit(vec![message], past);
        }
    }
    /// Asks about all that came in this turn.
    pub fn have_judged(&mut self) {
        for past in [false, true] {
            let messages = mem::take(&mut self.to_judge[usize::from(past)]);
            if !messages.is_empty() {
                self.judge(messages, past, move |at, may| at.admit(may, past));
            }
        }
    }

    /// Shows messages, or holds them back.
    fn admit(&mut self, messages: Vec<Message>, past: bool) {
        let mut shown = Vec::new();
        for message in messages {
            if let Some((had, is_held)) = self.known(&message.id) {
                // It was handed over before it was signed, and nobody else may hand it on without its seal.
                if message.is_seal_of(&had) {
                    if is_held { self.hold_back(&message) } else { self.change(&message) }
                } else if let Some(at) = message.edited {
                    let Message { id, from, text, mentions, edit_seal, sealed_words, .. } = message;
                    self.heard_edit(&id, Edit { from, words: text, mentions, at, seal: edit_seal, first: sealed_words });
                }
                continue;
            }
            let message = self.with_early_edit(message);
            let message = self.fit(message);
            if self.is_deleted_early(&message) {
                continue;
            }
            // A delayed delivery still counts when admitted. Replaying a history page does not.
            self.room.news.activity |= !past;
            if self.is_held_back(&message) {
                self.hold_back(&message);
            } else {
                shown.push(message);
            }
        }
        if !shown.is_empty() {
            self.add(shown);
        }
    }
    /// Puts messages among those that are shown.
    pub fn add(&mut self, messages: Vec<Message>) {
        let went = self.shelves.add(&self.room.space.room, messages.iter().map(row).collect(), self.now);
        if self.room.space.is_shared() {
            // A replay may contain posts already held or removed. Count only
            // the rows that were added, and forget any evicted in this turn.
            let mut added: std::collections::BTreeSet<_> = went.new.iter().map(String::as_str).collect();
            for message in messages {
                if added.remove(message.id.as_str()) && self.is_on_web(&message.id, &message.from) {
                    self.room.web_posts.insert(message.id);
                }
            }
            for id in &went.gone {
                self.room.web_posts.remove(id);
            }
        }
        self.room.news.messages.extend(went.new.into_iter().chain(went.gone));
        self.came_some();
    }

    /// Whether this person wrote a message where pages read it.
    pub fn is_on_web(&self, id: &str, from: &str) -> bool {
        self.room.space.is_shared() && self.room.is_one(from, &self.room.me) && !self.is_marked(Book::Inside, id)
    }

    /// Whoever wrote a message may give it other words. One that is not here yet has them when it comes.
    fn heard_edit(&mut self, id: &str, edit: Edit) {
        let Some((message, _)) = self.known(id) else {
            let room = &mut *self.room;
            let may = match room.early_edits.get(id) {
                Some(had) => had.at < edit.at || !room.is_one(&had.from, &edit.from),
                None => room.early_edits.len() < EARLY,
            };
            if may {
                room.early_edits.insert(id.into(), edit);
            }
            return;
        };
        if !self.room.is_edit_of(&edit, &message) {
            return;
        }
        if message.agent.is_none() {
            return if self.room.posts(&message.from) {
                self.take_edit(id, edit)
            };
        }
        let id = id.to_owned();
        self.judge(vec![message], false, move |at, may| {
            if !may.is_empty() {
                at.take_edit(&id, edit);
            }
        });
    }
    fn take_edit(&mut self, id: &str, edit: Edit) {
        let Some((message, is_held)) = self.known(id).filter(|it| self.room.is_edit_of(&edit, &it.0)) else { return };
        let message = edit.of(&message);
        match (is_held, self.is_held_back(&message)) {
            (false, false) => self.change(&message),
            (true, false) => self.add(vec![message]),
            (_, true) => {
                if !is_held {
                    self.shelves.take_out(&self.room.space.room, id);
                    self.room.web_posts.remove(id);
                }
                self.hold_back(&message);
            }
        }
    }
    fn with_early_edit(&mut self, message: Message) -> Message {
        let edit = self.room.early_edits.remove(&message.id).filter(|it| self.room.is_edit_of(it, &message));
        edit.map_or_else(|| message.clone(), |it| it.of(&message))
    }

    fn heard_deleted(&mut self, it: &Deleted) {
        let is_here = self.deletion(&it.id).is_some_and(|it| it.seal.is_some());
        if !is_here && !self.room.is_shut(&it.by) && self.hold(it.check(&self.room.space.room).map(|it| vec![it])) {
            self.heard_deletion(&it.id, &it.by, Some(&it.seal));
        }
    }
    fn heard_deletion(&mut self, id: &str, by: &str, seal: Option<&str>) {
        if let Some((message, is_held)) = self.known(id) {
            let room = &*self.room;
            if if is_held { room.is_one(&message.from, by) || room.lets_through(by, &message) } else { room.may_delete(by, &message) } {
                self.take_away(id, by, seal);
            }
        } else if let Some(writer) = self.deletion(id).and_then(|it| it.writer) {
            // It is gone. Now that the deletion is signed it can be handed on.
            if seal.is_some() && self.room.may_delete_of(by, &writer, None) {
                self.books(|books| books.bury(&Deletion { id: id.into(), by: by.into(), seal: seal.map(Into::into), writer: Some(writer) }));
            }
        } else if self.room.early_deletions.len() < EARLY {
            self.room.early_deletions.insert(id.into(), (by.into(), seal.map(Into::into)));
        }
    }
    fn is_deleted_early(&mut self, message: &Message) -> bool {
        let early = self.room.early_deletions.get(&message.id).filter(|(by, _)| self.room.may_delete(by, message));
        let Some((by, seal)) = early.cloned() else { return false };
        self.room.early_deletions.remove(&message.id);
        let (id, writer) = (message.id.clone(), Some(message.from.clone()));
        self.books(|books| books.bury(&Deletion { id, by, seal, writer }));
        true
    }
    pub fn take_away(&mut self, id: &str, by: &str, seal: Option<&str>) {
        self.shelves.delete(&self.room.space.room, id, by, seal);
        self.room.web_posts.remove(id);
        self.room.news.messages.insert(id.into());
    }
}

impl super::Room {
    fn is_edit_of(&self, edit: &Edit, message: &Message) -> bool {
        message.editable() && self.is_one(&message.from, &edit.from) && edit.at > message.edited.unwrap_or(0)
    }
}

impl Edit {
    fn of(self, message: &Message) -> Message {
        message.edit(&self.words, self.mentions, self.at, self.seal, self.first)
    }
}

/// What is said on messages.
impl At<'_> {
    fn heard_votes(&mut self, from: &str, votes: Vec<Vote>) {
        for it in votes {
            let had = self.books(|books| books.has_vote(&it.poll, &it.voter, it.at, it.seal.is_some()));
            if had || !self.room.writes(&it.voter, true) || !self.room.posts(&it.voter) {
                continue;
            }
            let words = seals::vote_words(&self.room.space.room, &it.voter, &it.poll, it.at, &it.choices);
            if self.is_from(from, &it.voter, it.seal.as_deref(), words) && self.books(|books| books.vote(&it)) {
                self.room.news.said.insert(it.poll);
            }
        }
    }
    fn heard_reactions(&mut self, from: &str, reactions: Vec<Reaction>) {
        for it in reactions {
            let had = self.books(|books| books.has_reaction(&it.message, &it.person, &it.emoji, it.at, it.seal.is_some()));
            if had || !self.room.writes(&it.person, true) {
                continue;
            }
            let words = seals::reaction_words(&self.room.space.room, &it.person, &it.message, &it.emoji, it.on, it.at);
            if self.is_from(from, &it.person, it.seal.as_deref(), words) && self.books(|books| books.react(&it)) {
                self.room.news.said.insert(it.message);
            }
        }
    }
    /// Whether a word that `from` said or handed on is `who`'s: by their seal, and without one only their own.
    fn is_from(&mut self, from: &str, who: &str, seal: Option<&str>, words: Option<Vec<u8>>) -> bool {
        match seal {
            None => self.room.is_one(who, from),
            Some(seal) => self.hold(seals::check(seal, who, words).map(|it| vec![it])),
        }
    }
}
