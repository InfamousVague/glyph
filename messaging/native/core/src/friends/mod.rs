//! Friends' messages on their way: who is a friend, what goes to them until they have it and what comes from them, and
//! bringing the account's own devices level with one another. The conversations themselves are the chats' ([`crate::chats`]),
//! and what a turn does to both is kept together.
//!
//! Who someone is, is told by the record that names the key they seal with, and by nothing else: never by an address a
//! route has for them, which may be what the admin of some group wrote.
mod answers;
mod copies;
mod device;
use device::{FriendDevice, FriendFilePeer, FriendFileTarget, FriendPresence, FriendReminder, FriendsWatch};
pub mod groups;
mod history;
mod marks;
pub mod outside;
mod since;
mod standing;
#[cfg(test)]
mod tests;
mod texts;

use crate::chats::NOTES;
use crate::packets::envelope::Envelope;
use crate::people::outside::OWN_HELLO;
use crate::running::{Core, Engine, friend_typing, friends_did};
use crate::text::units;
use crate::time::MINUTE;
use crate::wire;
use crate::{calls, json};
pub use marks::read_here;
use outside::{Routes, Stands, envelope, is_true, to_friend_now};
use std::collections::BTreeMap;

wire! {
    pub struct FriendWakePlan {
        pub kind: String,
        pub ack: bool,
        pub metered: bool,
        pub sealed: bool,
        pub via: String,
    }
    pub struct FriendRoute {
        pub up: bool,
        pub metered: bool,
        pub linked: Option<bool>,
    }
    pub struct FriendListing {
        pub key: String,
        pub state: String,
        pub id: Option<String>,
        pub installs: Vec<String>,
        pub friend: bool,
    }
    pub struct FriendsDirectory {
        pub offered: bool,
        pub records: Vec<FriendListing>,
    }
    pub struct FriendNow {
        /// As the record has it, a number or `@username`.
        pub address: String,
        pub stands: Stands,
        /// The installs that are theirs, by the names of their keys, the one they are written to first.
        pub installs: Vec<String>,
    }
    pub struct FriendsNow {
        /// Whether these are all, and not only those who changed.
        pub whole: bool,
        /// Whether friends can be offered: a relay has answered this device, now or before.
        pub offered: bool,
        pub people: Vec<FriendNow>,
        /// The addresses there is no record for any more.
        pub gone: Vec<String>,
    }
}

calls! {
    now {
        pub fn friend_card_limit() -> u32 { crate::signed::FileCard::LIMIT as u32 }
        pub fn friend_file_target(address: &str, shown: Vec<FriendFilePeer>) -> Option<FriendFileTarget> {
            device::target(address, shown)
        }
        pub fn friends_watch(known: bool, username: Option<&str>, friends: Vec<FriendPresence>) -> FriendsWatch {
            device::watch(known, username, friends)
        }
        pub fn friend_device(words: bool, remote: bool, android: bool) -> FriendDevice {
            device::device(words, remote, android)
        }
        pub fn friends_warn_move(me: Option<&str>, retired: bool, told: &str) -> Option<String> {
            me.filter(|&id| retired && told != id).map(str::to_owned)
        }
        pub fn friend_reminder(chat: &str, id: Option<&str>, title: &str, words: &str) -> FriendReminder {
            device::reminder(chat, id, title, words)
        }
        /// Eviction precedes lookup, including when this request is a replay.
        pub fn friends_drop_write(remembered: u32) -> bool { remembered > 1000 }
        /// A paired computer can be a device before signing in itself.
        pub fn own_device_present(signed_in: bool, holds_key: bool) -> bool {
            signed_in || holds_key
        }
        /// A request missing either the device or its relay identity
        /// needs no account, roster or pairing reads.
        pub fn own_device_query(device: &str, hub: &str) -> bool {
            !device.is_empty() && !hub.is_empty()
        }
        /// A device and its relay name must both be known before asking the roster.
        pub fn own_device_account(device: &str, hub: &str, signed_in: Option<&str>, paired: Option<&str>) -> Option<String> {
            if !own_device_query(device, hub) { return None; }
            signed_in.or(paired).filter(|it| !it.is_empty()).map(str::to_owned)
        }
        /// A roster name takes precedence. On failure a previously paired hub name
        /// is the only other proof, and it has no display name on the roster.
        pub fn own_device_vouched(device: &str, hub: &str, listed: Option<&str>, linked: Vec<&str>) -> Option<String> {
            if !own_device_query(device, hub) { return None; }
            listed.map(str::to_owned).or_else(|| linked.contains(&hub).then(String::new))
        }
        pub fn friends_kept_names() -> Vec<String> {
            [texts::OUT, texts::IN, standing::SEEN].into_iter().chain(OF_THE_ACCOUNT.iter().copied()).map(String::from).collect()
        }
        pub fn friends_visible_choice(name: &str) -> bool {
            name.starts_with("history_") || name == standing::SEEN
        }
        pub fn friends_probe_timeout() -> i64 {
            5 * SECOND
        }
        pub fn friend_sends_tune(address: &str) -> bool {
            address.starts_with('@')
        }
        pub fn friend_standing_name(stands: Stands) -> String {
            match stands {
                Stands::Want => "want",
                Stands::Asked => "asked",
                Stands::Invited => "invited",
                Stands::Yes => "yes",
                Stands::Nothing => "",
            }.into()
        }
        pub fn friend_address_key(address: &str) -> String {
            standing::digits(address)
        }
        pub fn friend_offer(available: bool, friend: &str, on: bool, offerable: bool) -> bool {
            available && friend.is_empty() && (on || offerable)
        }
        pub fn friends_online(on: bool, routes: Vec<FriendRoute>) -> bool {
            on && routes.iter().any(|it| it.up && !it.metered && it.linked.unwrap_or(true))
        }
        pub fn friends_probe(first: Option<&str>) -> bool {
            first.is_some_and(|s| s.contains("\"hello\""))
        }
        /// Wake is a content-free signal on the phone carrier only.
        pub fn friend_wake_plan() -> FriendWakePlan {
            FriendWakePlan { kind: "wake".into(), ack: false, metered: true, sealed: false, via: "sms".into() }
        }
        pub fn friend_history_note(name: &str, local_time: &str) -> crate::running::Kept {
            let name = crate::text::units::trim(name);
            let name = if name.is_empty() { "a device" } else { name };
            let day: String = local_time.chars().take(10).collect();
            crate::running::Kept { name: "history_note".into(), value: format!("History sent to {name} on {day}") }
        }
        pub fn friends_look_needed(offered: bool, enabled: bool) -> bool {
            !offered && enabled
        }
    }
    turn {
        /// Begins with what was kept: the texts, copies and read marks that nobody said they have, and the askings of the
        /// account's other devices that are open. What is of the conversations waits until those are open. `phone`: this device
        /// keeps the records for numbers and acts on them. Any other goes by usernames alone.
        pub fn friends_begin(core: &mut Core, phone: bool, routes: Routes) {
            let early = std::mem::take(&mut core.friends.marks);
            friends_end(core);
            *core.friends = Friends { begun: true, phone, was_on: routes.relay.clone(), routes, marks: early, ..Friends::default() };
            texts::load(core);
            standing::load(core);
            chats_opened(core);
        }
        pub fn friends_end(core: &mut Core) {
            texts::end(core);
            let owed = LISTS.into_iter().filter(|(name, _)| core.is_later(name)).collect::<Vec<_>>();
            core.friends.written.clear();
            owed.into_iter().for_each(|(_, write)| write(core));
            *core.friends = Friends::default();
            [CHANGED, READ, WATCH, STORE, HAND_ON, SINCE, ANSWERS].iter().for_each(|timer| core.not_later(timer));
        }
        /// The account is signed out of: what is left of its copies, its marks and its catching up is nobody's.
        pub fn friends_forget(core: &mut Core) {
            let begun = core.friends.begun;
            let (phone, routes) = (core.friends.phone, Routes { device: None, ..core.friends.routes.clone() });
            friends_end(core);
            for name in OF_THE_ACCOUNT {
                core.keep(name, String::new());
            }
            if begun {
                friends_begin(core, phone, routes);
            }
        }
        /// Something about the routes or the people changed, and the routes are as they say now.
        pub fn friends_routes(core: &mut Core, routes: Routes) {
            if core.friends.begun {
                core.friends.routes = routes;
                core.later(CHANGED, SETTLES, |core| standing::refresh(core, true));
            }
            groups::routes_changed(core);
        }
        /// What went to an install and is still waiting for its answer, as it went. It said that it never came.
        pub fn friends_held_for(core: &mut Core, to: &str, id: &str) -> Option<Vec<u8>> {
            texts::held_for(core, to, id)
        }
        /// Looks whether a relay answers, where that is not known. The person sees something that friends could be offered in.
        pub fn friends_look(core: &mut Core) {
            standing::look(core);
        }

        /// Asks someone to be friends. Where no key of theirs is here this phone's goes first, and the asking waits for
        /// theirs. [`friends_did`] says when it is done, as for all that has a ticket.
        pub fn contact_add(core: &mut Core, ticket: u32, address: &str) {
            standing::add(core, ticket, address);
        }
        pub fn contact_accept(core: &mut Core, address: &str) {
            standing::accept(core, address);
        }
        pub fn contact_decline(core: &mut Core, address: &str) {
            standing::set(core, address, Stands::Nothing);
            standing::say(core, address, "no", false);
        }
        /// Stops being friends, or takes the asking back.
        pub fn contact_remove(core: &mut Core, address: &str) {
            standing::set(core, address, Stands::Nothing);
            standing::say(core, address, "end", false);
        }
        /// Sends words to a friend, or keeps them with the person's notes. It did not go where this is no friend, where no route
        /// is up that costs nothing, or where every route refused it, one of them maybe saying why. `tune`: the person's own.
        pub fn friend_send(core: &mut Core, ticket: u32, address: &str, words: &str, tune: Option<&str>) {
            if address == NOTES && core.friends.open {
                texts::note(core, words);
                return friends_did(core, ticket, true, None);
            }
            texts::send(core, ticket, address, words, tune);
        }
        /// Tells a friend who is using the app now that the person is typing to them, or has stopped; and whether they have the
        /// conversation open, where that is to be said.
        pub fn friend_types(core: &mut Core, address: &str, on: bool, here: Option<bool>) {
            let Some(id) = core.friends.to_reach(address) else { return };
            let said = Envelope { ack: false, ..envelope(core, "typing", json!({"on": on}).and("here", here)) };
            to_friend_now(core, &id, said);
        }
        /// The person has read a conversation up to `at`, or a space, which is `s:` and its seed.
        pub fn friends_read(core: &mut Core, key: &str, at: i64) {
            marks::read_here(core, key, at);
        }
        /// Friends were taken in from the account's kept copy. What they said was passed over while they were nobody here, so
        /// all of it is asked for again.
        pub fn friends_catch_up_again(core: &mut Core) {
            since::from_the_start(core);
        }
        /// This device has just become one of an account's: it asks for all that the others hold.
        pub fn friends_now_of_account(core: &mut Core) {
            since::from_the_start(core);
            history::ask(core);
        }
    }
    feed {
        /// A complete display snapshot from the very same records that select
        /// the owners of installs. A phone only attaches names and photos to it.
        pub fn friends_directory(core: &Core, first: bool) -> Option<FriendsDirectory> {
            core.friends.people.directory(first, core.friends.offered())
        }
        /// Where everyone stands, once the records have been read, and again each time they are.
        pub fn friends(core: &Core, first: bool) -> Option<FriendsNow> {
            core.friends.people.news(first, core.friends.offered())
        }
    }
}

const SECOND: i64 = 1000;

// The times it asks to be woken at.
const CHANGED: &str = "friends changed";
const READ: &str = "friends read";
const WATCH: &str = "friends watch";
const STORE: &str = "friends store";
const HAND_ON: &str = "friends hand on";
const SINCE: &str = "friends since";
const ANSWERS: &str = "friends answers";

type ListWriter = fn(&mut Core);

/// The lists that are written out whole each time, and what writes each.
const LISTS: [(&str, ListWriter); 3] = [(texts::OUT, texts::keep), (texts::IN, texts::keep_seen), (copies::OUT, copies::keep)];
/// The longest that such a list is always written at once: see [`waits_to_be_written`].
const SHORT: usize = 20;

/// Many changes at once are one.
const SETTLES: i64 = 120;
/// How often what waits for an answer is looked at.
const LOOKS: i64 = 10 * SECOND;

/// What is kept of the account, and not of this device.
const OF_THE_ACCOUNT: &[&str] = &[
    "history_n",
    "history_done",
    "history_tries",
    "history_last",
    "history_answered",
    "history_note",
    "history_empty",
    "history_partial",
    "since_last",
    "since_by",
    "since_asks",
    "since_done",
    "since_reset",
    "since_again",
    "copies_out",
    "read_out",
];

#[derive(Default)]
pub struct Friends {
    begun: bool,
    /// Whether the conversations are open, and what was on its way to and from them has been read.
    open: bool,
    phone: bool,
    routes: Routes,
    /// The relay at the last change of the routes, and whether they have been down or on another since this device asked the
    /// others what it missed.
    was_on: String,
    away: bool,
    /// When what waits for an answer was last looked at.
    looked: i64,
    /// When each of the [`LISTS`] was last written out.
    written: BTreeMap<&'static str, i64>,
    people: standing::People,
    texts: texts::Texts,
    copies: copies::Copies,
    marks: marks::Marks,
    history: history::History,
    since: since::Since,
    answers: answers::Answers,
}

impl Engine for Friends {
    fn settle(&mut self) {
        let offered = self.offered();
        self.people.settle(offered);
    }
}

impl Friends {
    pub(crate) fn knows_friend(&self, id: &str) -> bool {
        self.people.is_friend(id)
    }
    pub(crate) fn knows_people(&self) -> bool {
        self.people.known
    }

    fn offered(&self) -> bool {
        self.routes.up || self.people.answered
    }
    /// The install a friend is written to, where that can go now.
    fn to_reach(&self, address: &str) -> Option<String> {
        self.people.friend(address).filter(|_| self.routes.up)
    }
    /// This device's number on the account's list, while a route is up that the others can be asked by.
    fn asks_as(&self) -> Option<String> {
        self.routes.device.clone().filter(|_| self.open && self.routes.up)
    }
}

/// The conversations were opened: with what was on its way to and from them, messages go and come from now on.
pub fn chats_opened(core: &mut Core) {
    if !core.friends.begun || !core.chats.are_open() {
        return;
    }
    core.friends.open = true;
    texts::opened(core);
    marks::load(core);
    copies::load(core);
    since::load(core);
    if core.friends.people.known {
        all_that_waits(core);
    }
}

/// They are open no more. Friends by number are written to and heard all the same.
pub fn chats_closed(core: &mut Core) {
    if std::mem::take(&mut core.friends.open) {
        texts::closed(core);
        let friends = &mut *core.friends;
        (friends.copies, friends.marks, friends.history, friends.since, friends.answers) = Default::default();
        [READ, HAND_ON, SINCE, ANSWERS].iter().for_each(|timer| core.not_later(timer));
    }
}

/// The kinds of envelope that are for here.
pub const KINDS: [&str; 12] =
    ["friend", "text", "typing", "group", copies::COPY, marks::MARKS, history::ASK, history::PAST, history::GOT, since::ASK, since::MORE, since::END];

/// Whether an envelope of this kind from the install `from` can be taken: not before it is known who is whose friend and
/// there is somewhere to keep it.
pub fn can_hear(core: &Core, from: &str, kind: &str) -> bool {
    let friends = &*core.friends;
    friends.people.known
        && match kind {
            // Only the phone has groups.
            "group" => !friends.phone || core.groups.are_read(),
            "friend" | "typing" => true,
            // What a friend by number writes is the phone's to keep.
            _ => friends.open || friends.people.address_of(from).is_some_and(|it| !it.starts_with('@')),
        }
}

/// An envelope came, sealed, from the install named `from`, by the route `via`. `mine`: that is this account, on its device
/// the relay calls `device`.
pub fn hear(core: &mut Core, from: &str, mine: bool, device: Option<&str>, via: &str, mut envelope: Envelope) {
    envelope.at = crate::chats::on_a_calendar(envelope.at);
    let came = Came { device: device.unwrap_or_default(), via, envelope: &envelope };
    if envelope.kind == "group" {
        groups::heard(core, from, &envelope);
    } else if !(mine && heard_own(core, &came)) {
        standing::heard(core, from, envelope);
    }
}

/// The app something was sent to says that it has it, however late. `mine`: it is on one of the account's own devices.
pub fn acked(core: &mut Core, who: &str, mine: bool, id: &str) {
    if mine {
        copies::came(core, id);
        marks::came(core, id);
        since::came(core, id);
    } else if texts::is_for(core, who, id) {
        texts::came(core, id);
    }
    watch(core);
}

/// An envelope of one of the account's own devices, and which the relay says it is.
struct Came<'a> {
    device: &'a str,
    via: &'a str,
    envelope: &'a Envelope,
}

/// Whether it is of a kind the account's devices say to one another.
fn heard_own(core: &mut Core, came: &Came) -> bool {
    match came.envelope.kind.as_str() {
        copies::COPY => copies::take(core, came.envelope),
        marks::MARKS => marks::take(core, came.envelope),
        history::ASK => answers::history_asked(core, came),
        history::PAST => history::take(core, came),
        history::GOT => answers::history_had(core, came),
        since::ASK => answers::since_asked(core, came, false),
        since::MORE => answers::since_asked(core, came, true),
        since::END => since::take_end(core, came),
        // One of them is here. What this device asked goes to it again, where only the relay has it: that one may never look.
        OWN_HELLO => {
            since::ask_again(core, false, true);
            history::ask_again(core);
        }
        _ => return false,
    }
    true
}

/// The records were read again after something changed: what waits goes now, and what is due is asked.
fn all_that_waits(core: &mut Core) {
    let friends = &mut *core.friends;
    friends.away |= !friends.routes.up || friends.routes.relay != friends.was_on;
    friends.was_on.clone_from(&friends.routes.relay);
    texts::resend(core, true);
    if core.friends.routes.up && core.friends.open {
        marks::send(core);
    }
    copies::look(core, true);
    history::ask(core);
    since::ask(core, false, false);
    own_again(core, true);
    watch(core);
}

/// What this device sent the account's others goes to them again where none has said it has it: what is due, or `all`.
fn own_again(core: &mut Core, all: bool) {
    if !core.friends.routes.up {
        return;
    }
    if !all && core.friends.copies.waits() {
        copies::look(core, false);
    }
    marks::send_again(core, all);
    since::go_on(core, all);
}

/// Sets when something that waits for an answer is next looked at. Nothing is while no route is up.
fn watch(core: &mut Core) {
    let friends = &*core.friends;
    let due = [friends.texts.due(), friends.copies.due(), friends.marks.due(), friends.since.due()].into_iter().flatten().min();
    // A clock that was put back doesn't hold it up.
    let next = friends.looked.min(core.now) + LOOKS;
    let at = due.filter(|_| friends.routes.up).map(|due| due.max(next));
    at_time(core, WATCH, at, |core| {
        core.friends.looked = core.now;
        texts::resend(core, false);
        own_again(core, false);
        watch(core);
    });
}

/// Has `then` done at the time `at`, or not at all where there is none.
fn at_time(core: &mut Core, name: &'static str, at: Option<i64>, then: fn(&mut Core)) {
    match at {
        Some(at) => core.later(name, at - core.now, then),
        None => core.not_later(name),
    }
}

/// Whether the list `name`, of `len`, is to be written out later, by `write`: a long one is no more than once a second, or in
/// a rush of messages each of them would have all the others written out too. An app that is ended within that second has
/// lost none: the conversations keep a friend's messages themselves, and the account's other devices ask for what they
/// missed.
fn waits_to_be_written(core: &mut Core, name: &'static str, len: usize, write: fn(&mut Core)) -> bool {
    let next = core.friends.written.get(name).map_or(0, |at| at + SECOND);
    let waits = len > SHORT && (next - SECOND..next).contains(&core.now);
    if waits {
        core.later(name, next - core.now, write);
    } else {
        core.not_later(name);
        core.friends.written.insert(name, core.now);
    }
    waits
}

/// How long something waits for its answer before it goes again: twenty seconds, then twice as long each time, five minutes
/// at most.
fn resend_after(tries: i64) -> i64 {
    ((20 * SECOND) << (tries - 1).clamp(0, 10)).min(5 * MINUTE)
}

/// A friend said something else than words.
fn heard_typing(core: &mut Core, address: &str, id: &str, envelope: &Envelope) {
    let body = &envelope.body;
    let here = body.get("here").and_then(crate::json::Json::bool);
    friend_typing(core, address, id, is_true(body.get("on")), here, envelope.at);
}

/// A name some other device gave, where it is one: never a long text.
fn is_name(name: &str) -> bool {
    !name.is_empty() && units::length(name) <= 64
}

#[cfg(test)]
mod handoff_note_tests {
    use super::*;
    #[test]
    fn a_wake_has_no_payload_or_ack_and_history_keeps_the_local_day() {
        let wake = friend_wake_plan();
        assert_eq!(wake.kind, "wake");
        assert_eq!(wake.via, "sms");
        assert!(wake.metered && !wake.sealed && !wake.ack);
        let note = friend_history_note("  Phone ", "2026-01-20T23:59:59");
        assert_eq!(note.name, "history_note");
        assert_eq!(note.value, "History sent to Phone on 2026-01-20");
        assert_eq!(friend_history_note(" ", "2026-01-01").value, "History sent to a device on 2026-01-01");
    }
}
