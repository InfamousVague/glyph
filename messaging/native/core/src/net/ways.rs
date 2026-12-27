//! How a connection leaves this device. HTTP clients and the relay use the same choice, including
//! while Tor or the hop is still opening.
use crate::json::Json;
use crate::running::Core;
use crate::time::SECOND;
use crate::{calls, names, wire};
use std::net::IpAddr;

const TOR_POLL: &str = "tunnel: read Tor progress";
const PROXY_TIME: i64 = 120 * SECOND;
const WAY: &str = "net_tunnel";
const HOP: &str = "net_hop";
const HOPS: &str = "net_hops";
const ONIONS: &str = "net_onions";

names! {
    pub enum TunnelWay {
        Off,
        Hop,
        Tor,
    }
    pub enum WayOut {
        Direct,
        Hop,
        Tor,
        Vpn,
        HopClosed,
        TorClosed,
        TlsOnly,
    }
    pub enum HopFailure {
        Forbidden,
        Refused,
        TimedOut,
        Unreached,
    }
    pub enum TunnelNo {
        Address,
        SameRelay,
        NoHop,
        NoRoute,
        NoTor,
    }
    pub enum RewardFailure {
        Missing,
        Status,
        Refused,
    }
    pub enum RouteMarkState {
        Off,
        Ready,
        Coming,
        Trouble,
        Waiting,
    }
}

wire! {
    pub struct TunnelTiming {
        pub startup: i64,
        pub hop_connect: i64,
        pub hop_request: i64,
        pub direct: i64,
        pub dial: i64,
        pub handshake: i64,
        pub drain: i64,
        pub proxy: i64,
        pub loopback: i64,
    }
    pub struct TunnelKeys {
        pub way: String,
        pub hop: String,
        pub hops: String,
        pub onions: String,
        pub hub: String,
    }
    pub struct TunnelOpening {
        pub way: TunnelWay,
        pub enabled: bool,
        pub tor: bool,
        pub hop: Option<HopChoice>,
    }
    pub struct HopReply {
        pub code: u32,
        pub failure: HopFailure,
    }
    pub struct TunnelProgress {
        pub state: String,
        pub progress: i64,
        pub ready: bool,
        pub failed: bool,
        pub poll: bool,
    }
    pub struct OnionName {
        pub host: String,
        pub address: String,
    }
    pub struct TunnelChoices {
        pub way: TunnelWay,
        pub hop: String,
        pub two_hops: bool,
        pub onions: Vec<OnionName>,
    }
    /// The exits that are open on the device. Ports and passwords stay there.
    pub struct Exits<'a> {
        pub way: TunnelWay,
        pub relay: &'a str,
        pub hop: &'a str,
        pub destinations: Vec<&'a str>,
        pub onions: Vec<OnionName>,
        pub open: bool,
        pub vpn: bool,
    }
    pub struct DialPlan {
        pub way: WayOut,
        pub secure: bool,
        pub host: String,
        pub port: u32,
        pub isolation: Option<String>,
        pub within: i64,
        pub proxy_within: i64,
        pub carries: bool,
    }
    pub struct HopChoice {
        pub address: String,
        pub plain: bool,
        pub no: Option<TunnelNo>,
    }
    pub struct RouteStatus<'a> {
        pub id: &'a str,
        pub off: bool,
        pub up: bool,
        pub connecting: bool,
        pub failed: bool,
    }
    pub struct RecentGroup {
        pub gone: bool,
        pub members: Vec<String>,
    }
    pub struct RecentRoute {
        pub group: bool,
        pub index: u32,
        pub last: String,
        pub at: i64,
    }
    pub struct RecentRoutes {
        pub rows: Vec<RecentRoute>,
        pub more: bool,
    }
    pub struct RewardClaim {
        pub body: Vec<u8>,
        pub time: i64,
        pub words: Vec<u8>,
    }
    pub struct RewardRules {
        pub daily: i64,
        pub per_step: i64,
        pub step: i64,
        pub most: i64,
        pub up: f64,
        pub every: i64,
        pub proofs: bool,
        pub quorum: Option<i64>,
    }
    pub struct RewardedRelay {
        pub relay: String,
        pub host: String,
        pub linked: bool,
        pub probes: i64,
        pub up: i64,
        pub bytes: i64,
        pub paid: i64,
        pub last: i64,
        pub seen: Option<i64>,
        pub uptime: Option<f64>,
    }
    pub struct RewardList {
        pub rules: RewardRules,
        pub relays: Vec<RewardedRelay>,
        pub relay: String,
        pub host: String,
        pub failed: Option<RewardFailure>,
        pub problem: Option<String>,
    }
    pub struct RouteSummary {
        pub id: String,
        pub state: RouteMarkState,
    }
}

#[derive(Default)]
pub struct Ways {
    pub(super) tor_due: bool,
    tunnel: bool,
    vpn: bool,
}

pub(crate) fn hidden(core: &Core) -> bool {
    core.net.ways.tunnel || core.net.ways.vpn
}

mod carrier_policy;
pub use carrier_policy::{RewardService, SmsPacketProblem};

calls! {
    now {
        /// Newest conversations first, with a group placed by the last of its members to send or hear.
        pub fn recent_routes(used: Vec<super::board::RouteUsed>, groups: Vec<RecentGroup>) -> RecentRoutes {
            let mut rows = Vec::new();
            let mut times = std::collections::HashMap::new();
            for (i, r) in used.into_iter().enumerate() {
                let came = !r.came_by.is_empty() && (r.sent_by.is_empty() || r.came_at > r.sent_at);
                let (last, at) = if came { (r.came_by, r.came_at) } else { (r.sent_by, r.sent_at) };
                times.insert(r.who, at);
                rows.push(RecentRoute { group: false, index: i as u32, last, at });
            }
            for (i, g) in groups.into_iter().enumerate() {
                if g.gone {
                    continue;
                }
                let Some(&at) = g.members.iter().filter_map(|m| times.get(m)).max() else { continue };
                rows.push(RecentRoute { group: true, index: i as u32, last: String::new(), at });
            }
            rows.sort_by_key(|r| std::cmp::Reverse(r.at));
            let more = rows.len() > 20;
            rows.truncate(20);
            RecentRoutes { rows, more }
        }
        pub fn sms_text_route() -> super::board::RouteIs<'static> {
            carrier_policy::SMS
        }
        pub fn sms_text_reaches(up: bool, address: Option<&str>) -> bool {
            up && address.is_some_and(super::start::is_sms_number)
        }
        /// The bridge sends one packet at a time. The switchboard partitions larger messages.
        pub fn sms_packet_problem(address: Option<&str>, bytes: u32) -> Option<SmsPacketProblem> {
            if !address.is_some_and(super::start::is_sms_number) { return Some(SmsPacketProblem::NoNumber); }
            (bytes > carrier_policy::SMS.max_packet).then_some(SmsPacketProblem::TooLong)
        }
        /// Browser requests use the page's allowed host. Native clients use the backend.
        pub fn reward_service(browser: bool, site: &str, backend: &str) -> RewardService {
            carrier_policy::service(browser, site, backend)
        }
        pub fn reward_defaults() -> RewardRules {
            carrier_policy::rules(&Json::Null)
        }
        pub fn reward_claim_path(base: &str) -> String {
            format!("{base}/claim")
        }
        pub fn reward_headers(key: &[u8], time: i64, signature: &[u8]) -> Vec<crate::money::outside::WebHeader> {
            carrier_policy::headers(key, time, signature)
        }
        /// The bytes a hosting claim is sent and authenticated with.
        pub fn reward_claim(hub: &str, path: &str, now: i64, last: i64) -> RewardClaim {
            let body = crate::json!({"hub":hub.trim()}).to_string().into_bytes();
            let time = now.max(last.saturating_add(1));
            let sha = crate::files::hex(&crate::crypto::sha256(&body));
            let words = crate::relays::request::words_to_sign("files", carrier_policy::POST, path, time, &sha);
            RewardClaim { body, time, words }
        }
        pub fn reward_list(status: u32, body: &[u8]) -> RewardList {
            let result = std::str::from_utf8(body).ok().and_then(Json::read).unwrap_or(Json::Null);
            let problem = result.get_str("err").map(str::to_owned);
            let failed = if result.map().is_none() && (status == 404 || status < 300) {
                Some(RewardFailure::Missing)
            } else if status >= 300 && problem.is_some() {
                Some(RewardFailure::Refused)
            } else if result.map().is_none() || status >= 300 {
                Some(RewardFailure::Status)
            } else {
                None
            };
            let rules = carrier_policy::rules(result.get("rules").unwrap_or(&Json::Null));
            let relays = result
                .get("relays")
                .and_then(Json::list)
                .unwrap_or_default()
                .iter()
                .filter_map(|row| {
                    let n = |key| row.get(key).and_then(Json::whole).unwrap_or(0);
                    let probes = n("probes");
                    let up = n("up");
                    Some(RewardedRelay {
                        relay: row.get_str("relay")?.into(),
                        host: row.get_str("host")?.into(),
                        linked: row.get("linked") == Some(&Json::Bool(true)),
                        probes,
                        up,
                        bytes: n("bytes"),
                        paid: n("paid"),
                        last: n("last"),
                        seen: row.get("seen").and_then(Json::whole),
                        uptime: (probes != 0).then(|| up as f64 / probes as f64),
                    })
                })
                .collect();
            RewardList {
                rules,
                relays,
                relay: result.get_str("relay").unwrap_or_default().into(),
                host: result.get_str("host").unwrap_or_default().into(),
                failed,
                problem,
            }
        }

        pub fn tunnel_timing() -> TunnelTiming {
            TunnelTiming {
                startup: 10 * SECOND, hop_connect: 8 * SECOND, hop_request: 10 * SECOND, direct: 15 * SECOND,
                dial: 10 * SECOND, handshake: 10 * SECOND, drain: 5 * SECOND,
                proxy: PROXY_TIME, loopback: 5 * SECOND,
            }
        }
        pub fn tunnel_keys() -> TunnelKeys {
            TunnelKeys { way: WAY.into(), hop: HOP.into(), hops: HOPS.into(), onions: ONIONS.into(), hub: "net_hub".into() }
        }
        /// The tunnel needs the host of the actual configured hub, even before the network starts.
        pub fn tunnel_relay(kept: &str, home: &str) -> String {
            let own = crate::text::units::trim(kept);
            if own.is_empty() { home.into() } else { own.into() }
        }
        pub fn tunnel_opening(way: TunnelWay, typed: Option<&str>, kept: &str, relay: &str) -> TunnelOpening {
            let hop = (way == TunnelWay::Hop).then(|| tunnel_hop(typed.unwrap_or(kept), relay));
            TunnelOpening { way, enabled: way != TunnelWay::Off, tor: way == TunnelWay::Tor, hop }
        }
        pub fn hop_accept(closed: bool, open: u32) -> bool {
            !closed && open < 64
        }
        /// Only the relay's TLS port is carried. The SOCKS reply is sent once the dial succeeds.
        pub fn hop_port_reply(port: u32) -> u32 {
            if port == 443 { 0 } else { 2 }
        }
        pub fn hop_socket(hop: &str, plain: bool, two: bool, host: &str) -> String {
            let scheme = if plain { "ws" } else { "wss" };
            let to = crate::relays::address::escaped(host);
            let extra = if two { "&hops=2" } else { "" };
            format!("{scheme}://{hop}/hop?to={to}{extra}")
        }
        pub fn hop_refusal(websocket: bool, status: Option<i64>, timeout: bool) -> HopReply {
            match (websocket, status, timeout) {
                (true, Some(403), _) => HopReply { code: 2, failure: HopFailure::Forbidden },
                (true, _, _) => HopReply { code: 4, failure: HopFailure::Refused },
                (_, _, true) => HopReply { code: 4, failure: HopFailure::TimedOut },
                _ => HopReply { code: 4, failure: HopFailure::Unreached },
            }
        }
        pub fn tunnel_ready(way: TunnelWay, open: bool, problem: bool, state: Option<&str>, progress: Option<i64>) -> TunnelProgress {
            let state = state.unwrap_or(if way == TunnelWay::Tor && open { "ready" } else { "off" });
            let progress = progress.unwrap_or(if state == "ready" { 100 } else { 0 });
            let ready = open && match way {
                TunnelWay::Off => false,
                TunnelWay::Hop => !problem,
                TunnelWay::Tor => state == "ready",
            };
            TunnelProgress {
                state: state.into(), progress, ready, failed: state == "failed",
                poll: way == TunnelWay::Tor && !matches!(state, "ready" | "failed"),
            }
        }
        pub fn tunnel_probe(hop: &str) -> String {
            let scheme = if tunnel_hop(hop, "").plain { "http" } else { "https" };
            format!("{scheme}://{hop}/hop")
        }
        pub fn tunnel_probe_accepts(status: i64) -> bool {
            status == 200
        }
        pub fn tunnel_needs_choices(host: &str, read: bool) -> bool {
            !read && !tunnel_local(host)
        }
        pub fn tunnel_secure(scheme: &str) -> bool {
            matches!(scheme, "https" | "wss")
        }
        /// Read the device's choices before a connection can be made.
        pub fn tunnel_choices(way: &str, hop: &str, hops: &str, onions: &str) -> TunnelChoices {
            let way = match way {
                "hop" => TunnelWay::Hop,
                "tor" => TunnelWay::Tor,
                _ => TunnelWay::Off,
            };
            let onions = Json::read(onions)
                .unwrap_or(Json::Null)
                .members()
                .iter()
                .filter_map(|(h, a)| Some(OnionName { host: h.clone(), address: a.str()?.to_owned() }))
                .collect();
            TunnelChoices { way, hop: hop.to_owned(), two_hops: hops == "2", onions }
        }
        pub fn tunnel_local(host: &str) -> bool {
            let name = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
            if name == "localhost" || name.ends_with(".localhost") || name.ends_with(".local") {
                return true;
            }
            match name.parse::<IpAddr>() {
                Ok(IpAddr::V4(ip)) => ip.is_private() || ip.is_link_local() || ip.is_loopback() || matches!(ip.octets(), [100, 64..=127, _, _]),
                Ok(IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unicast_link_local() || ip.is_unique_local(),
                _ => false,
            }
        }
        /// A hop must be different from the relay it dials. Check this before contacting it.
        pub fn tunnel_hop(typed: &str, relay: &str) -> HopChoice {
            let Some((host, port)) = address(typed) else { return HopChoice { address: String::new(), plain: false, no: Some(TunnelNo::Address) } };
            let no = host.eq_ignore_ascii_case(relay).then_some(TunnelNo::SameRelay);
            let plain = tunnel_local(&host);
            let address = match port {
                None | Some(443 | 80) => host,
                Some(p) => format!("{host}:{p}"),
            };
            HopChoice { address, plain, no }
        }
        /// Where the hop says it can take a connection.
        pub fn tunnel_destinations(body: &str) -> Option<Vec<String>> {
            let json = Json::read(body)?;
            if json.get("hop") != Some(&Json::Bool(true)) {
                return None;
            }
            Some(json.get("to")?.list()?.iter().filter_map(|it| Some(it.str()?.to_lowercase())).collect())
        }
        pub fn tunnel_check(way: TunnelWay, tor: bool, relay: &str, destinations: Option<Vec<String>>) -> Option<TunnelNo> {
            match way {
                TunnelWay::Tor if !tor => Some(TunnelNo::NoTor),
                TunnelWay::Hop => match destinations {
                    None => Some(TunnelNo::NoHop),
                    Some(to) if !relay.is_empty() && !to.iter().any(|s| s.eq_ignore_ascii_case(relay)) => Some(TunnelNo::NoRoute),
                    _ => None,
                },
                _ => None,
            }
        }
        pub fn tunnel_port(scheme: &str, port: u32) -> u32 {
            if port != 0 {
                port
            } else if tunnel_secure(scheme) {
                443
            } else {
                80
            }
        }
        pub fn tunnel_onion(host: &str, onions: Vec<OnionName>) -> Option<String> {
            let host = host.to_lowercase();
            onions.into_iter().find(|it| it.host == host).map(|it| it.address)
        }
        pub fn tunnel_dial(exits: Exits, host: &str, scheme: &str, port: u32, direct: i64) -> DialPlan {
            let secure = tunnel_secure(scheme);
            let h = host.to_lowercase();
            let remote = !tunnel_local(&h);
            let tor = remote && exits.way == TunnelWay::Tor;
            let hop = remote
                && exits.way == TunnelWay::Hop
                && address(exits.hop).is_none_or(|(name, _)| name != h)
                && (exits.relay.eq_ignore_ascii_case(&h) || exits.destinations.contains(&h.as_str()));
            let way = if tor {
                if exits.open { WayOut::Tor } else { WayOut::TorClosed }
            } else if hop {
                if !exits.open {
                    WayOut::HopClosed
                } else if !secure {
                    WayOut::TlsOnly
                } else {
                    WayOut::Hop
                }
            } else if remote && exits.vpn {
                WayOut::Vpn
            } else {
                WayOut::Direct
            };
            let extra = if tor || h.ends_with(".onion") {
                PROXY_TIME
            } else if way == WayOut::Vpn {
                30 * SECOND
            } else {
                0
            };
            let proxy_within = if way == WayOut::Vpn { 30 * SECOND } else { PROXY_TIME };
            let onion = tor.then(|| tunnel_onion(host, exits.onions)).flatten();
            DialPlan {
                way,
                secure,
                host: onion.unwrap_or_else(|| host.to_owned()),
                port: tunnel_port(scheme, port),
                isolation: tor.then_some(h),
                within: direct.saturating_add(extra),
                proxy_within,
                carries: !matches!(way, WayOut::Direct | WayOut::Vpn),
            }
        }
        pub fn tunnel_learn(host: &str, onion: &str) -> Option<OnionName> {
            let name = onion.strip_suffix(".onion")?;
            let host = host.to_lowercase();
            if host.is_empty()
                || host.ends_with(".onion")
                || name.len() != 56
                || !name.bytes().all(|c| c.is_ascii_lowercase() || (b'2'..=b'7').contains(&c))
            {
                return None;
            }
            Some(OnionName { host, address: onion.to_owned() })
        }
        /// The order on the network page, including Direct while it is stopped.
        pub fn route_order(routes: Vec<String>, order: Vec<String>, direct: bool) -> Vec<String> {
            let mut routes = routes;
            if direct && !routes.iter().any(|id| id == "p2p") {
                let at = |id: &str| order.iter().position(|it| it == id).unwrap_or(order.len());
                let pos = routes.iter().position(|id| at(id) > at("p2p")).unwrap_or(routes.len());
                routes.insert(pos, "p2p".into());
            }
            routes
        }
        pub fn route_summary(on: bool, anyone: bool, routes: Vec<RouteStatus>) -> Vec<RouteSummary> {
            routes
                .into_iter()
                .map(|r| {
                    let state = if r.off || !on {
                        RouteMarkState::Off
                    } else if !anyone {
                        RouteMarkState::Waiting
                    } else if r.up {
                        RouteMarkState::Ready
                    } else if r.connecting {
                        RouteMarkState::Coming
                    } else if r.failed {
                        RouteMarkState::Trouble
                    } else {
                        RouteMarkState::Off
                    };
                    RouteSummary { id: r.id.into(), state }
                })
                .collect()
        }
    }
    turn {
        /// Records the way in use before Direct is allowed to start.
        pub fn ways_open(core: &mut Core, way: TunnelWay, vpn: bool) -> bool {
            core.net.ways.tunnel = way != TunnelWay::Off;
            core.net.ways.vpn = vpn;
            hidden(core)
        }
        /// Schedule only the next sample. The host reads the native library
        /// on request, and reports whether it is still bootstrapping.
        pub fn ways_tor_watch(core: &mut Core, poll: bool) {
            core.net.ways.tor_due = false;
            if poll {
                core.later(TOR_POLL, 500, |c| c.net.ways.tor_due = true);
            } else {
                core.not_later(TOR_POLL);
            }
        }
        pub fn ways_choose(core: &mut Core, way: TunnelWay, hop: &str) {
            if way == TunnelWay::Hop {
                core.keep(HOP, hop.into());
            }
            core.keep(
                WAY,
                match way {
                    TunnelWay::Hop => "hop",
                    TunnelWay::Tor => "tor",
                    TunnelWay::Off => "",
                }
                .into(),
            );
            core.net.ways.tunnel = way != TunnelWay::Off;
        }
        pub fn ways_two_hops(core: &mut Core, on: bool) {
            core.keep(HOPS, if on { "2" } else { "" }.into());
        }
        pub fn ways_onion(core: &mut Core, host: &str, onion: &str) {
            let Some(name) = tunnel_learn(host, onion) else { return };
            let mut all = Json::read(core.kept(ONIONS)).unwrap_or(Json::Null).into_map();
            all.set(&name.host, name.address);
            core.keep(ONIONS, Json::Map(all).to_string());
        }
    }
    feed {
        pub fn ways_tor_due(core: &Core, _first: bool) -> Option<bool> {
            core.net.ways.tor_due.then_some(true)
        }
    }
}

fn address(typed: &str) -> Option<(String, Option<u16>)> {
    let text = typed.trim();
    let place = text.split_once("://").map_or(text, |(_, s)| s).split(['/', '?', '#']).next()?;
    let end = if place.starts_with('[') { place.find(']')? + 1 } else { place.find(':').unwrap_or(place.len()) };
    let host = place[..end].to_ascii_lowercase();
    let port = if end == place.len() { None } else { Some(place[end..].strip_prefix(':')?.parse().ok()?) };
    if host.is_empty() || !host.bytes().all(|c| c.is_ascii_alphanumeric() || b".-[]:".contains(&c)) {
        return None;
    }
    Some((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hop_bridge_matches_the_phone() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/net_bridge_v1.json")).unwrap();
        for r in cases["urls"].as_array().unwrap() {
            let url = hop_socket(r[0].as_str().unwrap(), r[1].as_bool().unwrap(), r[2].as_bool().unwrap(), r[3].as_str().unwrap());
            assert_eq!(url, r[4]);
        }
        for r in cases["limits"].as_array().unwrap() {
            assert_eq!(hop_accept(r[0].as_bool().unwrap(), r[1].as_u64().unwrap() as u32), r[2]);
        }
        for r in cases["ports"].as_array().unwrap() {
            assert_eq!(hop_port_reply(r[0].as_u64().unwrap() as u32), r[1]);
        }
        for r in cases["answers"].as_array().unwrap() {
            let reply = hop_refusal(r[0].as_bool().unwrap(), r[1].as_i64(), r[2].as_bool().unwrap());
            let words = match reply.failure {
                HopFailure::Forbidden => "That relay doesn't carry hops to yours.",
                HopFailure::Refused => "That relay didn't take the hop.",
                HopFailure::TimedOut => "That relay didn't answer in time.",
                HopFailure::Unreached => "That relay couldn't be reached.",
            };
            assert_eq!(reply.code, r[3]);
            assert_eq!(words, r[4]);
        }
        for r in cases["chosen"].as_array().unwrap() {
            let hub = tunnel_relay(r[0].as_str().unwrap(), "wss://home.example/hub");
            let host = crate::relays::address::bare_host(&hub);
            assert_eq!(host.trim_matches(['[', ']']), r[1]);
        }
        let t = tunnel_timing();
        let l = crate::net::links::link_limits();
        assert_eq!(serde_json::json!([t.direct, t.handshake, t.drain, t.dial, l.nudge, l.mark, l.alive]), cases["wait"]);
        let k = tunnel_keys();
        assert_eq!(serde_json::json!([k.way, k.hop, k.onions, k.hops]), cases["keys"]);
        let choice = tunnel_opening(TunnelWay::Hop, None, "up.example", "up.example");
        assert_eq!(choice.hop.unwrap().no, Some(TunnelNo::SameRelay));
        assert!(!tunnel_opening(TunnelWay::Off, None, "", "").enabled);
        assert!(tunnel_opening(TunnelWay::Tor, None, "", "").tor);
    }

    #[test]
    fn tunnel_states_and_tor_polling_match_the_phone() {
        let recorded: serde_json::Value = serde_json::from_str(include_str!("../../vectors/tunnel_ready_v1.json")).unwrap();
        for row in recorded.as_array().unwrap() {
            let way = TunnelWay::named(row[0].as_str().unwrap()).unwrap();
            let state = row[3].as_str();
            let now = tunnel_ready(way, row[1].as_bool().unwrap(), row[2].as_bool().unwrap(), state, state.map(|_| 45));
            assert_eq!(now.state, row[4]);
            assert_eq!(now.progress, row[5]);
            assert_eq!(now.ready, row[6]);
        }
        let mut d = crate::running::tests::Device::new([]);
        d.turn(|c| ways_tor_watch(c, true));
        d.now += 499;
        assert_eq!(d.turn(|c| ways_tor_due(c, false)), None);
        d.now += 1;
        assert_eq!(d.turn(|c| ways_tor_due(c, false)), Some(true));
        d.turn(|c| ways_tor_watch(c, true));
        d.turn(|c| ways_tor_watch(c, false));
        d.now += 500;
        assert_eq!(d.turn(|c| ways_tor_due(c, false)), None);
    }
    #[test]
    fn claims_and_uptime() {
        let claim = reward_claim(" wss://example.test/hub ", "/rewards/claim", 4, 5);
        assert_eq!(claim.body, br#"{"hub":"wss://example.test/hub"}"#);
        assert!(claim.words.starts_with(b"ghost-files v1\nPOST\n/rewards/claim\n6\n"));
        let list = reward_list(200, br#"{"relays":[{"relay":"one","host":"test","probes":4,"up":3},{}]}"#);
        assert_eq!(list.rules.step, 10 << 20);
        assert_eq!(list.relays.len(), 1);
        assert_eq!(list.relays[0].uptime, Some(0.75));
        assert_eq!(reward_list(404, b"").failed, Some(RewardFailure::Missing));
    }

    #[test]
    fn hop_and_onion_names_share_the_original_case_folded_lookup() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/net_handles_v1.json")).unwrap();
        for row in cases["targets"].as_array().unwrap() {
            let host = row[0].as_str().unwrap();
            let exits = |way| Exits {
                way,
                relay: "home.test",
                hop: "hop.test",
                destinations: vec!["first.test", "other.test"],
                open: true,
                vpn: false,
                onions: vec![
                    OnionName { host: "first.test".into(), address: "secret.onion".into() },
                    OnionName { host: "third.test".into(), address: "hidden.onion".into() },
                ],
            };
            assert_eq!(tunnel_dial(exits(TunnelWay::Hop), host, "https", 0, 10).carries, row[1]);
            assert_eq!(tunnel_dial(exits(TunnelWay::Tor), host, "https", 0, 10).host, row[2].as_str().unwrap_or(host));
        }
    }

    #[test]
    fn recorded_dials_and_addresses() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/ways_v1.json")).unwrap();
        for row in cases["dial"].as_array().unwrap() {
            let host = row[0].as_str().unwrap();
            let way = tunnel_choices(row[1].as_str().unwrap(), "", "", "").way;
            let exits = Exits {
                way,
                relay: "a.test",
                hop: "b.test:8443",
                destinations: vec!["c.test"],
                onions: vec![],
                open: true,
                vpn: row[2].as_bool().unwrap(),
            };
            let dial = tunnel_dial(exits, host, "wss", 0, 10_000);
            assert_eq!(dial.port, 443);
            assert_eq!(tunnel_local(&host.to_lowercase()), row[3]);
            assert_eq!(matches!(dial.way, WayOut::Hop | WayOut::Tor), row[4]);
            assert_eq!(dial.within, row[5]);
        }
        for (typed, expected) in cases["hop"].as_object().unwrap() {
            let result = tunnel_hop(typed, "");
            assert_eq!(result.no.is_none().then_some(result.address.as_str()), expected.as_str());
        }
    }
    #[test]
    fn opening_a_tunnel_keeps_its_destinations() {
        let exits = |way, open| Exits {
            way,
            relay: "relay.test",
            hop: "hop.test",
            destinations: vec![],
            onions: vec![OnionName { host: "relay.test".into(), address: "secret.onion".into() }],
            open,
            vpn: true,
        };
        assert_eq!(tunnel_dial(exits(TunnelWay::Tor, false), "relay.test", "wss", 0, 0).way, WayOut::TorClosed);
        assert_eq!(tunnel_dial(exits(TunnelWay::Hop, false), "relay.test", "wss", 0, 0).way, WayOut::HopClosed);
        assert_eq!(tunnel_dial(exits(TunnelWay::Hop, true), "relay.test", "ws", 0, 0).way, WayOut::TlsOnly);
        let plan = tunnel_dial(exits(TunnelWay::Tor, true), "RELAY.test", "https", 0, 0);
        assert_eq!(plan.isolation.as_deref(), Some("relay.test"));
        assert_eq!(plan.host, "secret.onion");
        assert_eq!(tunnel_hop("relay.test:443", "relay.test").no, Some(TunnelNo::SameRelay));
        assert_eq!(tunnel_check(TunnelWay::Hop, false, "one", Some(vec!["two".into()])), Some(TunnelNo::NoRoute));
    }
}
