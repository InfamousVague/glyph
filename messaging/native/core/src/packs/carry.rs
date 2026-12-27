//! Device views of the account's portable records. The body of a connection or
//! workspace comes from portable.rs, exactly as it does for the account merge.
use super::portable::{Topic, connection, hidden_name, of_chat, workspace};
use crate::account::carried::{CarriedConnection, CarriedDraft, CarriedNow};
use crate::text::units;
use crate::{calls, wire};
use std::collections::HashSet;

wire! {
    /// Compare a row without transferring SMS contents for a cache check.
    pub struct PluginTagChange {
        pub thread: i64,
        pub waiting: bool,
        pub previous: Option<i64>,
        pub at: i64,
        pub same_contact: bool,
        pub same_words: bool,
    }
    pub struct PluginTagSlice {
        pub schedule: bool,
        pub changed: bool,
        pub notify: bool,
    }
    pub struct PortableFeed {
        pub wake: bool,
        pub clear: bool,
    }
    pub struct PortableAccount {
        pub touch: bool,
        pub clear: bool,
    }
    pub struct PortableProvider {
        pub soon: bool,
        pub state: String,
    }
    pub struct PortableWorkspace {
        pub id: String,
        pub label: String,
        pub me: String,
        pub connected: bool,
        pub synced: Option<bool>,
        pub hidden: Option<bool>,
    }
    pub struct PortableNetwork {
        pub network: String,
        pub user: Option<String>,
        pub troubled: bool,
        pub workspaces: Vec<PortableWorkspace>,
    }
    pub struct PortableMatch {
        pub name: String,
        pub index: u32,
        pub workspace: Option<String>,
        pub connected: bool,
        pub record: String,
    }
    pub struct PortableService {
        pub id: String,
        pub label: String,
        pub soon: bool,
        pub state: String,
        pub wanting: bool,
        pub fetching: bool,
    }
    pub struct PortableListed {
        pub id: String,
        pub connected: bool,
    }
    pub struct PortableRow {
        pub index: u32,
        pub service: Option<u32>,
        pub label: String,
        pub status: String,
    }
    pub struct PortableSetting {
        pub plugin: String,
        pub pack: String,
        pub version: String,
        pub reviewed: bool,
        pub paused: bool,
        pub incoming: bool,
        pub signed_id: String,
        pub signed_version: String,
        pub hash: String,
        pub keys: Vec<String>,
    }
    pub struct PortableKey {
        pub name: String,
        pub key: String,
    }
}

fn rows(connections: &[CarriedConnection], services: &[PortableService], matches: &[PortableListed]) -> Vec<PortableRow> {
    let mut rows = connections
        .iter()
        .enumerate()
        .map(|(index, it)| {
            let network = services.iter().enumerate().find(|(_, n)| n.id == it.network);
            let available = network.filter(|(_, n)| !n.soon && (n.state != "unavailable" || n.wanting || n.fetching));
            let status = match available {
                None => "absent",
                Some((_, n)) => match matches.iter().find(|m| m.id == it.name).map(|m| m.connected) {
                    Some(true) => "ready",
                    Some(false) => "review",
                    None if n.state == "ready" => "away",
                    None => "sign_in",
                },
            };
            let title = network.map_or(&it.network, |(_, n)| &n.label);
            let name = it.label.clone().unwrap_or_else(|| units::start(&it.name, 6));
            PortableRow { index: index as u32, service: available.map(|(i, _)| i as u32), label: format!("{title} · {name}"), status: status.into() }
        })
        .collect::<Vec<_>>();
    let item = |row: &PortableRow| &connections[row.index as usize];
    let order = |row: &PortableRow| item(row).place.unwrap_or(connections.len() as i64);
    rows.sort_by(|a, b| {
        order(a).cmp(&order(b)).then_with(|| units::order(&a.label, &b.label)).then_with(|| units::order(&item(a).name, &item(b).name))
    });
    rows
}

calls! {
    now {
        /// Only the current account may remove reminders mirrored from another device.
        pub fn plugin_portable_feed(owner: &str, previous: Option<CarriedNow>, current: CarriedNow) -> PortableFeed {
            let carried = previous.is_some_and(|it| !it.on.is_empty());
            PortableFeed {
                wake: !carried && !current.on.is_empty(),
                clear: current.account == owner && !current.on.contains(&(Topic::Reminders as i64)),
            }
        }
        pub fn plugin_portable_account(owner: &str, account: &str) -> PortableAccount {
            PortableAccount { touch: account == owner, clear: account != owner && !owner.is_empty() }
        }
        pub fn plugin_portable_on(owner: &str, current: Option<CarriedNow>, slot: i64) -> bool {
            !owner.is_empty() && current.is_some_and(|it| it.account == owner && it.on.contains(&slot))
        }
        /// Decide which providers to ask before the host reads any user ids or workspaces.
        pub fn plugin_portable_providers(providers: Vec<PortableProvider>) -> Vec<u32> {
            providers.iter().enumerate().filter_map(|(i, p)| (!p.soon && p.state == "ready").then_some(i as u32)).collect()
        }
        pub fn plugin_setting_value(value: Option<String>, allowed: Vec<String>) -> Option<String> {
            value.filter(|v| allowed.contains(v))
        }
        pub fn plugin_connections(account: &str, networks: Vec<PortableNetwork>) -> Vec<PortableMatch> {
            let mut out = vec![];
            for (index, n) in networks.into_iter().enumerate() {
                let index = index as u32;
                let user = n.user.as_deref();
                if let Some(user) = user.filter(|u| !u.is_empty() && n.network != "slack") {
                    let (name, record) = connection(account, &n.network, user);
                    out.push(PortableMatch { name, index, workspace: None, connected: !n.troubled, record: record.to_string() });
                }
                for w in n.workspaces {
                    let who = if n.network == "slack" { &w.me } else { user.unwrap_or(&w.me) };
                    if who.is_empty() || w.id.is_empty() {
                        continue;
                    }
                    let (name, record) = workspace(account, &n.network, who, (&w.id, &w.label), w.synced.zip(w.hidden));
                    out.push(PortableMatch { name, index, workspace: Some(w.id), connected: w.connected && !n.troubled, record: record.to_string() });
                }
            }
            out
        }
        pub fn plugin_connection_rows(links: Vec<CarriedConnection>, services: Vec<PortableService>, known: Vec<PortableListed>) -> Vec<PortableRow> {
            rows(&links, &services, &known)
        }
        pub fn plugin_settings(account: &str, setting: PortableSetting) -> Vec<PortableKey> {
            if !setting.reviewed || setting.paused || setting.pack != setting.signed_id || setting.version != setting.signed_version || setting.incoming {
                return vec![];
            }
            setting.keys.into_iter().map(|key| PortableKey { name: hidden_name(account, &setting.plugin, &setting.hash, Some(&key)), key }).collect()
        }
        pub fn plugin_drafts(account: &str, chat: &str, drafts: Vec<CarriedDraft>, at: i64) -> Vec<u32> {
            if chat.is_empty() {
                return vec![];
            }
            let prefix = of_chat(account, chat);
            drafts.iter().enumerate().filter_map(|(i, d)| (d.id.starts_with(&prefix) && d.until > at).then_some(i as u32)).collect()
        }
        /// No work for a repeat. On the initial bind only queued rows need
        /// attention, while changing switches invalidates every held answer.
        pub fn plugin_tag_refresh(previous: Option<&str>, current: &str) -> Option<bool> {
            (previous != Some(current)).then_some(previous.is_some())
        }
        /// Rows arrive newest first. Once an update is queued, another row
        /// for the same thread in this delivery must replace that request.
        pub fn plugin_tag_reuse(rows: Vec<PluginTagChange>) -> Vec<bool> {
            let mut queued = HashSet::new();
            rows.into_iter().map(|row| {
                let reuse = !row.waiting && row.previous == Some(row.at) && row.same_contact && row.same_words && !queued.contains(&row.thread);
                if !reuse { queued.insert(row.thread); }
                reuse
            }).collect()
        }
        /// The first slice is drawn by its caller. Later slices notify only
        /// when the answers changed.
        pub fn plugin_tag_slice(waiting: bool, changed: bool, now: bool) -> PluginTagSlice {
            PluginTagSlice { schedule: waiting, changed, notify: changed && !now }
        }
        pub fn plugin_tag_batch(now: bool, done: i64, initial: i64, elapsed: i64, slice: i64) -> u32 {
            if done >= if now { initial } else { 1 } && elapsed >= slice {
                0
            } else if now && done < initial {
                initial.saturating_sub(done).clamp(1, 16) as u32
            } else {
                1
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    #[test]
    fn tag_updates_and_between_frame_notifications_match_the_list() {
        let data = Json::read(include_str!("../../vectors/plugin_host_v3.json")).unwrap();
        for row in data.get("switches").unwrap().list().unwrap() {
            let [previous, expected] = row.list().unwrap() else { panic!() };
            assert_eq!(plugin_tag_refresh(previous.str(), "same"), expected.bool());
        }
        for (i, row) in data.get("completed").unwrap().list().unwrap().iter().enumerate() {
            let got = plugin_tag_slice(i & 4 != 0, i & 1 != 0, i & 2 != 0);
            assert_eq!(Json::from(vec![got.schedule, got.changed, got.notify]), *row);
        }
        for (i, row) in data.get("reuse").unwrap().list().unwrap().iter().enumerate() {
            let held =
                PluginTagChange { thread: 1, waiting: i & 16 != 0, previous: (i & 1 != 0).then_some(5), at: 5, same_contact: true, same_words: true };
            let first = PluginTagChange { at: if i & 2 != 0 { 5 } else { 9 }, same_contact: i & 4 != 0, same_words: i & 8 != 0, ..held.clone() };
            let other = PluginTagChange { thread: 2, waiting: false, ..held.clone() };
            assert_eq!(Json::from(plugin_tag_reuse(vec![first, held, other])), *row);
        }
    }

    #[test]
    fn portable_feed_is_scoped_to_the_local_account() {
        let data = Json::read(include_str!("../../vectors/plugin_carry_v3.json")).unwrap();
        let mut feeds = data.get("feeds").unwrap().list().unwrap().iter();
        let mut changes = data.get("change").unwrap().list().unwrap().iter();
        for owner in ["", "a", "b"] {
            for account in ["", "a", "b"] {
                let change = plugin_portable_account(owner, account);
                assert_eq!(&Json::from(vec![change.touch, change.clear]), changes.next().unwrap());
                let now = |on| CarriedNow { account: account.into(), on, pending: false, not: None, mending: false, mended: None };
                for carried in [false, true] {
                    for on in [vec![], vec![1], vec![2], vec![1, 2]] {
                        let current = now(on);
                        let feed = plugin_portable_feed(owner, carried.then(|| now(vec![0])), current.clone());
                        let enabled = plugin_portable_on(owner, Some(current), 1);
                        assert_eq!(&Json::from(vec![feed.wake, feed.clear, enabled]), feeds.next().unwrap());
                    }
                }
            }
        }
        let providers = [false, true]
            .into_iter()
            .flat_map(|soon| ["ready", "unavailable", "starting"].map(|state| PortableProvider { soon, state: state.into() }));
        let actual = plugin_portable_providers(providers.collect());
        for (i, ready) in data.get("ready").unwrap().list().unwrap().iter().enumerate() {
            assert_eq!(Some(actual.contains(&(i as u32))), ready.bool());
        }
    }

    #[test]
    fn displayed_connections_replay() {
        let data = Json::read(include_str!("../../vectors/plugin_portable_v1.json")).unwrap();
        let links = [("123456789", None, None), ("other", Some("Alpha"), Some(1)), ("xyz", Some("abc"), None)].map(|(id, label, place)| {
            CarriedConnection { name: id.into(), label: label.map(Into::into), place, network: "n".into(), hidden: false, forgotten: false }
        });
        let known = [PortableListed { id: "other".into(), connected: true }, PortableListed { id: "xyz".into(), connected: false }];
        for (i, want) in data.get("items").unwrap().list().unwrap().iter().enumerate() {
            let bit = |j: usize| i & (1 << j) != 0;
            let state = if bit(2) {
                "ready"
            } else if bit(3) {
                "unavailable"
            } else {
                "other"
            };
            let services = bit(0).then(|| PortableService {
                id: "n".into(),
                label: "Server".into(),
                soon: bit(1),
                state: state.into(),
                wanting: bit(4),
                fetching: bit(5),
            });
            let result = rows(&links, services.as_slice(), &known);
            let entries = want.list().unwrap();
            assert_eq!(result.len(), entries.len());
            for (row, wanted) in result.iter().zip(entries) {
                let [id, label, status, local] = wanted.list().unwrap() else { panic!() };
                let words = match row.status.as_str() {
                    "absent" => "Unavailable in this build",
                    "ready" => "Ready here",
                    "review" => "Needs review",
                    "away" => "Available on another device",
                    "sign_in" => "Sign in here",
                    _ => panic!(),
                };
                assert_eq!(links[row.index as usize].name, id.str().unwrap());
                assert_eq!(words, status.str().unwrap());
                assert_eq!(row.label, label.str().unwrap());
                assert_eq!(row.service.is_some(), local.bool().unwrap());
            }
        }
    }

    #[test]
    fn the_first_screen_and_subsequent_slices_replay() {
        let data = Json::read(include_str!("../../vectors/plugin_portable_v1.json")).unwrap();
        for item in data.get("batches").unwrap().list().unwrap() {
            let [now, first, time, sizes] = item.list().unwrap() else { panic!() };
            let width = |done| plugin_tag_batch(now.bool().unwrap(), done, first.int().unwrap(), time.int().unwrap(), 1) as i64;
            let mut done = 0;
            for expect in sizes.list().unwrap() {
                let size = width(done);
                assert_eq!(size, expect.int().unwrap());
                done += size;
            }
            assert!(done >= 67 || width(done) == 0);
        }
    }
}
