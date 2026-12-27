//! Who has a username, who showed a relay that their number is theirs, and how often the app may ask on its own.
use super::usernames::name_key;
use crate::crypto::name_of;
use crate::json;
use crate::json::Json;
use crate::money::names::Verdict;
use crate::signed::tidy_username;
use crate::text::{base64, fold};
use crate::time::{HOUR, MINUTE};
use std::collections::{HashMap, VecDeque};
use std::mem::take;

/// How many names an account's devices look up in an hour on their own, and how few each may at least.
const MOST_AN_HOUR: usize = 30;
const LEAST: usize = 2;

/// The lookups this device makes unasked, held under what a relay allows an account, whose devices all count as one. A part
/// of them is left for the person's own.
#[derive(Default)]
pub struct Budget {
    made: Vec<i64>,
    refused: Option<i64>,
}

impl Budget {
    /// `devices`: how many the account has. `is_watching`: for the watch over friends' names, which may use them all.
    pub fn most(devices: usize, is_watching: bool) -> usize {
        let each = (MOST_AN_HOUR / devices.max(1)).max(LEAST);
        if is_watching { each } else { each - (each / 3).max(1) }
    }

    fn tidy(&mut self, now: i64) {
        self.made.retain(|at| (now - HOUR + 1..=now).contains(at));
        // The clock was set back.
        self.refused = self.refused.map(|at| at.min(now));
    }

    /// When the next one may be made: now, or later.
    pub fn next(&mut self, devices: usize, is_watching: bool, now: i64) -> i64 {
        self.tidy(now);
        let nth = self.made.len().checked_sub(Self::most(devices, is_watching));
        let free = nth.map_or(now, |at| self.made[at] + HOUR);
        free.max(self.refused_until(now).unwrap_or(now))
    }
    /// Counts one, where it may be made.
    pub fn take(&mut self, devices: usize, is_watching: bool, now: i64) -> bool {
        let may = self.next(devices, is_watching, now) <= now;
        if may {
            self.made.push(now);
        }
        may
    }

    /// The relay said that it were too many: none for an hour.
    pub fn refused(&mut self, now: i64) {
        self.refused = Some(now);
    }
    pub fn refused_until(&mut self, now: i64) -> Option<i64> {
        self.tidy(now);
        self.refused.map(|at| at + HOUR).filter(|until| *until > now)
    }
    /// When the relay can answer a lookup of the person's own again, as far as this device's are what filled the hour.
    pub fn frees_by(&mut self, now: i64) -> Option<i64> {
        let until = self.refused_until(now)?;
        let first = self.made.iter().filter(|at| (until - 2 * HOUR + 1..=until - HOUR).contains(at)).min();
        Some(first.map_or(until, |at| (at + HOUR).min(until)))
    }
}

/// How long an answer on a number counts, and how long nothing is asked after a relay said nothing.
const BADGE_LASTS: i64 = 30 * MINUTE;
const BACK_OFF: i64 = 30_000;
/// How many are asked of at once, of ids and of names, and how many are waited for and known at most.
const AT_ONCE: usize = 64;
const MOST_KNOWN: usize = 4096;

/// Who showed a relay that their number is theirs, by the text it sent there: a yes or a no, never the number.
#[derive(Default)]
pub struct Badges {
    /// By id and by username.
    known: [HashMap<String, (bool, i64)>; 2],
    wanted: [Vec<String>; 2],
    asked: Option<[Vec<String>; 2]>,
    failed: Option<i64>,
}

impl Badges {
    /// Whether this person did; none while it isn't known, and then it is asked.
    pub fn of(&mut self, id: &str, username: &str, now: i64) -> Option<bool> {
        let who = [id.to_owned(), fold(username).collect()];
        let known: [_; 2] = std::array::from_fn(|n| self.known[n].get(&who[n]).filter(|it| (0..=BADGE_LASTS).contains(&(now - it.1))).map(|it| it.0));
        if known.contains(&Some(true)) {
            return Some(true);
        }
        let may_ask = self.failed.is_none_or(|at| !(0..BACK_OFF).contains(&(now - at)));
        for (n, one) in who.iter().enumerate().filter(|(n, one)| known[*n].is_none() && !one.is_empty()) {
            if may_ask
                && self.asked.as_ref().is_none_or(|asked| !asked[n].contains(one))
                && self.wanted[n].len() < MOST_KNOWN
                && !self.wanted[n].contains(one)
            {
                self.wanted[n].push(one.clone());
            }
        }
        (known[0].is_some() && (known[1].is_some() || username.is_empty())).then_some(false)
    }

    pub fn requested(&self) -> Option<&[Vec<String>; 2]> {
        self.asked.as_ref()
    }

    /// What to ask the relay, one asking at a time. Its answer goes to `heard`: none where it said nothing in time.
    pub fn ask(&mut self) -> Option<Json> {
        if self.asked.is_some() || self.wanted.iter().all(Vec::is_empty) {
            return None;
        }
        let asked = self.wanted.each_mut().map(|all| all.drain(..all.len().min(AT_ONCE)).collect::<Vec<_>>());
        let list = |all: &Vec<String>| Json::List(all.iter().cloned().map(Into::into).collect());
        let ask = json!({"dir": "badges", "ids": list(&asked[0]), "names": list(&asked[1])});
        self.asked = Some(asked);
        Some(ask)
    }
    pub fn heard(&mut self, answer: Option<&Json>, now: i64) {
        let Some(asked) = self.asked.take() else { return };
        let Some(said) = answer else {
            self.failed = Some(now);
            self.wanted = Default::default();
            return;
        };
        self.failed = None;
        for (n, all) in asked.into_iter().enumerate() {
            let yes = said.get(["ids", "names"][n]).and_then(Json::list).unwrap_or_default();
            let yes: Vec<String> = yes.iter().filter_map(Json::str).map(|it| if n == 0 { it.into() } else { fold(it).collect() }).collect();
            if self.known[n].len() + all.len() > MOST_KNOWN {
                self.known[n].retain(|_, it| (0..=BADGE_LASTS).contains(&(now - it.1)));
            }
            while self.known[n].len() + all.len() > MOST_KNOWN {
                let Some(old) = self.known[n].iter().min_by_key(|(key, (_, at))| (*at, *key)).map(|(key, _)| key.clone()) else { break };
                self.known[n].remove(&old);
            }
            self.known[n].extend(all.into_iter().map(|one| (one.clone(), (yes.contains(&one), now))));
        }
    }
}

/// Who a username leads to: an identity and its public key, as the relay writes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Who {
    pub id: String,
    pub key: String,
}

#[derive(Debug, PartialEq)]
pub enum Do {
    /// Ask the relay this, and give its answer to `heard`: none where it said nothing in time.
    Ask(Json),
    /// Hold the relay's word on a name to the chain (`money::names`), and give what comes of it to `compared`. The name goes
    /// by its hash; nobody is meant where there is no id.
    Compare { name: String, id: String, key: Vec<u8>, moved: Json },
    /// Statements that someone goes on under new keys, to be taken where they are true (`signed::moves`).
    Moved(Vec<Json>),
    /// Who has the name: nobody, or none where no relay could say.
    Found(String, Option<Option<Who>>),
}

/// How long the chain's word on a name counts, and for how many names it is kept.
const CHAIN_LASTS: i64 = 10 * MINUTE;
const MOST_COMPARED: usize = 256;

/// Looking up who has a username, one after the other: a relay's refusal says no name, so it can only be the one's under way.
#[derive(Default)]
pub struct Lookups {
    names: VecDeque<String>,
    /// Whom the relay named, while the chain is asked.
    found: Option<Option<Who>>,
    chain: HashMap<String, (Verdict, i64)>,
    out: Vec<Do>,
}

impl Lookups {
    pub fn todo(&mut self) -> Vec<Do> {
        take(&mut self.out)
    }
    /// Asks for a name; one that is looked up already is answered with that.
    pub fn look_up(&mut self, name: &str) {
        let name = tidy_username(name);
        if self.names.contains(&name) {
            return;
        }
        self.names.push_back(name);
        if self.names.len() == 1 {
            self.start();
        }
    }
    fn start(&mut self) {
        let ask = self.names.front().map(|name| Do::Ask(json!({"dir": "whois", "name": name.as_str()})));
        self.out.extend(ask);
    }
    fn found(&mut self, who: Option<Option<Who>>) {
        let name = self.names.pop_front();
        self.found = None;
        self.out.extend(name.map(|name| Do::Found(name, who)));
        self.start();
    }

    /// What the chain said of a name when it was last held to it.
    pub fn on_chain(&self, name: &str) -> Option<&Verdict> {
        self.chain.get(&tidy_username(name)).map(|it| &it.0)
    }

    pub fn heard(&mut self, answer: Option<&Json>, now: i64) {
        self.heard_with(answer, now, |_| false);
    }
    pub fn heard_with(&mut self, answer: Option<&Json>, now: i64, retired: impl Fn(&str) -> bool) {
        let Some(name) = self.names.front().filter(|_| self.found.is_none()) else { return };
        // One that says another name is no answer to this, nor is one that came from another relay.
        let Some(said) = answer.filter(|it| it.get_str("name") == Some(name) && it.get("at").is_none()) else { return self.found(None) };
        let moves = said.get("moves").and_then(Json::list).unwrap_or_default();
        let moves: Vec<_> = said.get("move").into_iter().chain(moves).filter(|it| !it.is_null()).cloned().collect();
        if !moves.is_empty() {
            self.out.push(Do::Moved(moves));
        }
        // Two new keys say they are this person's: nobody is, whatever the chain still has.
        if said.get("contested").and_then(Json::bool) == Some(true) {
            return self.found(Some(None));
        }
        let is_nobody = said.get("none").and_then(Json::bool) == Some(true);
        let who = said.get_str("id").zip(said.get_str("key")).filter(|_| !is_nobody);
        let key = who.and_then(|(id, key)| base64::decode(key).filter(|it| name_of(it).as_deref() == Some(id)));
        if who.is_some() && key.is_none() {
            return self.found(None);
        }
        let who = who.map(|(id, key)| Who { id: id.into(), key: key.into() });
        let id = who.as_ref().map(|it| it.id.clone()).unwrap_or_default();
        let is_kept = |it: &&(Verdict, i64)| (0..CHAIN_LASTS).contains(&(now - it.1)) && !matches!(&it.0, Verdict::Same(holder) if holder.id != id);
        self.found = Some(who);
        match self.chain.get(name).filter(is_kept) {
            Some((verdict, _)) => {
                let verdict = verdict.clone();
                self.decide(&verdict, retired);
            }
            None => {
                let moved = said.get("move").cloned().unwrap_or(Json::Null);
                self.out.push(Do::Compare { name: name_key(name), id, key: key.unwrap_or_default(), moved });
            }
        }
    }

    pub fn compared(&mut self, verdict: Verdict, now: i64) {
        self.compared_with(verdict, now, |_| false);
    }
    pub fn compared_with(&mut self, verdict: Verdict, now: i64, retired: impl Fn(&str) -> bool) {
        let Some(name) = self.names.front().filter(|_| self.found.is_some()) else { return };
        if self.chain.len() >= MOST_COMPARED {
            self.chain.clear();
        }
        self.chain.insert(name.clone(), (verdict.clone(), now));
        self.decide(&verdict, retired);
    }
    /// Where the relay and the chain don't agree, the chain is right.
    fn decide(&mut self, verdict: &Verdict, retired: impl Fn(&str) -> bool) {
        let who = match verdict {
            Verdict::Differs(holder) if !retired(&holder.id) => Some(Who { id: holder.id.clone(), key: base64::encode(&holder.key) }),
            _ => self.found.take().flatten(),
        };
        self.found(Some(who));
    }
}
