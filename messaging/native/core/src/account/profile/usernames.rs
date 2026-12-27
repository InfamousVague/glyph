//! A person's username on every relay they use. A username is a name in one relay's directory; Uplink's own relays share one.
//! So a person has one in each directory they were on, and it is settled anew whenever another relay greets this device. A name
//! held for a week is put on the chain too, by a signature of the identity's key.
use crate::automod;
use crate::crypto::sha256;
use crate::files::{hex, unhex};
use crate::json;
use crate::json::Json;
use crate::money::chain::OWN;
use crate::money::names::{Act, CONTRACT, Holding, words_to_sign};
use crate::relays::choice::{HOME, official};
use crate::signed::{is_username, tidy_username};
use crate::text::base64;
use std::collections::{BTreeMap, VecDeque};
use std::mem::take;

/// Under which names it is kept: the username, the relay it was last settled for, those held on other relays, the one that
/// someone else has on this relay, the relays where the person gave theirs up, and how it stands on the chain.
pub const NAME: &str = "me_username";
pub const RELAY: &str = "me_relay";
const NAMES: &str = "me_names";
const TAKEN: &str = "me_name_taken";
const GIVEN_UP: &str = "me_names_none";
const CHAIN: &str = "me_name_chain";

pub const KEYS: [&str; 6] = [NAME, RELAY, NAMES, TAKEN, GIVEN_UP, CHAIN];

/// While a name is on its way to the chain the relay is asked again, so often and so many times.
const LOOKS_EVERY: i64 = 30_000;
const LOOKS: u8 = 20;

/// What a relay and the chain keep a username by.
pub fn name_key(name: &str) -> String {
    hex(&sha256(format!("ghost-name v1|{}", tidy_username(name)).as_bytes()))
}

/// Whether the usernames on two relays are one directory.
pub fn is_one_directory(a: &str, b: &str) -> bool {
    a == b || official(a).is_some() && official(b).is_some()
}

#[derive(Debug, PartialEq)]
pub enum Do {
    /// Ask the relay in use this, and give its answer to `heard`: none where it said nothing in time.
    Ask(Json),
    /// Ask the chain what this device's identity holds (`money::names`), and give it to `holds`: none where it can't be read.
    AskChain,
    /// Sign this with the identity's key, for `signed`.
    Sign(Vec<u8>),
    Keep(&'static str, String),
    /// The name the person claimed, or gave up.
    Ended(Result<(), Why>),
}

/// Why a username wasn't had, or couldn't be given up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    Taken,
    /// It has a word in it that no name is to have.
    Unfit,
    Refused,
    Unreachable,
}

/// What is under way, by whose answer it waits for.
#[derive(Debug, PartialEq)]
enum Step {
    /// Another relay than before: which name this identity has here, and then whether it may have that one.
    Settling,
    Wanting(String),
    /// The person wants another name, or none: whether theirs is on the chain, which lets it go only with a signature; that
    /// signature, good until then; and then the relay's word.
    Leaving(Option<String>),
    SigningOff(Option<String>, i64),
    Left(Option<String>, bool),
    /// How the name stands on the chain, and whether it may be sent there; what the chain has; and the signature for it.
    Looking(bool),
    Holding(String),
    SigningOn(i64),
    Sent,
}

pub struct Usernames {
    key: Option<[u8; 33]>,
    kept: BTreeMap<&'static str, String>,
    /// The relay in use.
    hub: String,
    /// What is under way, and after it what waits.
    steps: VecDeque<Step>,
    /// When the relay is asked again about the chain, and how many times more.
    look: Option<(i64, u8)>,
    out: Vec<Do>,
    every: i64,
    tries: u8,
}

impl Usernames {
    /// `key`: the public one of this device's identity. `hub`: the relay it is to use. `choice`: what the device keeps under a
    /// name, or nothing.
    pub fn new(key: [u8; 33], hub: &str, choice: impl Fn(&str) -> String) -> Self {
        Self::directory(Some(key), hub, choice)
    }

    fn directory(key: Option<[u8; 33]>, hub: &str, choice: impl Fn(&str) -> String) -> Self {
        let kept = KEYS.map(|name| (name, choice(name)));
        Self { key, kept: kept.into(), hub: hub.into(), steps: VecDeque::new(), look: None, out: vec![], every: LOOKS_EVERY, tries: LOOKS }
    }

    /// An isolated directory may have no chain signer at all. It can still receive ordinary claims and releases.
    pub(crate) fn stand_in(key: Option<[u8; 33]>, every: i64, tries: u8, choice: impl Fn(&str) -> String) -> Self {
        let mut names = Self::directory(key, HOME, choice);
        names.every = every.clamp(1, LOOKS_EVERY);
        names.tries = tries.min(LOOKS);
        names
    }

    pub(crate) fn finished(&self) -> bool {
        self.steps.is_empty()
    }

    pub fn todo(&mut self) -> Vec<Do> {
        take(&mut self.out)
    }

    fn get(&self, name: &str) -> &str {
        &self.kept[name]
    }
    fn set(&mut self, name: &'static str, value: String) {
        if self.kept[name] != value {
            self.kept.insert(name, value.clone());
            self.out.push(Do::Keep(name, value));
        }
    }

    pub fn name(&self) -> &str {
        self.get(NAME)
    }
    /// The username that couldn't follow this person here, as someone else has it, and the relay that said so.
    pub fn taken(&self) -> Option<(String, String)> {
        let kept = Json::read(self.get(TAKEN))?;
        Some((kept.get_text("n")?, kept.get_text("r")?))
    }
    /// How the name stands on the chain: `on`, `sending`, `waiting` where it isn't held long enough, or `failed`.
    pub fn on_chain(&self) -> Option<&str> {
        Some(self.get(CHAIN)).filter(|it| !it.is_empty() && !self.name().is_empty())
    }

    fn names(&self) -> Vec<(String, String)> {
        let kept = Json::read(self.get(NAMES)).unwrap_or(Json::Null).into_map();
        kept.0.into_iter().filter_map(|(hub, name)| Some((hub, name.str().filter(|it| is_username(it))?.into()))).collect()
    }
    fn given_up(&self) -> Vec<String> {
        let kept = Json::read(self.get(GIVEN_UP)).unwrap_or(Json::Null);
        kept.list().unwrap_or_default().iter().filter_map(Json::str).map(Into::into).collect()
    }
    fn note_given_up(&mut self, is_given_up: bool) {
        let mut all = self.given_up();
        let had = all.len();
        if !is_given_up {
            all.retain(|it| !is_one_directory(it, &self.hub));
        } else if !all.contains(&self.hub) {
            all.push(self.hub.clone());
        }
        if all.len() != had {
            self.set(GIVEN_UP, Json::List(all.into_iter().map(Into::into).collect()).to_string());
        }
    }

    // --- what happens

    pub fn wake(&self) -> Option<i64> {
        self.look.filter(|it| it.1 > 0).map(|it| it.0)
    }
    pub fn tick(&mut self, now: i64) {
        let Some((at, left)) = self.look.filter(|it| it.0 <= now && it.1 > 0) else { return };
        self.look = Some((at.max(now) + self.every, left - 1));
        self.begin(Step::Looking(false), now);
    }

    /// A relay took this device in, for the first time or again. What was asked before has no answer any more.
    #[cfg(test)]
    pub fn greeted(&mut self, hub: &str, now: i64) {
        self.greeting(hub, now, true)
    }
    pub(crate) fn greeting(&mut self, hub: &str, now: i64, chain: bool) {
        self.hub = hub.into();
        self.look = None;
        for step in take(&mut self.steps) {
            if matches!(step, Step::Leaving(_) | Step::SigningOff(..) | Step::Left(..)) {
                self.out.push(Do::Ended(Err(Why::Unreachable)));
            }
        }
        if self.get(RELAY).is_empty() && hub == HOME {
            self.set(RELAY, hub.into());
        } else if self.get(RELAY) != hub {
            self.begin(Step::Settling, now);
        }
        if chain {
            self.begin(Step::Looking(true), now);
        }
    }

    /// An account whose name isn't kept here asks the relay which one it holds.
    pub fn find(&mut self, now: i64) {
        if self.name().is_empty() && self.taken().is_none() {
            self.begin(Step::Settling, now);
        }
    }

    /// Checks the current name again when the person opens its chain page.
    pub fn check_chain(&mut self, now: i64) {
        self.begin(Step::Looking(true), now);
    }

    /// The person wants this name.
    pub fn claim(&mut self, name: &str, now: i64) {
        let name = tidy_username(name);
        if automod::check_name(&name, &automod::Rules::default()).is_some() {
            return self.out.push(Do::Ended(Err(Why::Unfit)));
        }
        self.by_hand(Some(name), now);
    }
    /// The person wants none.
    pub fn release(&mut self, now: i64) {
        self.by_hand(None, now);
    }
    fn by_hand(&mut self, want: Option<String>, now: i64) {
        if self.hub.is_empty() {
            return self.out.push(Do::Ended(Err(Why::Unreachable)));
        }
        self.begin(Step::Leaving(want), now);
    }

    fn begin(&mut self, step: Step, now: i64) {
        if self.steps.contains(&step) {
            return;
        }
        self.steps.push_back(step);
        if self.steps.len() == 1 {
            self.start(now);
        }
    }
    fn end(&mut self, now: i64) {
        self.steps.pop_front();
        self.start(now);
    }
    /// Goes on by the first of the steps, which stays there until its answer comes.
    fn start(&mut self, now: i64) {
        let Some(step) = self.steps.front() else { return };
        match step {
            Step::Leaving(want) if self.key.is_some() && self.is_leaving(want.as_deref()) => self.ask(json!({"dir": "name"})),
            Step::Leaving(want) => {
                let want = want.clone();
                self.leave(want, None);
            }
            Step::Looking(_) if self.name().is_empty() => {
                self.stands("", now);
                self.end(now);
            }
            _ => self.ask(json!({"dir": "name"})),
        }
    }
    fn go(&mut self, step: Step, first: Do) {
        self.steps[0] = step;
        self.out.push(first);
    }
    fn ask(&mut self, what: Json) {
        self.out.push(Do::Ask(what));
    }

    /// Settling and checking the chain on the same greeting use one answer.
    pub fn reuse_greeting(&mut self) -> bool {
        let looking = matches!(self.steps.front(), Some(Step::Looking(true)));
        let asking = matches!(self.out.last(), Some(Do::Ask(what)) if what.get_str("dir")==Some("name"));
        if looking && asking {
            self.out.pop();
            return true;
        }
        false
    }

    /// The directory gave an explicit error for a manual claim or release.
    /// Leave the name as it was and let the caller pass on the full reply.
    /// An earlier question about the old name is still only a best-effort read.
    pub(crate) fn failed_change(&mut self, now: i64) -> bool {
        if !matches!(self.steps.front(), Some(Step::Left(..))) {
            return false;
        }
        self.end(now);
        true
    }

    /// The relay's answer to what was asked last.
    pub fn heard(&mut self, answer: Option<&Json>, now: i64) {
        let is_ok = answer.is_some_and(|it| it.get("ok").and_then(Json::bool) == Some(true));
        let Some(step) = self.steps.front_mut() else { return };
        match (step, answer) {
            // Whatever fails leaves everything as it was, for the next greeting.
            (Step::Settling | Step::Wanting(_), None) => self.end(now),
            (Step::Settling, Some(said)) => self.settle(said, now),
            (Step::Wanting(want), Some(_)) => {
                let want = take(want);
                self.settled(if is_ok { &want } else { "" }, Some(&want).filter(|_| !is_ok), now);
            }
            (Step::Leaving(want), said) => {
                let want = take(want);
                let nonce = said.and_then(|it| self.is_ours(it)).filter(|chain| is(chain, "on")).and_then(|it| it.get("nonce")).and_then(Json::int);
                match nonce.and_then(|it| u64::try_from(it).ok()).and_then(|nonce| self.words(Act::Release, nonce, now)) {
                    Some((words, until)) => self.go(Step::SigningOff(want, until), Do::Sign(words)),
                    None => self.leave(want, None),
                }
            }
            (Step::Left(want, was_there), said) => {
                let (want, was_there) = (take(want), *was_there);
                self.left(want, was_there, said, now);
            }
            (Step::Looking(may_send), Some(said)) => {
                let may_send = *may_send;
                self.look(said, may_send, now);
            }
            (Step::Sent, Some(said)) => {
                self.stands(
                    if is_ok {
                        "sending"
                    } else if said.get_str("err") == Some("too-new") {
                        "waiting"
                    } else {
                        "failed"
                    },
                    now,
                );
                self.end(now);
            }
            (Step::Looking(_) | Step::Sent, None) => self.end(now),
            // Those wait for something else.
            (Step::SigningOff(..) | Step::SigningOn(_) | Step::Holding(_), _) => {}
        }
    }

    /// The signature asked for; none where it couldn't be made.
    pub fn signed(&mut self, signature: Option<&[u8]>, now: i64) {
        match self.steps.front_mut() {
            Some(Step::SigningOff(want, until)) => {
                let (want, until) = (take(want), *until);
                self.leave(want, signature.map(|it| json!({"deadline": until, "sig": base64::encode(it)})));
            }
            Some(Step::SigningOn(until)) => {
                let until = *until;
                match signature {
                    Some(it) => {
                        self.go(Step::Sent, Do::Ask(json!({"dir": "name-chain", "op": "claim", "deadline": until, "sig": base64::encode(it)})))
                    }
                    None => self.end(now),
                }
            }
            _ => {}
        }
    }

    // --- another relay

    /// What the relay says this identity holds: the hash of the name, and its letters, which an older relay doesn't say.
    fn settle(&mut self, said: &Json, now: i64) {
        let (names, was, hub) = (self.names_left(), self.name().to_owned(), self.hub.clone());
        let known = names.iter().find(|it| it.0 == hub).or_else(|| names.iter().find(|it| is_one_directory(&it.0, &hub))).map(|it| it.1.clone());
        if let Some(key) = said.get_str("k").filter(|it| !it.is_empty()) {
            let spelled = said.get_str("n").filter(|it| is_username(it)).map(tidy_username);
            let is_it = |name: &String| !name.is_empty() && name_key(name) == key;
            let next = spelled.into_iter().chain(known).chain([was]).find(is_it).unwrap_or_default();
            return self.settled(&next, None, now);
        }
        // It holds none here. From another directory it brings the one it had here before, or the one it goes by, unless the
        // person gave theirs up here. In the same directory it holds what that says, and no more.
        let is_new_here = !is_one_directory(self.from(), &hub) && !self.given_up().iter().any(|it| is_one_directory(it, &hub));
        let want = tidy_username(&known.unwrap_or(was));
        if !is_new_here || want.is_empty() {
            return self.settled("", None, now);
        }
        let ask = Do::Ask(json!({"dir": "claim", "name": want.as_str()}));
        self.go(Step::Wanting(want), ask);
    }

    /// The relay this device comes from: where nothing was kept of that, Uplink's.
    fn from(&self) -> &str {
        Some(self.get(RELAY)).filter(|it| !it.is_empty()).unwrap_or(HOME)
    }
    /// The names of all relays, with the one held on the relay that was left.
    fn names_left(&self) -> Vec<(String, String)> {
        let mut all = self.names();
        if !self.name().is_empty() {
            note(&mut all, self.from(), self.name());
        }
        all
    }
    fn settled(&mut self, next: &str, taken: Option<&String>, now: i64) {
        let (mut names, hub) = (self.names_left(), self.hub.clone());
        note(&mut names, &hub, next);
        self.keep_names(names);
        self.set(TAKEN, taken.map_or(String::new(), |name| json!({"n": name.as_str(), "r": hub.as_str()}).to_string()));
        self.is_named(next);
        self.set(RELAY, hub);
        self.end(now);
    }
    fn keep_names(&mut self, names: Vec<(String, String)>) {
        self.set(NAMES, Json::Map(json::Map(names.into_iter().map(|(hub, name)| (hub, name.into())).collect())).to_string());
    }
    fn is_named(&mut self, name: &str) {
        if self.name() != name {
            self.set(NAME, name.into());
            self.set(CHAIN, String::new());
            self.look = None;
        }
    }

    // --- by hand

    /// Whether the name this identity has is given up for that one.
    fn is_leaving(&self, want: Option<&str>) -> bool {
        !self.name().is_empty() && want.is_none_or(|it| name_key(it) != name_key(self.name()))
    }
    fn leave(&mut self, want: Option<String>, off_chain: Option<Json>) {
        let was_there = off_chain.is_some();
        let mut ask = json!({"dir": if want.is_some() { "claim" } else { "release" }}).into_map();
        if let Some(name) = &want {
            ask.set("name", name.as_str());
        }
        if let Some(off) = off_chain {
            ask.set("chain", off);
        }
        self.go(Step::Left(want, was_there), Do::Ask(ask.into()));
    }
    fn left(&mut self, want: Option<String>, was_there: bool, said: Option<&Json>, now: i64) {
        let ok = said.and_then(|it| it.get("ok")).and_then(Json::bool);
        let went = match (&want, said) {
            (_, None) => Err(Why::Unreachable),
            (Some(_), Some(said)) if ok != Some(true) => Err(match said.get_str("err") {
                Some("taken") => Why::Taken,
                Some("unfit") => Why::Unfit,
                _ => Why::Refused,
            }),
            (None, _) if ok == Some(false) => Err(Why::Refused),
            _ => Ok(()),
        };
        if went.is_ok() {
            if want.is_some() {
                self.set(TAKEN, String::new());
            } else {
                let (mut names, had) = (self.names(), self.names().len());
                names.retain(|it| !is_one_directory(&it.0, &self.hub));
                if names.len() != had {
                    self.keep_names(names);
                }
            }
            self.is_named(want.as_deref().unwrap_or_default());
            if was_there {
                self.stands("", now);
            }
            self.note_given_up(want.is_none());
        }
        self.out.push(Do::Ended(went));
        self.end(now);
    }

    // --- on the chain

    /// What the relay says of the chain, where it is this app's own chain and contract, and of the name this device goes by: no
    /// other is ever signed for, as a claim lets the one before it go.
    fn is_ours<'a>(&self, said: &'a Json) -> Option<&'a Json> {
        let chain = said.get("chain")?;
        let is_own = chain.get_str("contract") == Some(&CONTRACT.to_lowercase()) && chain.get("chainId").and_then(Json::int) == Some(OWN.id);
        (is_own && said.get_str("k") == Some(&name_key(self.name())) && !self.name().is_empty()).then_some(chain)
    }
    fn words(&self, act: Act, nonce: u64, now: i64) -> Option<(Vec<u8>, i64)> {
        let name = unhex(&name_key(self.name()))?.try_into().ok()?;
        Some(words_to_sign(act, &name, self.key.as_ref()?, nonce, now))
    }

    fn look(&mut self, said: &Json, may_send: bool, now: i64) {
        let is_other = said.get_str("k").is_some_and(|key| key.len() == 64 && key != name_key(self.name()));
        let stands = match self.is_ours(said) {
            None if is_other && said.get("chain").is_some() => "",
            None => return self.end(now),
            Some(chain) if is(chain, "on") => "on",
            Some(chain) if is(chain, "pending") => "sending",
            Some(chain) if !is(chain, "ready") => {
                if is(chain, "other") {
                    "failed"
                } else {
                    "waiting"
                }
            }
            // It was on its way, and is neither there nor on its way any more.
            Some(_) if !may_send => "failed",
            Some(_) => return self.go(Step::Holding(name_key(self.name())), Do::AskChain),
        };
        self.stands(stands, now);
        self.end(now);
    }

    /// What the chain itself has of this identity. The nonce signed is the chain's, never the relay's, and nothing is signed
    /// while the identity holds another name there, or while that can't be read.
    pub fn holds(&mut self, held: Option<&Holding>, now: i64) {
        let Some(Step::Holding(name)) = self.steps.front() else { return };
        let words = match held {
            Some(Holding { name: None, nonce }) => self.words(Act::Claim, *nonce, now),
            Some(held) => {
                let is_there = held.name.as_ref() == Some(name);
                self.stands(if is_there { "on" } else { "failed" }, now);
                None
            }
            None => None,
        };
        match words {
            Some((words, until)) => self.go(Step::SigningOn(until), Do::Sign(words)),
            None => self.end(now),
        }
    }

    /// The relay says unasked how a name that was sent went.
    pub fn told(&mut self, said: &Json, now: i64) {
        match said.get_str("state") {
            Some("done") if said.get_str("op") == Some("release") => self.stands("", now),
            Some("done") => self.stands("on", now),
            Some("failed") => self.stands("failed", now),
            _ => {}
        }
    }

    fn stands(&mut self, how: &str, now: i64) {
        self.look = (how == "sending").then(|| self.look.unwrap_or((now + self.every, self.tries)));
        self.set(CHAIN, how.into());
    }
}

fn is(said: &Json, name: &str) -> bool {
    said.get(name).and_then(Json::bool) == Some(true)
}

/// The name held on a relay, which is the one of its whole directory.
fn note(names: &mut Vec<(String, String)>, hub: &str, name: &str) {
    names.retain(|it| !is_one_directory(&it.0, hub));
    if !name.is_empty() {
        names.push((hub.into(), name.into()));
    }
}
