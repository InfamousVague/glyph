//! Rings are kept together so an invite cannot take the place of a call.
use super::names::Channel;
use super::ringing::{Came, Friend, Line, NoCall, Ring, Rings, What};
use crate::json::Json;
use crate::running::Core;
use crate::{calls, wire};

wire! {
    pub struct RingNotice { pub end: bool, pub begin: bool }
    pub struct CallFriend {
        pub id: String,
        pub name: String,
        pub reachable: bool,
        pub apart: bool,
    }
    pub struct IncomingRing {
        pub me: String,
        pub from: String,
        pub mine: bool,
        pub time: i64,
        pub packet: String,
        pub friend: Option<CallFriend>,
        pub group: Option<String>,
    }
    pub struct CallRing {
        pub channel: Channel,
        pub name: String,
        pub at: i64,
        pub invite: bool,
        pub offer: bool,
        pub video: bool,
        pub caller: Option<String>,
        pub number: Option<String>,
    }
    pub struct CallWaiting {
        pub friend: String,
        pub channel: Channel,
        pub ringing: bool,
        pub video: bool,
        pub number: String,
    }
    pub struct CallRings {
        pub keep: Vec<String>,
        pub outgoing: Option<String>,
        pub top: Option<CallRing>,
        pub waiting: Option<CallWaiting>,
        pub offers: Vec<CallRing>,
    }
    pub struct RingSend {
        pub to: String,
        pub body: String,
    }
    pub struct RingStart {
        pub channel: Option<Channel>,
        pub why: Option<NoCall>,
    }
}

impl From<CallFriend> for Friend {
    fn from(it: CallFriend) -> Self {
        let CallFriend { id, name, reachable, apart } = it;
        Self { id, name, reachable, apart }
    }
}

fn show(it: &Ring) -> CallRing {
    let (caller, number, video) = match &it.what {
        What::Friend { from, call, video } => (Some(from.clone()), Some(call.clone()), *video),
        _ => (None, None, false),
    };
    let offer = matches!(it.what, What::Offered { .. });
    let invite = offer || it.what == What::Shared;
    CallRing { channel: it.channel.clone(), name: it.name.clone(), at: it.at, invite, offer, video, caller, number }
}

const OFFERS: &str = "voice_offers";

impl crate::running::Engine for Rings {}

calls! {
    now {
        /// None leaves this packet for another handler. Otherwise return
        /// whether the sender can be treated as a current friend.
        pub fn ring_receive(packet: &str, me: &str, state: Option<&str>) -> Option<bool> {
            let body = Json::read(packet)?;
            let kind = body.get_str("t");
            if !matches!(kind, Some("channel" | "ring")) && body.get("i").and_then(Json::text).is_none() {
                return None;
            }
            Some(state == Some("yes") && (!me.is_empty() || kind == Some("channel")))
        }
        pub fn ring_notice(previous: Option<&str>, next: Option<&str>) -> RingNotice {
            RingNotice { end: previous.is_some() && previous != next, begin: next.is_some() && previous != next }
        }
        pub fn ring_outgoing(line: Line) -> bool { !matches!(line, Line::Missed | Line::OtherRelay) }
    }
    turn {
        pub fn rings_begin(core: &mut Core, me: &str, own: Vec<String>) {
            let offers = Json::read(core.kept(OFFERS));
            let mut rings = Rings::new(me, offers.as_ref(), core.now);
            rings.offers.retain(|one| !own.contains(&one.channel.seed));
            *core.rings = rings;
            settle(core);
        }
        pub fn ring_moved(core: &mut Core, channel: Channel) {
            core.rings.moved_away(channel, core.now);
            settle(core);
        }
        pub fn ring_noted(core: &mut Core, empty: Option<&str>) {
            match empty {
                Some(room) => core.rings.emptied(room, core.now),
                None => core.rings.moved_noted(core.now),
            }
            settle(core);
        }
        pub fn ring_offer(core: &mut Core, channel: Channel, from: &str) {
            core.rings.offer(channel, from, core.now);
            settle(core);
        }
        pub fn ring_taken(core: &mut Core, seed: &str) {
            core.rings.answer(seed, core.now);
            settle(core);
        }
        pub fn ring_dismiss(core: &mut Core, seed: &str) {
            core.rings.dismiss(seed, core.now);
            settle(core);
        }
        /// The room this device must come into before it can ring a friend.
        pub fn ring_friend(core: &mut Core, me: &str, friend: CallFriend, video: bool) -> RingStart {
            core.rings.me = me.into();
            let why = core.rings.call(&friend.into(), video, core.now).err();
            let channel = settle(core).join;
            RingStart { channel, why }
        }
        pub fn ring_group(core: &mut Core, me: &str, id: &str, members: Vec<String>, name: &str) -> Vec<RingSend> {
            core.rings.me = me.into();
            core.rings.call_group(id, &members, name);
            settle(core).sends
        }
        pub fn ring_group_sent(core: &mut Core, id: &str, reached: u32) {
            core.rings.group_rung(id, reached as usize, core.now);
            settle(core);
        }
        pub fn ring_joining(core: &mut Core, channel: Channel) {
            core.rings.joining(&channel, core.now);
            settle(core);
        }
        pub fn ring_came_in(core: &mut Core, room: &str, name: &str) -> Option<RingSend> {
            core.rings.came_in(room, name, core.now);
            settle(core).sends.pop()
        }
        /// A late answer for a previous ring is of no use for this one.
        pub fn ring_sent(core: &mut Core, number: &str, reached: bool) {
            if core.rings.waiting().is_some_and(|it| it.call == number) {
                core.rings.sent(reached, core.now);
                settle(core);
            }
        }
        pub fn ring_met(core: &mut Core, room: &str) {
            core.rings.met(room, core.now);
            settle(core);
        }
        pub fn ring_left(core: &mut Core, room: &str) {
            core.rings.left(room, core.now);
            settle(core);
        }
        /// An answer from the system call screen can arrive after the ring has gone.
        pub fn ring_answered(core: &mut Core, ring: CallRing) {
            let Some(call) = ring.number else { return };
            core.rings.accepted(ring.channel, ring.caller.unwrap_or_default(), call, ring.video, core.now);
            settle(core);
        }
        pub fn ring_heard(core: &mut Core, incoming: IncomingRing) {
            let IncomingRing { me, from, mine, time, packet, friend, group } = incoming;
            let Some(body) = Json::read(&packet) else { return };
            let came = Came { from: &from, mine, at: time, body: &body };
            core.rings.me = me;
            core.rings.received(&came, friend.map(Into::into).as_ref(), |_| group.clone(), core.now);
            settle(core);
        }
    }
    watch {
        pub fn moved_room(core: &Core) -> Option<String> { core.rings.moved().map(Channel::room) }
        pub fn call_rings(core: &Core) -> CallRings {
            let rings = &core.rings;
            let waiting = rings.waiting().map(|it| CallWaiting {
                friend: it.friend.clone(), channel: it.channel.clone(), ringing: it.rings_out(), video: it.video, number: it.call.clone(),
            });
            let top = rings.top().map(show);
            let offers: Vec<_> = rings.offers.iter().map(show).collect();
            let mut keep: Vec<_> = top.iter().chain(&offers).map(|r| r.channel.seed.clone()).collect();
            if let Some(w) = &waiting { keep.push(w.channel.seed.clone()); }
            let outgoing = waiting.as_ref().filter(|w| w.ringing && !w.number.is_empty()).map(|w| w.number.clone());
            CallRings { top, waiting, offers, keep, outgoing }
        }
    }
}

fn wake(core: &mut Core) {
    core.rings.tick(core.now);
    settle(core);
}

fn settle(core: &mut Core) -> super::outside::Outgoing {
    let rings = &mut core.rings;
    let out = rings.todo();
    match rings.wake() {
        Some(at) => core.later("rings", at - core.now, wake),
        None => core.not_later("rings"),
    }
    super::outside::rings(core, out)
}

#[cfg(test)]
#[test]
fn previous_friend_routing_and_system_ring() {
    assert_eq!(ring_receive(r#"{"t":"channel"}"#, "", Some("yes")), Some(true));
    assert_eq!(ring_receive(r#"{"t":"ring"}"#, "", Some("yes")), Some(false));
    assert_eq!(ring_receive("{}", "me", Some("yes")), None);
    assert_eq!(ring_receive(r#"{"i":""}"#, "me", Some("waiting")), Some(false));
    let step = ring_notice(Some("old"), Some("new"));
    assert!(step.end && step.begin);
    let same = ring_notice(Some("old"), Some("old"));
    assert!(!same.end && !same.begin);
}
