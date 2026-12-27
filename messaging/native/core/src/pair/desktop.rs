//! Choosing and maintaining the computer's route to one phone.
//! Time comes from the socket host in microseconds, including test clocks.
use super::outside::{mode, pair_label};
use crate::json::Json;
use crate::text::units;
use crate::time::{MINUTE, SECOND};
use crate::{calls, json, names, wire};
use std::collections::HashSet;

pub(super) const OFFER_LIFE: i64 = 10 * MINUTE;
pub(super) const HEARTBEAT: i64 = 20 * SECOND;
pub(super) const HELLO: i64 = 8 * SECOND;
const PHONE_RETRY: i64 = 2 * SECOND;

names! {
    pub enum PairPhoneLane { Inline, Pictures, Lists, Send, Translate, Storage }
}

names! {
    pub enum PairFallback { Skip, Open, Recheck }
}

wire! {
    /// A saved computer, or a temporary offer with its own reachability until pairing completes.
    pub struct PairPhoneRoute {
        pub id: String,
        pub name: String,
        pub how: String,
        pub relay: String,
        pub phase: Option<String>,
        pub started: i64,
    }
    pub struct PairPhoneChannel {
        pub key: String,
        pub position: u32,
    }
    pub struct PairPhoneService {
        pub wanted: bool,
        pub text: String,
        pub local: bool,
        pub channels: Vec<PairPhoneChannel>,
    }
    pub struct PairPhoneOffer {
        pub active: bool,
        pub expire: bool,
        pub confirm: bool,
        pub finish: bool,
        pub ended: bool,
        pub show: bool,
    }
    pub struct PairPhoneSockets {
        pub port: i32,
        pub maximum: i32,
        pub hello: i32,
        pub live: i32,
        pub forget: i64,
        pub delete: String,
        pub initial: i64,
    }
    pub struct PairPhoneSignal {
        pub accepted: bool,
        pub gone: bool,
        pub forget: bool,
    }
    pub struct PairPhoneWork {
        pub lane: PairPhoneLane,
        pub seconds: i64,
    }
    /// Milliseconds for the host's socket and cache timers. The normal
    /// heartbeat belongs to pair_due, including its response deadline.
    pub struct PairTimers {
        pub offer: i64,
        pub look: i64,
        pub upgrade: i64,
        pub ping: i64,
        pub connect: i64,
        pub hello: i64,
        pub retry: i64,
        pub switch_over: i64,
        pub forget: i64,
        pub flush: i64,
        pub save_list: i64,
        pub request: i64,
        pub wake: i64,
        pub quit: i64,
    }

    pub struct PairPeer {
        pub host: String,
        pub port: u32,
    }
    /// Carried unchanged between looks. A new pairing can try its channel immediately.
    pub struct PairBackoff {
        pub upgraded: i64,
        pub retry_at: i64,
        pub failures: u32,
    }
    /// The active session and the relay socket held for fallback.
    pub struct PairRoute<'a> {
        pub how: &'a str,
        pub relay: &'a str,
        pub refused: bool,
        pub live: &'a str,
        pub held: Option<&'a str>,
        pub closed: bool,
        pub joined: bool,
        pub peer: bool,
    }
    /// Try supplied addresses first, the last known host next, then discovered peers.
    pub struct PairHosts<'a> {
        pub given: Vec<String>,
        pub remembered: Option<&'a str>,
        pub found: Vec<String>,
    }
    pub struct PairLook {
        pub next: PairBackoff,
        pub local: Vec<PairPeer>,
        pub close: bool,
        pub url: Option<String>,
        pub token: Option<String>,
        pub try_relay: bool,
        pub fallback: PairFallback,
    }
    pub struct PairTimeout {
        pub connect: i64,
        pub hello: i64,
    }
    pub struct PairRelayState {
        pub joined: bool,
        pub peer: bool,
        pub end: bool,
    }
    pub struct PairMode {
        pub accepted: bool,
        pub disconnect: bool,
    }
}

pub(super) fn peers(hosts: PairHosts<'_>) -> Vec<PairPeer> {
    let PairHosts { given, remembered, found } = hosts;
    let mut seen = HashSet::new();
    given
        .iter()
        .map(String::as_str)
        .chain(remembered)
        .chain(found.iter().map(String::as_str))
        .filter_map(pair_peer)
        .filter(|p| seen.insert((p.host.clone(), p.port)))
        .collect()
}

pub(super) fn retry_millis(failures: u32) -> i64 {
    if failures == 0 { 0 } else { 2000 << (failures.min(5) - 1) }
}

fn relay_url(key: &[u8], how: &str, relay: &str) -> Option<String> {
    let relay = units::trim(relay);
    if how == "local" || relay.is_empty() {
        return None;
    }
    Some(format!("{}/{}", relay.trim_end_matches('/'), pair_label(key, "relay channel")?))
}

impl PairRoute<'_> {
    fn channel(&self, key: Option<&[u8]>) -> Option<String> {
        relay_url(key.filter(|_| !self.refused)?, self.how, self.relay)
    }

    fn admits(&self, url: Option<&str>) -> bool {
        self.live.is_empty() && self.joined && self.peer && !self.closed && url.is_some() && self.held == url
    }
}

calls! {
    now {
        /// Keep the notification while the pairing screen is open, but never listen for an expired offer.
        pub fn pair_phone_service(routes: Vec<PairPhoneRoute>, now: i64) -> PairPhoneService {
            let mut channels = vec![];
            let mut local = false;
            let mut offer = None;
            let mut computers = vec![];
            for (position, route) in routes.iter().enumerate() {
                let prefix = if let Some(phase) = route.phase.as_deref() {
                    if !matches!(phase, "waiting" | "code") { continue; }
                    offer = Some(&route.name);
                    if !pair_phone_offer(phase, route.started, now, false, false).active { continue; }
                    "pairing"
                } else {
                    computers.push(&route.name);
                    "p"
                };
                local |= route.how != "relay";
                if route.how != "local" && !route.relay.trim().is_empty() {
                    channels.push(PairPhoneChannel {key: format!("{prefix}:{}", route.id), position: position as u32});
                }
            }
            let text = match (offer, computers.as_slice()) {
                (Some(name), _) => format!("Pairing with {name}"),
                (_, [name]) => format!("Paired with {name}"),
                _ => format!("Paired with {} computers", computers.len()),
            };
            PairPhoneService { wanted: offer.is_some() || !computers.is_empty(), text, local, channels }
        }
        pub fn pair_phone_offer(phase: &str, started: i64, now: i64, mine: bool, theirs: bool) -> PairPhoneOffer {
            let ended = matches!(phase, "done" | "failed");
            let expire = !ended && pair_expired(now.saturating_sub(started), OFFER_LIFE);
            let confirm = phase == "code" && !expire;
            PairPhoneOffer {
                active: !expire && matches!(phase, "waiting" | "code"), expire, confirm,
                finish: confirm && mine && theirs, ended, show: confirm || phase == "done",
            }
        }
        /// Unknown modes are ignored. False distinguishes an offered mode that requires an absent relay.
        pub fn pair_phone_mode(how: &str, relay: Option<&str>) -> Option<bool> {
            mode(how).then(|| pair_mode(how, relay.map(str::trim), None).accepted)
        }
        pub fn pair_phone_via(routes: Vec<&str>) -> Option<String> {
            if routes.contains(&"local") { Some("local".into()) } else { routes.first().map(|s| (*s).into()) }
        }
        pub fn pair_phone_work(method: &str) -> PairPhoneWork {
            use PairPhoneLane::*;
            let lane = match method {
                "ping" => Inline,
                "photo" | "part" => Pictures,
                "conversations" | "conversationsPage" | "archivedCount" => Lists,
                "send" => Send,
                "translate" => Translate,
                _ => Storage,
            };
            let seconds = match method {
                "buddies" | "handover" | "telegram" => 30,
                "voice" | "rcs" => 10,
                "signins" => 15,
                _ => 40,
            };
            PairPhoneWork { lane, seconds }
        }
        pub fn pair_phone_save_seen(last: i64, now: i64) -> bool { now.saturating_sub(last) > MINUTE }
        pub fn pair_phone_clear_upload(modified: i64, now: i64) -> bool { now.saturating_sub(modified) > 60 * MINUTE }
        pub fn pair_phone_sockets(port: i32) -> PairPhoneSockets {
            PairPhoneSockets {
                port: if (1024..=65535).contains(&port) { port } else { 0 },
                maximum: 8, hello: 10_000, live: 90_000, forget: 30 * SECOND,
                delete: json!({"delete":true}).to_string(), initial: PHONE_RETRY,
            }
        }
        /// A best effort removal makes at most three attempts. A successful join resets the delay.
        pub fn pair_phone_again(previous: i64, joined: bool, forget_only: bool, attempt: i32) -> Option<i64> {
            if forget_only && attempt >= 3 { return None; }
            Some(if joined { PHONE_RETRY } else { previous.saturating_mul(2).min(MINUTE) })
        }
        pub fn pair_phone_signal(message: &str, forget: bool) -> Option<PairPhoneSignal> {
            let value = Json::read(message)?;
            let row = value.map()?;
            let yes = |v: &Json| v.bool() == Some(true) || v.str().is_some_and(|s| s.eq_ignore_ascii_case("true"));
            let accepted = row.get("ok").is_some_and(yes);
            let gone = row.get("peer").is_some_and(|it| !yes(it));
            Some(PairPhoneSignal { accepted, gone, forget: accepted && forget })
        }
        pub fn pair_timers() -> PairTimers {
            PairTimers {
                offer:OFFER_LIFE,look:3*SECOND,upgrade:15*SECOND,ping:HEARTBEAT,
                connect:1500,hello:HELLO,retry:200,switch_over:250,forget:150,
                flush:2*SECOND,save_list:300,request:20*SECOND,
                wake:crate::start::COMPUTER_LOOK,quit:5*SECOND,
            }
        }
        /// The last colon separates the port even for unbracketed IPv6.
        pub fn pair_peer(text: &str) -> Option<PairPeer> {
            let (host, port) = units::trim(text).rsplit_once(':')?;
            let host = host.strip_prefix('[').and_then(|v| v.strip_suffix(']')).unwrap_or(host);
            let port = units::trim(port);
            let port = port.strip_prefix('+').unwrap_or(port);
            let port = match port.strip_prefix("0x").or_else(|| port.strip_prefix("0X")) {
                Some(hex) if hex.bytes().all(|b| b.is_ascii_hexdigit()) => u16::from_str_radix(hex,16).ok()?,
                _ if port.bytes().all(|b| b.is_ascii_digit()) => port.parse::<u16>().ok()?,
                _ => return None,
            };
            (port > 0 && !host.is_empty()).then(|| PairPeer { host:host.to_owned(), port:port.into() })
        }
        pub fn pair_peer_text(host: &str, port: i64) -> String {
            if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
        }
        pub fn pair_relay_greeting(token: &str, temporary: bool) -> String {
            json!({"auth":token,"role":"desk"}).and("temp",temporary.then_some(true)).to_string()
        }
        pub fn pair_relay_state(message: &str, joined: bool, peer: bool) -> Option<PairRelayState> {
            let value = Json::read(message)?;
            if !matches!(value, Json::Map(_)) { return None }
            let accepted = value.get("ok").and_then(Json::bool) == Some(true);
            let presence = value.get("peer");
            let dropped = value.get("dropped").and_then(Json::bool) == Some(true);
            let next = if accepted || presence.is_some() {
                presence.and_then(Json::bool) == Some(true)
            } else { peer && !dropped };
            Some(PairRelayState { joined: joined || accepted, peer:next, end:!accepted && !next && (presence.is_some() || dropped) })
        }
        pub fn pair_expired(age: i64, lifetime: i64) -> bool {
            age > lifetime
        }
        pub fn pair_offer_mode(how: &str, relay: &str) -> String {
            if units::trim(relay).is_empty() { "local".into() } else { how.to_owned() }
        }
        pub fn pair_mode(how: &str, relay: Option<&str>, via: Option<&str>) -> PairMode {
            PairMode {
                accepted: mode(how) && (how == "local" || relay != Some("")),
                disconnect: matches!((how,via), ("local", Some("relay")) | ("relay", Some("local"))),
            }
        }
        pub fn pair_forget_channel(key: &[u8], how: &str, relay: &str, url: &str, temporary: bool, closed: bool) -> bool {
            !temporary && !closed && relay_url(key,how,relay).as_deref() == Some(url)
        }
        pub fn pair_backoff(previous: Option<PairBackoff>, joined: bool) -> PairBackoff {
            let mut next = previous.unwrap_or(PairBackoff { upgraded: 0, retry_at: 0, failures: 0 });
            if joined { next.failures = 0 } else { next.retry_at = 0 }
            next
        }
        /// Hold the relay ready while trying the LAN. Once live, only a periodic upgrade is needed.
        pub fn pair_look(
            previous: Option<PairBackoff>, now: i64, interval: i64, upgrade: i64,
            key: Option<&[u8]>, route: PairRoute<'_>, hosts: PairHosts<'_>,
        ) -> PairLook {
            let PairRoute { how, live, held, closed, .. } = route;
            let mut next = previous.unwrap_or_else(||pair_backoff(None, false));
            let url = route.channel(key);
            let close = held.is_some() && (closed || held != url.as_deref());
            if close && held == url.as_deref() {
                next.failures = next.failures.saturating_add(1);
                let delay = if interval < 1_000_000 { interval } else { retry_millis(next.failures) * 1000 };
                next.retry_at = now.saturating_add(delay);
            }
            let token = if url.is_some() && (held.is_none() || close) && now >= next.retry_at {
                key.and_then(|k|pair_label(k,"relay token"))
            } else { None };
            let upgrading = live == "relay" && now.saturating_sub(next.upgraded) >= upgrade;
            let local = if key.is_some() && !route.refused && how != "relay" && (live.is_empty() || upgrading) {
                if upgrading { next.upgraded = now }
                peers(hosts)
            } else { vec![] };
            let try_relay = url.is_some() && live.is_empty();
            let fallback = if try_relay && !local.is_empty() {
                PairFallback::Recheck
            } else if route.admits(url.as_deref()) {
                PairFallback::Open
            } else {
                PairFallback::Skip
            };
            PairLook { next, local, close, token, try_relay, fallback, url }
        }
        /// While a LAN socket was pending, either side could change mode,
        /// leave, or replace the channel. Recheck only the current route.
        /// Never spend a second retry budget or rediscover local peers.
        pub fn pair_link_fallback(key: Option<&[u8]>, route: PairRoute<'_>) -> bool {
            route.admits(route.channel(key).as_deref())
        }
        /// A ready fallback gives all local addresses a single connect budget.
        pub fn pair_timeout(pairing: bool, live: bool, joined: bool, peer: bool, elapsed: i64, connect: i64, hello: i64) -> Option<PairTimeout> {
            let fallback = !pairing && !live && joined && peer;
            let left = if fallback { connect.saturating_sub(elapsed) } else { connect };
            if fallback && left <= 0 { return None }
            Some(PairTimeout { connect:left, hello:if fallback { hello.min(connect) } else { hello } })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_availability_and_relay_timing() {
        let route = |phase: Option<&str>, how: &str| PairPhoneRoute {
            id: "a".into(),
            name: "Maya".into(),
            how: how.into(),
            relay: "wss://example.org".into(),
            phase: phase.map(str::to_owned),
            started: 0,
        };
        let plan = pair_phone_service(vec![route(None, "local"), route(Some("code"), "relay")], OFFER_LIFE);
        assert!(plan.wanted && plan.local);
        assert_eq!(plan.text, "Pairing with Maya");
        assert_eq!(plan.channels, [PairPhoneChannel { key: "pairing:a".into(), position: 1 }]);
        assert!(pair_phone_service(vec![route(Some("code"), "both")], OFFER_LIFE + 1).channels.is_empty());
        assert!(pair_phone_offer("code", 0, OFFER_LIFE, true, true).finish);
        assert!(!pair_phone_offer("code", 0, OFFER_LIFE + 1, true, true).finish);
        assert_eq!(pair_phone_mode("relay", Some(" ")), Some(false));
        assert_eq!(pair_phone_mode("unknown", None), None);
        assert_eq!(pair_phone_via(vec!["relay", "local"]).as_deref(), Some("local"));
        assert_eq!(pair_phone_sockets(80).port, 0);
        assert_eq!(pair_phone_again(40_000, false, false, 3), Some(60_000));
        assert_eq!(pair_phone_again(40_000, true, false, 3), Some(2000));
        assert_eq!(pair_phone_again(2000, true, true, 3), None);
        let step = pair_phone_signal(r#"{"ok":true,"peer":false}"#, true).unwrap();
        assert!(step.accepted && step.forget && step.gone);
        assert!(!pair_phone_save_seen(10, 60_010));
        assert_eq!(pair_phone_work("voice").seconds, 10);
        assert_eq!(pair_phone_work("send").lane, PairPhoneLane::Send);
    }

    #[test]
    fn paired_host_timeouts() {
        let t = pair_timers();
        assert_eq!(
            [t.offer, t.look, t.upgrade, t.ping, t.connect, t.hello, t.retry, t.switch_over, t.forget, t.flush, t.save_list],
            [600_000, 3000, 15_000, 20_000, 1500, 8000, 200, 250, 150, 2000, 300]
        );
        assert_eq!(t.request, 20_000);
        let record = Json::read(include_str!("../../vectors/desktop_timers_v1.json")).unwrap();
        assert_eq!(record.get("timers"), Some(&json!({"quit":t.quit,"wake":t.wake,"request":t.request})));
    }

    #[test]
    fn remembered_peers() {
        assert_eq!(pair_peer("\u{feff}[::1]:80\u{feff}"), pair_peer("[::1]:80"));
        assert_eq!(pair_offer_mode("both", "\u{feff} "), "local");
        let rows = peers(PairHosts {
            given: vec![" [fe80::1%en0]:47811 ".into(), "home:0001".into()],
            remembered: Some("[home]:1"),
            found: vec!["name:0x50".into(), "::1: 443".into(), "[host]:+65535".into(), "[]:9".into(), "home:65536".into()],
        });
        assert_eq!(
            rows.iter().map(|p| pair_peer_text(&p.host, p.port.into())).collect::<Vec<_>>(),
            ["[fe80::1%en0]:47811", "home:1", "name:80", "[::1]:443", "host:65535"]
        );
    }

    #[test]
    fn single_lookup_preserves_host_order_and_shared_connect_budget() {
        use crate::pair::texts::{PairSearch, pair_find};

        let hosts = PairHosts { given: vec!["a:1".into()], remembered: Some("b:2"), found: vec!["a:1".into(), "c:3".into()] };
        let search = PairSearch { ready: true, live: "", elapsed: 200, since_upgrade: 0, failures: 2 };
        let answer = pair_find("both", "wss://relay", hosts, search);
        assert_eq!(
            answer,
            concat!(
                r#"{"local":[{"host":"a","port":1},{"host":"b","port":2},{"host":"c","port":3}],"#,
                r#""connect":1300,"hello":1500,"relay":true,"retry":4000}"#
            )
        );
    }

    #[test]
    fn retry_and_budget() {
        assert_eq!((0..=6).map(retry_millis).collect::<Vec<_>>(), [0, 2000, 4000, 8000, 16000, 32000, 32000]);
        assert_eq!(pair_timeout(false, false, true, true, 100, 1500, 8000), Some(PairTimeout { connect: 1400, hello: 1500 }));
        assert_eq!(pair_timeout(false, false, true, true, 1500, 1500, 8000), None);
        assert_eq!(pair_timeout(true, false, true, true, 1500, 1500, 8000).unwrap().hello, 8000);
        let key = [7; 32];
        let look = |prev, now, live, held, closed| {
            pair_look(
                prev,
                now,
                3_000_000,
                15_000_000,
                Some(&key),
                PairRoute { how: "both", relay: " wss://r/// ", refused: false, live, held, closed, joined: false, peer: false },
                PairHosts { given: vec!["a:1".into()], remembered: None, found: vec![] },
            )
        };
        let first = look(None, 1, "", None, false);
        assert!(first.try_relay && first.token.is_some() && !first.local.is_empty());
        let held = first.url.as_deref();
        let local = pair_look(
            Some(first.next.clone()),
            2,
            3_000_000,
            15_000_000,
            Some(&key),
            PairRoute { how: "local", relay: "wss://r", refused: false, live: "", held, closed: false, joined: false, peer: false },
            PairHosts { given: vec![], remembered: None, found: vec![] },
        );
        assert!(local.close && !local.try_relay && local.url.is_none());
        let lost = look(Some(first.next), 2, "", held, true);
        assert!(lost.close && lost.token.is_none());
        let later = look(Some(lost.next), 2_000_002, "", None, false);
        assert!(later.token.is_some());
        let upgrade = look(Some(later.next), 15_000_000, "relay", held, false);
        assert!(!upgrade.try_relay && !upgrade.local.is_empty());
        assert!(look(Some(upgrade.next), 16_000_000, "relay", held, false).local.is_empty());
    }

    #[test]
    fn fallback_rechecks_the_live_channel_without_restarting_the_search() {
        let book = Json::read(include_str!("../../vectors/phone_link_handoffs.json")).unwrap();
        let cases = book.get("fallback").unwrap().list().unwrap();
        assert_eq!(cases.len(), 56);
        let key = [7; 32];
        let url = relay_url(&key, "both", "wss://relay").unwrap();
        for row in cases {
            let data = row.list().unwrap();
            let flag = |i: usize| data[i].bool().unwrap();
            let route = data[1].str().unwrap();
            let input = PairRoute {
                how: if route == "local" { "local" } else { "both" },
                relay: "wss://relay",
                refused: route == "refused",
                live: if route == "live" { "local" } else { "" },
                held: match route {
                    "missing" => None,
                    "other" => Some("wss://other/old"),
                    _ => Some(url.as_str()),
                },
                closed: route == "closed",
                joined: flag(2),
                peer: flag(3),
            };
            let hosts = PairHosts { given: if flag(0) { vec!["a:1".into()] } else { vec![] }, remembered: None, found: vec![] };
            let plan = pair_look(None, 1, 3_000_000, 15_000_000, Some(&key), input.clone(), hosts);
            assert_eq!(plan.try_relay, flag(4), "{row}");
            if route == "refused" {
                assert!(plan.local.is_empty());
            }
            let can_open = match plan.fallback {
                PairFallback::Skip => false,
                PairFallback::Open => {
                    assert!(!flag(0));
                    true
                }
                PairFallback::Recheck => {
                    assert!(flag(0));
                    pair_link_fallback(Some(&key), input.clone())
                }
            };
            assert_eq!(can_open, flag(5), "{row}");
            assert!(!pair_link_fallback(None, input));
        }
    }
}
