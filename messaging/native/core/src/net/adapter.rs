//! Choices made while opening a connection or asking the host about its routes.
use super::{board, board::NetWent, start::former_hub};
use crate::people::choices::PersonPresence;
use crate::relays::choice::{OFFICIAL, Shown, official, relay_onward, shared_hub};
use crate::relays::{
    address::{is_ghost_relay, tidy},
    here::RelayInUse,
};
use crate::running::{Core, Kept};
use crate::text::units::trim;
use crate::time::SECOND;
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

const MAX_WAITING: u32 = 128;
const MAX_LINES: u32 = 256;

names! {
    pub enum NetworkNotice { Test, Radio }
    pub enum NetworkProbeOutcome { Failed, Reached, Held, Sent }
    pub enum NetworkRoomAction { Close, Keep, Open }
    pub enum NetworkKeyAction { Absent, Read, Cached, Publish }

    pub enum RelaySampleAction { Read, Refine, Finish }
    pub enum NetworkLoad {
        Keys,
        Direct,
    }
    pub enum RelayChoiceStep {
        Invalid,
        Keep,
        Home,
        Ask,
        Check,
        Failed,
        Decide,
        Confirm,
        Declined,
        NeedsPass,
        Move,
    }
}
wire! {
    pub struct NetworkProbe {
        pub kind: String,
        pub metered: bool,
        pub only: Option<Vec<String>>,
    }
    pub struct RelaySampling {
        pub count: i64,
        pub refine: bool,
        pub choose_after: i64,
    }
    pub struct RelayVote {
        pub index: i64,
        pub cost: Option<i64>,
    }
    pub struct RelayCost {
        pub index: i64,
        pub cost: i64,
    }
    pub struct RelaySample {
        pub ms: i64,
        pub status: i64,
    }
    pub struct RelaySampleNext {
        pub action: RelaySampleAction,
        pub ms: i64,
        pub body: Option<u32>,
    }
    pub struct RelayRoad {
        pub a: String,
        pub b: String,
        pub up: bool,
        pub ms: Option<i64>,
    }
    pub struct RelayDecision {
        pub yes: bool,
        pub pass: Option<String>,
    }
    pub struct RelaySelection<'a> {
        pub typed: &'a str,
        pub current: &'a str,
        pub default_hub: &'a str,
        pub ask_first: bool,
        pub asked: Option<bool>,
        pub checked: Option<bool>,
        pub asks_pass: bool,
        pub mine: bool,
        pub decide: bool,
        pub confirm: bool,
        pub answer: Option<RelayDecision>,
    }
    pub struct RelayChoiceStepNow {
        pub step: RelayChoiceStep,
        pub url: String,
        pub pass: Option<String>,
    }
    pub struct RelayHttpTarget {
        pub scheme: String,
        pub path: String,
    }
    pub struct NetworkHub {
        pub choice: Kept,
        pub dialled: String,
        pub address: Option<String>,
        pub clear_helpers: bool,
    }
    pub struct PeerBatch {
        pub contact: Vec<String>,
    }
    pub struct PeerLoad {
        pub batches: Vec<PeerBatch>,
        pub rows: Vec<u32>,
    }
    pub struct BoardLine {
        pub number: u32,
        pub last: u32,
        pub evict: bool,
    }
    pub struct BoardArrival {
        pub attempt: u32,
        pub delay: i64,
    }
    pub struct RouteCandidate {
        pub id: String,
        pub named: bool,
        pub metered: bool,
        pub up: bool,
    }
    pub struct BoardDefaults {
        pub order: Vec<String>,
        pub waiting: u32,
        pub used: u32,
        pub small: u32,
        pub lines: u32,
        pub recent: u32,
    }
}

pub(super) fn notice(kind: &str) -> Option<NetworkNotice> {
    match kind {
        "ping" => Some(NetworkNotice::Test),
        "loraHi" => Some(NetworkNotice::Radio),
        _ => None,
    }
}

calls! {
    now {
        /// Over a tunnel try every relay once. On a direct socket the finalists get more samples.
        pub fn relay_sampling(count: i64, tunnel: bool) -> RelaySampling {
            RelaySampling { count: if tunnel && count != 1 { 1 } else { 4 }, refine: !tunnel && count != 1, choose_after: 1_500 }
        }
        pub fn relay_probe_cost(url: &str, ms: i64, mesh: &str) -> Option<i64> {
            let onward = if url == OFFICIAL[0].mesh() { 0 } else { relay_onward(mesh)? };
            Some(ms.wrapping_add(onward))
        }
        /// A failed probe still counts as an answer. Refinement and final
        /// completion can report the same socket, whose first vote wins.
        pub fn relay_choices_due(count: i64, current: i64, votes: Vec<RelayVote>, expired: bool) -> Option<Vec<i64>> {
            let mut seen = HashSet::new();
            let costs = votes.into_iter().filter(|v| seen.insert(v.index))
                .filter_map(|v| Some(RelayCost { index: v.index, cost: v.cost? })).collect();
            (expired || seen.len() as i64 == count).then(|| relay_finalists(current, costs))
        }
        /// Compare the same relay in use and the two fastest other paths to the box.
        /// Equal costs retain the order the answers came back.
        pub fn relay_finalists(current: i64, costs: Vec<RelayCost>) -> Vec<i64> {
            let mut costs = costs;
            costs.sort_by_key(|it| it.cost);
            let mut chosen = vec![current];
            chosen.extend(costs.iter().map(|it| it.index).filter(|&i| i != current).take(2));
            chosen
        }
        /// Follow one connection. The fastest successful timing and latest successful body can be
        /// from different replies. Only a finalist may keep its first answer after a broken connection.
        pub fn relay_sample_next(
            samples: Vec<RelaySample>, count: i64, refine: bool, chosen: Option<bool>, broken: bool,
        ) -> RelaySampleNext {
            use RelaySampleAction::*;
            let finish = RelaySampleNext { action: Finish, ms: 0, body: None };
            if broken && !refine || refine && samples.first().is_some_and(|r| r.status != 200) {
                return finish;
            }
            let mut ms = i64::from(i32::MAX);
            let mut body = None;
            for (index, sample) in (0u32..).zip(&samples) {
                if sample.status == 200 {
                    if index == 0 || sample.ms < ms { ms = sample.ms; }
                    body = Some(index);
                }
            }
            let action = if broken || chosen == Some(false) {
                Finish
            } else if samples.is_empty() {
                Read
            } else if refine && chosen.is_none() {
                Refine
            } else if (samples.len() as i64) < count {
                Read
            } else {
                Finish
            };
            RelaySampleNext { action, ms, body }
        }
        /// The HTTP route served beside a WebSocket hub. A mount point is
        /// retained only when the path ends in the hub segment.
        pub fn relay_http_target(scheme: &str, host: &str, path: &str, route: &str) -> Option<RelayHttpTarget> {
            if host.is_empty() { return None; }
            let scheme = match scheme {
                "wss" => "https",
                "ws" => "http",
                _ => return None,
            };
            let prefix = path.strip_suffix("/hub").unwrap_or_default();
            Some(RelayHttpTarget { scheme: scheme.into(), path: format!("{prefix}{route}") })
        }
        pub fn relay_shared_hub(url: &str, page: bool) -> String {
            if page { url.into() } else { shared_hub(url).into() }
        }
        pub fn relay_kept_elsewhere(url: &str) -> bool {
            official(url).is_some_and(|it| !it.is_home())
        }
        /// The relay map draws one line between each pair. Either report can
        /// establish that it is up. Prefer the first relay's measurement.
        pub fn relay_roads(said: Vec<RelayRoad>) -> Vec<RelayRoad> {
            let all = said.iter().map(|s| ((s.a.as_str(), s.b.as_str()), s)).collect::<HashMap<_, _>>();
            let mut roads = vec![];
            for (i, from) in OFFICIAL.iter().enumerate() {
                for to in &OFFICIAL[i + 1..] {
                    let (a, b) = (from.code, to.code);
                    let (ab, ba) = (all.get(&(a, b)), all.get(&(b, a)));
                    if ab.is_none() && ba.is_none() {
                        continue;
                    }
                    roads.push(RelayRoad {
                        a: a.into(),
                        b: b.into(),
                        up: ab.is_some_and(|it| it.up) || ba.is_some_and(|it| it.up),
                        ms: ab.and_then(|it| it.ms).or_else(|| ba.and_then(|it| it.ms)),
                    });
                }
            }
            roads
        }
        pub fn relay_visibility(shown: Vec<Shown>) -> Shown {
            if shown.contains(&Shown::All) {
                Shown::All
            } else if shown.contains(&Shown::InUse) {
                Shown::InUse
            } else {
                Shown::None
            }
        }
        /// A busy phone may also be away. A stale presence never overrides the last sighting.
        pub fn network_presence(here: bool, away: bool, busy: bool, seen: Option<i64>) -> Option<PersonPresence> {
            if !here && seen.is_none() {
                return None;
            }
            let online = here && !away;
            Some(PersonPresence { online, away: here && away && !busy, busy: here && busy, seen: if online { None } else { seen } })
        }
        /// A manual choice suppresses automatic picking only after acceptance. Returning
        /// to the bundled home, including by its former names, never contacts that name.
        pub fn network_relay_choice(selection: RelaySelection) -> RelayChoiceStepNow {
            let RelaySelection { typed, current, default_hub, ask_first, asked, checked, asks_pass, mine, decide, confirm, answer } = selection;
            use RelayChoiceStep::*;
            let Some(url) = tidy(typed) else {
                return RelayChoiceStepNow { step: Invalid, url: String::new(), pass: None };
            };
            let pass = answer.as_ref().and_then(|it| it.pass.as_deref()).map(|s| trim(s).to_owned());
            let step = if url.is_empty() || url == default_hub || former_hub(&url) {
                if current == default_hub { Keep } else { Home }
            } else if url == current {
                Keep
            } else if ask_first && asked.is_none() {
                Ask
            } else if asked == Some(false) {
                Declined
            } else if checked.is_none() {
                Check
            } else if checked == Some(false) {
                Failed
            } else if decide && answer.is_none() {
                Decide
            } else if confirm && answer.is_none() {
                Confirm
            } else if answer.is_some_and(|it| !it.yes) {
                Declined
            } else if asks_pass && pass.as_ref().is_none_or(String::is_empty) && !mine {
                NeedsPass
            } else {
                Move
            };
            RelayChoiceStepNow { step, url, pass }
        }
        /// The address signed into a home record can differ from the URL dialled
        /// (a hosted relay, or a build using an alternate default server).
        pub fn network_hub(here: RelayInUse, default_hub: &str, home: &str, temporary: bool) -> NetworkHub {
            let url = trim(here.url);
            let dialled = if url.is_empty() || former_hub(url) { home } else { url };
            let named = if url.is_empty() { default_hub } else { url };
            let address = if temporary { None } else { RelayInUse { url: named, id: here.id, own: here.own, via: here.via }.address() };
            NetworkHub {
                choice: Kept { name: "net_hub".into(), value: url.into() },
                dialled: dialled.into(),
                address,
                clear_helpers: !is_ghost_relay(url),
            }
        }
        /// An empty reply from a hosted relay makes no statement about Direct helpers.
        pub fn network_helpers(url: &str, helpers: Vec<String>) -> Option<Vec<String>> {
            (!helpers.is_empty() || !is_ghost_relay(url)).then_some(helpers)
        }
        /// Keep one address-book lookup per number, in batches of eight. For duplicate ids
        /// the last row wins, but the id keeps its first place in the contact list.
        pub fn network_peer_load(peers: Vec<Kept>) -> PeerLoad {
            let mut rows = vec![];
            let mut positions = HashMap::new();
            let mut seen = HashSet::new();
            let mut batches = vec![];
            for batch in peers.chunks(8) {
                let contact = batch.iter().filter(|p| !p.value.is_empty() && seen.insert(&p.value)).map(|p| p.value.clone()).collect::<Vec<_>>();
                if !contact.is_empty() {
                    batches.push(PeerBatch { contact });
                }
            }
            for (i, p) in (0u32..).zip(&peers) {
                let pos = *positions.entry(&p.name).or_insert_with(|| {
                    rows.push(i);
                    rows.len() - 1
                });
                rows[pos] = i;
            }
            PeerLoad { batches, rows }
        }
        /// The large seen-list replacement is marked separately for old phone readers.
        pub fn network_seen_mark(name: &str, units: i64, previous: &str) -> Option<Kept> {
            if units <= 16 * 1024 || (name != "fs_seen" && !name.starts_with("seen_env_")) {
                return None;
            }
            let next = crate::text::units::integer(previous).unwrap_or(0).wrapping_add(1);
            Some(Kept { name: "seen_whole".into(), value: next.to_string() })
        }
        /// The room follows the account key and the current hub together.
        pub fn network_room_action(board: bool, hub: bool, key: bool, same: bool) -> NetworkRoomAction {
            if !board || !hub || !key { NetworkRoomAction::Close }
            else if same { NetworkRoomAction::Keep }
            else { NetworkRoomAction::Open }
        }
        /// Before the read, current is absent. A stale read can use only a newer
        /// cached value for the same account, never its own result.
        pub fn network_key_action(here: bool, gone: bool, cached: bool, current: Option<bool>) -> NetworkKeyAction {
            use NetworkKeyAction::*;
            if !here || gone { return Absent; }
            match current {
                Some(true) => Publish,
                _ if cached => Cached,
                Some(false) => Absent,
                None => Read,
            }
        }
        pub fn network_event_peer(id: &str, name: Option<&str>, address: Option<&str>) -> String {
            let label = name.filter(|s| !s.is_empty()).or(address).unwrap_or_default();
            super::display::route_fallback(id, label)
        }
        /// Never spend a text on a route test unless SMS itself was selected.
        pub fn network_probe(only: Option<&str>) -> NetworkProbe {
            NetworkProbe { kind: "ping".into(), metered: only == Some("sms"), only: only.map(|route| vec![route.into()]) }
        }
        pub fn network_probe_outcome(sent: bool, acked: bool, held: bool) -> NetworkProbeOutcome {
            use NetworkProbeOutcome::*;
            if !sent { Failed } else if acked { Reached } else if held { Held } else { Sent }
        }
        /// Zero is reserved for a send that requests no completion.
        pub fn board_next_send(previous: u32) -> u32 {
            previous.wrapping_add(1).max(1)
        }
        pub fn board_lost() -> NetWent {
            NetWent::not(board::NotSent::Lost)
        }
        /// Callers know the recipient, then the address book, then just the id.
        /// The first known handle remains the fallback when none can reach them.
        pub fn board_peer(reaches: Vec<bool>) -> u32 {
            reaches.into_iter().position(|can| can).unwrap_or(0) as u32
        }
        /// A live handle keeps its number. Only a fresh handle can displace
        /// the one that has been quiet longest.
        pub fn board_line(number: Option<u32>, last: u32, held: u32) -> BoardLine {
            let next = number.unwrap_or_else(|| last.wrapping_add(1).max(1));
            BoardLine { number: next, last: if number.is_some() { last } else { next }, evict: number.is_none() && held >= MAX_LINES }
        }
        pub fn board_defaults() -> BoardDefaults {
            BoardDefaults {
                order: ["hub", "p2p", "lan", "sms"].into_iter().map(String::from).collect(),
                waiting: MAX_WAITING,
                used: board::USED_MOST as u32,
                small: board::SMALL as u32,
                lines: MAX_LINES,
                recent: 30,
            }
        }
        /// Which routes to list or ask for reachability. A named route can only be explicitly requested.
        pub fn board_candidates(
            routes: Vec<RouteCandidate>,
            order: Vec<String>,
            off: Vec<String>,
            sending: bool,
            starting: bool,
            metered: bool,
            only: Option<Vec<String>>,
        ) -> Vec<u32> {
            let mut rows: Vec<_> = (0u32..)
                .zip(&routes)
                .filter_map(|(i, r)| {
                    let take = if sending {
                        r.up && !off.contains(&r.id) && board::allows(&r.id, r.named, r.metered, metered, only.as_deref())
                    } else {
                        !r.named && (!starting || !off.contains(&r.id))
                    };
                    take.then_some(i)
                })
                .collect();
            rows.sort_by_key(|&i| board::rank(&order, &routes[i as usize].id));
            rows
        }
        /// Only the Direct route can produce a backlog that would hold up other routes.
        pub fn board_arrival(live_links: bool, waiting: u32) -> Option<BoardArrival> {
            (!live_links || waiting < MAX_WAITING).then_some(BoardArrival { attempt: 0, delay: 0 })
        }
        /// A failed core cannot schedule its own delivery. Its host holds the packet while it restarts.
        pub fn board_redeliver(failed: u32) -> Option<BoardArrival> {
            (failed < 9).then(|| BoardArrival { attempt: failed + 1, delay: SECOND << failed })
        }
    }
    turn {
        /// A phone's key store can be locked until the first unlock after a restart.
        /// A successful read or dropping the route cancels the outstanding retry.
        pub fn network_loaded(core: &mut Core, which: NetworkLoad, ready: bool) {
            let name = match which {
                NetworkLoad::Keys => "routes: unlock",
                NetworkLoad::Direct => "routes: direct",
            };
            if ready {
                core.not_later(name);
                core.net.start.loads.retain(|it| *it != which);
            } else {
                let again: fn(&mut Core) = match which {
                    NetworkLoad::Keys => |c| c.net.start.loads.push(NetworkLoad::Keys),
                    NetworkLoad::Direct => |c| c.net.start.loads.push(NetworkLoad::Direct),
                };
                core.later(name, 30 * SECOND, again);
            }
        }
    }
    feed {
        pub fn network_loads(core: &Core, _first: bool) -> Option<Vec<NetworkLoad>> {
            let pending = &core.net.start.loads;
            (!pending.is_empty()).then(|| pending.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json, json::Json};

    /// Flutter answers recorded before moving the choices from Net and Switchboard.
    fn before() -> Json {
        Json::read(include_str!("../../vectors/net_adapter_v1.json")).unwrap()
    }

    #[test]
    fn peer_fallback_and_the_live_line_limit_follow_the_old_handles() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/net_handles_v1.json")).unwrap();
        for row in cases["peers"].as_array().unwrap() {
            let mut handles = match row[0].as_str().unwrap() {
                "x" => vec![0, 2],
                "y" => vec![1],
                _ => vec![],
            };
            if row[1].as_bool().unwrap() {
                handles.push(3);
            }
            handles.push(4);
            let mask = row[2].as_i64().unwrap();
            let index = board_peer(handles.iter().map(|&i| mask & (1 << i) != 0).collect());
            assert_eq!(handles[index as usize], row[3]);
        }
        let mut held: Vec<(u64, u32)> = (0..254).map(|i| (i, i as u32 + 1)).collect();
        let mut last = 254;
        for row in cases["lines"].as_array().unwrap() {
            if let Some(key) = row[0].as_u64() {
                let number = held.iter().position(|(k, _)| *k == key).map(|i| held.remove(i).1);
                let plan = board_line(number, last, held.len() as u32);
                if plan.evict {
                    held.remove(0);
                }
                last = plan.last;
                held.push((key, plan.number));
                assert_eq!(plan.number, row[1]);
            } else {
                assert_eq!(row[1], 0);
            }
            assert_eq!(held[0].0, row[2]);
            assert_eq!(held.len(), row[3]);
        }
    }

    #[test]
    fn address_book_changes_match_the_old_switchboard() {
        use crate::net::{NetKey, net_book};
        let recorded = Json::read(include_str!("../../vectors/net_startup_v1.json")).unwrap();
        let mut core = Core::default();
        let mut expected = HashMap::new();
        for row in recorded.get("keys").unwrap().list().unwrap() {
            let [book, changes] = row.list().unwrap() else { panic!() };
            for change in changes.list().unwrap() {
                let [id, value] = change.list().unwrap() else { panic!() };
                let id = [id.str().unwrap().parse::<u8>().unwrap(); 16];
                if let Some(value) = value.int() {
                    expected.insert(id, [value as u8; 32]);
                } else {
                    expected.remove(&id);
                }
            }
            let rows = book
                .list()
                .unwrap()
                .iter()
                .map(|entry| {
                    let [id, value] = entry.list().unwrap() else { panic!() };
                    (crate::files::hex(&[id.int().unwrap() as u8; 16]), value.int().map(|v| [v as u8; 32]))
                })
                .collect::<Vec<_>>();
            net_book(&mut core, rows.iter().map(|(who, key)| NetKey { who, key: key.as_ref().map(|k| k.as_slice()) }).collect());
            assert_eq!(core.net.board.keys, expected);
        }
    }

    #[test]
    fn an_unanswered_relay_can_only_hold_open_other_probes_until_the_deadline() {
        let votes = vec![RelayVote { index: 1, cost: None }, RelayVote { index: 2, cost: Some(8) }, RelayVote { index: 2, cost: None }];
        assert_eq!(relay_choices_due(3, 0, votes.clone(), false), None);
        assert_eq!(relay_choices_due(3, 0, votes.clone(), true), Some(vec![0, 2]));
        assert_eq!(relay_choices_due(2, 0, votes, false), Some(vec![0, 2]));
        assert_eq!(super::super::using::relay_round_current(vec![&OFFICIAL[1].hub(), &OFFICIAL[0].hub()], "wss://gogho.st/hub"), 1);
    }

    #[test]
    fn a_hosted_relay_has_no_http_target_and_a_mounted_one_keeps_its_prefix() {
        let cases = Json::read(include_str!("../../vectors/net_http_v1.json")).unwrap();
        for row in cases.list().unwrap() {
            let [_, scheme, host, _, path, expected] = row.list().unwrap() else { panic!() };
            let plan = relay_http_target(scheme.str().unwrap_or_default(), host.str().unwrap_or_default(), path.str().unwrap_or_default(), "/peek");
            assert_eq!(plan.is_some(), !expected.is_null());
            if let Some(plan) = plan {
                let address = expected.str().unwrap();
                assert!(address.starts_with(&format!("{}://", plan.scheme)));
                assert!(address.ends_with(&format!("{}?q=Hello+world", plan.path)));
            }
        }
    }

    #[test]
    fn relay_map_keeps_one_link_and_the_shared_home() {
        let recorded = before();
        let mesh = recorded.get("mesh").unwrap();
        let input = mesh
            .get("input")
            .unwrap()
            .list()
            .unwrap()
            .iter()
            .map(|row| {
                let [a, b, up, ms] = row.list().unwrap() else { panic!() };
                RelayRoad { a: a.str().unwrap().into(), b: b.str().unwrap().into(), up: up.bool().unwrap(), ms: ms.int() }
            })
            .collect();
        let roads = relay_roads(input).into_iter().map(|it| json!([it.a, it.b, it.up, it.ms])).collect::<Vec<_>>();
        assert_eq!(Json::from(roads), *mesh.get("output").unwrap());
        for row in mesh.get("hubs").unwrap().list().unwrap() {
            let [url, shared, elsewhere] = row.list().unwrap() else { panic!() };
            let url = url.str().unwrap();
            assert_eq!(relay_shared_hub(url, false), shared.str().unwrap());
            assert_eq!(relay_shared_hub(url, true), url);
            assert_eq!(relay_kept_elsewhere(url), elsewhere.bool().unwrap());
        }
        assert_eq!(relay_visibility(vec![Shown::All, Shown::None, Shown::InUse]), Shown::All);
        assert_eq!(relay_visibility(vec![]), Shown::None);
    }

    #[test]
    fn a_present_phone_differs_from_a_last_sighting() {
        let recorded = before();
        for row in recorded.get("presence").unwrap().list().unwrap() {
            let [bits, want] = row.list().unwrap() else { panic!() };
            let i = bits.int().unwrap();
            let actual = network_presence(i & 1 != 0, i & 2 != 0, i & 4 != 0, (i & 8 != 0).then_some(44));
            assert_eq!(Json::from(actual.map(|p| json!([p.online, p.away, p.busy, p.seen]))), *want);
        }
        for row in recorded.get("writes").unwrap().list().unwrap() {
            let [key, length, before, after] = row.list().unwrap() else { panic!() };
            let old = before.str().unwrap();
            let mark = network_seen_mark(key.str().unwrap(), length.int().unwrap(), old);
            assert_eq!(mark.as_ref().map_or(old, |it| it.value.as_str()), after.str().unwrap());
        }
    }

    #[test]
    fn manual_relay_selection_can_return_home_without_a_probe() {
        use RelayChoiceStep::*;
        let recorded = before();
        let home = recorded.get_str("home").unwrap();
        let start = RelaySelection {
            typed: "",
            current: home,
            default_hub: home,
            ask_first: true,
            asked: None,
            checked: None,
            asks_pass: false,
            mine: false,
            decide: false,
            confirm: false,
            answer: None,
        };
        for row in recorded.get("relays").unwrap().list().unwrap() {
            let [typed, problem, declined, asked] = row.list().unwrap() else { panic!() };
            let choose = |asked| network_relay_choice(RelaySelection { typed: typed.str().unwrap(), asked, answer: None, ..start });
            let plan = choose(None);
            assert_eq!(plan.step == Invalid, problem.bool().unwrap());
            assert_eq!(plan.step == Ask, !asked.list().unwrap().is_empty());
            if plan.step == Ask {
                assert_eq!(asked.list().unwrap()[0].str(), Some(plan.url.as_str()));
                assert_eq!(choose(Some(false)).step == Declined, declined.bool().unwrap());
            }
        }
        let decide = |mine, pass: &str| {
            network_relay_choice(RelaySelection {
                typed: "relay.example",
                ask_first: false,
                checked: Some(true),
                asks_pass: true,
                mine,
                decide: true,
                confirm: true,
                answer: Some(RelayDecision { yes: true, pass: Some(pass.to_owned()) }),
                ..start
            })
        };
        assert_eq!(decide(false, " ").step, NeedsPass);
        assert_eq!(decide(true, "").step, Move);
        assert_eq!(decide(false, " secret ").pass.as_deref(), Some("secret"));
        assert_eq!(network_relay_choice(RelaySelection { current: "another", ..start }).step, Home);
        let here = RelayInUse { url: " ", id: None, own: None, via: None };
        let plan = network_hub(here, home, "test", false);
        assert_eq!(plan.dialled, "test");
        assert_eq!(plan.address.as_deref(), Some(home));
        assert_eq!(plan.choice.value, "");
        assert!(network_helpers("ghost-relay://room", vec![]).is_none());
        assert_eq!(network_helpers(home, vec![]), Some(vec![]));
    }

    #[test]
    fn a_named_route_needs_its_name_and_a_metered_route_needs_permission() {
        let recorded = before();
        let defaults = board_defaults();
        assert_eq!(json!([defaults.waiting as i64, defaults.used as i64, defaults.small as i64]), *recorded.get("limits").unwrap());
        for row in recorded.get("routes").unwrap().list().unwrap() {
            let [off, metered, only, want] = row.list().unwrap() else { panic!() };
            let ids = ["other", "sms", "named", "down", "hub", "lan"];
            let routes =
                ids.iter().map(|&id| RouteCandidate { id: id.into(), named: id == "named", metered: id == "sms", up: id != "down" }).collect();
            let off = if off.bool().unwrap() { vec!["hub".into()] } else { vec![] };
            let only = only.list().map(|ids| ids.iter().map(|id| id.str().unwrap().into()).collect());
            let rows = board_candidates(routes, defaults.order.clone(), off, true, false, metered.bool().unwrap(), only);
            assert_eq!(Json::from(rows.into_iter().map(|i| ids[i as usize]).collect::<Vec<_>>()), *want);
        }
        assert!(board_arrival(true, defaults.waiting).is_none());
        assert!(board_arrival(false, defaults.waiting).is_some());
        assert_eq!(board_redeliver(0), Some(BoardArrival { attempt: 1, delay: SECOND }));
        assert_eq!(board_redeliver(8), Some(BoardArrival { attempt: 9, delay: 256 * SECOND }));
        assert_eq!(board_redeliver(9), None);
    }

    #[test]
    fn failed_reads_are_requested_once_and_cancelled_on_unlock_or_reset() {
        use NetworkLoad::*;
        let mut d = crate::running::tests::Device::new([]);
        d.turn(|c| {
            network_loaded(c, Direct, false);
            network_loaded(c, Keys, false);
        });
        d.now += 30 * SECOND - 1;
        d.turn(|c| {
            assert_eq!(network_loads(c, false), None);
            network_loaded(c, Direct, true);
        });
        d.now += 1;
        assert_eq!(d.turn(|c| network_loads(c, false)), Some(vec![Keys]));
        assert_eq!(d.turn(|c| network_loads(c, false)), None);
        d.turn(|c| {
            network_loaded(c, Keys, false);
            super::super::start::reset(c);
        });
        d.now += 30 * SECOND;
        assert_eq!(d.turn(|c| network_loads(c, false)), None);
    }

    #[test]
    fn one_lookup_per_address_and_one_record_per_id() {
        let peer = |name: &str, value: &str| Kept { name: name.into(), value: value.into() };
        let mut peers = vec![peer("a", "1"), peer("b", "1"), peer("c", ""), peer("a", "2")];
        peers.extend((3..10).map(|id| peer(&id.to_string(), &id.to_string())));
        let plan = network_peer_load(peers);
        assert_eq!(plan.rows, [3, 1, 2, 4, 5, 6, 7, 8, 9, 10]);
        assert_eq!(plan.batches[0].contact, ["1", "2", "3", "4", "5", "6"]);
        assert_eq!(plan.batches[1].contact, ["7", "8", "9"]);
    }
    #[test]
    fn relay_ranking_and_repeated_http_samples_match_the_previous_transport() {
        let data = Json::read(include_str!("../../vectors/relay_handover_v1.json")).unwrap();
        for row in data.get("rank").unwrap().list().unwrap() {
            let [current, input, expected] = row.list().unwrap() else { panic!() };
            let costs = input
                .list()
                .unwrap()
                .iter()
                .map(|entry| {
                    let [i, c] = entry.list().unwrap() else { panic!() };
                    RelayCost { index: i.int().unwrap(), cost: c.int().unwrap() }
                })
                .collect();
            assert_eq!(Json::from(relay_finalists(current.int().unwrap(), costs)), *expected);
        }
        for row in data.get("timing").unwrap().list().unwrap() {
            let [choose, count, given, reads, expected] = row.list().unwrap() else { panic!() };
            let mut rows = vec![];
            let mut replies = given.list().unwrap().iter();
            let mut chosen = None;
            let mut broken = false;
            loop {
                let upcoming = relay_sample_next(rows.clone(), count.int().unwrap(), !choose.is_null(), chosen, broken);
                match upcoming.action {
                    RelaySampleAction::Read => {
                        let pair = replies.next().unwrap().list().unwrap();
                        if let [ms, status] = pair {
                            rows.push(RelaySample { ms: ms.int().unwrap(), status: status.int().unwrap() });
                        } else {
                            broken = true;
                        }
                    }
                    RelaySampleAction::Refine => chosen = choose.bool(),
                    RelaySampleAction::Finish => {
                        let result = upcoming.body.map(|i| json!([upcoming.ms, format!("body{}", i + 1)])).unwrap_or_default();
                        assert_eq!(result, *expected);
                        assert_eq!(rows.len() as i64 + i64::from(broken), reads.int().unwrap());
                        break;
                    }
                }
            }
        }
        assert_eq!(relay_probe_cost(&OFFICIAL[0].mesh(), 9, ""), Some(9));
        assert_eq!(relay_probe_cost(&OFFICIAL[1].mesh(), 9, ""), None);
        let links = r#"{"links":[{"url":"wss://deepspaceshipping.co/hub","up":true,"ms":17}]}"#;
        assert_eq!(relay_probe_cost(&OFFICIAL[1].mesh(), 9, links), Some(26));
        assert_eq!(relay_sampling(2, true).count, 1);
        assert_eq!(relay_sampling(1, true).count, 4);
        assert!(relay_sampling(2, false).refine);
    }
}

#[cfg(test)]
mod event_tests {
    use super::*;
    use serde_json::{Value, json};

    fn recorded() -> Value {
        serde_json::from_str(include_str!("../../vectors/net_events_dart_v1.json")).unwrap()
    }

    #[test]
    fn event_labels_metered_probe_and_delivery_match_dart() {
        let cases = recorded();
        for (i, kind) in ["ping", "loraHi", "voice", "Ping"].into_iter().enumerate() {
            let event = notice(kind).map(|n| match n {
                NetworkNotice::Test => "test",
                NetworkNotice::Radio => "radio",
            });
            assert_eq!(cases["events"][i], json!(event));
        }
        let names = [("abc", None, None), ("abcdefg", None, Some("")), ("1", Some(""), Some("home")), ("1", Some(" me "), Some("street"))];
        for (i, (id, name, address)) in names.into_iter().enumerate() {
            assert_eq!(cases["name"][i], network_event_peer(id, name, address));
        }
        for (i, only) in [None, Some("sms"), Some("hub"), Some("lan"), Some("lora"), Some("SMS")].into_iter().enumerate() {
            let p = network_probe(only);
            assert_eq!(cases["test"][i], json!([p.kind, p.metered, p.only]));
        }
        for i in 0..8 {
            let outcome = network_probe_outcome(i & 1 != 0, i & 2 != 0, i & 4 != 0);
            assert_eq!(cases["said"][i], format!("{outcome:?}").to_lowercase());
        }
    }

    #[test]
    fn own_room_and_key_reads_follow_the_active_account() {
        use NetworkKeyAction::*;
        let cases = recorded();
        for i in 0..16 {
            let (a, b, c, d) = (i & 1 != 0, i & 2 != 0, i & 4 != 0, i & 8 != 0);
            let room = network_room_action(a, b, c, d);
            assert_eq!(cases["room"][i], format!("{room:?}").to_lowercase());
            if i < 8 {
                let key = network_key_action(a, b, c, None);
                assert_eq!(cases["mine"][i], format!("{key:?}").to_lowercase());
            }
        }
        assert_eq!(network_key_action(true, false, false, Some(true)), Publish);
        assert_eq!(network_key_action(true, false, false, Some(false)), Absent);
        assert_eq!(network_key_action(true, false, true, Some(false)), Cached);
        assert_eq!(network_key_action(false, false, true, Some(false)), Absent);
        assert_eq!(network_key_action(true, true, true, Some(true)), Absent);
    }

    #[test]
    fn awaited_sends_never_use_zero() {
        assert_eq!(board_next_send(0), 1);
        assert_eq!(board_next_send(u32::MAX), 1);
        assert_eq!(board_next_send(31), 32);
        let lost = board_lost();
        assert!(lost.via.is_none() && !lost.acked && !lost.held);
        assert_eq!(lost.tried[0].why, Some(board::NotSent::Lost));
    }
}
