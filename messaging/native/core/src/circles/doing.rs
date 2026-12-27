//! What a person does with a circle: makes one, changes its record, has its key changed, gives it a word to be found by.
//! A change is made of the newest record and signed, and made anew where another record came while it was.
use super::change::{Change, Draft, Not};
use super::engine::{Circles, Signer, changed, put, tell_pair};
use super::keys::{self, CircleKeys, hand_out};
use super::links::link_in;
use super::outside::{Then, ask_word, circle_done, read_access, signed};
use super::pay::Terms;
use super::record::{Circle, Record};
use super::relays::{self, Offered, Unsigned};
use super::rights::CircleRight;
use super::shown::CircleDid;
use super::{invites, owner, room};
use crate::crypto::random;
use crate::files::hex;
use crate::json::Json;
use crate::running::Core;
use crate::time::HOUR;
use std::collections::VecDeque;

/// How often a change is made anew for records that came while it was being signed.
const TRIES: u8 = 5;
/// The words one relay's host says in a row at most: that the relay is no longer offered as it was, and that it is.
const MOST_WORDS: u8 = 3;

/// What makes a change of the circle as it is now; none where there is nothing to change any more.
type Make = Box<dyn Fn(&Circle) -> Option<Change> + Send>;

struct Doing {
    seed: String,
    by: Signer,
    make: Make,
    then: Then<CircleDid>,
    tries: u8,
    reviewed: bool,
}

/// Changes a circle's record as the person.
pub(super) fn change(core: &mut Core, seed: &str, change: Change, then: impl FnOnce(&mut Core, CircleDid) + Send + 'static) {
    change_by(core, seed, move |_| Some(change.clone()), then);
}
/// The same with a change that depends on what the circle is by then.
pub(super) fn change_by(
    core: &mut Core,
    seed: &str,
    make: impl Fn(&Circle) -> Option<Change> + Send + 'static,
    then: impl FnOnce(&mut Core, CircleDid) + Send + 'static,
) {
    let Some(by) = core.circles.me.clone() else { return then(core, CircleDid::Refused) };
    attempt(core, Doing { seed: seed.into(), by, make: Box::new(make), then: Box::new(then), tries: TRIES, reviewed: false });
}
pub(super) fn change_as(core: &mut Core, seed: &str, by: Signer, change: Change, then: impl FnOnce(&mut Core, CircleDid) + Send + 'static) {
    let make = move |_: &Circle| Some(change.clone());
    attempt(core, Doing { seed: seed.into(), by, make: Box::new(make), then: Box::new(then), tries: TRIES, reviewed: false });
}

/// A change reviewed against this exact record. Never reapply it to a newer one.
pub(super) fn reviewed(core: &mut Core, seed: &str, record: &str, change: Change, then: impl FnOnce(&mut Core, CircleDid) + Send + 'static) {
    let Some(by) = core.circles.me.clone() else { return then(core, CircleDid::Refused) };
    if core.circles.held(seed).is_none_or(|c| c.record.write().to_string() != record) {
        return then(core, CircleDid::Refused);
    }
    let make = move |_: &Circle| Some(change.clone());
    attempt(core, Doing { seed: seed.into(), by, make: Box::new(make), then: Box::new(then), tries: 1, reviewed: true });
}

fn attempt(core: &mut Core, doing: Doing) {
    let Some(circle) = core.circles.held(&doing.seed) else { return (doing.then)(core, CircleDid::Refused) };
    let was = circle.record.signature.clone();
    let draft = match (doing.make)(circle).map(|change| circle.record.apply(&doing.by.key, change)) {
        Some(Ok(draft)) => draft,
        Some(Err(Not::Allowed)) => return (doing.then)(core, CircleDid::Refused),
        Some(Err(Not::Needed)) | None => return (doing.then)(core, CircleDid::Same),
    };
    sign_draft(
        core,
        doing.by.id.clone(),
        draft,
        Box::new(move |core, record| {
            let circles = &*core.circles;
            let (Some(circle), Some(record)) = (circles.held(&doing.seed), record) else { return (doing.then)(core, CircleDid::Refused) };
            if doing.reviewed && circles.my_id() != doing.by.id {
                return (doing.then)(core, CircleDid::Refused);
            }
            if circle.record.signature != was {
                let tries = doing.tries.saturating_sub(1);
                return if tries == 0 { (doing.then)(core, CircleDid::Refused) } else { attempt(core, Doing { tries, ..doing }) };
            }
            let made_by = circles.keys.as_ref().and_then(|keys| keys.newest(&doing.seed)).map(|epoch| epoch.by.as_str());
            let another = takes_key(&circle.record, &record, made_by);
            if !publish(core, &doing.seed, record) {
                return (doing.then)(core, CircleDid::Refused);
            }
            let Doing { seed, then, .. } = doing;
            if another { new_key(core, &seed, Box::new(|core, _| then(core, CircleDid::Done))) } else { then(core, CircleDid::Done) }
        }),
    );
}

/// Whether a change shuts someone out who has the circle's key, so that what is said next needs another.
fn takes_key(was: &Record, now: &Record, made_by: Option<&str>) -> bool {
    let sells = |record: &Record| record.terms().is_some_and(Terms::sells_access);
    now.banned.difference(&was.banned).next().is_some()
        || now.kicked.iter().any(|(id, at)| was.kicked.get(id) < Some(at))
        || was.comped().difference(&now.comped()).next().is_some()
        || sells(now) && !sells(was)
        || made_by.is_some_and(|id| was.can_sign(id) && !now.can_sign(id))
}

/// Has the account `by` sign all that a changed record needs.
pub(super) fn sign_draft(core: &mut Core, by: String, mut draft: Draft, then: Then<Option<Record>>) {
    let Some(words) = draft.words() else { return then(core, draft.record()) };
    signed(
        core,
        &by.clone(),
        &words,
        Box::new(move |core, signature| match signature {
            Some(signature) => {
                draft.signed(&signature);
                sign_draft(core, by, draft, then);
            }
            None => then(core, None),
        }),
    );
}

/// Takes in a record that was signed here, and hands it to everyone in the circle and to the paired device.
pub(super) fn publish(core: &mut Core, seed: &str, record: Record) -> bool {
    let Some(next) = owner::merged(core, seed, record) else { return false };
    put(core, next);
    room::say_record(core, seed);
    tell_pair(core, seed);
    true
}

/// Makes a circle that `blank` is the look and the spaces of.
pub(super) fn make(core: &mut Core, work: u32, seed: String, blank: Record) {
    let Some(me) = core.circles.me.clone() else { return circle_done(core, work, CircleDid::Refused, "") };
    sign_draft(
        core,
        me.id,
        Draft::first(blank, &me.key),
        Box::new(move |core, record| {
            let Some(record) = record else { return circle_done(core, work, CircleDid::Refused, "") };
            let now = core.now;
            let circles = &mut *core.circles;
            circles.add(Circle { seed: seed.clone(), owner: record.owner.clone(), record, mine: true }, now);
            changed(core);
            room::say_record(core, &seed);
            tell_pair(core, &seed);
            circle_done(core, work, CircleDid::Done, &seed);
        }),
    );
}

/// Opens a space to the web under a fresh seed. A circle without a key of its own is given one first: what is said to the
/// web's pages by members is sealed with it.
pub(super) fn open_to_web(core: &mut Core, work: u32, seed: &str, space: &str) {
    let (of, space, fresh) = (seed.to_owned(), space.to_owned(), hex(&random::<32>()));
    let open = move |core: &mut Core, ready: bool| {
        let change_to = Change::OpenToWeb { space: space.clone(), fresh: fresh.clone(), at: core.now };
        if !ready {
            return circle_done(core, work, CircleDid::Refused, "");
        }
        change(core, &of, change_to, move |core, did| {
            if did == CircleDid::Done {
                let aliases = &mut core.circles.reseeded;
                for destination in aliases.values_mut().filter(|s| **s == space) {
                    destination.clone_from(&fresh);
                }
                aliases.insert(space, fresh.clone());
            }
            circle_done(core, work, did, &fresh);
        });
    };
    match &core.circles.keys {
        Some(keys) if keys.known(seed) == 0 && core.circles.i_sign(seed) => new_key(core, seed, Box::new(open)),
        keys => {
            let ready = keys.is_some();
            open(core, ready);
        }
    }
}

/// Changes a circle's key, for everyone who may still have one. `then` has whether it is another.
pub(super) fn new_key(core: &mut Core, seed: &str, then: Then<bool>) {
    let now = core.now;
    let circles = &mut *core.circles;
    if let Some(room) = circles.rooms.get_mut(seed) {
        room.inboxes.check(seed, None);
    }
    let draft = circles.held(seed).zip(circles.me.clone()).zip(circles.keys.as_ref()).and_then(|((circle, me), keys)| {
        let admins = circle.record.signers();
        let known = keys::Circle { seed, key: &circle.key(), admins: &admins, generation: circle.record.list };
        Some((keys.new_key(&known, &me.key, now)?, me.id))
    });
    let Some((draft, me)) = draft else { return then(core, false) };
    let (seed, words) = (seed.to_owned(), draft.words());
    signed(
        core,
        &me.clone(),
        words.as_bytes(),
        Box::new(move |core, signature| {
            let now = core.now;
            let circles = &mut *core.circles;
            let key = signature.zip(circles.keys.as_mut()).and_then(|(signature, keys)| keys.made(draft, &signature, now));
            // Another may have come while this one was signed.
            circles.settle_later(&seed, now);
            let (Some(key), Some(circle)) = (key, circles.held(&seed)) else { return then(core, false) };
            let to = circles.rooms.get(&seed).map(|room| {
                let device = circles.keys.as_ref().map_or("", CircleKeys::device);
                room.inboxes.for_key(&me, device, |id| circles.may_have_key(&seed, id, now))
            });
            let said = hand_out(&circle.key(), &key, &to.unwrap_or_default());
            let number = i64::from(key.epoch.number);
            said.iter().for_each(|one| room::say_plain(core, &seed, one, true));
            room::key_came(core, &seed);
            change(core, &seed, Change::KeyEpoch(number), |core, _| then(core, true));
        }),
    );
}

/// Changes the key of a circle because the person asked for it, or because it is time.
pub(super) fn renew_key(core: &mut Core, seed: &str, then: impl FnOnce(&mut Core, bool) + Send + 'static) {
    let circles = &mut *core.circles;
    if !circles.i_sign(seed) || !circles.renewing.insert(seed.into()) {
        return then(core, false);
    }
    circles.fresh.of(seed, false).line = true;
    let of = seed.to_owned();
    new_key(
        core,
        seed,
        Box::new(move |core, went| {
            core.circles.renewing.remove(&of);
            core.circles.fresh.of(&of, false).line = true;
            then(core, went);
        }),
    );
}

/// Changes the key of each circle where that is due and this device is the first who may: some weeks after the last one,
/// and within an hour of someone's paid time having run out.
pub(super) fn renew_keys(core: &mut Core) {
    let now = core.now;
    for seed in core.circles.seeds() {
        let circles = &mut *core.circles;
        if !circles.i_sign(&seed) {
            continue;
        }
        let Some(room) = circles.rooms.get_mut(&seed) else { continue };
        room.inboxes.check(&seed, None);
        let (Some(circle), Some(room), Some(keys)) = (circles.held(&seed), circles.rooms.get(&seed), &circles.keys) else { continue };
        let here: Vec<String> = room.present.iter().filter(|id| circle.record.can_sign(id)).cloned().collect();
        let wait = keys::turn(circles.my_id(), keys.device(), &here);
        let holders = room.inboxes.people();
        let made = keys.newest(&seed).map_or(0, |epoch| epoch.at);
        let lapsed = now - made >= HOUR && circles.has_lapsed(&seed, &holders, made, now);
        let due = lapsed || keys.renew_at(&seed, room.inboxes.count(), wait).is_some_and(|at| at <= now);
        let payers = circles.payers(&seed, holders.iter().map(String::as_str));
        if !payers.is_empty() {
            read_access(core, &seed, payers);
        }
        if due {
            renew_key(core, &seed, |_, _| ());
        }
    }
}

/// Makes this device another inbox where that is due, and says it in every circle.
pub(super) fn renew_inbox(core: &mut Core) {
    let now = core.now;
    let circles = &mut *core.circles;
    if circles.keys.as_mut().is_some_and(|keys| keys.renew_inbox(now)) {
        circles.rooms.values_mut().for_each(|room| room.inbox = None);
        let open: Vec<String> = circles.rooms.iter().filter(|(_, room)| room.in_at.is_some()).map(|(seed, _)| seed.clone()).collect();
        open.iter().for_each(|seed| room::say_inbox(core, seed));
    }
}

// The relays of a circle.

/// Makes the grants of the person's that are soon over again.
pub(super) fn renew_relays(core: &mut Core, seed: &str) {
    let now = core.now;
    let circles = &mut *core.circles;
    let Some(me) = circles.me.clone().filter(|_| circles.i_sign(seed)) else { return };
    let (Some(circle), Some(all)) = (circles.held(seed), circles.relays.get(seed)) else { return };
    let due = relays::due(all, &circle.record, &me.id, now).into_iter();
    let words: Vec<Unsigned> = due.map(|word| relays::grant(circle, &Offered::of(word), &me.key, now)).collect();
    let Some(room) = circles.rooms.get_mut(seed).filter(|room| room.in_at.is_some() && !room.granting && !words.is_empty()) else { return };
    room.granting = true;
    let (seed, count) = (seed.to_owned(), words.len());
    for (at, word) in words.into_iter().enumerate() {
        let of = seed.clone();
        say_relay(
            core,
            &seed,
            word,
            Box::new(move |core, _| {
                if let Some(room) = core.circles.rooms.get_mut(&of).filter(|_| at + 1 == count) {
                    room.granting = false;
                }
            }),
        );
    }
}

/// Signs a word about a relay and says it. `then` has whether it was taken.
fn say_relay(core: &mut Core, seed: &str, word: Unsigned, then: Then<bool>) {
    let Some(me) = core.circles.me.as_ref().map(|me| me.id.clone()) else { return then(core, false) };
    let seed = seed.to_owned();
    signed(
        core,
        &me,
        word.words().as_bytes(),
        Box::new(move |core, signature| {
            let open = core.circles.rooms.get(&seed).is_some_and(|room| room.in_at.is_some());
            let said = signature.filter(|_| open).map(|signature| word.signed(&signature)).filter(|said| room::heard_relay(core, &seed, said));
            if let Some(said) = &said {
                room::say_plain(core, &seed, said, true);
            }
            then(core, said.is_some());
        }),
    );
}

/// Says in a circle what the person's own relay is to be there: offered, granted where they may grant it, or no longer.
pub(super) fn host_relay(core: &mut Core, work: u32, seed: &str, own: Offered, chosen: bool) {
    host_step(core, work, seed.to_owned(), own, chosen, 0);
}
fn host_step(core: &mut Core, work: u32, seed: String, own: Offered, chosen: bool, said: u8) {
    let now = core.now;
    let circles = &*core.circles;
    let next = circles.held(&seed).zip(circles.me.as_ref()).and_then(|(circle, me)| {
        let none = relays::Relays::new();
        let next = relays::next(circles.relays.get(&seed).unwrap_or(&none), &circle.record, &own, chosen, &me.id, now)?;
        Some(match next {
            relays::Next::Offer(own) => relays::offer(circle, &own, &me.key, now),
            relays::Next::Grant(own) => relays::grant(circle, &own, &me.key, now),
            relays::Next::End => relays::end(circle, &own.relay, &me.key, now),
        })
    });
    let Some(word) = next.filter(|_| said < MOST_WORDS) else {
        return circle_done(core, work, if said > 0 { CircleDid::Done } else { CircleDid::Same }, "");
    };
    say_relay(
        core,
        &seed.clone(),
        word,
        Box::new(
            move |core, taken| {
                if taken { host_step(core, work, seed, own, chosen, said + 1) } else { circle_done(core, work, CircleDid::Refused, "") }
            },
        ),
    );
}

/// The person accepts a relay someone offered, or ends one: theirs, or as who may sign the circle's record.
pub(super) fn answer_relay(core: &mut Core, work: u32, seed: &str, relay: &str, yes: bool) {
    let now = core.now;
    let circles = &*core.circles;
    let word = circles.held(seed).zip(circles.me.as_ref()).and_then(|(circle, me)| {
        let offer = circles.relays.get(seed)?.get(relay)?.offer.as_ref();
        let signs = circle.record.can_sign(&me.id);
        if yes {
            Some(relays::grant(circle, &Offered::of(offer.filter(|_| signs)?), &me.key, now))
        } else {
            (signs || offer.is_some_and(|offer| offer.by == me.id)).then(|| relays::end(circle, relay, &me.key, now))
        }
    });
    let Some(word) = word else { return circle_done(core, work, CircleDid::Refused, "") };
    say_relay(core, seed, word, Box::new(move |core, taken| circle_done(core, work, if taken { CircleDid::Done } else { CircleDid::Refused }, "")));
}

/// Signs that a relay is the person's own, to be paid for what it keeps, where the last such card will not do.
pub(super) fn keeper_card(core: &mut Core, work: u32, relay: &str, had: Option<&Json>) {
    let now = core.now;
    let Some(me) = core.circles.me.clone() else { return circle_done(core, work, CircleDid::Refused, "") };
    let previous = had.or_else(|| core.circles.keeper_cards.get(relay));
    let Some(card) = relays::keeper_card(relay, previous, &me.key, now) else {
        // A caller that supplied the old card already has it. The host adapter now asks without one.
        if had.is_none()
            && let Some(saved) = previous
        {
            let saved = saved.to_string();
            return circle_done(core, work, CircleDid::Done, &saved);
        }
        return circle_done(core, work, CircleDid::Same, "");
    };
    let relay = relay.to_owned();
    let owner = me.id.clone();
    signed(
        core,
        &me.id,
        card.words().as_bytes(),
        Box::new(move |core, signature| match signature {
            Some(signature) if core.circles.my_id() == owner => {
                let signed = card.signed(&signature);
                let text = signed.to_string();
                core.circles.keeper_cards.insert(relay, signed);
                circle_done(core, work, CircleDid::Done, &text);
            }
            _ => circle_done(core, work, CircleDid::Refused, ""),
        }),
    );
}

// The word a circle is found by. One is seen to at a time, so that the last one the person chose is the one that stands.

pub(super) struct Word {
    /// None where a word that a circle has is claimed again, for the relay to go on holding it.
    pub work: Option<u32>,
    pub seed: String,
    pub word: Option<String>,
    /// The host of the relay that the circle's link has to name.
    pub relay: Option<String>,
}

#[derive(Default)]
pub(super) struct Words {
    waiting: VecDeque<Word>,
    busy: bool,
}

/// Has a circle found by another word, or by none.
pub(super) fn set_word(core: &mut Core, word: Word) {
    core.circles.words.waiting.push_back(word);
    next_word(core);
}

/// Claims every word again that a circle of the person's has: a relay lets go of one nobody asks for.
pub(super) fn renew_words(core: &mut Core, relay: Option<&str>) {
    let circles = &mut *core.circles;
    let with = circles.all.iter().filter(|circle| circle.record.word().is_some()).map(|circle| circle.seed.clone());
    let all: Vec<Word> = with.map(|seed| Word { work: None, seed, word: None, relay: relay.map(str::to_owned) }).collect();
    circles.words.waiting.extend(all);
    next_word(core);
}

fn word_done(core: &mut Core, work: Option<u32>, did: CircleDid, why: &str) {
    if let Some(work) = work {
        circle_done(core, work, did, why);
    }
    core.circles.words.busy = false;
    next_word(core);
}

impl Circles {
    /// A circle whose word the person may change.
    fn word_of(&self, seed: &str) -> Option<&Circle> {
        self.held(seed).filter(|circle| circle.record.may(self.my_id(), None, CircleRight::Circle))
    }
}

fn next_word(core: &mut Core) {
    let circles = &mut *core.circles;
    if circles.words.busy {
        return;
    }
    let Some(Word { work, seed, word, relay }) = circles.words.waiting.pop_front() else { return };
    circles.words.busy = true;
    let Some(circle) = circles.word_of(&seed) else { return word_done(core, work, CircleDid::Refused, "") };
    let had = circle.record.word().map(str::to_owned);
    let claimed = if work.is_none() { had.clone() } else { word.clone() };
    let Some(claimed) = claimed else { return let_go(core, work, seed, had, word) };
    let ask = invites::claim(&claimed, &invites::key(&claimed), &circle.link(relay.as_deref()));
    ask_word(
        core,
        &ask,
        Box::new(move |core, said| {
            if let Some(why) = why_not(said.as_ref()) {
                return word_done(core, work, CircleDid::Refused, &why);
            }
            if work.is_none() {
                return word_done(core, None, CircleDid::Done, "");
            }
            if core.circles.word_of(&seed).is_none() {
                return word_done(core, work, CircleDid::Refused, "");
            }
            let_go(core, work, seed, had, word);
        }),
    );
}

/// Why the relay did not do as it was asked about a word, where it did not.
fn why_not(said: Option<&Json>) -> Option<String> {
    said.map_or(Some(String::new()), |said| Some(said.get("error")?.text()?.into_owned()))
}

/// Lets go of the word a circle had, where that is another, and has its record say the new one.
fn let_go(core: &mut Core, work: Option<u32>, seed: String, had: Option<String>, word: Option<String>) {
    let had = had.filter(|had| word.as_ref() != Some(had));
    let write: Then<_> = Box::new(move |core, _| change(core, &seed, Change::Word(word), move |core, did| word_done(core, work, did, "")));
    match had {
        Some(had) => ask_word(core, &invites::let_go(&had), write),
        None => write(core, None),
    }
}

/// Looks up the link that a word stands for: none where no circle has it.
pub(super) fn find_word(core: &mut Core, work: u32, word: &str) {
    let key = invites::key(word);
    ask_word(
        core,
        &invites::find(word),
        Box::new(move |core, said| {
            if let Some(why) = why_not(said.as_ref()) {
                return circle_done(core, work, CircleDid::Refused, &why);
            }
            let found = said.and_then(|said| invites::found(&key, &said));
            circle_done(core, work, CircleDid::Done, found.as_deref().and_then(link_in).unwrap_or_default());
        }),
    );
}
