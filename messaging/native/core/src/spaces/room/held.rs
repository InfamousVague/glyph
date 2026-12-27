//! The automod in a room. Nobody but the people there can read what is said, so each device looks at what comes: a message
//! against the rules waits, out of the chat, for a moderator to let it through or take it away. What this device's person,
//! the owner and the moderators write is not looked at. A name that is unfit to show has another in its place.
use super::{At, Room, row};
use crate::automod::{Action, Approval, Epoch, Rules, SignedRules, check, check_name, epoch_words, next_epoch};
use crate::files::hex;
use crate::json::Json;
use crate::spaces::kept::{Book, Books, Paper, Rank};
use crate::spaces::message::{Message, Reply};
use crate::spaces::packets::What;
use crate::spaces::roster::Roster;

/// The most rules kept that came before the roster that lets their signer make them, one for each signer, and the most of
/// this person's messages known to be held back elsewhere.
const WAITING: usize = 8;
const HELD_ELSEWHERE: usize = 500;

#[derive(Default)]
pub struct Automod {
    /// The circle's, which go before the space's own.
    pub circle: Option<Rules>,
    own: Option<SignedRules>,
    /// The space's own, once whoever signed them may not any more. The next ones come after them all the same.
    lapsed: Option<SignedRules>,
    waiting: Vec<SignedRules>,
    usual: Rules,
}

impl Automod {
    /// With the space's own rules as they were kept.
    pub fn begin(kept: Option<&Json>, circle: Option<&str>, room: &str, roster: &Roster) -> Self {
        let kept = kept.and_then(SignedRules::read).filter(|it| it.is_signed(room, &roster.owner));
        let (own, lapsed) = kept.into_iter().partition::<Vec<_>, _>(|it| roster.can_manage(&it.by));
        let mut it = Self { own: own.into_iter().next(), lapsed: lapsed.into_iter().next(), ..Self::default() };
        it.set_circle(circle);
        it
    }
    pub fn set_circle(&mut self, rules: Option<&str>) {
        self.circle = rules.and_then(Json::read).map(|it| Rules::read(&it));
    }
    pub fn rules(&self) -> &Rules {
        self.circle.as_ref().or(self.own.as_ref().map(|it| &it.rules)).unwrap_or(&self.usual)
    }
    /// The space's own, where they are in force.
    pub fn own(&self) -> Option<&SignedRules> {
        self.own.as_ref()
    }
    fn last(&self) -> Option<&SignedRules> {
        self.own.as_ref().or(self.lapsed.as_ref())
    }

    fn take(&mut self, rules: SignedRules) {
        self.waiting.retain(|it| it.is_newer(&rules));
        (self.own, self.lapsed) = (Some(rules), None);
    }
    /// Keeps rules by someone who may not make them, as far as is known yet.
    fn wait(&mut self, rules: SignedRules) {
        if self.waiting.iter().any(|it| it.by == rules.by && !rules.is_newer(it)) {
            return;
        }
        self.waiting.retain(|it| it.by != rules.by);
        self.waiting.push(rules);
        if self.waiting.len() > WAITING {
            self.waiting.remove(0);
        }
    }
    /// There is another roster: some may make rules now, and some no longer. The rules that are in force since, where they
    /// are others.
    fn judge(&mut self, roster: &Roster) -> Option<SignedRules> {
        if self.own.as_ref().is_some_and(|it| !roster.can_manage(&it.by)) {
            self.lapsed = self.own.take();
        }
        let all = self.waiting.iter().chain(&self.lapsed).filter(|it| roster.can_manage(&it.by));
        let best = all.fold(None, |best: Option<&SignedRules>, it| best.filter(|best| !it.is_newer(best)).or(Some(it)))?;
        let best = best.clone();
        self.own.as_ref().is_none_or(|own| best.is_newer(own)).then(|| self.take(best.clone()))?;
        Some(best)
    }
}

impl Room {
    fn is_approved(&self, message: &Message, text: &str, books: &Books) -> bool {
        let all = books.approvals(&message.id).into_iter().filter_map(|it| Approval::read(&it));
        all.into_iter().any(|it| it.covers(message.edited.unwrap_or(0), text) && self.lets_through(&it.by, message) && it.is_signed(&self.space.room))
    }
    /// Whether a message waits for a moderator.
    pub fn is_held_back(&self, message: &Message, books: &Books) -> bool {
        if self.is_exempt(&message.from) {
            return false;
        }
        let text = message.automod_text();
        check(&text, self.automod.rules()).action != Action::Allow && !self.is_approved(message, &text, books)
    }
    /// What becomes of a message of this person's, on every device but their own.
    pub fn own_action(&self, message: &Message) -> Action {
        if self.is_moderator(&self.me) { Action::Allow } else { check(&message.automod_text(), self.automod.rules()).action }
    }

    fn is_fit(&self, name: &str) -> bool {
        name.is_empty() || check_name(name, self.automod.rules()).is_none()
    }
    /// A person's name, or the one that stands in for it.
    pub fn shown_name(&self, id: &str, name: &str) -> String {
        if self.is_exempt(id) || self.is_fit(name) { name.into() } else { self.stand_in(id) }
    }
    fn stand_in(&self, id: &str) -> String {
        self.names.stand_in.replace("{id}", &id.chars().take(4).collect::<String>())
    }
}

impl At<'_> {
    /// A message as it is fit to show. What somebody made up of the message they answer is looked at as their own words.
    pub fn fit(&self, message: Message) -> Message {
        let room = &*self.room;
        if room.is_exempt(&message.from) {
            return message;
        }
        let is_unfit = |words: &str| !words.is_empty() && check(words, room.automod.rules()).action != Action::Allow;
        let name = room.shown_name(&message.from, &message.name);
        let reply = message.reply.as_ref().map(|it| {
            let quoted = self.here(&it.id).map(|it| Reply::to(&it));
            let is_true = |of: fn(&Reply) -> &str| quoted.as_ref().is_some_and(|quoted| of(quoted) == of(it));
            let (bad_name, bad_words) = (!is_true(|it| &it.name) && !room.is_fit(&it.name), !is_true(|it| &it.text) && is_unfit(&it.text));
            Reply {
                name: if bad_name { room.stand_in(&it.from) } else { it.name.clone() },
                text: if bad_words { "…".into() } else { it.text.clone() },
                ..it.clone()
            }
        });
        let words = |details: &[(String, String)]| details.iter().map(|it| it.1.as_str()).collect::<Vec<_>>().join("\n");
        let note = message.note.clone().filter(|it| !is_unfit(&words(&it.details)));
        if name == message.name && reply == message.reply && note == message.note { message } else { message.fit(&name, reply, note) }
    }

    pub fn hold_back(&mut self, message: &Message) {
        let went = self.books(|books| books.hold(&row(message)));
        self.room.news.messages.extend(went.into_iter().chain([message.id.clone()]));
    }
    /// Looks at what waits again: the rules, or whose word counts, are others now.
    pub fn judge_again(&mut self) {
        for message in self.shelves.read(&self.room.space.room).held().iter().filter_map(super::read) {
            self.room.news.messages.insert(message.id.clone());
            if !self.is_held_back(&message) {
                self.add(vec![message]);
            }
        }
    }
    pub fn is_held_back(&self, message: &Message) -> bool {
        self.room.is_held_back(message, self.shelves.read(&self.room.space.room))
    }
    /// Looks at a message of this person's before it is said. Whether it may be.
    pub fn may_say(&mut self, message: &Message) -> bool {
        let action = self.room.own_action(message);
        if action == Action::Hold {
            self.room.held_elsewhere.insert(message.id.clone());
            self.room.news.messages.insert(message.id.clone());
            if self.room.held_elsewhere.len() > HELD_ELSEWHERE {
                self.room.held_elsewhere.pop_first();
            }
        }
        action != Action::Block
    }

    pub fn heard_rules(&mut self, json: &Json) {
        let (space, automod) = (&self.room.space, &mut self.room.automod);
        let Some(rules) = SignedRules::read(json) else { return };
        if automod.own.as_ref().is_some_and(|own| !rules.is_newer(own)) || !rules.is_signed(&space.room, &space.owner) {
            return;
        }
        if self.room.roster.can_manage(&rules.by) { self.take_rules(rules) } else { automod.wait(rules) }
    }
    fn take_rules(&mut self, rules: SignedRules) {
        self.keep_rules(&rules);
        self.room.automod.take(rules);
        self.rules_changed();
    }
    fn keep_rules(&mut self, rules: &SignedRules) {
        let epoch = rules.epoch.as_ref().map_or(0, |it| it.number);
        let rank = Rank { epoch, version: rules.version, signature: &rules.signature };
        self.books(|books| books.set_paper(Paper::Rules, &rank, &rules.write().to_string()));
    }
    pub fn rules_changed(&mut self) {
        self.room.news.everyone = true;
        self.judge_again();
    }
    /// There is another roster.
    pub fn judge_rules(&mut self) {
        if let Some(rules) = self.room.automod.judge(&self.room.roster) {
            self.keep_rules(&rules);
        }
        self.rules_changed();
    }

    pub fn set_rules(&mut self, task: u32, rules: &str) {
        match Json::read(rules).filter(|_| self.room.manages() && self.room.automod.circle.is_none()) {
            Some(rules) => self.publish_rules(Rules::read(&rules), move |at, went| at.done(task, went)),
            None => self.done(task, false),
        }
    }
    /// Signs the space's own rules and says them. The owner signs for a new epoch first.
    pub fn publish_rules(&mut self, rules: Rules, then: impl FnOnce(&mut At, bool) + Send + 'static) {
        let (owner, me) = (self.room.space.owner.clone(), self.room.me.clone());
        if !self.room.roster.is_owner(&me) {
            return self.sign_rules(rules, None, then);
        }
        let number = next_epoch(self.room.automod.last(), self.now);
        self.sign(&me, epoch_words(&owner, &self.room.space.room, number).into_bytes(), move |at, signature| match signature {
            Some(it) => at.sign_rules(rules, Some(Epoch { number, signature: hex(&it) }), then),
            None => then(at, false),
        });
    }
    fn sign_rules(&mut self, rules: Rules, epoch: Option<Epoch>, then: impl FnOnce(&mut At, bool) + Send + 'static) {
        let (room, me) = (self.room.space.room.clone(), self.room.me.clone());
        let had = self.room.automod.last().cloned();
        let Some(mut next) = SignedRules::next(rules, had.as_ref(), &me, &hex(&self.room.key), epoch) else { return then(self, false) };
        self.sign(&me, next.words_to_sign(&room).into_bytes(), move |at, signature| {
            if at.room.automod.last() != had.as_ref() {
                return at.publish_rules(next.rules, then);
            }
            next.signature = signature.map(|it| hex(&it)).unwrap_or_default();
            let went = next.is_signed(&room, &at.room.space.owner) && at.room.roster.can_manage(&next.by);
            if went {
                at.say(&What::Automod(next.write()));
                at.take_rules(next);
            }
            then(at, went);
        });
    }

    /// A moderator's word that lets a message through. One on a message that is not here yet has to be of somebody whose
    /// word counts for all.
    pub fn heard_approval(&mut self, json: &Json) {
        let Some(it) = Approval::read(json) else { return };
        let may = match self.known(&it.message) {
            Some((message, _)) => {
                let is_of_other_words = || it.edited == message.edited.unwrap_or(0) && !it.covers(it.edited, &message.automod_text());
                self.room.lets_through(&it.by, &message) && !is_of_other_words()
            }
            None => self.room.is_moderator(&it.by) || self.room.space.blend,
        };
        if may && self.has_no(&it) && it.is_signed(&self.room.space.room) {
            self.take_approval(&it);
        }
    }
    /// Whether the same word is not here yet: the relay hands over what it keeps each time this device comes in.
    fn has_no(&self, it: &Approval) -> bool {
        !self.shelves.read(&self.room.space.room).approvals(&it.message).contains(&it.write())
    }
    fn take_approval(&mut self, it: &Approval) {
        if !self.books(|books| books.approve(&it.write())) {
            return;
        }
        let Some((message, is_held)) = self.known(&it.message) else { return };
        let is_approved = self.room.is_approved(&message, &message.automod_text(), self.shelves.read(&self.room.space.room));
        if is_approved && self.room.held_elsewhere.remove(&message.id) {
            self.room.news.messages.insert(message.id.clone());
        }
        if is_held && is_approved {
            self.add(vec![message]);
        }
    }
    pub fn approve(&mut self, task: u32, id: &str) {
        let me = self.room.me.clone();
        let Some(message) = self.held(id).filter(|it| !self.room.key.is_empty() && self.room.lets_through(&me, it)) else {
            return self.done(task, false);
        };
        let mut it = Approval::new(id, message.edited.unwrap_or(0), &message.automod_text(), &me, &hex(&self.room.key));
        self.sign(&me, it.words_to_sign(&self.room.space.room).into_bytes(), move |at, signature| {
            it.signature = signature.map(|it| hex(&it)).unwrap_or_default();
            let went = it.is_signed(&at.room.space.room);
            if went {
                at.take_approval(&it);
                at.say(&What::Approved(it.write()));
            }
            at.done(task, went);
        });
    }

    /// Moderators' words on the messages that are told of, as they are handed on.
    pub fn approvals(&self, is_told: impl Fn(&str) -> bool) -> Vec<Json> {
        let books = self.shelves.read(&self.room.space.room);
        let all = books.all(Book::Approvals).filter(|id| is_told(id)).flat_map(|id| books.approvals(id));
        all.filter(|it| Approval::read(it).is_some_and(|it| it.is_signed(&self.room.space.room))).collect()
    }
}
