//! What the app does when none of Uplink's relays answers: after half a minute it goes on over a relay that one of the
//! person's circles keeps, and back to Uplink's as soon as one answers.
//!
//! It never leaves a relay of the person's own, nor moves in a call. Nobody's relay is reached straight, where its keeper
//! sees this device's address, without the keeper having let the circle do so and the person having said yes; two of a
//! circle's relays are used one over the other, so that only the first sees the address and only the second who signs in.
use super::outside::{self, CirclesReach, RelayOfCircle, RelaysOfCircle};
use super::using::{self, RelayUse, is_official};
use crate::crypto::random;
use crate::json;
use crate::json::Json;
use crate::relays::address::Hosted;
use crate::relays::link::LinkPhase;
use crate::running::{Core, Next, circle_ask, circle_hop, relay_use};
use crate::time::SECOND;
use crate::{calls, wire};
use std::collections::{HashSet, VecDeque};

wire! {
    /// Where the app is while it is on a circle's relays.
    pub struct OnCircle {
        pub circle: String,
        pub name: String,
        /// The relay of Uplink's it left, the one it is on, and the one that is reached over; that is empty where none is.
        pub from: String,
        pub to: String,
        pub via: String,
    }
    /// The way to one of a circle's relays over another.
    pub struct CircleHop {
        /// What is dialled so.
        pub url: String,
        pub circle: String,
        /// The device that is dialled, the relay behind it, and the device that is on.
        pub via: String,
        pub relay: String,
        pub target: String,
    }
    pub struct FallbackNow {
        pub on: Option<OnCircle>,
    }
}

calls! {
    now {
        /// A two-hop route still needs a live Direct transport which may dial other devices.
        pub fn circle_fallback_direct(chosen: bool, helpers_only: bool, on: Option<bool>) -> bool {
            chosen && !helpers_only && on == Some(true)
        }
        pub fn circle_hop_for(hop: Option<CircleHop>, url: &str) -> Option<CircleHop> {
            hop.filter(|it| it.url == url)
        }
        /// Whether a circle's relays may still be gone over one to the other, as its grants are now.
        pub fn circle_hop_holds(hop: CircleHop, now: CirclesReach) -> bool {
            let is = |it: &RelayOfCircle, name: Option<&str>, device: &str| it.direct == device && name.is_none_or(|name| it.name == name);
            let has = |it: &RelaysOfCircle| {
                it.relays.iter().any(|it| is(it, None, &hop.via)) && it.relays.iter().any(|it| is(it, Some(&hop.relay), &hop.target) && it.address == hop.url)
            };
            now.direct && now.circles.iter().any(|it| it.circle == hop.circle && has(it))
        }
    }
    turn {
        /// Begins, from where the app was when it last ran.
        pub fn fallback_begin(core: &mut Core) {
            let on = Json::read(core.kept(KEPT)).as_ref().and_then(OnCircle::read);
            core.net.fallback = Fallback { on, runs: true, new: true, next: Some(core.now + EVERY), ..Fallback::default() };
        }
        /// The person was asked whether someone may see this device's address (`circle_ask`). None: nobody could be asked.
        pub fn fallback_said(core: &mut Core, yes: Option<bool>) {
            let Some((mut away, plan)) = core.net.fallback.asked.take() else { return };
            match yes {
                Some(true) => outside::circles(core, |core, reach| {
                    away.reach = reach.unwrap_or(CirclesReach { direct: false, circles: Vec::new() });
                    go(core, away, plan);
                }),
                yes => {
                    if yes.is_some() {
                        core.net.fallback.declined.insert(plan.circle);
                    }
                    try_next(core, away);
                }
            }
        }
    }
    feed {
        pub fn fallback(core: &Core, first: bool) -> Option<FallbackNow> {
            let it = &core.net.fallback;
            (first || it.new).then(|| FallbackNow { on: it.on.clone() })
        }
    }
}

pub const KEPT: &str = "net_circle_fallback";

/// How often it looks while Uplink's relays are away, and for how long they are before the app moves.
const EVERY: i64 = 10 * SECOND;
const AFTER: i64 = 30 * SECOND;

/// A way onto a circle's relays: to one, over another or straight.
#[derive(Clone)]
struct Plan {
    circle: String,
    name: String,
    to: RelayOfCircle,
    via: Option<RelayOfCircle>,
}

/// A move off Uplink's relays under way: where from, and the ways that are left to try.
struct Away {
    from: String,
    plans: VecDeque<Plan>,
    reach: CirclesReach,
}

#[derive(Default)]
pub struct Fallback {
    on: Option<OnCircle>,
    runs: bool,
    /// When it looks next, and whether it is at it.
    next: Option<i64>,
    looking: bool,
    /// Goes on once all of Uplink's relays have answered.
    waiting: Option<Next>,
    down_since: Option<i64>,
    /// The circles whose keeper is not to see this device's address, until Uplink's relays are back.
    declined: HashSet<String>,
    asked: Option<(Away, Plan)>,
    /// What is dialled over another relay in this run of the app, and since when that has not been up.
    hop: Option<(String, Option<i64>)>,
    new: bool,
}

impl OnCircle {
    fn read(kept: &Json) -> Option<Self> {
        let text = |key| kept.get_text(key);
        let it = Self { circle: text("circle")?, name: text("name")?, from: text("from")?, to: text("to")?, via: text("via").unwrap_or_default() };
        (!it.to.is_empty()).then_some(it)
    }

    fn write(&self) -> String {
        let mut it = json!({"circle": &*self.circle, "name": &*self.name, "from": &*self.from, "to": &*self.to}).into_map();
        if !self.via.is_empty() {
            it.set("via", self.via.as_str());
        }
        Json::Map(it).to_string()
    }
}

impl RelayOfCircle {
    /// Its address straight at its keeper's device.
    fn straight(&self) -> Option<String> {
        let relay = Hosted::read(&self.address)?.relay;
        let node = Hosted::read(&format!("ghost-relay://{relay}?n={}", self.direct)).filter(|_| !self.direct.is_empty())?.node?;
        Some(Hosted { relay, node: Some(node), via: None }.to_string())
    }
}

impl CirclesReach {
    /// Whether the circle's grants still allow where the app is, or is to go.
    fn allows(&self, on: &OnCircle) -> bool {
        let Some(circle) = self.circles.iter().find(|it| it.circle == on.circle) else { return false };
        let to = |it: &RelayOfCircle| it.address == on.to || it.straight().as_ref() == Some(&on.to);
        circle.relays.iter().any(to) && (on.via.is_empty() || circle.relays.iter().any(|it| it.address == on.via))
    }

    /// The ways there are, those over two keepers' relays first. A circle with several relays is never reached straight.
    fn plans(&self, me: &str, mut pick: impl FnMut(usize) -> usize) -> VecDeque<Plan> {
        let (mut hopped, mut straight) = (VecDeque::new(), VecDeque::new());
        for RelaysOfCircle { circle, name, relays } in &self.circles {
            let plan = |to: &RelayOfCircle, via| Plan { circle: circle.clone(), name: name.clone(), to: to.clone(), via };
            if let [only] = &relays[..] {
                if only.straight().is_some() || only.host == me {
                    straight.push_back(plan(only, None));
                }
                continue;
            }
            let has_node = |it: &RelayOfCircle| Hosted::read(&it.address).is_some_and(|it| it.node.is_some());
            let good: Vec<_> = relays.iter().filter(|it| self.direct && it.straight().is_some() && it.host != me && !has_node(it)).collect();
            if good.len() < 2 {
                continue;
            }
            let to = good[pick(good.len())];
            let others: Vec<_> = good.into_iter().filter(|it| it.name != to.name && it.direct != to.direct).collect();
            if !others.is_empty() {
                hopped.push_back(plan(to, Some(others[pick(others.len())].clone())));
            }
        }
        hopped.append(&mut straight);
        hopped
    }
}

impl Fallback {
    pub fn wake(&self) -> Option<i64> {
        self.next.filter(|_| self.runs && !self.looking)
    }

    pub fn settle(&mut self) {
        self.new = false;
    }

    fn calm(&mut self) {
        self.down_since = None;
        self.declined.clear();
    }

    fn done(&mut self) {
        self.looking = false;
    }
}

/// The relay in use, and whether it is up.
fn using_now(core: &Core) -> Option<(String, LinkPhase)> {
    let link = core.net.links.link(core.net.homes.link()?)?;
    Some((link.url.clone(), link.state))
}

pub fn woke(core: &mut Core) {
    let now = core.now;
    if core.net.fallback.wake().is_some_and(|at| at <= now) {
        core.net.fallback.next = Some(now + EVERY);
        look(core);
    }
}

/// The state of the account's link changed. While that is up there is nothing to look for.
pub fn state(core: &mut Core, up: bool) {
    let now = core.now;
    let it = &mut core.net.fallback;
    if up && it.on.is_none() {
        it.calm();
        it.next = None;
    } else {
        it.next.get_or_insert(now + EVERY);
    }
}

fn look(core: &mut Core) {
    let Some((url, phase)) = using_now(core) else {
        core.net.fallback.next = None;
        return;
    };
    let on = core.net.fallback.on.clone();
    if on.as_ref().is_some_and(|on| on.to != url) {
        // Moved by hand meanwhile.
        return is_on(core, None);
    }
    if on.is_none() && (phase == LinkPhase::Up || phase == LinkPhase::Off || !is_official(&url)) {
        // It is looked again once the link changes.
        core.net.fallback.next = None;
        return core.net.fallback.calm();
    }
    core.net.fallback.looking = true;
    outside::circles(core, move |core, reach| {
        let same = using_now(core).is_some_and(|(now, _)| now == url) && core.net.fallback.on == on;
        let Some(reach) = reach.filter(|_| same) else { return core.net.fallback.done() };
        if let Some(on) = on.clone().filter(|on| !reach.allows(on) || lost(core, on, reach.direct)) {
            return if is_official(&on.from) { back(core, &on, vec![on.from.clone()]) } else { core.net.fallback.done() };
        }
        // Nobody has a relay to go to, so what all of Uplink's say would be of no use: only the one in use is asked, for
        // whoever sees how it stands.
        if on.is_none() && reach.circles.iter().all(|it| it.relays.is_empty()) {
            let now = core.now;
            core.net.using.relays.ask_now(now);
            using::work(core, None);
            core.net.fallback.down_since = None;
            return core.net.fallback.done();
        }
        let now = core.now;
        core.net.using.relays.is_asked(now);
        core.net.fallback.waiting = Some(Box::new(move |core| decide(core, url, on, reach)));
        using::work(core, None);
    });
}

/// Some of Uplink's relays said how they stand.
pub fn said(core: &mut Core) {
    if core.net.using.relays.all_said()
        && let Some(then) = core.net.fallback.waiting.take()
    {
        then(core);
    }
}

fn decide(core: &mut Core, url: String, on: Option<OnCircle>, reach: CirclesReach) {
    let now = core.now;
    let up = using::up(core);
    let same = using_now(core).filter(|(now, _)| *now == url && core.net.fallback.on == on);
    let it = &mut core.net.fallback;
    let Some((up, (_, phase))) = up.zip(same) else { return it.done() };
    if let Some(on) = on {
        return if up.is_empty() { it.done() } else { back(core, &on, up) };
    }
    if !up.is_empty() || phase == LinkPhase::Up {
        it.calm();
        return it.done();
    }
    if now - *it.down_since.get_or_insert(now) < AFTER {
        return it.done();
    }
    let plans = reach.plans(core.net.homes.me(), |n| u32::from_le_bytes(random()) as usize % n);
    try_next(core, Away { from: url, plans, reach });
}

fn try_next(core: &mut Core, mut away: Away) {
    let me = core.net.homes.me().to_owned();
    let Some(plan) = away.plans.pop_front() else { return core.net.fallback.done() };
    if plan.via.is_none() && plan.to.host == me {
        return go(core, away, plan);
    }
    if core.net.fallback.declined.contains(&plan.circle) {
        return try_next(core, away);
    }
    outside::in_a_call(core, move |core, in_call| {
        if in_call {
            return core.net.fallback.done();
        }
        let circle = plan.name.clone();
        core.net.fallback.asked = Some((away, plan));
        circle_ask(core, &circle);
    });
}

/// Goes by one of the ways, unless Uplink's relays came back, a call began or the grant was withdrawn while the person was
/// asked.
fn go(core: &mut Core, away: Away, plan: Plan) {
    let mine = plan.to.host == core.net.homes.me();
    let url = if plan.via.is_some() || mine { Some(plan.to.address.clone()) } else { plan.to.straight() };
    let via = plan.via.as_ref().map(|it| it.address.clone()).unwrap_or_default();
    let on = url.map(|to| OnCircle { circle: plan.circle.clone(), name: plan.name, from: away.from.clone(), to, via });
    let same = using_now(core).is_some_and(|(url, phase)| url == away.from && phase != LinkPhase::Up);
    let Some(on) = on.filter(|on| same && away.reach.allows(on)) else { return core.net.fallback.done() };
    outside::in_a_call(core, move |core, in_call| {
        if in_call {
            return core.net.fallback.done();
        }
        let why = if plan.via.is_some() { RelayUse::OverHop } else { RelayUse::Straight };
        if let Some(via) = plan.via {
            core.net.fallback.hop = Some((on.to.clone(), None));
            circle_hop(
                core,
                Some(CircleHop { url: on.to.clone(), circle: plan.circle, via: via.direct, relay: plan.to.name, target: plan.to.direct }),
            );
        }
        relay_use(core, &on.to.clone(), why, &on.name.clone(), move |core, went| {
            // Where nothing was said it may be there all the same: the next look tells.
            if went != Some(false) {
                is_on(core, Some(on));
            }
            core.net.fallback.done();
        });
    });
}

/// Whether the other relay is no way any more: the app started anew, Direct is off, or for a while nothing came of it.
fn lost(core: &mut Core, on: &OnCircle, direct: bool) -> bool {
    let up = using_now(core).is_some_and(|(_, phase)| phase == LinkPhase::Up);
    let now = core.now;
    if on.via.is_empty() {
        return false;
    }
    let Some((_, since)) = core.net.fallback.hop.as_mut().filter(|(url, _)| direct && *url == on.to) else { return true };
    if up {
        *since = None;
        return false;
    }
    now - *since.get_or_insert(now) >= AFTER
}

fn back(core: &mut Core, on: &OnCircle, up: Vec<String>) {
    let to = if up.contains(&on.from) { on.from.clone() } else { up[0].clone() };
    outside::in_a_call(core, move |core, in_call| {
        if in_call {
            return core.net.fallback.done();
        }
        relay_use(core, &to, RelayUse::Back, "", |core, went| {
            if went == Some(true) {
                is_on(core, None);
                core.net.fallback.calm();
            }
            core.net.fallback.done();
        });
    });
}

fn is_on(core: &mut Core, on: Option<OnCircle>) {
    core.keep(KEPT, on.as_ref().map(OnCircle::write).unwrap_or_default());
    let it = &mut core.net.fallback;
    (it.on, it.new) = (on, true);
    if it.on.is_none() && it.hop.take().is_some() {
        circle_hop(core, None);
    }
    let up = using_now(core).is_some_and(|(_, phase)| phase == LinkPhase::Up);
    state(core, up);
}
