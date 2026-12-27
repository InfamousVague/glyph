//! One sign-in room at a time. Its number belongs to the screen that began it.
//! A packet, a join or an authentication result for another room is ignored.
use super::handover::{Code, Do, NewDevice, Phase, Phone};
use super::words::Words;
use crate::running::{Core, Engine};
use crate::text::units;
use crate::{calls, names, wire};

const TIMER: &str = "account/transfer";

#[derive(Default)]
pub struct Transfer {
    session: u32,
    end: Option<End>,
    orders: Vec<(u32, Do)>,
}

impl Engine for Transfer {
    fn settle(&mut self) {
        self.orders.clear();
    }
}

enum End {
    Shows(NewDevice),
    Reads(Phone),
}

names! {
    pub enum TransferAction { Join, Say, Leave }
    pub enum TransferPhase { Starting, Waiting, Compare, Sent, Done, Expired, Refused, Failed, Unreachable }
}

wire! {
    /// A room action for the socket. Sent once, only to this screen.
    pub struct TransferOrder<'a> {
        pub action: TransferAction,
        pub room: &'a str,
        pub token: &'a str,
        pub packet: &'a [u8],
    }
    /// The six comparison digits are for the screen. The scan and recovery words never enter a watch.
    pub struct TransferView {
        pub phase: TransferPhase,
        pub digits: Option<String>,
        pub other_relay: Option<String>,
        pub take: bool,
    }
}

calls! {
    now {
        /// Which page handles a scanned code. The sign-in page checks it before opening any room.
        pub fn account_scan(text: &str) -> String {
            let text = units::trim(text);
            if Code::is_one(text) { "signin" }
            else if text.starts_with("GHOSTPAIR1:") || text.get(..16).is_some_and(|s| s.eq_ignore_ascii_case("ghostmsg://pair/")) { "pair" }
            else { "" }.into()
        }
        pub fn transfer_valid(text: &str) -> bool {
            text.len() <= 4096 && Code::read(text).is_some()
        }
    }
    turn {
        /// As a new device without a scan, or as the phone that read it. A fresh session
        /// number is required whenever either side begins again.
        pub fn transfer_start(core: &mut Core, session: u32, relay: &str, scan: Option<&str>) -> bool {
            if session == 0 || session == core.transfer.session || units::trim(relay).is_empty() || units::length(relay) > 200 { return false; }
            let end = if let Some(text) = scan {
                let Some(code) = (text.len() <= 4096).then(|| Code::read(text)).flatten() else { return false };
                End::Reads(Phone::new(code, Some(relay),core.now))
            } else {
                End::Shows(NewDevice::new(relay,core.now))
            };
            transfer_close(core,core.transfer.session);
            core.transfer.session = session;
            core.transfer.end = Some(end);
            send(core);
            true
        }
        /// The short-lived picture shown on the device that asked to join.
        pub fn transfer_picture(core: &mut Core, session: u32) -> Option<String> {
            if core.transfer.session != session { return None; }
            let End::Shows(device) = core.transfer.end.as_ref()? else { return None };
            device.code().map(|s| s.to_string())
        }
        /// The socket finished joining the room. A late answer is ignored.
        pub fn transfer_joined(core: &mut Core, session: u32, joined: bool) {
            if session != core.transfer.session { return; }
            let now = core.now;
            match core.transfer.end.as_mut() {
                Some(End::Shows(side)) if side.phase() == Phase::Starting => side.joined(joined, now),
                Some(End::Reads(side)) if side.phase() == Phase::Starting => side.joined(joined, now),
                _ => return,
            }
            send(core);
        }
        /// A room packet from the socket.
        pub fn transfer_packet(core: &mut Core, session: u32, packet: &[u8]) {
            if session != core.transfer.session || packet.len() > 8192 { return; }
            let now = core.now;
            match core.transfer.end.as_mut() {
                Some(End::Shows(side)) => side.heard(packet,now),
                Some(End::Reads(side)) => side.heard(packet,now),
                None => return,
            }
            send(core);
        }
        /// The person compared the digits and passed this phone's lock.
        pub fn transfer_confirm(core: &mut Core, session: u32, words: &str) -> bool {
            if session != core.transfer.session || words.len() > 1024 { return false; }
            let now = core.now;
            let Some(End::Reads(side)) = core.transfer.end.as_mut() else { return false };
            let sent = side.can_approve(now) && Words::read(words).is_some_and(|w| side.approve(&w,now));
            send(core);
            sent
        }
        /// Gives the words to sign-in exactly once after a successful transfer.
        pub fn transfer_take(core: &mut Core, session: u32) -> Option<String> {
            if session != core.transfer.session { return None; }
            let End::Shows(device) = core.transfer.end.as_mut()? else { return None };
            device.words().map(|w| w.text().to_owned())
        }
        /// The page went away or the person said no.
        pub fn transfer_close(core: &mut Core, session: u32) {
            if session != core.transfer.session { return; }
            match core.transfer.end.as_mut() {
                Some(End::Shows(side)) => side.close(),
                Some(End::Reads(side)) => side.close(),
                None => return,
            }
            send(core);
            core.transfer.end = None;
        }
    }
    watch {
        /// What this sign-in page shows, or none when another took its place.
        pub fn transfer_view(core: &Core, session: u32) -> Option<TransferView> {
            if session != core.transfer.session { return None; }
            let (phase,digits,other_relay) = match core.transfer.end.as_ref()? {
                End::Shows(side) => (side.phase(),side.digits(),None),
                End::Reads(side) => (side.phase(),side.digits(),side.other_relay.clone()),
            };
            let phase = match phase {
                Phase::Starting => TransferPhase::Starting,
                Phase::Waiting => TransferPhase::Waiting,
                Phase::Compare => TransferPhase::Compare,
                Phase::Sent => TransferPhase::Sent,
                Phase::Done => TransferPhase::Done,
                Phase::Expired => TransferPhase::Expired,
                Phase::Refused => TransferPhase::Refused,
                Phase::Failed => TransferPhase::Failed,
                Phase::Unreachable => TransferPhase::Unreachable,
            };
            let take = phase == TransferPhase::Done && matches!(core.transfer.end.as_ref(), Some(End::Shows(_)));
            Some(TransferView {phase,digits,other_relay,take})
        }
    }
    feed {
        /// Listen before starting this session. Preserve packet order, including a last packet before leaving.
        pub fn transfer_orders(core: &Core, _first: bool, session: u32) -> Option<Vec<TransferOrder<'_>>> {
            let orders: Vec<_> = core.transfer.orders.iter().filter(|(who, _)| *who == session)
                .map(|(_, order)| match order {
                    Do::Join { room, token } => TransferOrder { action: TransferAction::Join, room, token, packet: &[] },
                    Do::Say(packet) => TransferOrder { action: TransferAction::Say, room: "", token: "", packet },
                    Do::Leave => TransferOrder { action: TransferAction::Leave, room: "", token: "", packet: &[] },
                }).collect();
            (!orders.is_empty()).then_some(orders)
        }
    }
}

fn wake(core: &mut Core) {
    let now = core.now;
    match core.transfer.end.as_mut() {
        Some(End::Shows(side)) => side.tick(now),
        Some(End::Reads(side)) => side.tick(now),
        None => return,
    }
    send(core);
}

fn send(core: &mut Core) {
    let session = core.transfer.session;
    let (out, wake_at) = match core.transfer.end.as_mut() {
        Some(End::Shows(side)) => (side.todo(), side.wake()),
        Some(End::Reads(side)) => (side.todo(), side.wake()),
        None => return,
    };
    core.transfer.orders.extend(out.into_iter().map(|order| (session, order)));
    match wake_at {
        Some(at) => core.later(TIMER, at.saturating_sub(core.now).max(0), wake),
        None => core.not_later(TIMER),
    }
}
