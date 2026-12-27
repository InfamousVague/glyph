//! What friends' messages ask of the rest of the app: the routes and the relay, the account's list of devices, the records
//! of who is whose friend, the phone's own messages and groups, and what the person sees and hears. The questions
//! themselves are in the list every part shares ([`crate::running::QUESTIONS`]).
use crate::chats::on_a_calendar;
use crate::json::{Json, Map};
use crate::net;
use crate::net::board::{self, Letter, NetWent};
use crate::net::own::{self, By, OwnHow};
use crate::packets::digits;
use crate::packets::envelope::Envelope;
use crate::running::Core;
use crate::time::MINUTE;
use crate::{names, wire};
use std::borrow::Cow;
use std::collections::BTreeMap;

names! {
    /// How far two people are with being friends, as this device has it.
    pub enum Stands {
        Nothing,
        /// To be asked as soon as their key is here.
        Want,
        Asked,
        /// They have asked.
        Invited,
        Yes,
    }
}

wire! {
    /// The routes as they are now.
    pub struct Routes {
        /// Whether one that costs nothing is up.
        pub up: bool,
        /// The relay this device is signed in to; empty where that is not known.
        pub relay: String,
        /// This device's number on the account's list; none where it is in no account.
        pub device: Option<String>,
    }
    /// What became of something given to the routes.
    pub struct NetSent {
        /// Whether the routes know anyone of that name.
        pub known: bool,
        /// Whether one of them took it.
        pub sent: bool,
        /// Whether it is kept for them until they are there.
        pub held: bool,
        /// Whether they have said already that it came.
        pub acked: bool,
        /// Whether what goes to them waits at this app's relay for theirs to be reached.
        pub waits: bool,
        /// What each route that did not take it said, after its name: `hub: not up`.
        pub why: Vec<String>,
    }
    /// The record of someone keys were exchanged with, or of a friend by username.
    pub struct FriendRecord {
        /// A phone number, or `@username`.
        pub address: String,
        /// Whether what goes to them is encrypted: both have the other's key.
        pub on: bool,
        pub stands: Stands,
        /// Their install, by the name of its key, and others that are theirs too.
        pub id: Option<String>,
        pub others: Vec<String>,
    }
    pub struct FriendRecords {
        pub all: Vec<FriendRecord>,
        /// Every install in the list of friends by username, whatever they stand at.
        pub listed: Vec<String>,
        /// The usernames of those who are blocked, each with its `@`.
        pub blocked: Vec<String>,
    }
    /// How far a space has been read.
    pub struct SpaceRead {
        pub seed: String,
        pub at: i64,
    }
    /// A group of friends as the phone keeps it.
    pub struct GroupRecord {
        pub id: String,
        pub name: String,
        /// How many times it has been changed.
        pub v: i64,
        /// The person has left it or was taken out.
        pub gone: bool,
        pub members: Vec<GroupMember>,
    }
    pub struct GroupMember {
        pub id: String,
        pub key: String,
        /// The address the group has for them, which is what one of its admins wrote.
        pub address: String,
        /// What they are called on this phone; empty where it knows nothing of them.
        pub name: String,
        pub admin: bool,
        pub me: bool,
    }
}

#[allow(clippy::derivable_impls)] // not by `wire!`
impl Default for Routes {
    fn default() -> Self {
        Self { up: false, relay: String::new(), device: None }
    }
}

impl From<NetWent> for NetSent {
    fn from(it: NetWent) -> Self {
        let why = it.tried.iter().filter_map(|one| Some(format!("{}: {}", one.route, one.words()?))).collect();
        Self { known: true, sent: it.via.is_some(), held: it.held, acked: it.acked, waits: false, why }
    }
}

impl NetSent {
    /// No route has taken it, or nobody knows what became of it.
    pub fn lost() -> Self {
        Self { known: true, sent: false, held: false, acked: false, waits: false, why: Vec::new() }
    }
    /// Whether it will reach them, or has.
    pub fn is_safe(&self) -> bool {
        self.sent && (self.acked || self.held)
    }
    /// Why a relay refused it, without the name of the route. None where no more is known than that no route is up.
    pub fn refusal(&self) -> Option<&str> {
        let mut why = self.why.iter().filter_map(|it| it.split_once(": ")).filter(|(route, _)| !route.is_empty()).map(|(_, why)| why);
        why.find(|why| why.contains("relay") && !why.contains("could not be reached") && !why.contains("not connected"))
    }
}

/// How something goes to the account's other devices: by the relay, by the account's own room or by both.
#[derive(Clone, Copy)]
pub struct Way {
    room: Option<OwnHow>,
    relay: bool,
}

impl Way {
    /// Kept for every device of the account.
    pub const KEPT: Self = Self { room: Some(OwnHow::Kept), relay: true };
    /// To the devices that are on this relay.
    pub const HERE: Self = Self { room: None, relay: true };
    /// Kept in the room alone, for the devices on other relays.
    pub const ROOM: Self = Self { room: Some(OwnHow::Kept), relay: false };

    /// Back to a device whose envelope came by `via`. One that came by the account's room is from a device on another
    /// relay, and this one would only keep the answer for nobody.
    pub fn back(via: &str, room: OwnHow) -> Self {
        if matches!(via, own::LATER | own::LIVE) { Self { room: Some(room), relay: false } } else { Self::HERE }
    }
}

/// No route takes this long to say what it did.
const SLEPT: i64 = MINUTE;

/// `body` in an envelope that is to be answered.
pub fn envelope(core: &Core, kind: &str, body: Json) -> Envelope {
    let Json::Map(body) = body else { unreachable!("a body is a map") };
    Envelope { ack: true, ..Envelope::new(kind, body, core.now) }
}

/// An envelope that goes once more, under the name and at the time it first had.
pub fn again(id: &str, kind: &str, body: Json, at: i64) -> Envelope {
    let Json::Map(body) = body else { unreachable!("a body is a map") };
    Envelope { id: id.into(), ack: true, ..Envelope::new(kind, body, at) }
}

/// Sends to an install by the name of its key. `metered`: by a route that costs something too. None where nobody knows what
/// became of it: the computer slept while the routes had it.
pub fn to_friend(core: &mut Core, id: &str, envelope: Envelope, metered: bool, then: impl FnOnce(&mut Core, Option<NetSent>) + Send + 'static) {
    #[cfg(test)]
    if net::is_played(core) {
        return crate::running::net_send(core, id, &envelope.write(), metered, then);
    }
    let board = &core.net.board;
    let Some((to, key)) = digits(id).and_then(|to| Some((to, *board.keys.get(&to)?))) else {
        // Nobody can say who is known before the network has begun.
        let known = !board.is_begun();
        return core.soon(move |core| then(core, Some(NetSent { known, ..NetSent::lost() })));
    };
    let (letter, since) = (Letter { metered, ..Letter::new(to, Some(key), envelope) }, core.now);
    let went = move |core: &mut Core, went: NetWent| {
        let slept = went.via.is_none() && core.now - since >= SLEPT;
        let waits = net::person(core, &to).is_some_and(|it| it.waiting);
        then(core, (!slept).then(|| NetSent { waits, ..went.into() }));
    };
    board::send(core, letter, Box::new(went));
}

/// Sends to someone who is using the app now, and to nobody who is not.
pub fn to_friend_now(core: &mut Core, id: &str, envelope: Envelope) {
    #[cfg(test)]
    if net::is_played(core) {
        return crate::running::net_send_now(core, id, &envelope.write());
    }
    if digits(id).and_then(|id| net::person(core, &id)).is_some_and(|it| it.here && !it.away) {
        to_friend(core, id, envelope, false, |_, _| {});
    }
}

/// Sends to the account's other devices. `hub`: by nothing but the relay, which says which device it is from.
pub fn to_own(core: &mut Core, envelope: Envelope, hub: bool, way: Way, then: impl FnOnce(&mut Core, NetSent) + Send + 'static) {
    #[cfg(test)]
    if net::is_played(core) {
        let then = |core: &mut Core, sent: Option<NetSent>| then(core, sent.unwrap_or_else(NetSent::lost));
        return crate::running::net_send_own(core, &envelope.write(), hub, way.room, way.relay, then);
    }
    let by = match way {
        Way { relay: false, .. } => By::No,
        _ if hub => By::Relay,
        _ => By::Any,
    };
    own::tell(core, envelope, by, way.room, |core, went| then(core, went.into()));
}

/// What a body has under `key`, where that is a text.
pub fn says<'a>(body: &'a Map, key: &str) -> Option<Cow<'a, str>> {
    body.get(key)?.text()
}

/// The same, where there is something in it.
pub fn says_some<'a>(body: &'a Map, key: &str) -> Option<Cow<'a, str>> {
    says(body, key).filter(|it| !it.is_empty())
}

/// A number, as near to what it says as the times of a calendar go.
pub fn number(it: Option<&Json>) -> Option<i64> {
    it?.whole().map(on_a_calendar)
}

/// Times by what each is of, as they go and are kept.
pub fn written(times: &BTreeMap<String, i64>) -> Json {
    Map(times.iter().map(|(of, at)| (of.clone(), Json::Int(*at))).collect()).into()
}

/// How a body says that something is so.
pub fn one(is_so: bool) -> Option<i64> {
    is_so.then_some(1)
}

pub fn is_one(it: Option<&Json>) -> bool {
    it.is_some_and(Json::is_one)
}

pub fn is_true(it: Option<&Json>) -> bool {
    it.and_then(Json::bool) == Some(true)
}

/// The tune of a friend's call sign, where a body has one: a rhythm and four steps.
pub fn tune(body: &Map) -> Option<String> {
    let tune = says(body, "cs")?;
    let (rhythm, steps) = tune.as_bytes().split_first()?;
    (steps.len() == 4 && matches!(rhythm, b'0'..=b'3') && steps.iter().all(|step| matches!(step, b'0'..=b'7'))).then(|| tune.into())
}
