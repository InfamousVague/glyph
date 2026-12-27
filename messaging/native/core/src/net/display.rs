//! Network settings and call status. The host provides snapshots of its carrier
//! handles and keeps localization and platform callbacks.
use super::adapter::RelayRoad;
use crate::relays::{address::relay_tidy, choice::OFFICIAL};
use crate::text::units;
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

names! {
    pub enum RouteHeadline { Missing, Off, Empty, Connected, Connecting, Down }
    pub enum RouteAgeUnit { Now, Minutes, Hours, Days }
    pub enum RouteTor { Off, Coming, Through, Stuck }
}
wire! {
    pub struct RouteEdge {
        pub a: u32,
        pub b: u32,
        pub up: bool,
    }
    pub struct RouteMap {
        pub labels: Vec<u32>,
        pub pins: Vec<u32>,
        pub links: Vec<RouteEdge>,
    }
    pub struct RoutePersonLabel {
        pub name: String,
        pub group: bool,
    }
    pub struct RouteGroupLabel {
        pub title: String,
        pub gone: bool,
        pub member: bool,
    }
    pub struct RoutePathItem {
        pub id: String,
        pub path: String,
    }
    pub struct RoutePathCount {
        pub total: u32,
        pub straight: u32,
        pub helped: u32,
    }
    pub struct RouteHeadlineView {
        pub state: RouteHeadline,
        pub ready: u32,
        pub whole: bool,
    }
    pub struct RouteAge {
        pub unit: RouteAgeUnit,
        pub value: i64,
    }
    pub struct RouteMask {
        pub masked: bool,
        pub stuck: bool,
        pub enable: bool,
        pub disable: bool,
    }
    pub struct RouteRelayHistory {
        pub prior: Vec<u32>,
        pub wrong: Vec<u32>,
        pub checked: bool,
        pub ask: bool,
    }
    pub struct RouteCallBanner {
        pub changed: bool,
        pub through: bool,
    }
    pub struct VpnPlaceState {
        pub checked: bool,
        pub disabled: bool,
        pub select: bool,
        pub quick: bool,
        pub official: Option<u32>,
        pub country: String,
        pub lat: Option<f64>,
        pub lon: Option<f64>,
    }
    pub struct VpnDataChoice {
        pub gb: i64,
        pub price: i64,
        pub disabled: bool,
    }
    pub struct VpnWalletPage {
        pub address: Option<String>,
        pub again: bool,
        pub show_code: bool,
        pub connect: bool,
    }
}

calls! {
    now {
        pub fn route_map(codes: Vec<&str>, here: Option<&str>, small: bool, links: Vec<RelayRoad>) -> RouteMap {
            let mut index = HashMap::new();
            let mut pins = vec![];
            for (i, code) in codes.into_iter().enumerate() {
                index.entry(code).or_insert(i as u32);
                if Some(code) != here {
                    pins.push(i as u32);
                }
            }
            let selected = here.and_then(|s| index.get(s).copied());
            let labels = selected.into_iter().chain(pins.iter().copied()).collect();
            pins.extend(selected);
            let links = links
                .into_iter()
                .filter(|l| !small || Some(l.a.as_str()) == here || Some(l.b.as_str()) == here)
                .filter_map(|l| Some(RouteEdge { a: *index.get(l.a.as_str())?, b: *index.get(l.b.as_str())?, up: l.up }))
                .collect();
            RouteMap { labels, pins, links }
        }
        pub fn route_fallback(id: &str, name: &str) -> String {
            if name.is_empty() { units::start(id, 6) } else { name.into() }
        }
        pub fn route_contact(name: Option<&str>, address: Option<&str>) -> Option<String> {
            [name, address].into_iter().flatten().map(units::trim).find(|s| !s.is_empty()).map(str::to_owned)
        }
        pub fn route_replacing(text: &str, shown: &str) -> bool {
            units::trim(text) == shown
        }
        pub fn route_person(id: &str, name: Option<&str>, address: Option<&str>, groups: Vec<RouteGroupLabel>) -> RoutePersonLabel {
            if let Some(value) = route_contact(name, address) {
                return RoutePersonLabel { name: value, group: false };
            }
            if let Some(g) = groups.into_iter().find(|g| !g.gone && g.member) {
                return RoutePersonLabel { name: g.title, group: true };
            }
            RoutePersonLabel { name: units::start(id, 8), group: false }
        }
        pub fn route_paths(paths: Vec<RoutePathItem>) -> RoutePathCount {
            let links: HashMap<_, _> = paths.into_iter().map(|p| (p.id, p.path)).collect();
            RoutePathCount {
                total: links.len() as u32,
                straight: links.values().filter(|s| s.as_str() == "direct").count() as u32,
                helped: links.values().filter(|s| s.as_str() == "helper").count() as u32,
            }
        }
        pub fn route_headline(problem: bool, on: bool, people: Option<u32>, marks: Vec<&str>) -> RouteHeadlineView {
            use RouteHeadline::*;
            let ready = marks.iter().filter(|s| **s == "ready").count() as u32;
            let state = if problem {
                Missing
            } else if !on {
                Off
            } else if people == Some(0) {
                Empty
            } else if ready > 0 {
                Connected
            } else if marks.contains(&"coming") {
                Connecting
            } else {
                Down
            };
            RouteHeadlineView { state, ready, whole: on && ready > 0 }
        }
        pub fn route_age(seconds: i64, days: bool) -> RouteAge {
            use RouteAgeUnit::*;
            let (unit, value) = match seconds {
                ..=59 => (Now, 0),
                60..=3599 => (Minutes, seconds / 60),
                n if days && n >= 172800 => (Days, n / 86400),
                _ => (Hours, seconds / 3600),
            };
            RouteAge { unit, value }
        }
        pub fn route_page(id: &str) -> Option<String> {
            Some(
                match id {
                    "hub" => "routes-relay",
                    "p2p" => "routes-direct",
                    "lan" => "routes-lan",
                    "sms" => "routes-sms",
                    "lora" => "routes-lora",
                    _ => return None,
                }
                .into(),
            )
        }
        pub fn route_tests(ids: Vec<&str>, lan: bool) -> Vec<String> {
            ["hub", "p2p", "lan", "sms"].into_iter().filter(|id| (*id != "lan" || lan) && ids.contains(id)).map(str::to_owned).collect()
        }
        pub fn route_lately() -> u32 {
            8
        }
        pub fn route_history(urls: Vec<&str>, current: &str, last: i64, times: Vec<i64>, direct: bool, can: bool) -> RouteRelayHistory {
            let prior = urls.into_iter().enumerate().filter_map(|(i, url)| (url != current).then_some(i as u32)).collect();
            let checked = last > 0;
            RouteRelayHistory { prior, wrong: if checked { (0..times.len() as u32).rev().collect() } else { vec![] }, checked, ask: direct && can }
        }
        pub fn route_added(url: &str, urls: Vec<String>) -> Option<String> {
            let tidy = relay_tidy(url);
            urls.into_iter().find(|s| s == url || Some(s.as_str()) == tidy.as_deref())
        }
        pub fn route_port(text: &str) -> Option<i64> {
            units::integer(text)
        }
        pub fn route_phrase(text: &str) -> Option<String> {
            let phrase = units::trim(text);
            (!phrase.is_empty()).then(|| phrase.into())
        }
        pub fn route_tor(tor: bool, trouble: bool, failed: bool, ready: bool) -> RouteTor {
            if !tor {
                RouteTor::Off
            } else if trouble || failed {
                RouteTor::Stuck
            } else if ready {
                RouteTor::Through
            } else {
                RouteTor::Coming
            }
        }
        pub fn route_mask(through: bool, ready: bool, problem: bool, masked: bool) -> RouteMask {
            let stuck = through && (!ready || problem);
            RouteMask { masked: masked || (through && !stuck), stuck, enable: !masked && !through, disable: masked && !through }
        }
        pub fn route_coming(joined: bool, joining: bool, me: Option<&str>, voice: Vec<&str>, members: Vec<&str>, most: u32) -> u32 {
            if joined || !joining {
                return 0;
            }
            let members: HashSet<_> = members.into_iter().collect();
            voice.into_iter().filter(|id| Some(*id) != me && !members.contains(id)).take(most as usize).count() as u32
        }
        pub fn route_mic_delay(waiting: bool, joined: bool, live: bool, elapsed: Option<i64>) -> Option<i64> {
            if !waiting || !joined || live {
                return None;
            }
            let left = (crate::talk::call_patience() * 1000).saturating_sub(elapsed?);
            (left > 0).then(|| left.saturating_add(50_000))
        }
        pub fn route_call_flash() -> i64 {
            1600
        }
        pub fn route_call_banner(switched: bool, same: bool, had: bool, next: bool, joined: bool) -> RouteCallBanner {
            RouteCallBanner { changed: switched || !same, through: !switched && had && !next && joined }
        }
        pub fn vpn_place(code: &str, chosen: Option<&str>, full: bool, lat: Option<f64>, lon: Option<f64>) -> VpnPlaceState {
            let checked = chosen == Some(code);
            let official = OFFICIAL.iter().position(|r| r.code == code);
            let relay = official.map(|i| &OFFICIAL[i]);
            let location = lat.zip(lon).or_else(|| relay.map(|r| (r.lat, r.lon)));
            VpnPlaceState {
                checked,
                disabled: full && !checked,
                select: !full,
                quick: !checked && !full,
                official: official.map(|i| i as u32),
                country: relay.map_or("", |r| r.country).into(),
                lat: location.map(|p| p.0),
                lon: location.map(|p| p.1),
            }
        }
        pub fn vpn_data_choices(spends: bool, packs: Vec<i64>, per_gb: i64, buying: bool, have: i64) -> Vec<VpnDataChoice> {
            if !spends {
                return vec![];
            }
            packs
                .into_iter()
                .filter_map(|gb| {
                    let price = gb.checked_mul(per_gb)?;
                    Some(VpnDataChoice { gb, price, disabled: buying || have < price })
                })
                .collect()
        }
        pub fn vpn_wallet_page(addresses: Vec<Option<String>>, own: bool, reconnect: bool, ready: bool, setup: bool) -> VpnWalletPage {
            VpnWalletPage { address: addresses.into_iter().next().flatten(), again: !own && reconnect, show_code: !ready, connect: !ready && setup }
        }
    }
}

#[cfg(test)]
mod tests;
