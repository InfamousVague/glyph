//! Which relay the account uses: how those there are stand, and the nearest of Uplink's own, which the app moves to by
//! itself unless the person chose another.
use super::visits::RelayMet;
use super::{fallback, outside, visits};
use crate::relays::choice::{Do, Measured, NotAdded, OFFICIAL, Relays, Shown, official};
use crate::relays::visit::{Answer, Why};
use crate::relays::wire::RelayAt;
use crate::running::{Core, relay_added, relay_use, relays_measure};
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

wire! {
    /// How one of Uplink's own relays took being measured.
    pub struct RelayMeasured<'a> {
        pub hub: &'a str,
        pub how: RelayMeasure,
        /// How long it took, in milliseconds, and what it says at `/mesh`.
        pub ms: i64,
        pub mesh: &'a str,
    }
    pub struct RelayLinkIs {
        /// The code of the relay it is to.
        pub to: String,
        pub up: bool,
        pub ms: Option<i64>,
    }
    /// How a relay stands, as it was last asked.
    pub struct RelayStands {
        /// Its hub's address.
        pub hub: String,
        /// Whether it is known; what follows says nothing otherwise.
        pub known: bool,
        pub up: bool,
        pub ms: Option<i64>,
        /// For Uplink's own, its links to the others.
        pub links: Vec<RelayLinkIs>,
        /// For one that was added: whether it passes packets on to other relays, and where it says it is.
        pub talks: bool,
        pub place: Option<RelayAt>,
    }
    pub struct RelayLabel {
        pub kind: RelayLabelKind,
        pub value: String,
    }
    pub struct AddedUpdate {
        pub hub: String,
        pub row: Option<u32>,
    }
    pub struct AddedChanges {
        pub urls: Vec<String>,
        pub changes: Vec<AddedUpdate>,
        pub changed: bool,
    }
    pub struct OfficialUpdate {
        pub code: String,
        pub row: Option<u32>,
    }
    pub struct RelayMoveChoice {
        pub address: String,
        pub temporary: bool,
    }
    pub struct RelaysNow {
        /// Those that changed.
        pub relays: Vec<RelayStands>,
        /// All that the person added, by their hubs; none where that did not change.
        pub added: Option<Vec<String>>,
    }
}

names! {
    pub enum RelayLabelKind { DefaultHub, City, HostedHere, HostedAway, Home, Custom }
    pub enum RelayMeasure {
        Took,
        Silent,
        /// It could not be asked, which says nothing of the relay.
        Unknown,
    }
    pub enum RelayNotAdded {
        NoAddress,
        /// It is one of Uplink's own, which are there already.
        Official,
        TooMany,
        /// No relay answered there.
        NoAnswer,
    }
    /// Why the app moves to another relay by itself.
    pub enum RelayUse {
        /// It is nearer.
        Nearer,
        /// None of Uplink's own answers, and a circle has relays: over one of them to another, or straight to its only one.
        OverHop,
        Straight,
        /// Uplink's own answer again.
        Back,
    }
}

calls! {
    now {
        pub fn relay_listening(close: i64, listening: bool) -> Shown {
            if close > 0 { Shown::All } else if listening { Shown::InUse } else { Shown::None }
        }
        pub fn relay_automatic(page: bool, enabled: bool, attached: bool) -> bool {
            !page && enabled && attached
        }
        /// Merge one feed delta into the oldest-first list. Drop cached answers
        /// for relays no longer in the list, even with no new measurement.
        pub fn relay_added_updates(previous: Vec<String>, held: Vec<String>, now: RelaysNow) -> AddedChanges {
            let mut changed = now.added.is_some();
            let urls = now.added.unwrap_or(previous);
            let mut changes = Vec::new();
            for (i, relay) in now.relays.into_iter().enumerate() {
                if urls.contains(&relay.hub) {
                    changes.push(AddedUpdate { hub: relay.hub, row: relay.known.then_some(i as u32) });
                    changed = true;
                }
            }
            for hub in held {
                if !urls.contains(&hub) { changes.push(AddedUpdate { hub, row: None }); }
            }
            AddedChanges { urls, changes, changed }
        }
        /// A label for an added relay omits the scheme's default port.
        pub fn relay_host_label(url: &str, scheme: &str, host: &str, port: Option<u32>) -> String {
            if host.is_empty() { return url.into(); }
            let default = if scheme == "ws" { 80 } else { 443 };
            port.filter(|p| *p != default).map_or_else(|| host.into(), |p| format!("{host}:{p}"))
        }
        pub fn relay_use_label(url: &str, default_hub: &str, here: Option<&str>, host: Option<&str>, port: Option<u32>) -> RelayLabel {
            use RelayLabelKind::*;
            let (kind, value) = if url == default_hub { (DefaultHub, String::new()) }
            else if let Some(place) = official(url).filter(|it| !it.is_home()) { (City, place.city.into()) }
            else if let Some(it) = crate::relays::address::Hosted::read(url) {
                if Some(it.relay.as_str()) == here { (HostedHere, String::new()) } else { (HostedAway, crate::text::units::start(&it.relay, 8)) }
            } else {
                let host = host.unwrap_or(url);
                let title = port.map_or_else(|| host.into(), |p| format!("{host}:{p}"));
                (if crate::relays::choice::is_home(url) { Home } else { Custom }, title)
            };
            RelayLabel { kind, value }
        }
        /// The released host used one-character uppercasing and two ASCII letters.
        pub fn relay_flag(iso: &str) -> String {
            let mut out = String::new();
            if iso.chars().count() != 2 { return out; }
            for c in iso.chars() {
                let mut upper = c.to_uppercase();
                let Some(letter) = upper.next().filter(char::is_ascii_uppercase) else { return String::new() };
                if upper.next().is_some() { return String::new(); }
                out.push(char::from_u32(0x1f1e6 + letter as u32 - 'A' as u32).unwrap());
            }
            out
        }
        pub fn relay_failure_line(why: &str) -> String {
            use crate::text::units;
            let first = units::trim(why.split_once('\n').map_or(why, |(line, _)| line));
            if units::length(first) > 120 { format!("{}…", units::start(first, 120)) } else { first.into() }
        }
        pub fn relay_official_updates(relays: Vec<RelayStands>) -> Vec<OfficialUpdate> {
            (0u32..).zip(relays).filter_map(|(i, row)| Some(OfficialUpdate {
                code: official(&row.hub)?.code.into(), row: row.known.then_some(i),
            })).collect()
        }
        pub fn relay_round_current(hubs: Vec<&str>, using: &str) -> i64 {
            let Some(current) = official(using) else { return -1 };
            hubs.iter().position(|hub| official(hub) == Some(current)).map_or(-1, |i| i as i64)
        }
        pub fn relay_move_choice(hub: &str, home: &str, why: RelayUse) -> RelayMoveChoice {
            RelayMoveChoice { address: if hub == home { String::new() } else { hub.into() }, temporary: why != RelayUse::Nearer }
        }
    }
    turn {
        /// Begins with the relays the person added. With `picks` the app looks for a nearer relay by itself from now on, as long
        /// as it may.
        pub fn relays_begin(core: &mut Core, picks: bool) {
            let using = core.net.homes.link().and_then(|link| core.net.links.link(link)).map(|it| it.url.clone());
            let sequence = core.net.using.sequence;
            core.net.using = Using { relays: Relays::new(core.now, core.kept(ADDED), picks), sequence, ..Using::default() };
            is(core, using.as_deref());
            work(core, None);
        }
        /// Which of them someone is looking at.
        pub fn relays_shown(core: &mut Core, shown: Shown) {
            let now = core.now;
            core.net.using.relays.show(now, shown);
            work(core, None);
        }
        /// The app came into sight, or went.
        pub fn relays_sight(core: &mut Core, in_sight: bool) {
            let now = core.now;
            core.net.using.relays.sight(now, in_sight);
            work(core, None);
        }
        /// Asks the one in use now, where anyone sees how it stands: the way to it is another.
        pub fn relays_ask(core: &mut Core) {
            let now = core.now;
            core.net.using.relays.ask_now(now);
            work(core, None);
        }
        /// Looks for a nearer relay now, as the app does by itself from time to time.
        pub fn relays_look(core: &mut Core) {
            look(core);
        }
        /// Begin a group of concurrent probes. A late answer must never stand for a later round on the same relay.
        pub fn relay_round_begin(core: &mut Core, hubs: Vec<String>, current: &str) -> u32 {
            let now = core.now;
            let using = &mut core.net.using;
            using.sequence = using.sequence.wrapping_add(1);
            let number = using.sequence;
            let current = official(current).map_or_else(|| current.to_owned(), |relay| relay.hub());
            using.rounds.push(Round::new(number, now, hubs, current));
            number
        }
        /// One completed probe, or none when the transport stopped before reporting them all.
        pub fn relay_round_said(core: &mut Core, number: u32, answer: Option<RelayMeasured>) -> bool {
            let now = core.now;
            let using = &mut core.net.using;
            let Some(round) = using.rounds.iter_mut().find(|it| it.number == number) else { return false };
            let took = round.answer(now, answer);
            using.publish(now);
            work(core, None);
            took
        }
        /// What came of measuring some of those that `relays_measure` named, each once.
        pub fn relays_measured(core: &mut Core, all: Vec<RelayMeasured>) {
            for it in all {
                core.net.using.relays.measured(it.hub, &measured(it.how, it.ms, it.mesh));
            }
            work(core, None);
        }
        /// Adds a relay at the address the person typed, once one answers there: `relay_added` says under `number` what came
        /// of it.
        pub fn relay_add(core: &mut Core, number: u32, typed: &str) {
            let using = &mut core.net.using;
            let address = using.relays.add(typed);
            using.adding.entry(address).or_default().push(number);
            work(core, None);
        }
        pub fn relay_remove(core: &mut Core, address: &str) {
            core.net.using.relays.remove(address);
            work(core, None);
        }
    }
    feed {
        /// Uplink's own relays, and those the person added.
        pub fn relays(core: &Core, first: bool) -> Option<RelaysNow> {
            let using = &core.net.using;
            let added = (first || using.listed).then(|| using.relays.added().to_vec());
            let own = OFFICIAL.iter().map(|it| it.hub());
            let all = own.chain(using.relays.added().iter().cloned()).filter(|it| first || using.changed.contains(it));
            let relays: Vec<_> = all.map(|hub| using.stands(hub)).filter(|it| !first || it.known).collect();
            (first || added.is_some() || !relays.is_empty()).then_some(RelaysNow { relays, added })
        }
    }
}

/// What the relays the person added are kept under.
pub const ADDED: &str = "net_relays";

fn measured(how: RelayMeasure, ms: i64, mesh: &str) -> Measured<'_> {
    match how {
        RelayMeasure::Took => Measured::Took(ms, mesh),
        RelayMeasure::Silent => Measured::Silent,
        RelayMeasure::Unknown => Measured::Unknown,
    }
}

/// Each group has a separate deadline. A reply from the active relay updates its indicator immediately.
struct Round {
    number: u32,
    current: String,
    open: Vec<String>,
    pending: Vec<(String, RelayMeasure, i64, String)>,
    deadline: i64,
    gather: Option<i64>,
}

impl Round {
    fn new(number: u32, now: i64, open: Vec<String>, current: String) -> Self {
        Self { number, current, open, pending: Vec::new(), deadline: now + 12_000, gather: None }
    }

    fn wake(&self) -> i64 {
        self.gather.map_or(self.deadline, |at| at.min(self.deadline))
    }

    fn answer(&mut self, now: i64, answer: Option<RelayMeasured>) -> bool {
        let Some(one) = answer else {
            self.deadline = now;
            return false;
        };
        let Some(i) = self.open.iter().position(|it| it == one.hub && now < self.deadline) else { return false };
        self.pending.push((self.open.remove(i), one.how, one.ms, one.mesh.to_owned()));
        self.gather.get_or_insert(now + 80);
        if one.hub == self.current || self.open.is_empty() {
            self.gather = Some(now);
        }
        true
    }

    fn ready(&mut self, now: i64) -> Vec<(String, RelayMeasure, i64, String)> {
        if self.wake() > now {
            return Vec::new();
        }
        if self.deadline <= now {
            self.pending.extend(self.open.drain(..).map(|hub| (hub, RelayMeasure::Unknown, 0, String::new())));
        }
        self.gather = None;
        std::mem::take(&mut self.pending)
    }
}

pub struct Using {
    pub relays: Relays,
    sequence: u32,
    rounds: Vec<Round>,
    /// Who waits for a relay to be added, by its address.
    adding: HashMap<String, Vec<u32>>,
    changed: HashSet<String>,
    listed: bool,
}

impl Default for Using {
    fn default() -> Self {
        let (adding, changed) = Default::default();
        Self { relays: Relays::new(0, "", false), sequence: 0, rounds: Vec::new(), adding, changed, listed: false }
    }
}

impl Using {
    pub fn wake(&self) -> Option<i64> {
        self.relays.wake().into_iter().chain(self.rounds.iter().map(Round::wake)).min()
    }

    fn publish(&mut self, now: i64) {
        for round in &mut self.rounds {
            for (hub, how, ms, mesh) in round.ready(now) {
                self.relays.measured(&hub, &measured(how, ms, &mesh));
            }
        }
        self.rounds.retain(|it| !it.open.is_empty());
    }

    pub fn look(&mut self) {
        (self.changed, self.listed) = self.relays.changed();
    }

    pub fn settle(&mut self) {
        self.changed.clear();
        self.listed = false;
    }

    fn stands(&self, hub: String) -> RelayStands {
        let reach = self.relays.reach(&hub);
        let known = reach.is_some();
        let it = reach.cloned().unwrap_or_default();
        let links = it.links.into_iter().map(|link| RelayLinkIs { to: link.to.into(), up: link.up, ms: link.ms }).collect();
        RelayStands { hub, known, up: it.up, ms: it.ms, links, talks: it.talks, place: it.place }
    }
}

/// Has done what the relays want done; `met` is what was just heard of one that was asked.
pub fn work(core: &mut Core, met: Option<&RelayMet>) {
    let mut hubs = Vec::new();
    loop {
        let all = core.net.using.relays.todo();
        if all.is_empty() {
            break;
        }
        for one in all {
            match one {
                Do::Measure(hub) => hubs.push(hub),
                Do::Check(address) => {
                    let of = address.clone();
                    visits::check(core, &address, move |core, met| checked(core, &of, met));
                }
                Do::Keep(all) => core.keep(ADDED, all),
                Do::Added(address, how) => {
                    let no = how.err().map(|no| match no {
                        NotAdded::NoAddress => RelayNotAdded::NoAddress,
                        NotAdded::Official => RelayNotAdded::Official,
                        NotAdded::TooMany => RelayNotAdded::TooMany,
                        NotAdded::Why(_) => RelayNotAdded::NoAnswer,
                    });
                    let met = met.filter(|_| no == Some(RelayNotAdded::NoAnswer));
                    for number in core.net.using.adding.remove(&address).unwrap_or_default() {
                        relay_added(core, number, no, met.and_then(|it| it.why), met.and_then(|it| it.said.as_deref()));
                    }
                }
                Do::Look => look(core),
                Do::Use(it) => {
                    let (hub, from) = (it.hub(), core.net.using.relays.using.clone());
                    // The person may have chosen meanwhile, or a call may have begun.
                    outside::may_move(core, move |core, may| {
                        if may && core.net.using.relays.using == from {
                            relay_use(core, &hub, RelayUse::Nearer, "", |_, _| {});
                        }
                    });
                }
            }
        }
    }
    if !hubs.is_empty() {
        relays_measure(core, hubs);
    }
    fallback::said(core);
}

fn look(core: &mut Core) {
    outside::may_move(core, |core, may| {
        if may {
            let now = core.now;
            core.net.using.relays.look(now);
            work(core, None);
        }
    });
}

fn checked(core: &mut Core, address: &str, met: visits::Met) {
    let answer = match &met.what {
        Ok(Answer::Relay(hello)) => Ok((met.took, &**hello)),
        Ok(Answer::Found(_)) => Err(Why::NoRelay),
        Err(why) => Err(why.clone()),
    };
    core.net.using.relays.checked(address, answer);
    work(core, Some(&(&met).into()));
}

/// The account uses another relay now, or none.
pub fn is(core: &mut Core, url: Option<&str>) {
    core.net.using.relays.using = url.unwrap_or_default().into();
}

pub fn woke(core: &mut Core) {
    let now = core.now;
    core.net.using.publish(now);
    core.net.using.relays.woke(now);
    work(core, None);
}

/// The hubs of those of Uplink's own that answered; none where none could be asked.
pub fn up(core: &Core) -> Option<Vec<String>> {
    let relays = &core.net.using.relays;
    let known: Vec<_> = OFFICIAL.iter().map(|it| it.hub()).filter_map(|hub| Some((relays.reach(&hub)?.up, hub))).collect();
    (!known.is_empty()).then(|| known.into_iter().filter(|(up, _)| *up).map(|(_, hub)| hub).collect())
}

pub fn is_official(url: &str) -> bool {
    official(url).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json, json::Json};

    #[test]
    fn relay_answers_arrive_in_the_same_batches_until_the_deadline() {
        let recorded = Json::read(include_str!("../../vectors/net_timers_v1.json")).unwrap();
        for test in recorded.get("measure").unwrap().list().unwrap() {
            let [times, expected] = test.list().unwrap() else { panic!() };
            let names = ["a", "b", "c", "d", "e", "f"];
            let mut round = Round::new(1, 0, names.map(String::from).to_vec(), "a".into());
            let mut arrivals = names.into_iter().zip(times.list().unwrap()).map(|(name, at)| (at.int().unwrap(), name)).collect::<Vec<_>>();
            arrivals.sort_unstable();
            let mut batches = vec![];
            let mut publish = |round: &mut Round, at| {
                let mut answers = Vec::new();
                for (hub, how, ms, _) in round.ready(at) {
                    let kind = match how {
                        RelayMeasure::Silent => "silent",
                        RelayMeasure::Took => "took",
                        RelayMeasure::Unknown => "unknown",
                    };
                    answers.push(json!([hub, kind, ms]));
                }
                if !answers.is_empty() {
                    batches.push(json!([at, answers]));
                }
            };
            for (at, hub) in arrivals {
                while !round.open.is_empty() && round.wake() <= at {
                    let due = round.wake();
                    publish(&mut round, due);
                }
                let (how, ms) = if hub == "c" { (RelayMeasure::Silent, 0) } else { (RelayMeasure::Took, at) };
                let one = RelayMeasured { hub, how, ms, mesh: "" };
                assert_eq!(round.answer(at, Some(one)), at < 12_000);
                publish(&mut round, at);
            }
            assert_eq!(Json::from(batches), *expected);
        }
    }

    #[test]
    fn a_late_probe_does_not_answer_for_the_next_round() {
        let mut d = crate::running::tests::Device::new([]);
        let start = |c: &mut Core| relay_round_begin(c, vec!["a".into()], "a");
        let first = d.turn(start);
        d.now += 12_000;
        let second = d.turn(start);
        let send = |c: &mut Core, n| relay_round_said(c, n, Some(RelayMeasured { hub: "a", how: RelayMeasure::Took, ms: 2, mesh: "" }));
        assert!(!d.turn(|c| send(c, first)));
        assert!(d.turn(|c| send(c, second)));
        assert!(!d.turn(|c| send(c, second)));
        assert!(d.core.net.using.rounds.is_empty());
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;
    use serde_json::{Value, json};

    fn recorded() -> Value {
        serde_json::from_str(include_str!("../../vectors/net_relay_views_dart_v1.json")).unwrap()
    }
    #[test]
    fn labels_and_limits_match_the_dart_view() {
        let expected = recorded();
        for (i, (scheme, host, port)) in
            [("ws", "node.example", Some(80)), ("wss", "node.example", Some(443)), ("wss", "node.example", Some(88)), ("", "", None)]
                .into_iter()
                .enumerate()
        {
            assert_eq!(expected["hosts"][i], relay_host_label("invalid", scheme, host, port));
        }
        for row in expected["flags"].as_array().unwrap() {
            assert_eq!(row[1], relay_flag(row[0].as_str().unwrap()));
        }
        for (i, text) in ["   word  \nsecond".to_string(), "x".repeat(120), "x".repeat(121)].into_iter().enumerate() {
            assert_eq!(expected["lines"][i], relay_failure_line(&text));
        }
        let official = &OFFICIAL[1];
        assert_eq!(relay_use_label(&official.hub(), "", None, None, None).value, official.city);
        assert_eq!(relay_use_label("hub", "hub", None, None, None).kind, RelayLabelKind::DefaultHub);
        assert_eq!(relay_use_label("wss://node.example:443", "", None, Some("node.example"), Some(443)).value, "node.example:443");
    }
    #[test]
    fn a_removed_relay_drops_its_old_answer() {
        let expected = recorded();
        let relay = |hub: &str, known| RelayStands { hub: hub.into(), known, up: true, ms: None, links: vec![], talks: false, place: None };
        let previous = ["a", "b", "gone", "off"].map(String::from).to_vec();
        let now = RelaysNow {
            added: Some(["b", "a", "c", "off"].map(String::from).to_vec()),
            relays: vec![relay("off", false), relay("b", true), relay("gone", true)],
        };
        let plan = relay_added_updates(previous.clone(), previous, now);
        assert!(plan.changed);
        let mut held = json!({"a":"one","b":"two","gone":"gone","off":"gone"});
        for update in plan.changes {
            if let Some(i) = update.row {
                assert_eq!(i, 1);
                held[update.hub] = "new".into();
            } else {
                held.as_object_mut().unwrap().remove(&update.hub);
            }
        }
        assert_eq!(held, expected["held"]);
        let placed: Vec<_> = plan.urls.into_iter().filter(|id| held.get(id).is_some()).collect();
        assert_eq!(json!(placed), expected["placed"]);
        use crate::net::direct::direct_linked;
        let links = vec!["me", "other", "me"];
        for (i, who) in [Some("me"), Some("other"), Some("third"), None].into_iter().enumerate() {
            assert_eq!(expected["linked"][i], direct_linked(links.clone(), "me", who));
        }
        assert_eq!(expected["linked"][4], direct_linked(vec!["me"], "me", None));
    }
}
