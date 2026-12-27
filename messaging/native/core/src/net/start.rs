//! The network's choices, which routes to start, and what the device keeps of their use.
use super::{
    NetDevice,
    board::{self, RouteUsed},
    direct, links,
    own::OwnHow,
    visits,
};
use crate::crypto::{derive, random, seal};
use crate::files::{hex, is_hex};
use crate::json::{Json, Map};
use crate::packets::digits;
use crate::relays::{
    choice::{for_links, is_home},
    link::News,
    visit::Answer,
    wire::RelayAt,
};
use crate::running::{self, Core, Kept};
use crate::time::{DAY, MINUTE, SECOND};
use crate::{calls, json, names, wire};
use std::collections::BTreeSet;
use zeroize::Zeroizing;

const USED: &str = "routes: save";
const PAIR: &str = "routes: pair";
const AGAIN: &str = "routes: qr";
const PLACES: &str = "routes: places";
const DIRECT: &str = "net_direct";
const LAN: &str = "net_lan";

names! {
    pub enum HostedPath { Invalid, Circle, Local, Direct }
    pub enum NetworkPreference { Enabled, HelpersOnly, PostQuantum }
    pub enum NetworkTarget { Direct, Lan, Carrier }
}

wire! {
    pub struct RelayPassSource {
        pub local: bool,
        pub given: Option<String>,
    }
    pub struct NetworkSwitch {
        pub target: NetworkTarget,
        pub choice: Kept,
        pub disabled: Vec<String>,
    }
    pub struct NetworkRadio {
        pub choice: Kept,
        pub needs_link: bool,
    }
    pub struct NetworkSiblings {
        pub pq: bool,
        pub keys: Option<Vec<NetDevice>>,
    }
    pub struct DeviceName {
        pub device: String,
        pub replaced: Option<String>,
        pub at: i64,
    }
    pub struct NumberPeer {
        pub id: Option<String>,
        pub state: String,
        pub friend: String,
    }
    pub struct NetworkHardware {
        pub direct_default: bool,
        pub direct: bool,
        pub lan: bool,
        pub tunnel: bool,
        pub vpn: bool,
    }
    pub struct NetworkStartup {
        pub direct: bool,
        pub contacts: bool,
        pub off: Vec<String>,
    }
    pub struct NetworkChoices {
        pub direct_chosen: bool,
        pub contacts: bool,
        pub on: bool,
        pub hub: String,
        pub off: Vec<String>,
        pub direct: bool,
        pub lan: bool,
        pub pq: bool,
        pub helpers_only: bool,
    }
    pub struct NetworkPlanInput {
        pub on: bool,
        pub hosting: bool,
        pub direct: bool,
        pub wants: Vec<String>,
        pub routes: Vec<String>,
        pub disabled: Vec<String>,
        pub peers: Vec<String>,
        pub watch: Vec<String>,
    }
    pub struct RoutePlan {
        /// One instruction per handle, in the order reported by the adapter.
        pub active: Vec<bool>,
        pub watch: Vec<String>,
    }
    pub struct MapRelayGrant {
        pub name: String,
        pub addr: String,
        pub circle: String,
    }
    pub struct CirclePlace {
        pub name: String,
        pub circle: String,
        pub place: RelayAt,
        pub up: bool,
        pub ms: Option<i64>,
    }
}

calls! {
    now {
        pub fn circle_map_interval() -> i64 {
            MINUTE
        }
        /// A shared relay is labelled with the first circle that took it in.
        pub fn circle_map_grants(grants: Vec<MapRelayGrant>) -> Vec<MapRelayGrant> {
            let mut grants = grants;
            let mut seen = BTreeSet::new();
            grants.retain(|r| seen.insert(r.name.clone()));
            grants
        }
        /// A failed dial keeps the last point, marked down. A greeting without
        /// a location withdraws the point when the probe can distinguish it.
        pub fn circle_map_sighting(grant: MapRelayGrant, old: Option<RelayAt>, answered: bool, place: Option<RelayAt>, ms: Option<i64>) -> Option<CirclePlace> {
            let place = if answered { place } else { old }?;
            Some(CirclePlace { name: grant.name, circle: grant.circle, place, up: answered, ms: ms.filter(|_| answered) })
        }
        /// Direct and LAN have their own choices. Hiding the address leaves the choice of Direct intact.
        pub fn network_choice_names() -> Vec<String> {
            ["net_on", "net_hub", "net_off", DIRECT, LAN, "fs_pq", "p2p_helpers_only"].into_iter().map(String::from).collect()
        }
        /// The check for a restored installation needs no device key when
        /// the backup has no old device name or no previous direct node.
        pub fn network_check_node(device: &str, node: &str) -> bool {
            crate::text::units::length(device) == 32 && !node.is_empty()
        }
        pub fn network_install_names() -> Vec<String> {
            ["hub_device", "hub_device_was", "p2p_id", "p2p_card", "p2p_told"].into_iter().map(String::from).collect()
        }
        pub fn network_local(paired: bool, own: bool) -> bool {
            !paired || own
        }
        pub fn network_choices(kept: Vec<Kept>, home: &str, hardware: NetworkHardware) -> NetworkChoices {
            let get = |key: &str| kept.iter().find(|x| x.name == key).map(|x| x.value.as_str()).unwrap_or_default();
            let own = crate::text::units::trim(get("net_hub"));
            let hub = if own.is_empty() || former_hub(own) { home } else { own };
            let off = off(get("net_off"));
            let direct_chosen = !(hardware.tunnel || hardware.vpn)
                && match get(DIRECT) {
                    "on" => true,
                    "off" => false,
                    _ => hardware.direct_default,
                };
            let direct = direct_chosen && hardware.direct;
            let lan = hardware.lan && get(LAN) == "on";
            NetworkChoices {
                direct_chosen,
                contacts: direct || lan,
                on: get("net_on") != "off",
                hub: hub.into(),
                off,
                direct,
                lan,
                pq: get("fs_pq") != "off",
                helpers_only: get("p2p_helpers_only") == "on",
            }
        }
        /// The settings can change while the system opens its stores. Never create a
        /// Direct node unless selected both before and after that wait. Keep the off
        /// list tied to the routes actually attached, even if choices change again.
        pub fn network_startup(wanted: bool, made: Option<bool>, lan: bool, choices: NetworkChoices) -> NetworkStartup {
            let direct = made.unwrap_or(wanted && choices.direct);
            let mut off = choices.off;
            if !direct {
                off.push(direct::ID.into());
            }
            if lan && !choices.lan {
                off.push("lan".into());
            }
            NetworkStartup { direct, contacts: wanted || choices.lan, off }
        }
        pub fn former_hub(url: &str) -> bool {
            let Some((scheme, rest)) = crate::text::units::trim(url).split_once("://") else { return false };
            let (authority, path) = rest.split_once('#').map_or(rest, |(head, _)| head).split_once('/').unwrap_or_default();
            let host = authority.rsplit('@').next().unwrap_or_default().to_ascii_lowercase();
            scheme.eq_ignore_ascii_case("wss") && path == "hub" && !host.contains([':', '?'])
                && host != "deepspaceshipping.co" && is_home(&format!("wss://{host}/hub"))
        }
        pub fn network_online(mode: &str, away: bool) -> bool {
            !away && matches!(mode, "online" | "busy")
        }
        pub fn network_call_direct(chosen: bool, helpers_only: bool, friend: bool) -> bool {
            chosen && !helpers_only && friend
        }
        pub fn network_post_quantum(kept: &str) -> bool {
            kept != "off"
        }
        /// A phone number the data text route can reach.
        pub fn is_sms_number(address: &str) -> bool {
            let s = crate::text::units::trim(address);
            let s = s.strip_prefix('+').unwrap_or(s);
            s.bytes().all(|b| b.is_ascii_digit() || b" ().-".contains(&b)) && s.bytes().filter(u8::is_ascii_digit).count() >= 7
        }
        pub fn network_preference(choice: NetworkPreference, on: bool) -> Kept {
            let name = match choice {
                NetworkPreference::Enabled => "net_on",
                NetworkPreference::HelpersOnly => "p2p_helpers_only",
                NetworkPreference::PostQuantum => "fs_pq",
            };
            flag(name, on)
        }
        /// The names requested by open views outlive a switchboard. Replay the
        /// same snapshot on a new board, even if the request preceded sign-in.
        pub fn network_want(held: Vec<String>, who: &str, yes: bool) -> Option<Vec<String>> {
            let mut held = held;
            membership(&mut held, who, yes).then_some(held)
        }
        /// Keep the phone's order, even when the people store was loaded later.
        pub fn network_friends(peers: Vec<String>, friends: Vec<&str>) -> Vec<String> {
            let friends: BTreeSet<_> = friends.into_iter().collect();
            peers.into_iter().filter(|id| friends.contains(id.as_str())).collect()
        }
        pub fn network_siblings(devices: Vec<NetDevice>, locked: bool) -> NetworkSiblings {
            let pq = devices.iter().any(|d| d.wants_pq);
            let keys = (!locked).then(|| {
                let mut rows = Vec::with_capacity(devices.len());
                let mut at = std::collections::BTreeMap::new();
                for d in devices {
                    let pos = *at.entry(d.device.clone()).or_insert(rows.len());
                    if pos == rows.len() { rows.push(d); } else { rows[pos] = d; }
                }
                rows
            });
            NetworkSiblings { pq, keys }
        }
        pub fn network_own_room(room: Option<&str>) -> Option<OwnHow> {
            match room? {
                "live" => Some(OwnHow::Live),
                "kept" => Some(OwnHow::Kept),
                _ => None,
            }
        }
        /// Report the trimmed place to the platform first. If it cannot make a
        /// link, the only valid change is to remove the board altogether.
        pub fn network_radio_place(place: &str) -> NetworkRadio {
            let place = crate::text::units::trim(place);
            NetworkRadio {
                choice: Kept { name: "lora_host".into(), value: place.into() },
                needs_link: !place.is_empty(),
            }
        }
        /// Direct and LAN are tracked in the live set, never in the shared
        /// switch named net_off, even when turned off before routes exist.
        pub fn network_set_route(id: &str, on: bool, disabled: Vec<String>) -> NetworkSwitch {
            let mut disabled = disabled;
            membership(&mut disabled, id, !on);
            let (target, choice) = match id {
                direct::ID => (NetworkTarget::Direct, flag(DIRECT, on)),
                "lan" => (NetworkTarget::Lan, flag(LAN, on)),
                _ => (NetworkTarget::Carrier, Kept { name: "net_off".into(), value: off(&disabled.join(",")).join(",") }),
            };
            NetworkSwitch { target, choice, disabled }
        }
        /// A granted circle hop takes priority, including over a relay here.
        /// A failure on that path must never dial the named node instead.
        pub fn network_hosted_path(relay: Option<&str>, here: Option<&str>, circle: bool) -> HostedPath {
            if relay.is_none() { HostedPath::Invalid }
            else if circle { HostedPath::Circle }
            else if relay == here { HostedPath::Local }
            else { HostedPath::Direct }
        }
        /// Never fall back to a stored visitor pass for our own relay.
        pub fn network_pass_source(kept: &str, url: &str, mine: bool) -> RelayPassSource {
            RelayPassSource { local: mine, given: if mine { None } else { network_pass(kept, url) } }
        }
        pub fn network_radio_enable(kept: &str, disabled: bool) -> bool {
            disabled && super::lora::radio_plug(kept, false, false) != super::lora::RadioPlug::Ignore
        }
        pub fn network_pass(kept: &str, url: &str) -> Option<String> {
            let j = Json::read(kept)?;
            (j.get_str("u") == Some(url)).then_some(())?;
            j.get_text("p").filter(|s| !s.is_empty())
        }
        pub fn network_pass_text(url: &str, pass: &str) -> String {
            let pass = crate::text::units::trim(pass);
            if pass.is_empty() {
                return String::new();
            }
            json!({"u":url,"p":pass}).to_string()
        }
    }
    turn {
        /// The phone can open the routes before either address book has started.
        /// A failed read keeps the last good list from that source for this account.
        pub fn network_contacts(core: &mut Core, names: Option<&str>, numbers: Option<Vec<NumberPeer>>) -> Vec<String> {
            if let Some(names) = names.filter(|s| Json::read(s).is_some_and(|j| j.list().is_some())) {
                let held = crate::people::friend::read_list(names);
                core.net.start.names = Some(
                    held.into_iter().filter(|f| f.is(crate::people::friend::YES) && crate::people::is_key_of(&f.key, &f.id)).map(|f| f.id).collect(),
                );
            }
            if let Some(numbers) = numbers {
                core.net.start.numbers = Some(
                    numbers.into_iter().filter(|s| s.state == "on" && s.friend == "yes").filter_map(|s| s.id.filter(|id| is_hex(id, 32))).collect(),
                );
            }
            direct::keys(core);
            core.net.board.keys.keys().map(|k| hex(k)).filter(|id| friend(core, id)).collect()
        }

        /// A saved node id without its local key marks a restore. None for a store that could not be read.
        pub fn network_device(core: &mut Core, node_key: Option<&str>) -> DeviceName {
            let device = core.kept("hub_device");
            let node = core.kept("p2p_id");
            let fresh = if !is_hex(device, 32) || (!node.is_empty() && node_key == Some("")) {
                hex(&random::<16>())
            } else { String::new() };
            let install = crate::start::installation(device, core.kept("hub_device_was"), node,
                node_key.map(|key| !key.is_empty()), &fresh, core.now);
            for change in install.changes { core.keep(&change.name, change.value); }
            DeviceName {
                device: install.device, at: install.replaced.as_ref().map_or(0, |was| was.at),
                replaced: install.replaced.map(|was| was.device),
            }
        }
        /// Routes to run, in order, after the keys are available.
        pub fn network_plan(core: &mut Core, setup: NetworkPlanInput) -> RoutePlan {
            let NetworkPlanInput { on, hosting, direct, wants, routes, disabled, peers, watch } = setup;
            let all = on && !peers.is_empty();
            let hub = !wants.is_empty() || core.net.start.pair.is_some();
            let active = routes.iter().map(|id| {
                !disabled.contains(id) && (all || id == board::RELAY && hub || id == direct::ID && hosting && on) && (id != direct::ID || direct)
            }).collect();
            let watch = if all { peers.into_iter().chain(watch).collect() } else { vec![] };
            RoutePlan { active, watch }
        }
        /// The file of recently used routes, outside backups.
        pub fn routes_read(core: &mut Core, text: Option<&str>) {
            // A read error still allows later changes to be kept, but a late
            // read after a wipe must neither repopulate nor restart the file.
            let me = hex(&core.net.board.me());
            let rows = core.net.start.history.read(text, &me, core.now);
            core.net.board.used_before(rows.into_iter().filter_map(|r| Some((digits(&r.who)?, r))).collect());
        }
        pub fn routes_wipe(core: &mut Core) {
            core.net.start.history = History::Wiped;
            core.not_later(USED);
            core.net.board.forget_used();
            running::net_write(core, vec![Kept { name: super::ledger::ROUTE_FILE.into(), value: String::new() }]);
        }
        /// Makes a short-lived room for a pairing code. The link is shown only after joining.
        pub fn pair_room_open(core: &mut Core, number: u32) {
            if core.net.start.pair.is_some() {
                return running::pair_result(core, number, None);
            }
            let secret = Zeroizing::new(random::<32>());
            let room = hex(&derive(secret.as_ref(), "gmpair room")[..16]);
            let key = derive(secret.as_ref(), "gmpair key");
            let token = Zeroizing::new(hex(&derive(secret.as_ref(), "gmpair token")));
            let url = Zeroizing::new(format!("https://uplinkmessenger.com/pair/#{}", hex(secret.as_ref())));
            core.net.start.pair =
                Some(Pair { number, room, token, key, url, joined: false, until: core.now + 10 * SECOND, link: None, last: None, said: false });
            running::network_apply(core);
            join(core);
        }
        pub fn pair_room_show(core: &mut Core, number: u32, url: &str) {
            let Some(p) = core.net.start.pair.as_mut().filter(|p| p.number == number) else { return };
            if p.said && p.last.as_deref() == Some(url) {
                return;
            }
            p.last = Some(url.into());
            p.said = false;
            code(core);
        }
        pub fn pair_room_done(core: &mut Core, number: u32) {
            if let Some(p) = core.net.start.pair.as_mut().filter(|p| p.number == number) {
                p.last = None;
                core.not_later(AGAIN);
                say(core, json!({"t":"paired"}));
            }
        }
        pub fn pair_room_close(core: &mut Core, number: u32) {
            if core.net.start.pair.as_ref().is_some_and(|p| p.number == number) {
                leave(core);
            }
        }
        /// Follows the relays of circles while the map is visible.
        pub fn circle_places_follow(core: &mut Core, on: bool) {
            core.net.start.looking = on;
            if on {
                places(core);
            } else {
                core.not_later(PLACES);
            }
        }
        pub fn circle_places_refresh(core: &mut Core) {
            places(core);
        }
    }
    watch {
        pub fn circle_places(core: &Core) -> Vec<CirclePlace> {
            core.net.start.places.clone()
        }
    }
}

#[derive(Default)]
pub struct Start {
    pub(super) loads: Vec<super::adapter::NetworkLoad>,
    names: Option<BTreeSet<String>>,
    numbers: Option<BTreeSet<String>>,
    history: History,
    pair: Option<Pair>,
    places: Vec<CirclePlace>,
    looking: bool,
    asking: usize,
    round: u32,
}
pub fn friend(core: &Core, id: &str) -> bool {
    let named = if core.people.ready {
        core.people.friend(id).is_some_and(|p| crate::people::is_key_of(&p.key, id))
    } else {
        core.net.start.names.as_ref().is_some_and(|ids| ids.contains(id))
    };
    named
        || if core.friends.knows_people() {
            core.friends.knows_friend(id)
        } else {
            core.net.start.numbers.as_ref().is_some_and(|ids| ids.contains(id))
        }
}

pub fn contacts_known(core: &Core) -> bool {
    (core.people.ready || core.net.start.names.is_some()) && (core.friends.knows_people() || core.net.start.numbers.is_some())
}

fn flag(name: &str, on: bool) -> Kept {
    Kept { name: name.into(), value: if on { "on" } else { "off" }.into() }
}

fn membership(held: &mut Vec<String>, id: &str, yes: bool) -> bool {
    match (yes, held.iter().position(|s| s == id)) {
        (true, None) => held.push(id.into()),
        (false, Some(index)) => {
            held.remove(index);
        }
        _ => return false,
    }
    true
}

fn off(text: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    text.split(',').filter(|s| !matches!(*s, "" | "p2p" | "lan") && seen.insert(*s)).map(String::from).collect()
}
#[derive(Default, Copy, Clone, Eq, PartialEq)]
enum History {
    #[default]
    Waiting,
    Active,
    Wiped,
}

impl History {
    fn read(&mut self, text: Option<&str>, me: &str, now: i64) -> Vec<RouteUsed> {
        if *self == History::Wiped {
            return vec![];
        }
        *self = History::Active;
        text.map(|it| used_in(it, me, now)).unwrap_or_default()
    }
}

fn used_in(text: &str, me: &str, now: i64) -> Vec<RouteUsed> {
    let Some(j) = Json::read(text).filter(|j| j.get("v").is_some_and(Json::is_one) && j.get_str("me") == Some(me)) else { return vec![] };
    let one = |via: &Json, at: &Json| {
        let route = via.str().filter(|s| !s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
        if let (Some(via), Some(at)) = (route, at.int().filter(|t| *t > 0)) { (via.to_string(), at) } else { (String::new(), 0) }
    };
    let mut rows = Vec::new();
    for (id, row) in j.get("u").into_iter().flat_map(Json::members) {
        let Some([s, t, c, u]) = row.list().filter(|_| is_hex(id, 32)) else { continue };
        let (sent_by, sent_at) = one(s, t);
        let (came_by, came_at) = one(c, u);
        let last = sent_at.max(came_at);
        if last > 0 && last >= now - 7 * DAY && last <= now + DAY {
            rows.push(RouteUsed { who: id.clone(), sent_by, sent_at, came_by, came_at });
        }
    }
    rows.sort_by_key(|r| r.sent_at.max(r.came_at));
    rows.drain(..rows.len().saturating_sub(200));
    rows
}
pub fn changed(core: &mut Core) {
    if core.net.start.history == History::Active && !core.is_later(USED) && core.net.board.used(false).is_some() {
        core.later(USED, 8 * SECOND, flush);
    }
}
pub fn save(core: &mut Core) {
    if core.net.start.history != History::Active || !core.is_later(USED) && core.net.board.used(false).is_none() {
        return;
    }
    core.not_later(USED);
    flush(core);
}
fn flush(core: &mut Core) {
    if core.net.start.history != History::Active {
        return;
    }
    let Some(rows) = core.net.board.used(true) else { return };
    let mut used = Vec::new();
    for r in rows.used {
        if r.sent_at.max(r.came_at) <= core.now - 7 * DAY {
            continue;
        }
        let (s, c) = (r.sent_at > 0, r.came_at > 0);
        used.push((r.who, json!([s.then_some(r.sent_by), s.then_some(r.sent_at), c.then_some(r.came_by), c.then_some(r.came_at)])));
    }
    let value = json!({"v":1,"me":hex(&core.net.board.me()),"u":Map(used)}).to_string();
    running::net_write(core, vec![Kept { name: super::ledger::ROUTE_FILE.into(), value }]);
}

struct Pair {
    number: u32,
    room: String,
    token: Zeroizing<String>,
    key: Zeroizing<Vec<u8>>,
    url: Zeroizing<String>,
    joined: bool,
    until: i64,
    link: Option<u32>,
    last: Option<String>,
    said: bool,
}
fn join(core: &mut Core) {
    let link = core.net.board.route(board::RELAY).and_then(|r| r.link);
    let Some(p) = core.net.start.pair.as_mut() else { return };
    if p.joined {
        return;
    }
    if p.until <= core.now {
        let number = p.number;
        leave(core);
        return running::pair_result(core, number, None);
    }
    if let Some(link) = link
        && p.link != Some(link)
    {
        p.link = Some(link);
        let room = p.room.clone();
        let token = p.token.clone();
        links::link_join(core, link, links::LinkJoin { room: &room, token: &token, ro: None, circle: None, recover: false, own: false });
    }
    core.later(PAIR, 500, join);
}
pub fn pair_news(core: &mut Core, link: u32, room: &str, news: &News) {
    let Some(p) = core.net.start.pair.as_mut().filter(|p| p.room == room && p.link == Some(link)) else { return };
    let number = p.number;
    let fresh = matches!(news, News::Joined(_)) && !p.joined;
    let came = matches!(news, News::Came(_)) || matches!(news,News::Joined(who) if !who.is_empty());
    if came {
        p.said = false;
    }
    if fresh {
        p.joined = true;
        let mut url = p.url.to_string();
        if let Some(host) = direct::hub(core).and_then(|hub| for_links(&hub.url)) {
            url.push('@');
            url.push_str(&host);
        }
        core.not_later(PAIR);
        core.later(AGAIN, 6 * SECOND, again);
        running::pair_result(core, number, Some(&url));
    } else if came {
        running::pair_came(core, number);
    } else if matches!(news, News::Refused(_) | News::Unanswered) && !p.joined {
        p.link = None;
    }
}
fn say(core: &mut Core, j: Json) -> bool {
    let Some(p) = core.net.start.pair.as_ref().filter(|p| p.joined) else {
        return false;
    };
    let Some(link) = p.link else {
        return false;
    };
    let packet = seal(&p.key, crate::crypto::BOUND, j.to_string().as_bytes());
    links::link_room_send(core, link, &p.room.clone(), &packet, links::RoomHow::Now, None)
}
fn code(core: &mut Core) {
    if let Some(url) = core.net.start.pair.as_ref().and_then(|p| p.last.clone())
        && say(core, json!({"t":"qr","url":url}))
        && let Some(p) = core.net.start.pair.as_mut()
    {
        p.said = true;
    }
}
fn again(core: &mut Core) {
    code(core);
    if core.net.start.pair.is_some() {
        core.later(AGAIN, 6 * SECOND, again);
    }
}
fn leave(core: &mut Core) {
    core.not_later(PAIR);
    core.not_later(AGAIN);
    if let Some(p) = core.net.start.pair.take() {
        if let Some(link) = p.link {
            links::link_leave(core, link, &p.room);
        }
        running::network_apply(core);
    }
}
pub fn reset(core: &mut Core) {
    // A page can have asked for a room while the board was starting. Let it
    // stop waiting, or withdraw a link issued by the previous account.
    if let Some(number) = core.net.start.pair.as_ref().map(|room| room.number) {
        leave(core);
        running::pair_result(core, number, None);
    }
    core.none_later("routes:");
    let round = core.net.start.round.wrapping_add(1);
    core.net.start = Start { round, ..Start::default() };
}

fn places(core: &mut Core) {
    let s = &mut core.net.start;
    if s.asking > 0 {
        return;
    }
    s.round = s.round.wrapping_add(1);
    let round = s.round;
    s.asking = 1;
    if s.looking {
        core.later(PLACES, circle_map_interval(), places);
    }
    super::outside::circles(core, move |core, list| {
        if core.net.start.round != round {
            return;
        }
        core.net.start.asking = 0;
        let Some(list) = list else { return };
        let grants = list
            .circles
            .into_iter()
            .flat_map(|circle| circle.relays.into_iter().map(move |r| MapRelayGrant { name: r.name, addr: r.address, circle: circle.name.clone() }))
            .collect();
        let grants = circle_map_grants(grants);
        let seen: BTreeSet<_> = grants.iter().map(|g| g.name.clone()).collect();
        for mut grant in grants {
            core.net.start.asking += 1;
            let addr = std::mem::take(&mut grant.addr);
            visits::check(core, &addr, move |core, answer| {
                let s = &mut core.net.start;
                if s.round != round {
                    return;
                }
                s.asking -= 1;
                let place = match answer.what {
                    Ok(Answer::Relay(r)) => r.place,
                    _ => None,
                };
                let slot = s.places.iter().position(|it| it.name == grant.name);
                let old = slot.map(|i| s.places[i].place.clone());
                if let Some(next) = circle_map_sighting(grant, old, place.is_some(), place, Some(answer.took)) {
                    match slot {
                        Some(i) => s.places[i] = next,
                        None => s.places.push(next),
                    }
                }
            });
        }
        core.net.start.places.retain(|p| seen.contains(&p.name));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::running::tests::Device;
    #[test]
    fn map_keeps_the_first_grant_and_only_reuses_a_place_on_failure() {
        let grant = |circle: &str| MapRelayGrant { name: "relay".into(), addr: "a".into(), circle: circle.into() };
        let grants = circle_map_grants(vec![grant("first"), grant("second")]);
        assert_eq!(grants.len(), 1);
        assert_eq!(grants[0].circle, "first");
        let p = RelayAt { city: "Charlotte".into(), lat: 35.2271, lon: -80.8431 };
        let live = circle_map_sighting(grant("first"), None, true, Some(p), Some(80)).unwrap();
        assert!(live.up);
        assert_eq!(live.ms, Some(80));
        let down = circle_map_sighting(grant("first"), Some(live.place), false, None, None).unwrap();
        assert!(!down.up);
        assert_eq!(down.ms, None);
        assert_eq!(down.place.city, "Charlotte");
        assert!(circle_map_sighting(grant("first"), Some(down.place), true, None, Some(30)).is_none());
        assert_eq!(circle_map_interval(), 60_000);
    }

    #[test]
    fn a_room_without_a_network_ends_on_the_deadline_or_board_reset() {
        use crate::running::QUESTIONS;
        use crate::wire::{In, Take};
        for restarting in [false, true] {
            let mut d = Device::new([]);
            let results = |d: &Device| {
                d.asked
                    .iter()
                    .filter(|q| QUESTIONS[q.question as usize].name == "pair_result")
                    .map(|q| {
                        let input = &mut In::new(&q.given);
                        (u32::take(input).unwrap(), <Option<String> as Take>::take(input).unwrap())
                    })
                    .collect::<Vec<_>>()
            };
            d.turn(|c| pair_room_open(c, 42));
            d.wait(SECOND, |_| {});
            assert!(results(&d).is_empty());
            if restarting {
                d.turn(reset);
            } else {
                d.wait(9 * SECOND - 1, |_| {});
                assert!(results(&d).is_empty());
                d.wait(1, |_| {});
            }
            d.wait(10 * SECOND, |_| {});
            assert_eq!(results(&d), vec![(42, None)]);
            assert!(d.core.net.start.pair.is_none());
        }
    }
    #[test]
    fn a_restore_and_a_store_that_cannot_be_read() {
        let old = "bc".repeat(16);
        let mut d =
            Device::new([("hub_device", old.as_str()), ("p2p_id", "id"), ("p2p_card", "card"), ("p2p_told", "told"), ("p2p_helpers_only", "on")]);
        d.now = 123;
        assert_eq!(d.turn(|c| network_device(c, None)).device, old);
        assert!(d.written.is_empty());
        let new = d.turn(|c| network_device(c, Some("")));
        assert_eq!(new.replaced.as_deref(), Some(old.as_str()));
        assert_ne!(new.device, old);
        assert_eq!(new.at, 123);
        for n in ["p2p_id", "p2p_card", "p2p_told"] {
            assert_eq!(d.kept(n), "");
        }
        assert_eq!(d.kept("p2p_helpers_only"), "on");
    }
    #[test]
    fn friends_before_the_rooms_open() {
        let mut core = Core::default();
        let who = "12".repeat(16);
        let peer = |state: &str| NumberPeer { id: Some(who.clone()), state: state.into(), friend: "yes".into() };
        network_contacts(&mut core, Some("[]"), Some(vec![peer("on")]));
        assert!(friend(&core, &who) && contacts_known(&core));
        network_contacts(&mut core, None, None);
        assert!(friend(&core, &who));
        network_contacts(&mut core, None, Some(vec![peer("none")]));
        assert!(!friend(&core, &who));
    }
    #[test]
    fn startup_uses_the_selected_routes_that_were_present_during_key_loading() {
        let recorded = Json::read(include_str!("../../vectors/net_startup_v1.json")).unwrap();
        for row in recorded.get("startup").unwrap().list().unwrap() {
            let [wanted, now, lan, enabled, made, contacts, off] = row.list().unwrap() else { panic!() };
            let hardware = NetworkHardware { direct_default: now.bool().unwrap(), direct: true, lan: lan.bool().unwrap(), tunnel: false, vpn: false };
            let choices = network_choices(
                vec![
                    Kept { name: "net_off".into(), value: "sms".into() },
                    Kept { name: LAN.into(), value: if enabled.bool().unwrap() { "on" } else { "off" }.into() },
                ],
                "home",
                hardware,
            );
            let plan = network_startup(wanted.bool().unwrap(), None, lan.bool().unwrap(), choices);
            assert_eq!(Some(plan.direct), made.bool());
            assert_eq!(Some(plan.contacts), contacts.bool());
            assert_eq!(Json::from(plan.off), *off);
        }
        let hardware = NetworkHardware { direct_default: true, direct: false, lan: false, tunnel: false, vpn: false };
        let picked = network_choices(vec![], "home", hardware);
        assert!(picked.direct_chosen && !picked.direct && !picked.contacts);
        assert!(!network_local(true, false));
        assert!(network_local(false, false) && network_local(true, true));
    }
    #[test]
    fn route_and_device_snapshots_survive_restarts() {
        let recorded = Json::read(include_str!("../../vectors/net_replay_v1.json")).unwrap();
        let group = |name| recorded.get(name).unwrap().list().unwrap();
        let mut held = Vec::new();
        for step in group("demands") {
            let [who, yes, after] = step.list().unwrap() else { panic!() };
            let update = network_want(held.clone(), who.str().unwrap(), yes.bool().unwrap());
            assert_eq!(update.is_some(), Json::from(held.clone()) != *after);
            held = update.unwrap_or(held);
            assert_eq!(Json::from(held.clone()), *after);
        }
        for step in group("routes") {
            let [id, on, after] = step.list().unwrap() else { panic!() };
            let plan = network_set_route(id.str().unwrap(), on.bool().unwrap(), vec!["lan".into(), "hub".into(), "p2p".into()]);
            if plan.target == NetworkTarget::Carrier {
                assert_eq!(plan.choice.value, off(&plan.disabled.join(",")).join(","));
            }
            assert_eq!(Json::from(plan.disabled), *after);
        }
        for step in group("among") {
            let [peers, friends, after] = step.list().unwrap() else { panic!() };
            let peers = peers.list().unwrap().iter().map(|s| s.str().unwrap().to_owned()).collect();
            let friends = friends.list().unwrap().iter().map(|s| s.str().unwrap()).collect();
            assert_eq!(Json::from(network_friends(peers, friends)), *after);
        }
        for step in group("account") {
            let [count, locked, pq, keys] = step.list().unwrap() else { panic!() };
            let devices = [("d", 10, false), ("e", 12, true), ("d", 18, false)]
                .into_iter()
                .take(count.int().unwrap() as usize)
                .map(|(device, made, wants_pq)| NetDevice { device: device.into(), made, wants_pq })
                .collect();
            let snapshot = network_siblings(devices, locked.bool().unwrap());
            assert_eq!(Some(snapshot.pq), pq.bool());
            let seen = snapshot.keys.map(|all| Map(all.into_iter().map(|d| (d.device, d.made.into())).collect()));
            assert_eq!(Json::from(seen), *keys);
        }
        for step in group("rooms") {
            let [room, how] = step.list().unwrap() else { panic!() };
            assert_eq!(network_own_room(room.str()).map(|it| it as i64), how.int());
        }
        for step in group("boards") {
            let [where_, made, value] = step.list().unwrap() else { panic!() };
            let radio = network_radio_place(where_.str().unwrap());
            let kept = (!radio.needs_link || made.bool().unwrap()).then_some(radio.choice.value);
            assert_eq!(kept.as_deref(), value.str());
        }
    }
    #[test]
    fn only_the_relay_with_no_peers() {
        let mut core = Core::default();
        let wants = network_want(vec![], "test", true).unwrap();
        let plan = network_plan(
            &mut core,
            NetworkPlanInput {
                on: false,
                hosting: false,
                direct: true,
                wants,
                routes: vec!["hub".into(), "p2p".into()],
                disabled: vec![],
                peers: vec![],
                watch: vec![],
            },
        );
        assert_eq!(plan.active, [true, false]);
        let kept = vec![Kept { name: "net_off".into(), value: "p2p,sms,lan".into() }, Kept { name: "net_direct".into(), value: "on".into() }];
        let hardware = |tunnel| NetworkHardware { direct_default: true, direct: true, lan: false, tunnel, vpn: false };
        let hidden = network_choices(kept.clone(), "home", hardware(true));
        assert_eq!(hidden.off, ["sms"]);
        assert!(!hidden.direct && network_choices(kept, "home", hardware(false)).direct);
    }
    #[test]
    fn hosted_order_and_device_reads_follow_the_released_startup() {
        let recorded: serde_json::Value = serde_json::from_str(include_str!("../../vectors/net_install_dart_v1.json")).unwrap();
        for (i, relay) in [None, Some("remote"), Some("local")].into_iter().enumerate() {
            for (j, hop) in [None, Some("other"), Some("requested")].into_iter().enumerate() {
                let path = network_hosted_path(relay, Some("local"), hop == Some("requested"));
                assert_eq!(recorded["path"][3 * i + j], format!("{path:?}").to_lowercase());
            }
        }
        for (i, n) in [0, 31, 32, 33].into_iter().enumerate() {
            for (j, node) in ["", "known"].into_iter().enumerate() {
                assert_eq!(recorded["read"][2 * i + j], network_check_node(&"a".repeat(n), node));
            }
        }
        let visitor = network_pass_text("foreign", "given");
        for i in 0..4 {
            let answer = network_pass_source(&visitor, if i & 1 != 0 { "foreign" } else { "another" }, i & 2 != 0);
            if answer.local {
                assert!(answer.given.is_none());
            }
            let pass = if answer.local { Some("here") } else { answer.given.as_deref() };
            assert_eq!(recorded["pass"][i], serde_json::json!(pass));
        }
        for (i, place) in ["", "usb", "away"].into_iter().enumerate() {
            assert_eq!(recorded["radio"][2 * i], network_radio_enable(place, false));
            assert_eq!(recorded["radio"][2 * i + 1], network_radio_enable(place, true));
        }
    }
    #[test]
    fn a_failed_read_allows_future_history_but_a_wipe_is_final() {
        let recorded = Json::read(include_str!("../../vectors/net_history_dart_v1.json")).unwrap();
        let saved = recorded.get("saved").unwrap();
        let owner = saved.get_str("me").unwrap();
        let mut history = History::default();
        let missing = history.read(None, owner, 900000000);
        assert_eq!(Some(missing.is_empty()), recorded.get("missing").and_then(Json::bool));
        assert!(history == History::Active);
        let text = saved.to_string();
        assert_eq!(history.read(Some(&text), owner, 900000000).len(), 1);
        history = History::Wiped;
        assert!(history.read(Some(&text), owner, 900000000).is_empty());
        assert!(history == History::Wiped);
        assert_eq!(recorded.get_str("after"), Some(""));
    }

    // v0.16.6 Net.hubUrl, SmsCarrier.isNumber, Net._keepJoinPass and RoutesKept.read.
    fn saved() -> serde_json::Value {
        serde_json::from_str(include_str!("../../vectors/network_choices_0166.json")).unwrap()
    }

    #[test]
    fn released_hub_addresses() {
        for row in saved()["trim"].as_array().unwrap() {
            let gap = row[0].as_str().unwrap();
            let hardware = NetworkHardware { direct_default: false, direct: false, lan: false, tunnel: false, vpn: false };
            let choice = Kept { name: "net_hub".into(), value: format!("{gap}wss://relay.example/hub{gap}") };
            assert_eq!(network_choices(vec![choice], "home", hardware).hub, row[1]);
        }
    }

    #[test]
    fn released_text_recipients() {
        for row in saved()["trim"].as_array().unwrap() {
            let gap = row[0].as_str().unwrap();
            assert_eq!(is_sms_number(&format!("{gap}+44 123 4567{gap}")), row[2].as_bool().unwrap());
        }
    }

    #[test]
    fn released_visitor_preferences() {
        for row in saved()["trim"].as_array().unwrap() {
            let gap = row[0].as_str().unwrap();
            assert_eq!(network_pass_text("r", &format!("{gap}two words{gap}")), row[3]);
            assert_eq!(network_pass_text("r", gap), row[4]);
        }
    }

    #[test]
    fn released_recent_routes() {
        for row in saved()["history"].as_array().unwrap() {
            assert_eq!(used_in(row[0].as_str().unwrap(), "m", 1_700_000_000_001).len() as u64, row[1].as_u64().unwrap());
        }
    }

    #[test]
    fn released_whole_store_counter() {
        for row in saved()["marks"].as_array().unwrap() {
            let mark = crate::net::adapter::network_seen_mark("fs_seen", 16 * 1024 + 1, row[0].as_str().unwrap()).unwrap();
            assert_eq!(mark.value, row[1]);
        }
    }

    #[test]
    fn the_last_route_belongs_to_this_account_for_a_week() {
        let id = "12".repeat(16);
        let j = json!({"me":"me","v":1,"u":Map(vec![(id.clone(),json!(["hub",DAY,"p2p",2*DAY]))])}).to_string();
        assert!(used_in(&j, "other", 3 * DAY).is_empty());
        assert!(used_in(&j, "me", 10 * DAY).is_empty());
        assert_eq!(used_in(&j, "me", 9 * DAY)[0].who, id);
        assert!(is_sms_number("+1 (415) 555-1212"));
        assert!(!is_sms_number("a1234567"));
    }
}
