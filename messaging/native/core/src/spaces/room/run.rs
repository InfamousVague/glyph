//! How the space is run: its roster, its description and its pin, who is muted or put out, and what websites are told of
//! its circle. Whatever changes it is signed first, and stands where every device would believe it.
use super::outside::{RoomFacts, RoomSpace, RoomWeb};
use super::shown::RoomOut;
use super::{At, Slot};
use crate::automod::Rules;
use crate::crypto::name_of;
use crate::files::{hex, is_hex};
use crate::json::Json;
use crate::spaces::kept::{Paper, Rank};
use crate::spaces::packets::What;
use crate::spaces::roster::{ADMIN, Kind, LISTENER, MEMBER, Notice, PERMS, Perm, Role, Roster};
use crate::spaces::web_roster::{Draft, Named, WebRoster};
use crate::text::units;
use crate::time::DAY;
use std::collections::BTreeSet;
use std::mem;

/// The most units of a description that is said, and how long what pages go by stands before it is said again.
const ABOUT_MOST: usize = 300;
const WEB_AGAIN: i64 = 20 * DAY;

const FILES: [Perm; 2] = [Perm::UploadFiles, Perm::ManageFiles];

/// The roster and what is signed beside it, as they come and as this person changes them.
impl At<'_> {
    pub fn heard_roster(&mut self, json: &Json) {
        let (space, held) = (&self.room.space, &self.room.roster);
        if let Some(it) = Roster::read(json).filter(|it| it.replaces(held) && it.trusted(&space.owner)) {
            self.take_roster(it);
        }
    }
    fn take_roster(&mut self, roster: Roster) {
        let rank = Rank { epoch: 0, version: roster.version, signature: "" };
        self.books(|books| books.set_paper(Paper::Roster, &rank, &Json::Map(roster.write()).to_string()));
        self.room.roster = roster;
        let room = &mut *self.room;
        // What somebody signed who may not any more waits, in case they may again.
        for slot in &mut room.notices {
            if let Some(it) = slot.held.take_if(|it| !room.roster.can_manage(&it.by)) {
                slot.wait(it);
            }
        }
        for kind in [Kind::About, Kind::Pin] {
            let slot = &mut self.room.notices[kind as usize];
            if let Some(it) = slot.waiting.take_if(|it| self.room.roster.can_manage(&it.by)) {
                self.take_notice(it);
            }
        }
        self.judge_rules();
        let room = &mut *self.room;
        if room.roster.banned.contains(&room.me) {
            room.out = Some(RoomOut::Banned);
        } else if room.out == Some(RoomOut::Banned) {
            room.out = None;
        }
    }

    pub fn heard_notice(&mut self, it: Notice) {
        let (room, roster) = (&self.room.space.room, &self.room.roster);
        let slot = &mut self.room.notices[it.kind as usize];
        if !it.replaces(slot.held.as_ref()) || !it.is_signed(room) {
            return;
        }
        if roster.can_manage(&it.by) { self.take_notice(it) } else { slot.wait(it) }
    }
    fn take_notice(&mut self, it: Notice) {
        let (paper, rank) = (it.kind.paper(), Rank { epoch: 0, version: it.version, signature: &it.signature });
        self.books(|books| books.set_paper(paper, &rank, &Json::Map(it.write()).to_string()));
        let slot = &mut self.room.notices[it.kind as usize];
        slot.waiting.take_if(|waiting| waiting.version <= it.version);
        slot.held = Some(it);
    }
    pub fn set_notice(&mut self, task: u32, kind: Kind, words: &str) {
        let words = if kind == Kind::About { units::cut(units::trim(words), ABOUT_MOST) } else { words };
        let slot = &self.room.notices[kind as usize];
        let next = Notice::next(kind, words, slot.held.as_ref(), &self.room.key).filter(|_| self.room.manages());
        let Some(mut next) = next else { return self.done(task, false) };
        let (room, me, words) = (self.room.space.room.clone(), self.room.me.clone(), words.to_owned());
        let had = slot.held.clone();
        self.sign(&me, next.words_to_sign(&room), move |at, signature| {
            if at.room.notices[kind as usize].held != had {
                return at.set_notice(task, kind, &words);
            }
            next.signature = signature.map(|it| hex(&it)).unwrap_or_default();
            let went = next.is_signed(&room) && at.room.roster.can_manage(&next.by);
            if went {
                at.say(&What::Notice(next.clone()));
                at.take_notice(next);
            }
            at.done(task, went);
        });
    }

    /// Signs the next roster by the holder of `key` and says it. Where there is another by the time it is signed, that one is
    /// changed instead. In a space open to websites the circle's list stands in its place, and it is not changed.
    fn publish(&mut self, key: &[u8], change: impl Fn(&mut Roster) + Send + 'static, then: impl FnOnce(&mut At, bool) + Send + 'static) {
        let Some(by) = name_of(key).filter(|_| !self.room.space.is_shared()) else { return then(self, false) };
        let (key, had) = (key.to_owned(), self.room.roster.signature.clone());
        let mut next = self.room.roster.next(&key, &change);
        self.sign(&by, next.words_to_sign(), move |at, signature| {
            if at.room.roster.signature != had {
                return at.publish(&key, change, then);
            }
            next.signature = signature.map(|it| hex(&it));
            // As every other device reads it.
            let json = Json::Map(next.write());
            let next = Roster::read(&json).filter(|it| it.version > at.room.roster.version && it.trusted(&at.room.space.owner));
            let went = next.is_some();
            if let Some(next) = next {
                at.say(&What::Roster(json));
                at.take_roster(next);
            }
            then(at, went);
        });
    }
    /// Changes the roster where this person may, and says so.
    fn change_roster(&mut self, task: u32, may: bool, change: impl Fn(&mut Roster) + Send + 'static) {
        if !may || !self.room.manages() {
            return self.done(task, false);
        }
        let key = self.room.key.clone();
        self.publish(&key, change, move |at, went| at.done(task, went));
    }

    pub fn set_role(&mut self, task: u32, id: &str, role: &str) {
        let (roster, me) = (&self.room.roster, self.room.me.clone());
        let is_owner = roster.is_owner(&me);
        // An admin gives out only roles below their own, and the owner alone makes admins.
        let may = roster.outranks(&me, id) && roster.role(role).is_some_and(|it| is_owner || (role != ADMIN && it.rank < roster.role_of(&me).rank));
        if role == ADMIN && may && self.room.manages() {
            let key = self.room.key.clone();
            return self.make_admin(task, &key, id);
        }
        let (id, role) = (id.to_owned(), role.to_owned());
        self.change_roster(task, may, move |roster| {
            roster.grants.remove(&id);
            roster.assigned.insert(id.clone(), role.clone());
        });
    }
    fn make_admin(&mut self, task: u32, key: &[u8], id: &str) {
        let (key, id) = (key.to_owned(), id.to_owned());
        let owner = name_of(&key).unwrap_or_default();
        self.sign(&owner, self.room.roster.grant_to_sign(&id), move |at, signature| {
            let Some(grant) = signature else { return at.done(task, false) };
            let change = move |roster: &mut Roster| {
                roster.grants.insert(id.clone(), hex(&grant));
                roster.assigned.insert(id.clone(), ADMIN.into());
            };
            at.publish(&key, change, move |at, went| at.done(task, went));
        });
    }
    /// Has the owner, by the key they had, make somebody an admin. Nothing is to be done where that is not the owner's, or
    /// they are one.
    pub fn grant(&mut self, task: u32, owner: &[u8], id: &str) {
        let is_owner = name_of(owner).is_some_and(|it| self.room.roster.is_owner(&it));
        if !is_owner || self.room.roster.can_manage(id) {
            self.done(task, true);
        } else if !self.room.reached {
            self.done(task, false);
        } else {
            self.make_admin(task, owner, id);
        }
    }

    pub fn save_role(&mut self, task: u32, mut role: Role) {
        // Only what a space of this kind has, and no leave to comment beside the one to write, which is more.
        let is_admin = role.id == ADMIN;
        let is_of_kind = |it: &Perm| self.room.space.files || !FILES.contains(it);
        role.perms = PERMS.iter().map(|it| it.0).filter(|it| is_of_kind(it) && (is_admin || role.perms.contains(it))).collect();
        if role.perms.contains(&Perm::Chat) {
            role.perms.remove(&Perm::Comment);
        }
        role.rank = if is_admin { 30 } else { role.rank.clamp(1, 29) };
        self.change_roster(task, true, move |roster| {
            roster.roles = roster.ranked().into_iter().cloned().collect();
            match roster.roles.iter_mut().find(|it| it.id == role.id) {
                Some(it) => *it = Role { other: it.other.clone(), other_perms: it.other_perms.clone(), ..role.clone() },
                None => roster.roles.push(role.clone()),
            }
        });
    }
    pub fn delete_role(&mut self, task: u32, id: &str) {
        let may = id != ADMIN && id != self.room.roster.newcomer;
        let id = id.to_owned();
        self.change_roster(task, may, move |roster| {
            roster.roles = roster.ranked().into_iter().filter(|it| it.id != id).cloned().collect();
            roster.assigned.retain(|_, role| *role != id);
        });
    }
    pub fn set_newcomer(&mut self, task: u32, role: &str) {
        let may = role != ADMIN && self.room.roster.role(role).is_some();
        let role = role.to_owned();
        self.change_roster(task, may, move |roster| roster.newcomer.clone_from(&role));
    }
    pub fn set_stage(&mut self, task: u32, on: bool) {
        self.change_roster(task, on != self.room.is_stage(), move |roster| {
            let listener = roster.role(LISTENER).is_none().then(Role::listener);
            roster.roles = roster.ranked().into_iter().cloned().chain(listener).collect();
            roster.newcomer = if on { LISTENER } else { MEMBER }.into();
            roster.assigned.retain(|_, role| on || role != LISTENER);
        });
    }

    /// Mutes somebody for everyone. A mute stands in the roster where this person signs it; a moderator's is said to those
    /// who are there, and holds for as long as they are.
    pub fn mute(&mut self, task: u32, id: &str, on: bool) {
        if !self.room.may_mute(&self.room.me, id) {
            return self.done(task, false);
        }
        let (manages, is_held) = (self.room.manages(), self.room.mutes.contains(id));
        if !manages || (!on && is_held) {
            self.pass_on(&What::Mute { who: id.into(), on }, None);
            self.hold_mute(id, on);
        }
        if manages && (on || !is_held || self.room.roster.muted.contains(id)) {
            let id = id.to_owned();
            self.change_roster(task, true, move |roster| put(&mut roster.muted, &id, on));
        } else {
            self.done(task, true);
        }
    }
    pub fn hold_mute(&mut self, id: &str, on: bool) {
        put(&mut self.room.mutes, id, on);
        self.room.news.people.insert(id.into());
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let may = self.room.may_remove(&self.room.me, id);
        if may {
            self.put_out(id);
        }
        may
    }
    fn put_out(&mut self, id: &str) {
        self.pass_on(&What::Kick, Some(id));
        self.room.people.remove(id);
        self.room.news.people.insert(id.into());
    }
    pub fn ban(&mut self, task: u32, id: &str, on: bool) {
        let room = &*self.room;
        if !room.roster.can(&room.me, Perm::Ban) || !room.roster.outranks(&room.me, id) || !room.manages() {
            return self.done(task, false);
        }
        let (key, id) = (room.key.clone(), id.to_owned());
        let who = id.clone();
        let change = move |roster: &mut Roster| put(&mut roster.banned, &who, on);
        self.publish(&key, change, move |at, went| {
            if went && on {
                at.put_out(&id);
            }
            at.done(task, went);
        });
    }
}

/// Has somebody be among some, or no longer.
fn put(all: &mut BTreeSet<String>, id: &str, on: bool) {
    if on {
        all.insert(id.into());
    } else {
        all.remove(id);
    }
}

impl Slot {
    fn wait(&mut self, it: Notice) {
        if self.waiting.as_ref().is_none_or(|waiting| it.version > waiting.version) {
            self.waiting = Some(it);
        }
    }
}

impl Kind {
    fn paper(self) -> Paper {
        match self {
            Self::About => Paper::About,
            Self::Pin => Paper::Pin,
        }
    }
}

/// What the rest of the app has to say of the space.
impl At<'_> {
    pub fn is_space(&mut self, space: RoomSpace) {
        let was = mem::replace(&mut self.room.space, space);
        let (web, files) = (self.room.space.web, self.room.space.files);
        if web != was.web {
            if was.web == RoomWeb::Never {
                self.know_inside();
            }
            self.room.news.whole = true;
            // Who is here and what was missed are asked again: what goes under which key is another thing now.
            self.say_hi(true, None);
            self.ask();
        }
        if files != was.files {
            self.is_kind(files);
        }
        self.mirror();
    }
    /// It is for files now, or no longer: each role gains what its like has in such a space, or loses what only those have.
    fn is_kind(&mut self, files: bool) {
        if self.room.roster.version == 0 && self.room.roster.signature.is_none() {
            self.room.roster = Roster::first(&self.room.space.owner, files);
            return self.rules_changed();
        }
        if self.room.manages() {
            let (key, usual) = (self.room.key.clone(), Role::first(true));
            let change = move |roster: &mut Roster| {
                roster.roles = roster.ranked().into_iter().cloned().collect();
                for role in &mut roster.roles {
                    role.perms.retain(|it| !FILES.contains(it));
                    let like = usual.iter().find(|it| it.id == role.id && files);
                    role.perms.extend(like.into_iter().flat_map(|it| &it.perms).filter(|it| FILES.contains(it)));
                }
            };
            self.publish(&key, change, |_, _| {});
        }
    }
    /// Has it be known which messages are the circle's alone. The first time all that is here is: it is from before.
    pub fn know_inside(&mut self) {
        if self.books(|books| !books.knows_inside()) {
            let ids: Vec<_> = self.shelves.page(&self.room.space.room, None, usize::MAX).into_iter().rev().map(|it| it.id).collect();
            self.books(|books| books.know_inside(ids.iter().map(String::as_str)));
        }
    }

    pub fn is_told(&mut self, facts: RoomFacts) {
        let facts = facts.sorted();
        if self.room.told != facts {
            if self.room.told.automod != facts.automod {
                self.room.automod.set_circle(facts.automod.as_deref());
            }
            self.room.places = facts.places();
            self.room.told = facts;
            self.rules_changed();
            self.send_waiting();
        }
        self.mirror();
    }
}

type Signed = Box<dyn FnOnce(&mut At, Vec<Vec<u8>>) + Send>;

/// What pages go by: they have the space's link alone, and none of the circle's list.
impl At<'_> {
    pub fn heard_web(&mut self, json: &Json) {
        let (space, held) = (&self.room.space, self.room.web.as_ref());
        if let Some(it) = WebRoster::read(json, &space.owner, &space.room).filter(|it| it.replaces(held)) {
            self.room.web = Some(it);
            self.keep_web();
        }
    }
    fn keep_web(&mut self) {
        let Some(it) = &self.room.web else { return };
        let rank = Rank { epoch: it.epoch, version: it.version, signature: "" };
        let said = crate::json!({"r": it.json.clone(), "at": self.room.web_said});
        self.books(|books| books.set_paper(Paper::WebRoster, &rank, &said.to_string()));
    }
    fn say_web(&mut self) {
        self.room.web_said = self.now;
        self.keep_web();
        let said = self.room.web.as_ref().map(|it| What::Roster(it.json.clone().into()));
        said.iter().for_each(|it| self.say(it));
    }

    /// Tells pages who runs the circle and whom it put out, and its rules, where they were told something else. The owner
    /// says all of it; an admin whom they put out, where it was they who did. It is said again every so often, for the
    /// relay keeps nothing for ever.
    pub fn mirror(&mut self) {
        let room = &*self.room;
        if !room.space.is_open() || !room.reached || room.key.is_empty() || room.web_signing {
            return;
        }
        // One that is no id would have a page refuse all of it.
        let ids = |all: &[String]| all.iter().filter(|it| is_hex(it, 32)).cloned().collect::<BTreeSet<_>>();
        let (admins, moderators, removed) = (ids(&room.told.admins), ids(&room.told.moderators), ids(&room.told.removed));
        let named = Named { admins: &admins, moderators: &moderators, removed: &removed };
        let (held, owns) = (room.web.as_ref(), room.roster.is_owner(&room.me));
        let is_old = self.now - room.web_said > WEB_AGAIN;
        let space = &room.space;
        if owns && !held.is_some_and(|it| it.says(named)) {
            return self.sign_web(Draft::by_owner(&space.owner, &space.room, held, named, &Role::first(space.files)), true);
        }
        if let Some(held) = held.filter(|it| !owns && room.told.changed_by == room.me && it.banned != removed)
            && let Some(draft) = Draft::by_admin(&room.me, held, &removed)
        {
            return self.sign_web(draft, false);
        }
        if is_old && held.is_some_and(|it| owns || it.manages(&room.me)) {
            self.say_web();
        }
        if owns {
            self.mirror_rules(is_old);
        }
    }
    fn sign_web(&mut self, draft: Draft, owns: bool) {
        self.room.web_signing = true;
        let words = if owns { draft.owner_words() } else { Vec::new() };
        self.sign_all(
            words,
            Vec::new(),
            Box::new(move |at, signatures| {
                let mut draft = if owns { draft.granted(&signatures) } else { draft };
                let (me, words) = (at.room.me.clone(), draft.words_to_sign(&at.room.key));
                at.sign(&me, words, move |at, signature| {
                    at.room.web_signing = false;
                    let space = &at.room.space;
                    let next = signature.and_then(|it| WebRoster::read(&draft.signed(&it), &space.owner, &space.room));
                    if let Some(next) = next.filter(|_| space.is_open() && at.room.reached) {
                        at.room.web = Some(next);
                        at.say_web();
                        at.mirror();
                    }
                });
            }),
        );
    }
    /// Asks for one signature after another. Those that are not given are empty, and nobody believes them.
    fn sign_all(&mut self, mut words: Vec<Vec<u8>>, mut signed: Vec<Vec<u8>>, then: Signed) {
        if words.is_empty() {
            return then(self, signed);
        }
        let (me, first) = (self.room.me.clone(), words.remove(0));
        self.sign(&me, first, move |at, signature| {
            signed.push(signature.unwrap_or_default());
            at.sign_all(words, signed, then);
        });
    }
    /// Has the space's own rules be the circle's, for pages know no others.
    fn mirror_rules(&mut self, is_old: bool) {
        let circle = self.room.automod.circle.clone().unwrap_or_default();
        let own = self.room.automod.own();
        if own.map_or_else(Rules::default, |it| it.rules.clone()) != circle {
            self.room.web_signing = true;
            self.publish_rules(circle, |at, _| at.room.web_signing = false);
        } else if let Some(own) = own.filter(|_| is_old).cloned() {
            self.say(&What::Automod(own.write()));
        }
    }
}
