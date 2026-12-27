//! The network, its first half: connections to relays ([`links`]), and the switchboard that finds the way to someone
//! ([`board`]). What an envelope says is for others.
//!
//! Whoever runs the core has the sockets, the account's key, and the routes that are no relay's. It tells what happened
//! there, and is asked to say, to sign or to carry something.
pub mod adapter;
pub mod board;
pub mod direct;
pub mod display;
pub mod fallback;
pub mod homes;
pub(crate) mod kinds;
pub mod lan;
pub mod ledger;
pub mod links;
pub mod lora;
pub mod mesh;
pub mod moves;
pub mod node;
pub mod outside;
pub mod own;
pub mod socks;
pub mod start;
#[cfg(test)]
pub mod tests;
pub mod using;
pub mod visits;
pub mod ways;

use crate::blocks::Block;
use crate::files::hex;
use crate::packets::envelope::Envelope;
use crate::packets::{Name, Packets, digits};
use crate::relays::link::Person;
use crate::running::{Core, Engine, net_sent};
use crate::{calls, wire};
use board::{Board, Letter, Route, RouteIs, RouteUsed, RoutesUsed, Way};
use fallback::Fallback;
use homes::Homes;
use links::Links;
use moves::Moves;
use own::Own;
use using::Using;
use visits::Visits;

wire! {
    /// What is sealed with for someone; none where no key of theirs is held any more.
    pub struct NetKey<'a> {
        pub who: &'a str,
        pub key: Option<&'a [u8]>,
    }
    /// Another device of the account's, which offered a key to seal with.
    pub struct NetDevice {
        pub device: String,
        /// When it made the key.
        pub made: i64,
        /// Whether it is set to use post-quantum packets.
        pub wants_pq: bool,
    }
    /// An envelope that is to go to someone.
    pub struct NetSend<'a> {
        /// What `net_sent` says it became is said under this number; under 0 nothing is.
        pub number: u32,
        pub to: &'a str,
        /// What it is sealed with, where that is known.
        pub key: Option<&'a [u8]>,
        /// As JSON.
        pub envelope: &'a [u8],
        pub sealed: bool,
        /// Whether it may go by a route that costs something.
        pub metered: bool,
        /// It goes on by the next route even where one keeps it for them.
        pub urgent: bool,
        /// Only by these routes.
        pub only: Option<Vec<String>>,
        /// By a route of connections only where one is open: nothing is dialled.
        pub links_only: bool,
        /// Nobody wrote it, though its kind doesn't say so.
        pub quiet: bool,
        /// The route, and which of its connections, that brought what it answers. It goes back by that.
        pub answers: Option<&'a str>,
        pub line: u32,
    }
    /// A packet that a route brought.
    pub struct RouteCame<'a> {
        pub route: &'a str,
        /// Who sent it, where the route vouches for that.
        pub from: Option<&'a str>,
        /// Which of the sender's devices it is from, where that is known.
        pub device: Option<&'a str>,
        /// Where it is from on a route that has addresses of its own, as a phone number.
        pub address: Option<&'a str>,
        /// Which of the route's connections it came on, by a number of the host's own; 0 where that says nothing.
        pub line: u32,
        pub packet: &'a [u8],
    }
}

calls! {
    now {
        /// How the names begin that what goes and comes is kept under, of the account's own room too. Whatever is kept under such
        /// a name is told before the network begins.
        pub fn net_names() -> Vec<String> {
            KEPT.into_iter().chain(own::KEPT).map(Into::into).collect()
        }
    }
    turn {
        /// Begins the network of an account, on this device. `replaced`: the device whose place this one took, and when. The
        /// links, the routes and the keys are told after it. What was on its way is said not to have gone.
        pub fn net_begin(core: &mut Core, me: &str, device: &str, replaced: Option<&str>, replaced_at: i64) -> bool {
            let (Some(me), Some(device)) = (digits(me), digits(device)) else { return false };
            let mut packets = Packets::read(me, device, core.now, |name| core.kept(name));
            packets.prekeys.replaced = replaced.and_then(digits).map(|name| (name, replaced_at));
            board::begin(core, Board::new(me, packets));
            true
        }
        /// What the system's store has under `fs_prekeys`, empty where it has nothing. Never told while the store can't be
        /// read: new keys would be written over those it has.
        pub fn net_unlock(core: &mut Core, secrets: &str) {
            core.net.board.packets.prekeys.unlock(secrets);
            board::renew(core);
        }
        /// Keeps now what would be kept in a while: the app is put away.
        pub fn net_save(core: &mut Core) {
            board::save(core);
            ledger::save(core);
            start::save(core);
        }
        /// Forgets the device's keys and all that is kept, for signing out. The network goes on where the app does: a device
        /// that is off its account's list still talks to its friends, with new keys.
        pub fn net_forget(core: &mut Core) {
            direct::forget(core);
            board::forget(core);
        }
        /// Whether this device is set to use post-quantum packets.
        pub fn net_post_quantum(core: &mut Core, on: bool) {
            core.net.board.packets.prekeys.wants_pq = on;
        }
        /// A host address book is a snapshot. Rows without keys are absent,
        /// not tombstones for an earlier key of the same account. Avoid refreshing
        /// every Direct card and LAN connection when nothing changed.
        pub fn net_book(core: &mut Core, peers: Vec<NetKey>) {
            let mut keys = std::collections::HashMap::new();
            for peer in peers {
                if let (Some(who), Some(key)) = (digits(peer.who), peer.key) {
                    if let Ok(key) = <[u8; 32]>::try_from(key) {
                        keys.insert(who, key);
                    } else {
                        keys.remove(&who);
                    }
                }
            }
            if keys != core.net.board.keys {
                core.net.board.keys = keys;
                direct::keys(core);
                lan::lan_refresh(core);
            }
        }

        /// The keys that changed of the people this account knows, itself among them; with `whole` all there are.
        pub fn net_keys(core: &mut Core, whole: bool, keys: Vec<NetKey>) {
            let held = &mut core.net.board.keys;
            if whole {
                held.clear();
            }
            for NetKey { who, key } in keys {
                let Some(who) = digits(who) else { continue };
                match key.and_then(|key| key.try_into().ok()) {
                    Some(key) => held.insert(who, key),
                    None => held.remove(&who),
                };
            }
            direct::keys(core);
            lan::lan_refresh(core);
        }

        /// Adds a route, or tells what it is now.
        pub fn route_is(core: &mut Core, route: RouteIs) {
            core.net.board.route_is(Route::of(&route));
        }
        pub fn route_gone(core: &mut Core, id: &str) {
            core.net.board.route_gone(id);
        }
        /// The order the routes are tried in, and those that are turned off.
        pub fn routes_are(core: &mut Core, order: Vec<String>, off: Vec<String>) {
            core.net.board.routes_are(order, off);
        }
        /// Something came by a route that is not a link's.
        pub fn route_came(core: &mut Core, it: RouteCame) {
            let way = Way { route: it.route.into(), device: it.device.map(str::to_owned), address: it.address.map(str::to_owned), line: it.line };
            match it.from.map(digits) {
                // Not from a name, though the route says so.
                Some(None) => {}
                from => board::came(core, from.flatten(), way, it.packet),
            }
        }
        /// What everyone was last reached by, from the last run, the one longest quiet first.
        pub fn routes_used_before(core: &mut Core, kept: Vec<RouteUsed>) {
            let kept = kept.into_iter().filter_map(|it| Some((digits(&it.who)?, it))).collect();
            core.net.board.used_before(kept);
        }
        pub fn routes_used_forget(core: &mut Core) {
            core.net.board.forget_used();
        }

        /// Sends an envelope by the first route that brings it to them.
        pub fn net_send(core: &mut Core, it: NetSend) {
            let number = it.number;
            let then = Box::new(move |core: &mut Core, sent| {
                if number > 0 {
                    net_sent(core, number, sent);
                }
            });
            let (Some(to), Some(envelope)) = (digits(it.to), Envelope::read(it.envelope)) else {
                return then(core, board::NetWent::not(board::NotSent::NoRoute));
            };
            let answers = it.answers.map(|route| Way { route: route.into(), line: it.line, ..Way::default() });
            let key = it.key.and_then(|key| key.try_into().ok());
            let NetSend { sealed, metered, urgent, only, links_only, quiet, .. } = it;
            board::send(core, Letter { to, key, envelope, sealed, metered, urgent, only, links_only, quiet, answers }, then);
        }
        /// An envelope to someone that they haven't answered, as JSON, while it may still be sent again.
        pub fn net_unanswered(core: &mut Core, who: &str, id: &str) -> Option<Vec<u8>> {
            core.net.board.unanswered(core.now, &digits(who)?, id).map(Envelope::write)
        }
        /// It is known by another way that they have it.
        pub fn net_has(core: &mut Core, who: &str, id: &str) {
            if let Some(who) = digits(who) {
                board::answered(core, &who, id);
            }
        }
        /// Whether someone keeps a ledger of what goes and comes: `net_logged` tells of it.
        pub fn net_log(core: &mut Core, on: bool) {
            core.net.board.logs = on;
        }
        /// Lets go of all that is held for someone, who is no friend any more.
        pub fn net_let_go(core: &mut Core, who: &str) {
            if let Some(who) = digits(who) {
                board::let_go(core, &who);
            }
        }
    }
    feed {
        /// What everyone was last reached by, the one longest quiet first.
        pub fn routes_used(core: &Core, first: bool) -> Option<RoutesUsed> {
            core.net.board.used(first)
        }
        /// The account's other devices that something is sealed for.
        pub fn net_devices(core: &Core, first: bool) -> Option<Vec<NetDevice>> {
            let (devices, new) = &core.net.devices;
            (first || *new).then(|| devices.clone())
        }
    }
}

/// How the names begin that [`Packets`] keeps things under.
const KEPT: [&str; 5] = ["seen_env", "fs_peers", "fs_seen", "fs_old", "fs_passed"];

#[derive(Default)]
pub struct Net {
    pub lan: lan::Lan,
    pub lora: lora::Lora,
    pub links: Links,
    pub board: Board,
    pub start: start::Start,
    pub direct: direct::Direct,
    pub ledger: ledger::Ledger,
    pub moves: Moves,
    pub homes: Homes,
    pub own: Own,
    pub visits: Visits,
    pub ways: ways::Ways,
    pub using: Using,
    pub fallback: Fallback,
    /// The account's other devices, and whether that changed.
    devices: (Vec<NetDevice>, bool),
    /// How many links were made here ([`own_number`]).
    made: u32,
}

impl Engine for Net {
    fn commit(&mut self) -> Vec<Block> {
        self.links.look();
        self.moves.look();
        self.homes.look();
        self.own.look();
        self.using.look();
        Vec::new()
    }

    fn settle(&mut self) {
        self.links.settle();
        self.board.settle();
        self.moves.settle();
        self.homes.settle();
        self.own.settle();
        self.using.settle();
        self.fallback.settle();
        self.start.loads.clear();
        self.ways.tor_due = false;
        self.devices.1 = false;
    }
}

/// What the relay that things are sent by says of someone.
pub fn person<'a>(core: &'a Core, who: &Name) -> Option<&'a Person> {
    let relay = core.net.board.route(board::RELAY)?;
    core.net.links.link(relay.link?)?.person(&hex(who))
}

/// Whether a test of the parts alone stands for the network, which was never begun.
#[cfg(test)]
pub fn is_played(core: &Core) -> bool {
    !core.net.board.is_begun()
}

/// The one time it is woken at.
const WAKE: &str = "net";

/// The number of a link that is made here. Those of whoever runs the core count up from one.
fn own_number(core: &mut Core) -> u32 {
    core.net.made += 1;
    u32::MAX - core.net.made
}

/// Has done what a turn led to, and notes when it wants to be woken next.
pub fn run(core: &mut Core) {
    links::work(core);
    ledger::note(core);
    start::changed(core);
    let devices = core.net.board.devices(core.now);
    if core.net.devices.0 != devices {
        core.net.devices = (devices, true);
    }
    let net = &core.net;
    let all = [net.links.wake(), net.board.wake(), net.visits.wake(), net.homes.wake(), net.own.wake(), net.using.wake(), net.fallback.wake()];
    let at = all.into_iter().flatten().min();
    match at {
        Some(at) => core.later(WAKE, at - core.now, woke),
        None => core.not_later(WAKE),
    }
}

fn woke(core: &mut Core) {
    let now = core.now;
    core.net.links.woke(now);
    board::woke(core);
    visits::woke(core);
    homes::woke(core);
    own::woke(core);
    using::woke(core);
    fallback::woke(core);
}
