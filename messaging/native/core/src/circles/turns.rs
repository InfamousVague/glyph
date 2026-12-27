//! What can be asked of the circles. What a person changes is given a `work` of the caller's choosing, and how it came out
//! is told by `circle_done` under the same: a signature may be long in coming.
use super::change::{Change, Picture, RoleStep, destination};
use super::engine::{self, AdminAsk, Signer, finish};
use super::invites::{self, WordProblem};
use super::keys::{Opened, Purpose, Ring};
use super::links::Invite;
use super::outside::{circle_done, circle_room_again};
use super::pages::{CircleMembers, circle_members};
use super::pay::Terms;
use super::record::{Circle, HUES, Record, Space, SpaceKind, SpaceWriters, hue_of_seed};
use super::relays::{Limits, Offered, address_of};
use super::rights::{CircleRight, EVERYONE, Rights, Role};
use super::sharing::{BlendView, blends_shown};
use super::shown::{self, CircleDid, CircleRecord, CircleShown, CirclesShown};
use super::welcome::welcome_for;
use super::{blends, doing, links, owner, paired, people, room};
use crate::crypto::{name_of, random};
use crate::files::{hex, is_hex};
use crate::json::{Json, Map};
use crate::net::moves;
use crate::running::Core;
use crate::{calls, names, wire};
use std::collections::BTreeSet;

names! {
    pub enum CircleSave { Idle, Queued, Writing, Pending, Failed }
    pub enum CircleSaveEvent { Change, Start, Stored, Error }
    /// What a person does with an invite that waits.
    pub enum InviteAnswer { Accept, Later, Dismiss, Seen }
    /// What becomes of someone in a circle: out for good, out until they come in again, or let back in.
    pub enum MemberStep { Ban, Kick, LetBack }
    /// What a seal is for, beside the circle's own room.
    pub enum CirclePurpose { Space, Files, WebMember, Call }
}

wire! {
    pub struct ReviewedCircleRight<'a> {
        pub work: u32,
        pub seed: &'a str,
        pub record: &'a str,
        pub id: &'a str,
        pub space: &'a str,
        pub right: CircleRight,
        pub on: bool,
    }
    pub struct CirclePostCheck<'a> {
        pub record: &'a str,
        pub circle: &'a str,
        pub space: &'a str,
        pub id: &'a str,
        pub same: &'a str,
        pub assistant: bool,
        pub proof: Option<&'a str>,
        pub principal: &'a str,
        pub out: Vec<&'a str>,
        pub actor: Option<&'a str>,
        pub revoked: bool,
        pub history: bool,
        pub at: Option<i64>,
        pub room: &'a str,
        pub message: Option<&'a str>,
        pub now: i64,
    }
    /// A device drawing circles, members and blends together applies the whole turn before it redraws.
    pub struct CircleUpdates {
        pub notify: bool,
        pub refresh_names: bool,
        pub shown: Option<CirclesShown>,
        pub members: Vec<CircleMembers>,
        pub blends: Option<BlendView>,
    }
    pub struct NewCircle<'a> {
        pub name: &'a str,
        /// One of the circles' colours; none for one by its seed.
        pub hue: Option<&'a str>,
        pub icon: &'a str,
        pub picture: Option<&'a str>,
        /// None for those every circle begins with.
        pub spaces: Option<Vec<NewCircleSpace<'a>>>,
        /// All else its record is to say, as a JSON object.
        pub rest: &'a str,
    }
    pub struct NewCircleSpace<'a> {
        /// None for a fresh one.
        pub seed: Option<&'a str>,
        pub name: &'a str,
        pub kind: SpaceKind,
        pub grouping: Option<&'a str>,
        /// All else that is said of it, as a JSON object.
        pub rest: &'a str,
    }
    /// How a circle is to look; none where that stays.
    pub struct CircleLook<'a> {
        pub name: Option<&'a str>,
        pub hue: Option<&'a str>,
        pub icon: Option<&'a str>,
        pub picture: Option<CirclePicture<'a>>,
        pub banner: Option<CirclePicture<'a>>,
    }
    pub struct CirclePicture<'a> {
        /// The small one the record holds; none to take it away.
        pub small: Option<&'a str>,
        /// Where the whole one is, as a JSON object.
        pub file: Option<&'a str>,
    }
    pub struct NewCircleRole<'a> {
        pub id: &'a str,
        pub name: &'a str,
        pub hue: &'a str,
        /// Bits, each by its place in `CircleRight`.
        pub rights: u32,
    }
    /// A relay the person runs.
    pub struct OwnRelay<'a> {
        pub relay: &'a str,
        /// The address of the hub it is reached by.
        pub hub: &'a str,
        pub direct: Option<&'a str>,
        pub disk: i64,
        pub up: i64,
        pub down: i64,
    }
    pub struct SeenPerson<'a> {
        pub id: &'a str,
        pub name: &'a str,
    }
    pub struct CircleSteps {
        pub step: RoleStep,
        /// A role, or `@` for none at all.
        pub role: String,
        pub ids: Vec<String>,
    }
    pub struct CircleGives {
        pub give: u32,
        pub take: u32,
    }
    /// A packet as it opened.
    pub struct CircleOpened {
        /// None where it stayed shut.
        pub clear: Option<Vec<u8>>,
        /// It names a key this device lacks: that is to be asked for, and `circle_key` tells when to try again.
        pub unknown: bool,
        /// It opened under a key from before the newest whose time is over.
        pub stale: bool,
    }
    /// What a link says of the circle it is to.
    pub struct CircleOfLink {
        pub seed: String,
        /// Its owner's key; empty where the link names none.
        pub owner: String,
        pub name: String,
        pub hue: String,
    }
}

pub(super) fn read(record: &str) -> Option<Record> {
    Record::read(&Json::read(record)?)
}

/// A permission of the composer needs the right to post as well.
pub(super) fn circle_requires_post(kind: SpaceKind, right: CircleRight) -> bool {
    matches!(right, CircleRight::Claude | CircleRight::Codex | CircleRight::Delegate) || right == CircleRight::Files && kind == SpaceKind::Text
}

calls! {
    now {
        /// The platform owns the key store. Coalesce changes before a write
        /// starts, then schedule one more snapshot if it changed in flight.
        /// An explicit flush observes the last attempted write, as on release.
        pub fn circle_key_save(state: CircleSave, event: CircleSaveEvent) -> CircleSave {
            use CircleSave::*;
            use CircleSaveEvent::*;
            match (state, event) {
                (Writing | Pending, Change) => Pending,
                (_, Change) | (Pending, Stored | Error) => Queued,
                (Queued, Start) => Writing,
                (Writing, Stored) => Idle,
                (Writing, Error) => Failed,
                _ => state,
            }
        }
        /// The name a relay knows this circle by.
        pub fn circle_room_hash(room: &str) -> String {
            super::relays::room_hash(room)
        }
        /// Whether an invite to the testers' circle is still due on this install.
        pub fn circle_alpha(kept: &str, store: bool, new_install: bool, seen: bool) -> String {
            if store || !kept.is_empty() {
                kept.into()
            } else if new_install || !seen {
                "due".into()
            } else {
                "done".into()
            }
        }
        /// Delay for the one retry of a lookup that failed.
        pub fn circle_alpha_retry(last: bool) -> Option<i64> {
            (!last).then_some(crate::time::MINUTE)
        }
        /// What may be written in this space, including a delegated post and a hosted assistant.
        pub fn circle_post(input: CirclePostCheck) -> bool {
            let CirclePostCheck { record, circle, space, id, same, assistant, proof, principal, out, actor, revoked, history, at, room, message, now } = input;
            let out = actor.is_some_and(|actor| [id,same,actor,principal].iter().any(|who|out.contains(who)));
            let Some(m) = read(record) else { return false };
            let Some(s) = m.space(space) else { return true };
            if s.is_blend() {
                return true;
            }
            let hosted = || {
                !id.is_empty()
                    && ["claude", "codex"].iter().any(|plugin| {
                        m.plugin_on(plugin) == Some(true) && m.plugin(plugin).and_then(|j| j.get("ci")).and_then(Json::str) == Some(id)
                    })
            };
            if proof.is_some() || assistant || hosted() {
                if s.writers() == SpaceWriters::People || s.read_only() {
                    return false;
                }
                let Some(proof) = proof else { return true };
                if out || revoked || m.rest.get("pay").is_some_and(|j| !j.is_null()) {
                    return false;
                }
                let Some(proof) = Json::read(proof).as_ref().and_then(crate::agents::Proof::read) else { return false };
                let paper = &proof.paper;
                if !paper.is_on(at.unwrap_or(now)) || !history && !paper.is_on(now) {
                    return false;
                }
                let verified = match (message, at) {
                    (Some(message), Some(at)) => proof.is_of(&crate::agents::Said { by: id, room, id: message, at }, circle, space),
                    _ => paper.agent == id && paper.covers(circle, space) && paper.holds(),
                };
                let may = |right| [paper.person.as_str(), principal].iter().any(|who| m.may(who, Some(space), right));
                return verified && may(CircleRight::Write) && may(CircleRight::Delegate);
            }
            s.writers() != SpaceWriters::Agents
                && [id, same].iter().any(|who| m.may(who, Some(space), CircleRight::Write))
                && (!s.read_only() || [id, same].iter().any(|who| m.can_sign(who)))
        }
        pub fn circle_agent_choice(kind: SpaceKind, blend: bool, may: bool, writers: SpaceWriters, system: bool, sms: bool) -> bool {
            !blend && kind != SpaceKind::Files && may && (writers != SpaceWriters::Agents || (!system && !sms))
        }
        /// The words who comes into a circle is greeted with, for someone of this name.
        pub fn circle_welcome_for(text: &str, name: &str) -> String {
            welcome_for(text, name)
        }
        /// The first link to a circle in a text.
        pub fn circle_link_in(text: &str) -> Option<String> {
            Circle::link_in(text).map(str::to_owned)
        }
        /// The circle a link is to, or what stands after its `#`.
        pub fn circle_of_link(link: &str) -> Option<CircleOfLink> {
            let Circle { seed, owner, record, .. } = Circle::from_link(links::split_relay(link).0)?;
            Some(CircleOfLink { seed, owner, name: record.name, hue: record.hue })
        }
        /// What someone wrote as an invite word, as one; none where nothing of it is left.
        pub fn circle_word_tidy(said: &str) -> Option<String> {
            invites::tidy(said)
        }
        /// Why a word can't be had, before any relay is asked.
        pub fn circle_word_problem(said: &str) -> Option<WordProblem> {
            invites::problem(said)
        }
        /// The word in the first such link of a text.
        pub fn circle_word_in(text: &str) -> Option<String> {
            invites::word_in(text)
        }
        /// A circle as a record shows it to the person `me`: one that is written by hand, or not joined yet. `seed`: empty for
        /// a record alone. None where it is no record.
        pub fn circle_read(seed: &str, owner: &str, record: &str, me: &str) -> Option<CircleShown> {
            Some(shown::read(Circle { seed: seed.into(), owner: owner.into(), record: read(record)?, mine: false }, me))
        }
        /// The steps with a role that `me` can make for some of these people, and for whom.
        pub fn circle_steps(record: &str, me: &str, ids: Vec<&str>) -> Vec<CircleSteps> {
            let Some(record) = read(record) else { return vec![] };
            let roles: Vec<&str> = record.roles.iter().map(|role| role.id.as_str()).chain([EVERYONE]).collect();
            let of = |step: RoleStep, role: &str| {
                let ids = ids.iter().filter(|id| record.after_step(me, id, step, role).is_some());
                CircleSteps { step, role: role.into(), ids: ids.map(|id| (*id).to_owned()).collect() }
            };
            let all = RoleStep::ALL.iter().flat_map(|step| roles.iter().map(|role| of(*step, role)));
            all.filter(|it| !it.ids.is_empty()).collect()
        }
        /// What `me` can allow someone by name in each space, and take back, in the order of the spaces.
        pub fn circle_gives(record: &str, me: &str, id: &str) -> Vec<CircleGives> {
            let Some(record) = read(record) else { return vec![] };
            let may = |seed: &str, on| CircleRight::ALL.iter().copied().filter(|right| record.may_give(me, id, seed, *right, on)).collect::<Vec<_>>();
            let bits = |space: &Space, on| Rights::of(&may(&space.seed, on)).bits();
            let of = |space: &Space| CircleGives { give: bits(space, true), take: bits(space, false) };
            record.ordered().into_iter().map(of).collect()
        }
        /// A record as a step with a role for these people would leave it. None where `me` can't make it.
        pub fn circle_after_step(record: &str, me: &str, ids: Vec<&str>, step: RoleStep, role: &str) -> Option<CircleRecord> {
            let ids = ids.into_iter().map(Into::into).collect();
            shown::after(&read(record)?, me, Change::Step { ids, step, role: role.into() })
        }
        /// The same for something someone is allowed in one space by name, or no longer.
        pub fn circle_after_direct(record: &str, me: &str, id: &str, space: &str, right: CircleRight, on: bool) -> Option<CircleRecord> {
            shown::after(&read(record)?, me, Change::Direct { id: id.into(), space: space.into(), right, on })
        }
        /// Seals something said in a circle under its newest key. `keys`: those of its line. `base`: the key that the space or
        /// the call has without them. None where the newest is still to come.
        pub fn circle_seal(keys: &[u8], base: &[u8], purpose: CirclePurpose, clear: &[u8]) -> Option<Vec<u8>> {
            Ring::read(keys)?.seal(base, purpose.into(), clear)
        }
        pub fn circle_open(keys: &[u8], base: &[u8], purpose: CirclePurpose, sealed: Vec<&[u8]>, now: i64) -> Vec<CircleOpened> {
            let Some(ring) = Ring::read(keys) else { return vec![] };
            let open = |one: &[u8]| ring.open(base, purpose.into(), one, now);
            let shown = |it: Opened| CircleOpened { clear: it.clear, unknown: it.unknown, stale: it.stale };
            sealed.into_iter().map(open).map(shown).collect()
        }
    }
    turn {
        /// Begins with what was kept. `keys`: what `keep_circle_keys` had kept last, empty where nothing was, and none where
        /// the key store could not be read. `quantum`: keys are handed to this device safe from a quantum computer too.
        pub fn circles_begin(core: &mut Core, keys: Option<&str>, device: &str, quantum: bool) {
            engine::begin(core, keys, device, quantum);
            crate::agents::circles_ready(core);
            moves::tell_soon(core);
            finish(core);
        }
        /// Lets go of every circle's key, and of this device's inbox for them: the person signed out.
        pub fn circles_forget_keys(core: &mut Core) {
            let now = core.now;
            if let Some(keys) = &mut core.circles.keys {
                keys.wipe(now);
            }
            core.circles.rooms.values_mut().for_each(|room| room.inbox = None);
            for seed in core.circles.seeds() {
                core.circles.fresh.of(&seed, false).line = true;
            }
            finish(core);
        }
        /// Whether keys are handed to this device safe from a quantum computer too, from the next time it says how.
        pub fn circles_quantum(core: &mut Core, on: bool) {
            let circles = &mut *core.circles;
            circles.quantum = on;
            circles.rooms.values_mut().for_each(|room| room.inbox = None);
        }
        /// Whose circles they are, by their public key, and the name they go by. From then on `sign` is asked for that
        /// account, and every circle's room is opened. Without a key, all are closed.
        pub fn circles_sign_in(core: &mut Core, key: Option<&[u8]>, name: &str) {
            let me = key.and_then(|key| Some(Signer { id: name_of(key)?, key: key.into() }));
            engine::signed_in(core, me, name);
            crate::agents::circles_ready(core);
            finish(core);
        }
        /// Keeps at once what past words changed: before the place reached in the room of `seed` is noted, for what came
        /// before that place does not come again; or in any, as the app is put away.
        pub fn circles_keep(core: &mut Core, seed: Option<&str>) {
            engine::keep_now(core, seed);
            finish(core);
        }

        /// The carrier may deliver the roster both with its join answer and as an event.
        pub fn circle_route_event(core: &mut Core, seed: &str, closed: bool, members: Option<Vec<&str>>, came: Option<&str>, went: Option<&str>) {
            let Some(room) = core.circles.rooms.get_mut(seed) else { return };
            if closed {
                if room.roster(false) { circle_room_out(core, seed); }
            } else if let Some(here) = members {
                if room.roster(true) { circle_room_in(core, seed, here); }
            } else if let Some(id) = came.or(went) {
                circle_room_moved(core, seed, id, came.is_some());
            }
        }
        /// This device is in a circle's room, or in it again, with who else is.
        pub fn circle_room_in(core: &mut Core, seed: &str, here: Vec<&str>) {
            room::came_in(core, seed, here);
            finish(core);
        }
        pub fn circle_room_out(core: &mut Core, seed: &str) {
            room::went_out(core, seed);
            finish(core);
        }
        /// Someone else came into it, or went.
        pub fn circle_room_moved(core: &mut Core, seed: &str, id: &str, here: bool) {
            if here { room::came(core, seed, id) } else { room::went(core, seed, id) }
            finish(core);
        }
        /// A packet from the holder of `from` in a circle's room.
        pub fn circle_heard(core: &mut Core, seed: &str, from: &str, sealed: &[u8]) {
            room::heard(core, seed, from, sealed);
            finish(core);
        }
        /// Asks for a circle's newest record, with all the relay still has of its room.
        pub fn circle_again(core: &mut Core, work: u32, seed: &str) {
            let now = core.now;
            let open = core.circles.rooms.get(seed).is_some_and(|room| room.in_at.is_some());
            if open && core.circles.held(seed).is_some_and(|circle| !core.circles.is_loading(circle)) {
                core.circles.load(seed, engine::FIRST_ANSWER, Some(work), now);
                if let Some(room) = core.circles.rooms.get_mut(seed) { room.roster_delivered = false; }
                circle_room_again(core, seed);
            } else {
                circle_done(core, work, CircleDid::Refused, "");
            }
            finish(core);
        }

        /// People who were heard of in a circle's spaces. `all`: nobody is missing among those heard of so far.
        pub fn circle_people(core: &mut Core, seed: &str, people: Vec<SeenPerson>, all: bool) {
            let now = core.now;
            let circles = &mut *core.circles;
            if all && circles.held(seed).is_some_and(|circle| !circles.is_loading(circle)) && circles.gathered.insert(seed.into()) {
                circles.fresh.of(seed, false).line = true;
            }
            circles.remember(seed, people.iter().map(|it| (it.id, it.name)), false, now);
            finish(core);
        }
        /// People that a circle turned out not to have.
        pub fn circle_forget_people(core: &mut Core, seed: &str, ids: Vec<&str>) {
            core.circles.forget(seed, ids);
            finish(core);
        }

        /// Makes a circle. Its seed is what is said of the work.
        pub fn circle_make(core: &mut Core, work: u32, circle: NewCircle) {
            let seed = hex(&random::<32>());
            let key = core.circles.me.as_ref().map(|me| hex(&me.key)).unwrap_or_default();
            let hue = circle.hue.filter(|hue| HUES.contains(hue)).unwrap_or_else(|| hue_of_seed(&seed));
            let mut blank = Record::blank(&key, circle.name, hue);
            (blank.icon, blank.picture, blank.rest) = (circle.icon.into(), circle.picture.map(Into::into), object(circle.rest));
            let first = || {
                let space = |name, kind| NewCircleSpace { seed: None, name, kind, grouping: None, rest: "" };
                vec![space("General", SpaceKind::Text), space("Lounge", SpaceKind::Voice)]
            };
            blank.spaces = circle.spaces.unwrap_or_else(first).into_iter().enumerate().map(|(at, it)| it.made(at as i64)).collect();
            doing::make(core, work, seed, blank);
            finish(core);
        }
        /// Comes into the circle of a link, with what an invite to it says where one waits. The circle's seed.
        pub fn circle_join(core: &mut Core, link: &str) -> Option<String> {
            let circle = Circle::from_link(links::split_relay(link).0)?;
            let (now, seed) = (core.now, circle.seed.clone());
            let waits = core.circles.invite(&seed).map(|invite| invite.circle.clone()).filter(|waits| waits.owner == circle.owner);
            engine::join(core, waits.map_or(circle.clone(), |waits| waits.with(circle.record, now).unwrap_or(waits)));
            finish(core);
            Some(seed)
        }
        /// Holds the circle of a link for the person to say whether they come in. `from`: who sent it, empty where nobody
        /// did. Its seed, of one they are in too.
        pub fn circle_offer(core: &mut Core, link: &str, from: &str) -> Option<String> {
            let circle = Circle::from_link(links::split_relay(link).0)?;
            let seed = circle.seed.clone();
            if core.circles.held(&seed).is_none() {
                engine::offer(core, circle, from, true);
            }
            finish(core);
            Some(seed)
        }
        /// Whether there was such an invite.
        pub fn circle_answer(core: &mut Core, seed: &str, answer: InviteAnswer) -> bool {
            let circles = &mut *core.circles;
            let Some(at) = circles.invites.iter().position(|invite| invite.circle.seed == seed) else { return false };
            match answer {
                InviteAnswer::Accept => {
                    let circle = circles.invites[at].circle.clone();
                    engine::join(core, circle);
                }
                InviteAnswer::Dismiss => drop(circles.answered(seed)),
                InviteAnswer::Seen if !circles.invites[at].fresh => return true,
                InviteAnswer::Later | InviteAnswer::Seen => {
                    circles.invites[at].fresh = false;
                    circles.invites[at].later |= answer == InviteAnswer::Later;
                    circles.invites_changed();
                }
            }
            finish(core);
            true
        }
        /// Ends the hosted blends, then publishes a single empty record before leaving.
        pub fn circle_delete(core: &mut Core, work: u32, seed: &str, record: &str) {
            let Some(c) =
                core.circles.held(seed).filter(|c| c.record.owner_id == core.circles.my_id() && c.record.write().to_string() == record)
            else {
                return circle_done(core, work, CircleDid::Refused, "");
            };
            let hosts = c.record.spaces.iter().filter(|s| s.host().is_some()).map(|s| s.seed.clone()).collect();
            empty(core, work, seed.into(), hosts);
            finish(core);
        }
        pub fn circle_leave(core: &mut Core, seed: &str) {
            engine::leave(core, seed);
            finish(core);
        }
        /// The invite to a circle for a friend, a JSON object. `by`: the name the person goes by.
        pub fn circle_invite(core: &mut Core, seed: &str, by: &str) -> Option<String> {
            Some(core.circles.invite_to(seed, by)?.to_string())
        }

        /// Tries the smaller stand-in once if the first would not go.
        pub fn circle_picture(
            core: &mut Core,
            work: u32,
            seed: &str,
            banner: bool,
            small: &str,
            lighter: Option<&str>,
            file: Option<&str>,
        ) {
            let (file, lighter, of) = (file.map(object), lighter.map(str::to_owned), seed.to_owned());
            let change = move |small| {
                let picture = Some(Picture { small: Some(small), file: file.clone() });
                let (picture, banner) = if banner { (None, picture) } else { (picture, None) };
                Change::Look { name: None, hue: None, icon: None, picture, banner }
            };
            doing::change(core, seed, change(small.into()), move |core, did| {
                if let Some(next) = super::artwork::circle_art_retry(did == CircleDid::Refused, lighter) {
                    make(core, work, &of, change(next))
                } else {
                    circle_done(core, work, did, "")
                }
            });
            finish(core);
        }
        /// Gives a circle another name, colour, icon or picture.
        pub fn circle_look(core: &mut Core, work: u32, seed: &str, look: CircleLook) {
            let own = |it: Option<&str>| it.map(str::to_owned);
            let picture = |it: Option<CirclePicture>| it.map(|it| Picture { small: own(it.small), file: it.file.map(object) });
            let (name, hue, icon) = (own(look.name), own(look.hue), own(look.icon));
            make(core, work, seed, Change::Look { name, hue, icon, picture: picture(look.picture), banner: picture(look.banner) });
        }
        /// Has a circle found by a word, or by none. `relay`: the host its link has to name, if any. Where a relay will not
        /// have the word, what is said of the work is why.
        pub fn circle_word(core: &mut Core, work: u32, seed: &str, word: Option<&str>, relay: Option<&str>) {
            let [word, relay] = [word, relay].map(|it| it.map(str::to_owned));
            doing::set_word(core, doing::Word { work: Some(work), seed: seed.into(), word, relay });
            finish(core);
        }
        /// Claims the words of the person's circles again: a relay lets go of one that is not.
        pub fn circle_words_again(core: &mut Core, relay: Option<&str>) {
            doing::renew_words(core, relay);
            finish(core);
        }
        /// Looks up the link a word stands for, which is what is said of the work: nothing where no circle has it.
        pub fn circle_word_find(core: &mut Core, work: u32, word: &str) {
            doing::find_word(core, work, word);
            finish(core);
        }
        /// `rules`: the automod's, as a JSON object.
        pub fn circle_automod(core: &mut Core, work: u32, seed: &str, rules: &str) {
            make(core, work, seed, Change::Automod(object(rules).into()));
        }
        /// The words who comes in is greeted with, and the space they land in.
        pub fn circle_welcome(core: &mut Core, work: u32, seed: &str, text: &str, space: Option<&str>) {
            make(core, work, seed, Change::Welcome { text: text.into(), space: space.map(Into::into) });
        }
        /// Where newcomers are greeted, and where the circle's own news is told; none for nowhere.
        pub fn circle_greet_space(core: &mut Core, work: u32, seed: &str, space: Option<&str>) {
            make(core, work, seed, Change::GreetSpace(space.map(Into::into)));
        }
        pub fn circle_system_space(core: &mut Core, work: u32, seed: &str, space: Option<&str>) {
            make(core, work, seed, Change::SystemSpace(space.map(Into::into)));
        }
        /// `choices`: what else is set of the plugin, as a JSON object.
        pub fn circle_plugin(core: &mut Core, work: u32, seed: &str, id: &str, on: bool, choices: &str) {
            make(core, work, seed, Change::Plugin { id: id.into(), on, choices: object(choices) });
        }

        /// Adds a space. Its seed is what is said of the work.
        pub fn circle_add_space(core: &mut Core, work: u32, seed: &str, space: NewCircleSpace) {
            let Space { seed: of, name, kind, grouping, rest, .. } = space.made(0);
            let add = Change::AddSpace { seed: of.clone(), name, kind, grouping, rest };
            doing::change(core, seed, add, move |core, did| circle_done(core, work, did, &of));
            finish(core);
        }
        /// Each none where it stays. `grouping`: the heading the space stands under, empty for none.
        pub fn circle_edit_space(
            core: &mut Core, work: u32, seed: &str, space: &str, name: Option<&str>, kind: Option<SpaceKind>, grouping: Option<&str>,
        ) {
            let grouping = grouping.map(|name| (!name.is_empty()).then(|| name.to_owned()));
            make(core, work, seed, Change::EditSpace { space: space.into(), name: name.map(Into::into), kind, grouping });
        }
        pub fn circle_slow_mode(core: &mut Core, work: u32, seed: &str, space: &str, seconds: i64) {
            make(core, work, seed, Change::SlowMode { space: space.into(), seconds });
        }
        pub fn circle_read_only(core: &mut Core, work: u32, seed: &str, space: &str, on: bool) {
            make(core, work, seed, Change::ReadOnly { space: space.into(), on });
        }
        pub fn circle_admins_only(core: &mut Core, work: u32, seed: &str, space: &str, on: bool) {
            make(core, work, seed, Change::AdminsOnly { space: space.into(), on });
        }
        pub fn circle_writers(core: &mut Core, work: u32, seed: &str, space: &str, who: SpaceWriters) {
            make(core, work, seed, Change::Writers { space: space.into(), who });
        }
        /// Opens a space to the web, or closes it. It opens under a fresh seed, which is what is said of the work.
        pub fn circle_web(core: &mut Core, work: u32, seed: &str, space: &str, on: bool) {
            if on {
                doing::open_to_web(core, work, seed, space);
                finish(core);
            } else {
                make(core, work, seed, Change::CloseToWeb(space.into()));
            }
        }
        /// Takes a space away; a blend it hosts is ended first.
        pub fn circle_remove_space(core: &mut Core, work: u32, seed: &str, space: &str) {
            let (of, remove) = (seed.to_owned(), Change::RemoveSpace(space.into()));
            blends::open(core, seed, space, false, move |core, did| match did {
                CircleDid::Refused => circle_done(core, work, did, ""),
                _ => doing::change(core, &of, remove, move |core, did| circle_done(core, work, did, "")),
            });
            finish(core);
        }
        /// Moves a space to a place among all of them.
        pub fn circle_move_space(core: &mut Core, work: u32, seed: &str, space: &str, to: i64) {
            make(core, work, seed, Change::MoveSpace { space: space.into(), to: destination(to) });
        }
        /// Puts a space under a heading or none, before another there or last.
        pub fn circle_place_space(core: &mut Core, work: u32, seed: &str, space: &str, grouping: Option<&str>, before: Option<&str>) {
            make(core, work, seed, Change::PlaceSpace { space: space.into(), grouping: grouping.map(Into::into), before: before.map(Into::into) });
        }
        pub fn circle_add_grouping(core: &mut Core, work: u32, seed: &str, name: &str) {
            make(core, work, seed, Change::AddGrouping(name.into()));
        }
        pub fn circle_rename_grouping(core: &mut Core, work: u32, seed: &str, from: &str, to: &str) {
            make(core, work, seed, Change::RenameGrouping { from: from.into(), to: to.into() });
        }
        pub fn circle_remove_grouping(core: &mut Core, work: u32, seed: &str, name: &str) {
            make(core, work, seed, Change::RemoveGrouping(name.into()));
        }
        pub fn circle_move_grouping(core: &mut Core, work: u32, seed: &str, name: &str, to: i64) {
            make(core, work, seed, Change::MoveGrouping { name: name.into(), to: destination(to) });
        }

        /// Opens a space to other circles, or ends that.
        pub fn circle_blend(core: &mut Core, work: u32, seed: &str, space: &str, on: bool) {
            let Some(room) = core.circles.held(seed).and_then(|c| c.record.space(space)) else {
                return circle_done(core, work, CircleDid::Refused, "");
            };
            if (on && room.is_blend()) || (!on && room.host().is_none()) {
                return circle_done(core, work, CircleDid::Refused, "");
            }
            blends::open(core, seed, space, on, move |core, did| circle_done(core, work, did, ""));
            finish(core);
        }
        /// Makes an invite for one more circle, whose link is what is said of the work. `to`: whom it is for.
        pub fn circle_blend_invite(core: &mut Core, work: u32, seed: &str, space: &str, to: &str) {
            blends::invite(core, work, seed, space, to);
            finish(core);
        }
        /// Takes a circle out of a blend, by its id there; `unsent`: only an invite that never went out.
        pub fn circle_blend_remove(core: &mut Core, work: u32, seed: &str, space: &str, id: &str, unsent: bool) {
            if core.circles.held(seed).and_then(|c| c.record.space(space)?.host()).is_none_or(|h| h.circle(id).is_none()) {
                return circle_done(core, work, CircleDid::Refused, "");
            }
            let (of, then) = (id.to_owned(), move |core: &mut Core, did| circle_done(core, work, did, ""));
            if unsent { blends::not_sent(core, seed, space, id, then) } else { blends::leave_out(core, seed, space, move |one| one.id() == of, then) }
            finish(core);
        }
        /// Takes back the invites that nobody took up in time.
        pub fn circle_blend_sweep(core: &mut Core, seed: &str, space: &str) {
            let now = core.now;
            blends::leave_out(core, seed, space, move |one| one.lapsed(now), |_, _| ());
            finish(core);
        }
        /// Takes another circle's blend, by the link of its invite, into this one.
        pub fn circle_blend_join(core: &mut Core, work: u32, seed: &str, link: &str, grouping: Option<&str>) {
            match Invite::from_link(links::split_relay(link).0) {
                Some(invite) => {
                    let id = invite.guest().id();
                    blends::join(core, seed, invite, grouping.map(Into::into), move |core, did| {
                        if did == CircleDid::Done {
                            super::sharing::blend_answer(core, &id, InviteAnswer::Accept);
                        }
                        circle_done(core, work, did, "")
                    })
                }
                None => circle_done(core, work, CircleDid::Refused, ""),
            }
            finish(core);
        }
        /// What a guest circle said in the room of a blend that is hosted here: `hi` or `bye`, with what it sealed.
        pub fn circle_blend_heard(core: &mut Core, space: &str, id: &str, what: &str, sealed: &str) {
            blends::heard(core, space, id, what, sealed);
            finish(core);
        }

        /// An entire role, or a new one, as it was reviewed.
        pub fn circle_reviewed_role(core: &mut Core, work: u32, seed: &str, record: &str, role: NewCircleRole) {
            let NewCircleRole { id, name, hue, rights } = role;
            let change = Change::SaveRole(Role { id: id.into(), name: name.into(), hue: hue.into(), rights: Rights::of_bits(rights) });
            doing::reviewed(core, seed, record, change, move |core, did| circle_done(core, work, did, ""));
            finish(core);
        }
        /// The assignment or administrator change that the owner saw.
        pub fn circle_reviewed_member(
            core: &mut Core,
            work: u32,
            seed: &str,
            record: &str,
            id: &str,
            roles: Option<Vec<String>>,
            admin: Option<bool>,
        ) {
            let change = match (roles, admin) {
                (Some(roles), None) => Change::RolesOf { id: id.into(), roles },
                (None, Some(on)) => Change::Admin { id: id.into(), on },
                _ => return circle_done(core, work, CircleDid::Refused, ""),
            };
            if admin != Some(false) && core.circles.held(seed).is_none_or(|c| core.circles.is_out(seed, &c.record, id)) {
                return circle_done(core, work, CircleDid::Refused, "");
            }
            doing::reviewed(core, seed, record, change, move |core, did| circle_done(core, work, did, ""));
            finish(core);
        }
        /// Changes a role, or everyone's rights, exactly as reviewed in the table.
        pub fn circle_reviewed_grant(core: &mut Core, work: u32, seed: &str, record: &str, role: Option<&str>, right: CircleRight) {
            let Some(m) = core.circles.held(seed).map(|c| &c.record) else { return circle_done(core, work, CircleDid::Refused, "") };
            let toggle = |rights: Rights| Rights::of_bits(super::pages::circle_toggle(rights.bits(), right, role.is_none()).rights);
            let change = match role {
                None => Change::Everyone(toggle(m.everyone())),
                Some(id) => {
                    let Some(mut role) = m.roles.iter().find(|r| r.id == id).cloned() else {
                        return circle_done(core, work, CircleDid::Refused, "");
                    };
                    role.rights = toggle(role.rights);
                    Change::SaveRole(role)
                }
            };
            doing::reviewed(core, seed, record, change, move |core, did| circle_done(core, work, did, ""));
            finish(core);
        }
        pub fn circle_save_role(core: &mut Core, work: u32, seed: &str, role: NewCircleRole) {
            let NewCircleRole { id, name, hue, rights } = role;
            make(core, work, seed, Change::SaveRole(Role { id: id.into(), name: name.into(), hue: hue.into(), rights: Rights::of_bits(rights) }));
        }
        pub fn circle_delete_role(core: &mut Core, work: u32, seed: &str, role: &str) {
            make(core, work, seed, Change::DeleteRole(role.into()));
        }
        pub fn circle_move_role(core: &mut Core, work: u32, seed: &str, role: &str, to: i64) {
            make(core, work, seed, Change::MoveRole { role: role.into(), to: destination(to) });
        }
        /// What everyone may do, as bits.
        pub fn circle_everyone(core: &mut Core, work: u32, seed: &str, rights: u32) {
            make(core, work, seed, Change::Everyone(Rights::of_bits(rights)));
        }
        /// What a space says of one right for a role, or `@` for everyone: allowed, refused, or nothing of its own.
        pub fn circle_except(core: &mut Core, work: u32, seed: &str, space: &str, role: &str, right: CircleRight, state: Option<bool>) {
            make(core, work, seed, Change::Except { space: space.into(), role: role.into(), right, state });
        }
        pub fn circle_clear_exceptions(core: &mut Core, work: u32, seed: &str, space: &str, role: &str) {
            make(core, work, seed, Change::ClearExceptions { space: space.into(), role: role.into() });
        }
        /// Gives someone these roles and no others.
        pub fn circle_roles_of(core: &mut Core, work: u32, seed: &str, id: &str, roles: Vec<&str>) {
            let roles = roles.into_iter().map(Into::into).collect();
            make_for(core, work, seed, &[id], Change::RolesOf { id: id.into(), roles });
        }
        /// Changes what was reviewed only if all the people and the reviewed record still qualify.
        pub fn circle_reviewed_roles(core: &mut Core, work: u32, seed: &str, record: &str, ids: Vec<&str>, step: RoleStep, role: &str) {
            let people = ids.iter().map(|id| (*id).to_owned()).collect();
            reviewed(core, work, seed, record, &ids, Change::Step { ids: people, step, role: role.into() });
        }
        pub fn circle_reviewed_right(core: &mut Core, input: ReviewedCircleRight) {
            let ReviewedCircleRight { work, seed, record, id, space, right, on } = input;
            reviewed(core, work, seed, record, &[id], Change::Direct { id: id.into(), space: space.into(), right, on });
        }
        /// One step with a role for several people, for all of them or none.
        pub fn circle_step_role(core: &mut Core, work: u32, seed: &str, ids: Vec<&str>, step: RoleStep, role: &str) {
            let all: BTreeSet<String> = ids.iter().map(|id| (*id).to_owned()).collect();
            make_for(core, work, seed, &ids, Change::Step { ids: all, step, role: role.into() });
        }
        /// Allows someone one thing in one space by name, or no longer.
        pub fn circle_direct(core: &mut Core, work: u32, seed: &str, id: &str, space: &str, right: CircleRight, on: bool) {
            make_for(core, work, seed, &[id], Change::Direct { id: id.into(), space: space.into(), right, on });
        }
        /// Makes someone an admin with the owner's word, or no longer.
        pub fn circle_admin(core: &mut Core, work: u32, seed: &str, id: &str, on: bool) {
            let change = Change::Admin { id: id.into(), on };
            if on { make_for(core, work, seed, &[id], change) } else { make(core, work, seed, change) }
        }
        /// An admin who went on under another key is made one again, or not.
        pub fn circle_admin_again(core: &mut Core, work: u32, seed: &str, old: &str, now: &str, yes: bool) {
            let same = |ask: &&AdminAsk| ask.seed == seed && ask.old == old && ask.now == now;
            match core.circles.asks.iter().find(same).cloned() {
                Some(ask) if yes => people::make_admin_again(core, ask, move |core, did| circle_done(core, work, did, "")),
                Some(ask) => (core.circles.drop_ask(&ask), circle_done(core, work, CircleDid::Done, "")).1,
                None => circle_done(core, work, CircleDid::Refused, ""),
            }
            finish(core);
        }
        /// Puts someone out, with another key for everyone else, or lets them back in.
        pub fn circle_member(core: &mut Core, work: u32, seed: &str, id: &str, step: MemberStep) {
            let (id, at) = (id.to_owned(), core.now);
            make(core, work, seed, match step {
                MemberStep::Ban => Change::Ban(id),
                MemberStep::Kick => Change::Kick { id, at },
                MemberStep::LetBack => Change::LetBack(id),
            });
        }
        /// What the owner asks for being in the circle, a JSON object that is not signed yet, or nothing any more.
        pub fn circle_pay(core: &mut Core, work: u32, seed: &str, terms: Option<&str>) {
            let read = terms.map(|terms| Json::read(terms).as_ref().and_then(Terms::read));
            match read {
                Some(None) => (circle_done(core, work, CircleDid::Refused, ""), finish(core)).1,
                read => make(core, work, seed, Change::Pay(read.flatten())),
            }
        }
        /// Lets someone in for nothing, or no longer.
        pub fn circle_comped(core: &mut Core, work: u32, seed: &str, id: &str, on: bool) {
            make(core, work, seed, Change::Comped { id: id.into(), on });
        }

        /// Changes a circle's key for everyone in it.
        pub fn circle_new_key(core: &mut Core, work: u32, seed: &str) {
            doing::renew_key(core, seed, move |core, went| circle_done(core, work, if went { CircleDid::Done } else { CircleDid::Refused }, ""));
            finish(core);
        }
        /// Asks for a circle's newest key where this device lacks it; again at once where the person said so.
        pub fn circle_ask_key(core: &mut Core, seed: &str, again: bool) {
            if let Some(keys) = core.circles.keys.as_mut().filter(|_| again) {
                keys.ask_again(seed);
            }
            room::ask_key(core, seed);
            finish(core);
        }
        /// Something was said in a circle: its key is changed the sooner the more was said under it.
        pub fn circle_said(core: &mut Core, seed: &str) {
            let now = core.now;
            if let Some(keys) = &mut core.circles.keys {
                keys.note_said(seed, now);
            }
            finish(core);
        }

        /// Says in a circle what the person's own relay is to be there: offered, or granted where they may, with what it
        /// gives; or, where `chosen` is not so, no longer.
        pub fn circle_host_relay(core: &mut Core, work: u32, seed: &str, own: OwnRelay, chosen: bool) {
            let limits = Limits { disk: own.disk, up: own.up, down: own.down };
            let offered = |address| Offered { relay: own.relay.into(), address, direct: own.direct.map(Into::into), limits };
            match address_of(own.relay, own.hub).map(offered) {
                Some(own) => doing::host_relay(core, work, seed, own, chosen),
                None => circle_done(core, work, CircleDid::Refused, ""),
            }
            finish(core);
        }
        /// Accepts a relay someone offered; or ends one, as who offered it or who may sign the circle's record.
        pub fn circle_answer_relay(core: &mut Core, work: u32, seed: &str, relay: &str, yes: bool) {
            doing::answer_relay(core, work, seed, relay, yes);
            finish(core);
        }
        /// Signs that a relay is the person's own, to be paid for what it keeps, unless the card there is (`had`) will do.
        /// With no supplied card, return the current one, reusing the one remembered for this relay.
        pub fn circle_keeper_card(core: &mut Core, work: u32, relay: &str, had: Option<&str>) {
            doing::keeper_card(core, work, relay, had.and_then(Json::read).as_ref());
            finish(core);
        }

        /// The account goes on under the key that was last signed in with, and `sign` is asked for the `old` one too.
        /// `statement`: the move as both signed it, where the whole account started over; then the circles the old one owned
        /// go under the new. It is said in every circle but those in `done`, and what is said of the work is where it was, the
        /// seeds with a space between them.
        pub fn circles_go_on(core: &mut Core, work: u32, old: &[u8], statement: Option<&str>, done: Vec<&str>) {
            let signer = name_of(old).filter(|_| core.circles.me.is_some()).map(|id| Signer { id, key: old.into() });
            match (signer, statement.map(Json::read)) {
                (None, _) | (_, Some(None)) => circle_done(core, work, CircleDid::Refused, ""),
                (Some(old), statement) => owner::go_on(core, work, old, statement.flatten(), &done),
            }
            finish(core);
        }
        /// The person says who the owner of a circle is that more than one claim, by the key. Whether that can be.
        pub fn circle_choose_owner(core: &mut Core, seed: &str, key: &str) -> bool {
            let can = owner::choose(core, seed, key);
            finish(core);
            can
        }

        /// The circles another device of the account has, a list as JSON. How many are new here.
        pub fn circles_shared(core: &mut Core, circles: &str) -> u32 {
            let new = paired::take_all(core, paired::circles(Json::read(circles).as_ref()));
            finish(core);
            new
        }
        /// All there is to tell the paired computer, a JSON object with `circles` and `circles_gone`.
        pub fn circles_for_pair(core: &mut Core) -> String {
            core.circles.for_pair().to_string()
        }
        /// What the paired computer says with one of `circle`, `circle-join` and `circle-forget` as its `op`, and what it is
        /// answered; both JSON objects.
        pub fn circles_pair_says(core: &mut Core, what: &str) -> String {
            let said = paired::pair_says(core, &Json::read(what).unwrap_or(Json::Null));
            finish(core);
            said.to_string()
        }
        /// The same of the paired phone, whose list this computer takes over: what it lacks goes back to it by `tell_pair`.
        pub fn circles_pair_has(core: &mut Core, all: &str) {
            if let Some(all) = Json::read(all).filter(|all| all.get("circles").and_then(Json::list).is_some()) {
                paired::pair_has(core, &all);
                finish(core);
            }
        }
    }
    feed {
        /// The same changes as the separate feeds, including a turn that changes only members or only blends.
        pub fn circle_updates(core: &Core, first: bool) -> Option<CircleUpdates> {
            let shown = circles(core, first);
            let members = circle_members(core, first).unwrap_or_default();
            let blends = blends_shown(core, first);
            let notify = shown.as_ref().is_some_and(|updates| updates.notify) || !members.is_empty() || blends.is_some();
            let refresh_names = members.iter().any(|change| change.order.is_some());
            (shown.is_some() || notify).then_some(CircleUpdates { shown, members, blends, notify, refresh_names })
        }
        /// The circles, for as long as they are looked at.
        pub fn circles(core: &Core, first: bool) -> Option<CirclesShown> {
            shown::shown(&core.circles, first, core.now)
        }
    }
}

fn reviewed(core: &mut Core, work: u32, seed: &str, record: &str, ids: &[&str], change: Change) {
    let all = &*core.circles;
    let can = |c: &Circle| {
        ids.iter().all(|&id| {
            !all.is_out(seed, &c.record, id)
                && all.same(id) == id
                && c.record.may_edit_quickly(all.my_id(), id)
                && (c.record.given.contains_key(id) || all.people.get(seed).is_some_and(|p| p.seen.contains_key(id)))
        })
    };
    if ids.is_empty() || !all.held(seed).is_some_and(can) {
        return circle_done(core, work, CircleDid::Refused, "");
    }
    doing::reviewed(core, seed, record, change, move |core, did| circle_done(core, work, did, ""));
    finish(core);
}

fn empty(core: &mut Core, work: u32, seed: String, mut hosts: Vec<String>) {
    let Some(c) = core.circles.held(&seed).filter(|c| !core.circles.my_id().is_empty() && c.record.owner_id == core.circles.my_id()) else {
        return circle_done(core, work, CircleDid::Refused, "");
    };
    if let Some(space) = hosts.pop() {
        return blends::open(core, &seed.clone(), &space, false, move |core, did| {
            if did == CircleDid::Refused { circle_done(core, work, did, "") } else { empty(core, work, seed, hosts) }
        });
    }
    let record = c.record.write().to_string();
    doing::reviewed(core, &seed.clone(), &record, Change::Empty, move |core, did| {
        if did != CircleDid::Refused && core.circles.held(&seed).is_some_and(|c| c.record.spaces.is_empty()) {
            engine::leave(core, &seed);
            circle_done(core, work, CircleDid::Done, "");
        } else {
            circle_done(core, work, CircleDid::Refused, "");
        }
    });
}

/// A circle another device of the account is in, by its link.
pub struct CircleStands<'a> {
    pub link: &'a str,
    pub mine: bool,
    /// When the person last came into it.
    pub at: i64,
}
pub struct CircleLeftAt<'a> {
    pub seed: &'a str,
    pub at: i64,
}
/// What the account's other devices say of the circles that were left, and of those they are in.
pub fn circles_stand(core: &mut Core, left: Vec<CircleLeftAt>, held: Vec<CircleStands>) {
    let circle = |it: CircleStands| Some((Circle { mine: it.mine, ..Circle::from_link(it.link)? }, it.at));
    let left = left.into_iter().map(|it| (it.seed.to_owned(), it.at)).collect();
    paired::take_standings(core, left, held.into_iter().filter_map(circle).collect());
    finish(core);
}

/// Makes a change and tells how it came out.
fn make(core: &mut Core, work: u32, seed: &str, change: Change) {
    doing::change(core, seed, change, move |core, did| circle_done(core, work, did, ""));
    finish(core);
}

/// The same with one that gives something to people, none of whom may be out of the circle.
fn make_for(core: &mut Core, work: u32, seed: &str, ids: &[&str], change: Change) {
    let circles = &core.circles;
    if circles.held(seed).is_some_and(|circle| ids.iter().any(|id| circles.is_out(seed, &circle.record, id))) {
        circle_done(core, work, CircleDid::Refused, "");
        return finish(core);
    }
    make(core, work, seed, change);
}

fn object(text: &str) -> Map {
    match Json::read(text) {
        Some(Json::Map(map)) => map,
        _ => Map::default(),
    }
}

impl NewCircleSpace<'_> {
    fn made(self, order: i64) -> Space {
        let seed = self.seed.filter(|seed| is_hex(seed, 64)).map_or_else(|| hex(&random::<32>()), str::to_owned);
        let mut space = Space::new(&seed, self.name, self.kind, order);
        (space.grouping, space.rest) = (self.grouping.map(Into::into), object(self.rest));
        space
    }
}

impl From<CirclePurpose> for Purpose {
    fn from(purpose: CirclePurpose) -> Self {
        [Self::Space, Self::Files, Self::WebMember, Self::Call][purpose as usize]
    }
}

#[cfg(test)]
mod updates {
    use super::*;
    use crate::circles::pages::{CircleAuthor, circle_company, circle_pages_begin, follow};
    use crate::running::Engine;

    fn settle(core: &mut Core) {
        core.circle_pages.settle();
        core.circles.settle();
        assert!(circle_updates(core, false).is_none());
    }

    #[test]
    fn changes_coalesce_and_an_explicit_flush_reports_the_last_write() {
        use CircleSave::*;
        use CircleSaveEvent::*;
        for row in include_str!("../../vectors/rooms_save_v1.jsonl").lines() {
            let input = Json::read(row).unwrap();
            let [first, queued, last, writes, failed] = input.list().unwrap() else { panic!() };
            let result = |error: &Json| if error.bool().unwrap() { Error } else { Stored };
            let mut state = circle_key_save(circle_key_save(Idle, Change), Change);
            let mut issued = vec![];
            assert_eq!(state, Queued);
            state = circle_key_save(state, Start);
            issued.push("b");
            if queued.bool().unwrap() {
                state = circle_key_save(circle_key_save(state, Change), Change);
            }
            state = circle_key_save(state, result(first));
            if state == Queued {
                state = circle_key_save(state, Start);
                issued.push("d");
                state = circle_key_save(state, result(last));
            }
            assert_eq!(writes, &Json::from(issued));
            assert_eq!(state, if failed.bool().unwrap() { Failed } else { Idle });
            assert_eq!(circle_key_save(state, Change), Queued);
        }
    }

    #[test]
    fn a_live_join_flushes_the_earlier_names_and_notes_once() {
        let mut core = Core::default();
        core.now = 100_000;
        let seed = "ab".repeat(32);
        let record = Record::blank("", "Example", "blue");
        core.circles.add(Circle { seed: seed.clone(), record, owner: String::new(), mine: false }, core.now);
        finish(&mut core);
        settle(&mut core);
        people::heard_joined(&mut core, &seed, "early", "Early", 40_000);
        finish(&mut core);
        settle(&mut core);
        people::heard_joined(&mut core, &seed, "new", "New", 101_000);
        finish(&mut core);
        let update = circle_updates(&core, false).unwrap().shown.unwrap();
        assert_eq!(update.circles[0].notes.as_ref().unwrap().len(), 2);
        assert_eq!(update.circles[0].people.iter().map(|it| it.id.as_str()).collect::<Vec<_>>(), ["early", "new"]);
        for part in ["circles_last_join", "circles_seen", "circles_system", "circles_joins"] {
            assert!(core.kept(part).contains("early") && core.kept(part).contains("new"), "{part}");
        }
        settle(&mut core);
        engine::keep_now(&mut core, Some(&seed));
        finish(&mut core);
        assert!(circle_updates(&core, false).is_none());
    }

    #[test]
    fn one_delivery_includes_every_changed_view() {
        let mut core = Core::default();
        core.now = 100_000;
        let mut record = Record::blank("", "Example", "blue");
        record.owner_id = "owner".into();
        let seed = "ab".repeat(32);
        core.circles.add(Circle { seed: seed.clone(), record, owner: String::new(), mine: false }, core.now);
        circle_pages_begin(&mut core);
        follow(&mut core);
        let all = circle_updates(&core, true).unwrap();
        assert_eq!(all.shown.unwrap().order.unwrap(), std::slice::from_ref(&seed));
        assert!(all.blends.is_some());
        assert_eq!(all.members[0].order.as_ref().unwrap(), &["owner"]);
        settle(&mut core);

        people::heard_joined(&mut core, &seed, "early", "Early", 40_000);
        follow(&mut core);
        // A join from the past waits until the history is flushed.
        assert!(circle_updates(&core, false).is_none());
        engine::keep_now(&mut core, Some(&seed));
        follow(&mut core);
        let old = circle_updates(&core, false).unwrap();
        assert_eq!(old.shown.unwrap().circles[0].notes.as_ref().unwrap().len(), 1);
        assert_eq!(old.members[0].changed[0].id, "early");
        settle(&mut core);

        people::heard_joined(&mut core, &seed, "new", "New", 101_000);
        follow(&mut core);
        let join = circle_updates(&core, false).unwrap();
        assert_eq!(join.shown.unwrap().circles[0].notes.as_ref().unwrap().len(), 2);
        assert_eq!(join.members[0].changed[0].id, "new");
        settle(&mut core);

        circle_company(&mut core, vec![], vec![CircleAuthor { id: "owner".into(), name: "Ada".into() }], "", "", "");
        follow(&mut core);
        let people = circle_updates(&core, false).unwrap();
        assert_eq!(people.members[0].changed[0].name, "Ada");
        assert!(people.blends.is_none());
        settle(&mut core);

        core.circle_pages.sharing.changed = true;
        let blends = circle_updates(&core, false).unwrap();
        assert!(blends.blends.is_some() && blends.members.is_empty() && blends.shown.is_none());
        settle(&mut core);
    }
}
