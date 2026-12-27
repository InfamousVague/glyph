//! File work that spans turns. Each exchange belongs to one account on one device.
use super::drop::{self, Ask, Do, Drop};
use super::{inside, kinds};
use crate::json::Json;
use crate::locks::outside::{vault_host, vault_owner};
use crate::running::{Core, Engine, drop_finished};
use crate::spaces::file;
use crate::{calls, wire};
use std::collections::HashMap;

#[derive(Default)]
pub struct SharedFiles {
    pub(super) relay: super::store::Relay,
    pub(super) streams: HashMap<u32, super::stream::Player>,
    pub(super) page: super::screen::Screen,
    pub(super) restoring: HashMap<u32, (String, Vec<super::list::Entry>)>,
    pub(super) books: HashMap<u32, super::book::Book>,
    pub(super) queues: HashMap<u32, super::send::Queue>,
    pub(super) receiving: HashMap<u32, super::receive::Receiving>,
    pub(super) pacing: HashMap<String, super::sync::Turns>,
    pub(super) folders: HashMap<u32, super::sync::Pass>,
    drops: HashMap<u32, Exchange>,
    probes: HashMap<u32, HashMap<i64, Vec<u8>>>,
}

impl Engine for SharedFiles {
    fn settle(&mut self) {
        for book in self.books.values_mut() {
            book.settle();
        }
    }
}

struct Exchange {
    drop: Drop,
    clip: HashMap<u32, Ask>,
    number: u32,
}

wire! {
    pub struct DropCandidate {
        pub reviewed: bool,
        pub approved: bool,
        pub paused: bool,
        pub drop: bool,
        pub pin: bool,
    }
    pub struct DropSession {
        pub account: Option<String>,
        pub buddy: Option<String>,
        pub epoch: i64,
        pub locked: bool,
    }
    pub struct DropGrant {
        pub slot: String,
        pub until: i64,
        pub timeout: u32,
    }
    /// The reply to one device, and what it handed over where there was something.
    pub struct DropReply {
        pub grant: Option<DropGrant>,
        pub packet: Option<String>,
        pub arrived: Option<String>,
        pub pulled: bool,
        pub clipboard: Option<u32>,
    }
    /// What a file is by its name and type.
    pub struct FileType {
        pub kind: u32,
        pub mime: String,
        pub picture: bool,
    }
    /// Either the next piece wanted or what is in the file.
    pub struct MediaRead {
        pub offset: i64,
        pub length: u32,
        pub found: Option<u32>,
    }
}

calls! {
    now {
        /// How this file is shown, and the type to give it when sent.
        pub fn file_type(name: &str, mime: &str, heic: bool) -> FileType {
            FileType { kind: kinds::Kind::of(name, mime) as u32, mime: file::mime_of(name).into(), picture: kinds::is_drawn(name, mime, heic) }
        }
        /// An ending the system treats as a program.
        pub fn program_ending(name: &str) -> Option<String> {
            kinds::program_ending(name)
        }
        /// The ending it may be kept under.
        pub fn kept_ending(name: &str) -> String {
            kinds::kept_ending(name).into()
        }
        /// Whether opening these bytes would start a program.
        pub fn starts_as_program(head: &[u8], known: bool) -> bool {
            kinds::starts_as_program(head, known)
        }
        pub fn drop_id() -> String {
            drop::new_id()
        }
        pub fn drop_valid_id(id: &str) -> bool {
            crate::files::is_hex(id, 32)
        }
        pub fn drop_available(web: bool, network: bool) -> bool {
            !web && network
        }
        /// Only these plugins, in registry order, may be asked for a live authorization.
        pub fn drop_candidates(location: bool, plugins: Vec<DropCandidate>) -> Vec<u32> {
            plugins.into_iter().enumerate()
                .filter(|(_, p)| vault_host(p.reviewed, p.approved, p.paused, if location { p.pin } else { p.drop }))
                .map(|(i, _)| i as u32).collect()
        }
        /// Recheck before touching the device identity. A lock permanently invalidates older grants.
        pub fn drop_session(session: DropSession, original: Option<DropSession>) -> bool {
            !session.locked && original.as_ref().is_none_or(|old| *old == session)
                && vault_owner(session.account.as_deref(), session.buddy.as_deref()).is_some()
        }
        /// Ignore a loopback. A packet to our own account must be vouched for by the hub.
        pub fn drop_vouch(own: bool, sender: &str, local: &str, hub: Option<&str>) -> Option<bool> {
            (sender != local && (!own || hub.is_some_and(|s| !s.is_empty()))).then_some(own)
        }
        pub fn drop_kind(location: bool) -> String {
            if location { "pin.v1" } else { "drop.v1" }.into()
        }
        /// Handshakes can start without a local grant. Deliveries never can.
        pub fn drop_current(until: Option<i64>, now: i64, arrived: bool) -> bool {
            until.map_or(!arrived, |end| end > now)
        }
        /// Return the feature to which the host can present a verified device.
        pub fn drop_incoming(kind: &str, sealed: bool, key: bool, checking: u32, device: &str) -> Option<bool> {
            if !sealed || !key || checking >= 12 || !drop_valid_id(device) { return None }
            match kind { "pin.v1" => Some(true), "drop.v1" => Some(false), _ => None }
        }
        /// Pick the callback before taking an asynchronous turn. A later grant
        /// cannot authorize an older packet.
        pub fn drop_slot(peer: &str, packet: &str) -> Option<String> {
            let packet = Json::read(packet)?;
            let id = packet.get_str("id")?;
            Some(if packet.get_str("op")? == "data" { drop::incoming(peer, packet.get_str("d")?, id) } else { id.into() })
        }
        /// What may be offered through Drop or Share Location.
        pub fn drop_fits(body: &str, location: bool) -> bool {
            Json::read(body).is_some_and(|it| drop::fits(&it, location))
        }
        /// The seed an account's devices share for their files.
        pub fn own_files_seed(shared: &[u8]) -> String {
            super::seed_of_own(shared)
        }
        /// The signer used by all devices for their own files.
        pub fn own_files_key(seed: &str) -> Option<Vec<u8>> {
            super::key_of_own(seed)
        }
    }
    turn {
        /// Begins an exchange for a single feature.
        pub fn drop_begin(core: &mut Core, wire: u32, account: &str, device: &str, location: bool) {
            let drop = Drop::new(account, device, location);
            core.files.drops.insert(wire, Exchange { drop, clip: HashMap::new(), number: 0 });
        }
        /// Ends all its sessions, including any requests for the clipboard.
        pub fn drop_close(core: &mut Core, wire: u32) {
            core.files.drops.remove(&wire);
            wake(core);
        }
        /// Makes an offer, or asks for what is on the clipboard where there is no body.
        pub fn drop_offer(core: &mut Core, wire: u32, peer: &str, body: Option<&str>) -> Option<DropReply> {
            let body = match body {
                Some(text) => Some(Json::read(text)?),
                None => None,
            };
            let exchange = core.files.drops.get_mut(&wire)?;
            exchange.drop.offer(peer, body, core.now);
            finish(core, wire).filter(|it| it.packet.is_some())
        }
        /// A packet from a verified device on a sealed route.
        pub fn drop_receive(core: &mut Core, wire: u32, peer: &str, packet: &str) -> Option<DropReply> {
            let said = Json::read(packet)?;
            core.files.drops.get_mut(&wire)?.drop.receive(peer, &said, core.now);
            finish(core, wire)
        }
        /// The result of a single clipboard request. The host checks the grant again before answering.
        pub fn drop_clipboard(core: &mut Core, wire: u32, number: u32, words: Option<&str>) -> Option<String> {
            let exchange = core.files.drops.get_mut(&wire)?;
            let ask = exchange.clip.remove(&number)?;
            if let Some(words) = words {
                exchange.drop.clipboard(&ask, words, core.now);
            }
            finish(core, wire)?.packet
        }
        /// The offers or incoming sessions that no longer have the person's permission.
        pub fn drop_cancel(core: &mut Core, wire: u32, slots: Vec<&str>) {
            if let Some(exchange) = core.files.drops.get_mut(&wire) {
                for slot in slots {
                    exchange.drop.unsent(slot);
                }
                finish(core, wire);
            }
        }
        /// Reads only the pieces needed to decide if a player may open the file.
        pub fn media_read(core: &mut Core, probe: u32, offset: i64, piece: Vec<u8>) -> MediaRead {
            let pieces = core.files.probes.entry(probe).or_default();
            pieces.insert(offset, piece);
            let mut next = MediaRead { offset: 0, length: 0, found: None };
            let result = inside::inside(|from, length| {
                next.offset = from;
                next.length = length as u32;
                pieces.get(&from).cloned()
            });
            if result.is_some() || pieces.len() >= 32 {
                next.found = Some(result.unwrap_or(inside::Inside::Unknown) as u32);
                core.files.probes.remove(&probe);
            }
            next
        }
        /// The file could not be read.
        pub fn media_stop(core: &mut Core, probe: u32) {
            core.files.probes.remove(&probe);
        }
    }
}

fn finish(core: &mut Core, wire: u32) -> Option<DropReply> {
    let mut reply = DropReply { grant: None, packet: None, arrived: None, pulled: false, clipboard: None };
    for action in core.files.drops.get_mut(&wire)?.drop.todo() {
        match action {
            Do::Send { peer, packet } => {
                let id = packet.get_str("id")?;
                let slot = match packet.get_str("op")? {
                    "offer" | "pull" => Some(id.to_owned()),
                    "ready" => Some(drop::incoming(&peer, packet.get_str("to")?, id)),
                    _ => None,
                };
                if let Some(slot) = slot {
                    reply.grant = Some(DropGrant { slot, until: packet.get("until")?.int()?, timeout: 5000 });
                }
                reply.packet = Some(packet.to_string());
            }
            Do::Over { id, taken } => drop_finished(core, wire, &id, taken),
            Do::Arrived { body, pulled, .. } => {
                reply.arrived = Some(body.to_string());
                reply.pulled = pulled;
            }
            Do::Clipboard(ask) => {
                let exchange = core.files.drops.get_mut(&wire)?;
                exchange.number += 1;
                reply.clipboard = Some(exchange.number);
                exchange.clip.insert(exchange.number, ask);
            }
        }
    }
    wake(core);
    Some(reply)
}

fn wake(core: &mut Core) {
    let next = core.files.drops.values().flat_map(|it| it.drop.wake().into_iter().chain(it.clip.values().map(|it| it.until))).min();
    match next {
        Some(at) => core.later("files.drop", (at - core.now).max(0), expire),
        None => core.not_later("files.drop"),
    }
}

fn expire(core: &mut Core) {
    for wire in core.files.drops.keys().copied().collect::<Vec<_>>() {
        if let Some(exchange) = core.files.drops.get_mut(&wire) {
            exchange.clip.retain(|_, ask| ask.until > core.now);
            exchange.drop.pass(core.now);
            finish(core, wire);
        }
    }
    wake(core);
}
