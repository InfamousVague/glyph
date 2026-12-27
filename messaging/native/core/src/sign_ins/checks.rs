//! Whether each network that is signed in to still answers, and keeping it so.
//!
//! Being signed in says nothing of the connection. So each network is asked every few minutes, says itself as its connection
//! goes and comes, and is begun afresh where it stays down although this device is online. What asking costs the service is
//! each network's own to see to. [`Helper`] keeps the program running that some of them need.
use super::{MINUTE, SECOND, whole};
use crate::json::Json;
use crate::text::units;
use serde::{Deserialize, Serialize};
use std::mem::take;

/// How often a network is asked while the app can be seen, and while it can't. One that is down is asked at every look.
const EVERY: [i64; 2] = [5 * MINUTE, 15 * MINUTE];
/// How often it is looked at which are due.
const LOOK: [i64; 2] = [MINUTE, 5 * MINUTE];
/// Past the time of a look by this much, the device was asleep.
const SLEPT: i64 = 2 * MINUTE;
/// How long an answer may take.
const WAIT: i64 = 45 * SECOND;
/// How soon after one of their own the person may have another check.
const BY_HAND: i64 = 10 * SECOND;
/// Down for this long is no longer a moment.
const LONGER: i64 = 3 * MINUTE;

/// How long a connection is down before it is begun afresh, once its own tries have had their time. Services mind an app
/// that keeps knocking.
pub(super) fn begin_after(begins: u32) -> i64 {
    match begins {
        0 => 10 * MINUTE,
        1 => 30 * MINUTE,
        _ => 60 * MINUTE,
    }
}

#[test]
fn check_deadlines() {
    let times = Json::read(include_str!("../../vectors/signin_timing_v1.json")).unwrap();
    assert_eq!(times.get("slow").and_then(Json::int), Some(LONGER));
    assert_eq!(times.get("visible").and_then(Json::int), Some(EVERY[0]));
    assert_eq!(times.get("away").and_then(Json::int), Some(EVERY[1]));
    for case in times.get("again").unwrap().list().unwrap() {
        let row = case.list().unwrap();
        assert_eq!(begin_after(row[0].int().unwrap() as u32), row[1].int().unwrap());
    }
}

/// How a network's connection stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stands {
    /// Not signed in to, or it has no way to say.
    Nowhere,
    /// Not connected yet since the app started.
    Connecting,
    Up,
    /// It looks open, but the service gave no answer.
    Silent,
    /// Lost a moment ago: it comes back by itself.
    Lost,
    Down,
    /// This device has no network to reach it over.
    Offline,
    /// The service will not have this device for now, and says why.
    Held,
}

/// What a network said of its connection.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub connected: bool,
    /// The service answered lately, by any road, and when, and how long it took.
    pub answered: bool,
    pub heard: Option<i64>,
    pub took: Option<i64>,
    /// Why the service will not have this device for now, in its words.
    pub held: Option<String>,
    /// Its app on the phone has not been opened in a long while, after which it lets this device go.
    pub phone_idle: bool,
    /// The workspaces that are not connected, by their ids.
    pub out: Vec<String>,
}

impl Answer {
    /// What a helper answers to `ping`. One that does not know that word is asked for its `status`, which says only whether
    /// it is connected.
    pub fn read(said: &Json, status: bool) -> Self {
        let yes = |key| said.get(key).and_then(Json::bool) == Some(true);
        let number = |key| said.get(key).and_then(whole);
        let connected = said.get("connected").filter(|it| !it.is_null()).map_or_else(|| yes("logged_in"), |_| yes("connected"));
        let words = |it: &Json| it.text().map_or_else(|| it.to_string(), Into::into);
        let parts = said.get("workspaces").and_then(Json::list).filter(|_| !status).unwrap_or_default();
        let out = parts.iter().filter(|it| it.map().is_some() && it.get("connected").and_then(Json::bool) != Some(true));
        Self {
            connected,
            answered: if status { connected } else { yes("answered") },
            heard: number("heard"),
            took: number("ms"),
            held: said.get("held").and_then(Json::text).map(|it| units::trim(&it).to_owned()).filter(|it| !it.is_empty()),
            phone_idle: yes("phone_idle"),
            out: out.map(|it| words(it.get("id").unwrap_or(&Json::Null))).collect(),
        }
    }
}

/// What is to be done, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Ask a network, under this number, for `answered`. `by_hand` has it ask the service itself, where it can.
    Ask { number: u32, id: String, by_hand: bool },
    /// This device was asleep: the network looks to its connection.
    Slept(String),
    /// Begin the network's connection afresh, and say with `begun` that it was. Not while anything asked of it is not
    /// answered yet, nor during a call: it is asked again at the next look.
    Begin(String),
    /// What `stands`, `answer` or `asking` says is another.
    Changed,
}

/// What is known of one network's connection.
#[derive(Default, Serialize, Deserialize)]
struct Link {
    id: String,
    up: Option<bool>,
    answer: Option<Answer>,
    checked: Option<i64>,
    by_hand: Option<i64>,
    lost: Option<i64>,
    begun: Option<i64>,
    begins: u32,
    was_up: bool,
    /// The number it is asked under now, and until when it may answer.
    asking: Option<(u32, i64)>,
}

impl Link {
    fn set(&mut self, up: bool, now: i64) {
        self.up = Some(up);
        if up {
            (self.lost, self.begun, self.begins, self.was_up) = (None, None, 0, true);
        } else {
            self.lost.get_or_insert(now);
        }
    }
}

/// The networks signed in to on this device that can say how they are.
#[derive(Default, Serialize, Deserialize)]
pub struct Checks {
    links: Vec<Link>,
    /// This device has a network of its own ([`is_network`]). It is to be right whenever an answer is told.
    pub online: bool,
    /// Nothing is known to be reached over any.
    offline: bool,
    away: bool,
    /// It was away since the last look.
    was_away: bool,
    looked: Option<i64>,
    number: u32,
    #[serde(skip)]
    out: Vec<Do>,
}

impl Checks {
    pub fn todo(&mut self) -> Vec<Do> {
        take(&mut self.out)
    }
    /// When `tick` is to be called next. With no network signed in to, never.
    pub fn wake(&self) -> Option<i64> {
        let look = self.looked.map(|at| at + LOOK[usize::from(self.away)]);
        self.links.iter().filter_map(|it| Some(it.asking?.1)).chain(look).min()
    }
    pub fn tick(&mut self, now: i64) {
        let late: Vec<_> = self.links.iter().filter_map(|it| it.asking).filter(|it| it.1 <= now).collect();
        for (number, _) in late {
            self.answered(number, None, now);
        }
        if self.looked.is_some_and(|at| at + LOOK[usize::from(self.away)] <= now) {
            self.look(now);
        }
    }
    /// The app can be seen again, or no more. Come back to, it looks at once.
    pub fn seen(&mut self, seen: bool, now: i64) {
        let back = seen && self.away;
        self.away = !seen;
        self.was_away |= self.away;
        if back && self.looked.is_some() {
            self.look(now);
        }
    }
    /// Which networks are signed in to. A new one is asked at once, and what was known of one that is gone was that
    /// account's.
    pub fn signed_in(&mut self, ids: &[String], now: i64) {
        self.follow(ids, now, true);
    }
    pub(super) fn follow(&mut self, ids: &[String], now: i64, newly_signed_in: bool) {
        let before = self.links.len();
        self.links.retain(|it| ids.contains(&it.id));
        let mut changed = before != self.links.len();
        for id in ids {
            if self.link(id).is_none() {
                self.links.push(Link { id: id.clone(), ..Link::default() });
                changed = true;
            }
            if newly_signed_in && self.link(id).is_some_and(|l| l.checked.is_none()) {
                self.check(id, false, now);
            }
        }
        self.looked = if ids.is_empty() { None } else { self.looked.or(Some(now)) };
        if changed {
            self.out.push(Do::Changed);
        }
    }
    pub(super) fn ids(&self) -> impl Iterator<Item = &str> {
        self.links.iter().map(|link| link.id.as_str())
    }
    // A network can report a connection before the app begins following the full list.
    pub(super) fn ensure(&mut self, id: &str) {
        if self.link(id).is_none() {
            self.links.push(Link { id: id.into(), ..Link::default() });
        }
    }
    pub(super) fn forget(&mut self, id: &str) {
        let had = self.links.len();
        self.links.retain(|l| l.id != id);
        if self.links.is_empty() {
            self.looked = None;
        }
        if had != self.links.len() {
            self.out.push(Do::Changed);
        }
    }

    /// Looks at every network, asks those that are due and begins afresh those that have been down too long.
    pub fn look(&mut self, now: i64) {
        if self.links.is_empty() {
            self.looked = None;
            return;
        }
        let gap = now - self.looked.replace(now).unwrap_or(now);
        let slept = gap > LOOK[usize::from(self.away || self.was_away)] + SLEPT;
        self.was_away = self.away;
        let every = EVERY[usize::from(self.away)];
        for i in 0..self.links.len() {
            let link = &mut self.links[i];
            if slept {
                self.out.push(Do::Slept(link.id.clone()));
            }
            let silent = link.answer.as_ref().is_some_and(|it| !it.answered);
            if slept || silent || link.up != Some(true) || link.checked.is_none_or(|at| now - at >= every) {
                self.ask(i, false, now);
            }
        }
    }
    /// Asks a network now: `by_hand` where the person wants to know, and otherwise as a page that shows it opens. One asked a
    /// moment ago is not asked again.
    pub fn check(&mut self, id: &str, by_hand: bool, now: i64) {
        let Some(i) = self.links.iter().position(|it| it.id == id) else { return };
        let link = &mut self.links[i];
        let (last, wait) = if by_hand { (link.by_hand, BY_HAND) } else { (link.checked, MINUTE) };
        if last.is_some_and(|at| now - at < wait) {
            return;
        }
        if by_hand {
            link.by_hand = Some(now);
        }
        self.ask(i, by_hand, now);
    }
    fn ask(&mut self, i: usize, by_hand: bool, now: i64) {
        let link = &mut self.links[i];
        if link.asking.is_none() {
            self.number = self.number.wrapping_add(1);
            link.asking = Some((self.number, now + WAIT));
            self.out.push(Do::Ask { number: self.number, id: link.id.clone(), by_hand });
            self.out.push(Do::Changed);
        }
    }
    /// What the network asked under this number said, or nothing: its helper doesn't run, or gave no answer. One signed out
    /// of meanwhile is asked under it no more.
    pub fn answered(&mut self, number: u32, answer: Option<Answer>, now: i64) {
        let Some(i) = self.links.iter().position(|it| it.asking.is_some_and(|it| it.0 == number)) else { return };
        let link = &mut self.links[i];
        let heard = link.answer.as_ref().and_then(|it| it.heard);
        let answer = answer.unwrap_or(Answer { heard, ..Answer::default() });
        let (up, well) = (answer.connected, answer.connected && answer.answered);
        (link.asking, link.answer, link.checked) = (None, Some(answer), Some(now));
        self.set(i, up, now);
        if !well {
            self.offline = !self.online;
        }
        if self.offline {
            // Nothing any of them could have done: how long each is down counts from the end of that, or all would be begun
            // afresh as the network is back, over their own tries.
            for link in self.links.iter_mut().filter(|it| it.lost.is_some()) {
                (link.lost, link.begun, link.begins) = (Some(now), None, 0);
            }
        }
        self.mend(i, now);
        self.out.push(Do::Changed);
    }
    /// The network says that its connection came up, or went, by itself.
    pub fn said(&mut self, id: &str, up: bool, now: i64) {
        let Some(i) = self.links.iter().position(|it| it.id == id) else { return };
        let link = &mut self.links[i];
        let silent = link.answer.as_ref().is_some_and(|it| !it.answered);
        if link.up == Some(up) && !(up && silent) {
            return;
        }
        // Up again is an answer. What an earlier check said stands no longer.
        if up {
            link.answer = Some(Answer { connected: true, answered: true, heard: Some(now), ..Answer::default() });
        }
        self.set(i, up, now);
        self.out.push(Do::Changed);
    }
    fn set(&mut self, i: usize, up: bool, now: i64) {
        self.links[i].set(up, now);
        self.offline &= !up;
    }
    fn mend(&mut self, i: usize, now: i64) {
        let link = &self.links[i];
        let held = link.answer.as_ref().is_some_and(|it| it.held.is_some());
        let since = link.begun.or(link.lost).filter(|_| link.up == Some(false) && !held);
        if !self.offline && since.is_some_and(|since| now - since >= begin_after(link.begins)) {
            self.out.push(Do::Begin(link.id.clone()));
        }
    }
    /// The network's connection was begun afresh.
    pub fn begun(&mut self, id: &str, now: i64) {
        if let Some(link) = self.links.iter_mut().find(|it| it.id == id && it.lost.is_some()) {
            link.begun = Some(now);
            link.begins = link.begins.saturating_add(1);
        }
    }

    fn link(&self, id: &str) -> Option<&Link> {
        self.links.iter().find(|it| it.id == id)
    }
    pub fn stands(&self, id: &str, now: i64) -> Stands {
        let Some(link) = self.link(id) else { return Stands::Nowhere };
        let Some(up) = link.up else { return Stands::Connecting };
        let answer = link.answer.as_ref();
        match up {
            false if answer.is_some_and(|it| it.held.is_some()) => Stands::Held,
            true if answer.is_none_or(|it| it.answered) => Stands::Up,
            _ if self.offline => Stands::Offline,
            true => Stands::Silent,
            false if link.lost.is_some_and(|at| now - at >= LONGER) => Stands::Down,
            false if link.was_up => Stands::Lost,
            false => Stands::Connecting,
        }
    }
    /// What the last check said, and when that was.
    pub fn answer(&self, id: &str) -> Option<(&Answer, Option<i64>)> {
        let link = self.link(id)?;
        Some((link.answer.as_ref()?, link.checked))
    }
    pub fn asking(&self, id: &str) -> bool {
        self.link(id).is_some_and(|it| it.asking.is_some())
    }
}

/// Whether what a device calls by this name is a network it could reach a service over. A VPN, a virtual machine and a
/// container each leave one in place that has nothing behind it.
pub fn is_network(name: &str) -> bool {
    let then = |start: &str, next: fn(&u8) -> bool| name.strip_prefix(start).is_some_and(|rest| rest.as_bytes().first().is_some_and(next));
    let bare = ["utun", "vmnet", "vmenet", "vboxnet", "virbr", "docker", "br-", "awdl", "llw", "vEthernet (WSL", "vEthernet (Default Switch"];
    !(bare.iter().any(|it| name.starts_with(it))
        || ["tun", "tap", "wg", "bridge"].iter().any(|it| then(it, u8::is_ascii_digit))
        || then("veth", |c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        || name.contains("VirtualBox")
        || name.contains("VMware"))
}

/// The program a network is run by, kept running. One that ends is started again after a wait, longer each time, and the
/// person is told where it keeps ending.
#[derive(Debug, Default)]
pub struct Helper {
    ends: u32,
    up: Option<i64>,
    again: Option<i64>,
    /// Which start is the latest. One that was overtaken by the person's own lets go of what it started.
    pub run: u32,
    /// The network was signed out of while no helper heard it. Its session is still on this device, so the next helper is
    /// told first of all, before any sign-in, and nothing it says of the account is taken until it was.
    pub sign_out_waits: bool,
}

impl Helper {
    /// How many ends in a row are told, and how long one runs for the count to begin again.
    const TOLD: u32 = 3;
    const STANDS: i64 = 5 * MINUTE;

    /// By the word kept as `inbox_signout_<network>`.
    pub fn new(sign_out: &str) -> Self {
        Self { sign_out_waits: sign_out == "waits", ..Self::default() }
    }
    /// The word to keep.
    pub fn sign_out(&self) -> &'static str {
        if self.sign_out_waits { "waits" } else { "" }
    }
    /// The network is switched on, or started with the app. Whatever start was waiting is off.
    pub fn asked(&mut self) {
        self.let_go();
        self.ends = 0;
    }
    /// The network is let go of: no more starts.
    pub fn let_go(&mut self) {
        self.again = None;
        self.run = self.run.wrapping_add(1);
    }
    pub fn up(&mut self, now: i64) {
        self.up = Some(now);
        self.again = None;
    }
    /// It ended, or could not be started. `on` is whether the network is still switched on.
    pub fn ended(&mut self, on: bool, now: i64) {
        if self.up.take().is_some_and(|at| now - at >= Self::STANDS) {
            self.ends = 0;
        }
        self.again = None;
        if on {
            self.ends = self.ends.saturating_add(1);
            self.run = self.run.wrapping_add(1);
            self.again = Some(now + wait(self.ends));
        }
    }
    /// A start is waited for, and when it is.
    pub fn wake(&self) -> Option<i64> {
        self.again
    }
    /// Whether it is to be started now: as soon as the one before has ended, if `run` is still the same. Two at once would be
    /// two connections with the same sign-in.
    pub fn start(&mut self, now: i64) -> bool {
        self.again.take_if(|at| *at <= now).is_some()
    }
    /// It keeps stopping, and the person is told.
    pub fn troubled(&self) -> bool {
        self.ends >= Self::TOLD
    }
}

/// The wait after so many ends in a row.
fn wait(ends: u32) -> i64 {
    if ends > 10 { 10 * MINUTE } else { (SECOND << ends.saturating_sub(1).min(6)).min(MINUTE) }
}

crate::names! {
    pub enum HelperTransition { Asked, Done, Up, Ended }
}

crate::wire! {
    pub struct ConnectionTimes {
        pub every: i64, pub away: i64, pub longer: i64, pub probe: i64, pub unknown: bool,
    }
    pub struct ConnectionProbe {
        pub eligible: bool, pub standing: u32,
    }
    /// Continuation for a host that owns a helper process and its timer.
    pub struct HelperProgress {
        pub run: u32,
        pub ends: u32,
        pub up: Option<i64>,
        pub troubled: bool,
        pub wait_ms: Option<i64>,
    }
    pub struct HelperTiming {
        pub input_ms: i64,
        pub exit_ms: i64,
    }
    pub struct HelperRetry {
        pub ends: u32,
        pub troubled: bool,
        pub wait_ms: Option<i64>,
    }
}

crate::calls! {
    now {
        pub fn connection_times() -> ConnectionTimes {
            ConnectionTimes { every: EVERY[0], away: EVERY[1], longer: LONGER, probe: 5 * SECOND, unknown: true }
        }
        pub fn connection_probe(soon: bool, ready: bool, ping: bool, standing: Option<u32>) -> ConnectionProbe {
            let eligible = !soon && ready && ping;
            let standing = if eligible { standing.unwrap_or(Stands::Connecting as u32) } else { Stands::Nowhere as u32 };
            ConnectionProbe { eligible, standing }
        }
        /// Already talking to the service proves the device is online without
        /// asking the OS. If inspection fails, let each service speak for itself.
        pub fn connection_online(connected: bool, answered: bool, interfaces: Option<Vec<&str>>) -> Option<bool> {
            if connected && answered { return Some(true); }
            interfaces.map(|names| names.into_iter().any(is_network))
        }
        /// Give the process time to finish writing its session before ending it.
        pub fn helper_timing() -> HelperTiming {
            HelperTiming { input_ms: 500, exit_ms: 4 * SECOND }
        }
        /// An automatic restart waits for the former process to exit. A manual start or stop can supersede it meanwhile.
        pub fn helper_wanted(current: u32, run: u32, choice: &str) -> bool {
            current == run && choice != "off"
        }
        pub fn helper_watch(previous: Option<HelperProgress>, event: HelperTransition, now: i64, choice: &str) -> HelperProgress {
            let mut helper = Helper::default();
            if let Some(old) = previous {
                (helper.run, helper.ends, helper.up) = (old.run, old.ends, old.up);
            }
            match event {
                HelperTransition::Asked => helper.asked(),
                HelperTransition::Done => helper.let_go(),
                HelperTransition::Up => helper.up(now),
                HelperTransition::Ended => helper.ended(choice != "off", now),
            }
            HelperProgress {
                run: helper.run, ends: helper.ends, up: helper.up, troubled: helper.troubled(),
                wait_ms: helper.wake().map(|at| at - now),
            }
        }
        /// How long before the next start of a helper that keeps ending.
        pub fn helper_wait(ends: u32) -> i64 {
            wait(ends)
        }
        /// What to do after a helper ends. Its host keeps the timer and the process.
        pub fn helper_restart(ends: u32, ran: Option<i64>, on: bool) -> HelperRetry {
            let mut helper = Helper { ends, up: ran.map(|ms| -ms.max(0)), ..Helper::default() };
            helper.ended(on, 0);
            HelperRetry { ends: helper.ends, troubled: helper.troubled(), wait_ms: helper.wake() }
        }
    }
}

#[test]
fn recorded_helper_lifecycle() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/account_helper_v1.json")).unwrap();
    let mut current = None;
    for row in cases["runs"].as_array().unwrap() {
        let event = HelperTransition::named(row[0].as_str().unwrap()).unwrap();
        let next = helper_watch(current, event, row[1].as_i64().unwrap(), row[2].as_str().unwrap());
        let observed = serde_json::json!([next.run, next.ends, next.up, next.troubled, next.wait_ms]);
        assert_eq!(observed.as_array().unwrap().as_slice(), &row.as_array().unwrap()[3..]);
        current = Some(next);
    }
    assert!(helper_wanted(3, 3, ""));
    assert!(!helper_wanted(3, 2, "on"));
    assert!(!helper_wanted(3, 3, "off"));
}

#[cfg(test)]
#[test]
fn connection_checks_skip_disabled_networks_and_probe_unanswered_pings() {
    // connection_check_test.dart:81, 104, 124, 159 and 167
    assert_eq!(connection_probe(false, true, true, None).standing, Stands::Connecting as u32);
    assert_eq!(connection_probe(true, true, true, Some(2)).standing, Stands::Nowhere as u32);
    assert!(!connection_probe(false, false, true, None).eligible);
    assert_eq!(connection_online(true, false, None), None);
    assert_eq!(connection_online(true, true, None), Some(true));
    assert_eq!(connection_online(false, false, Some(vec!["utun0"])), Some(false));
}
