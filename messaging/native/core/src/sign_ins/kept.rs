//! The sign-ins to other networks that the account keeps, so that one made on a device is there on the person's others.
//!
//! In the account's record a network has the sign-in made last: `{"cookies": {…}, "at": ms, "from": "<device>", …}`. Signed
//! out of, it has `{"gone": ms}` instead: when that was, and nothing of the sign-in. What the person did last stands,
//! whichever device it was on and whenever that device next reaches the relay.
use super::rules::{Case, Failed, Use, choose};
use super::switches::Switches;
use super::{No, SECOND, TRIES, every, known, whole};
use crate::crypto::sha256;
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::names;
use crate::text::units;
use std::collections::{BTreeMap, HashMap};
use std::mem::take;

/// How long a helper that was just started has to say that it is up.
pub(super) const COMING_UP: i64 = 10 * SECOND;
/// How long a computer that asked waits for what the account keeps. After that it is told of this phone's own.
const ANSWER: i64 = 6 * SECOND;

/// A sign-in to one network, whole. Whoever has it is signed in, so neither it nor anything that holds one can be shown:
/// they have no `Debug`.
#[derive(Clone, Default, PartialEq)]
pub struct SignIn {
    /// With the token of a service that has one among them, as `token`.
    pub cookies: BTreeMap<String, String>,
    /// When it was made: 0 where that is not known.
    pub at: i64,
    /// The browser it was made in, or nothing. A service may end a session that turns up under another name.
    pub agent: String,
    /// Which of the service's sites it is of, where it has more than one.
    pub site: String,
    /// The sign-ins to the service's other workspaces, each with a token of its own.
    pub others: Vec<SignIn>,
}

impl SignIn {
    /// None for anything that is no sign-in.
    pub fn read(entry: &Json) -> Option<Self> {
        let said = |one: &Json| one.text().map_or_else(|| one.to_string(), Into::into);
        let words = |key| entry.get(key).and_then(Json::text).unwrap_or_default().into_owned();
        let cookies: BTreeMap<_, _> = entry.get("cookies")?.map()?.0.iter().map(|(name, one)| (name.clone(), said(one))).collect();
        (!cookies.is_empty()).then(|| Self {
            cookies,
            at: entry.get("at").and_then(whole).unwrap_or(0),
            agent: words("agent"),
            site: words("site"),
            others: entry.get("others").and_then(Json::list).unwrap_or_default().iter().filter_map(Self::read).collect(),
        })
    }
    /// As it is kept, `from` the device of that name. Older apps and the browser's extension know the first two alone.
    pub fn json(&self, from: Option<&str>) -> Map {
        let mut out = Map(vec![("cookies".into(), Map(self.cookies.iter().map(|(name, one)| (name.clone(), one.as_str().into())).collect()).into())]);
        if self.at > 0 {
            out.set("at", self.at);
        }
        for (key, one) in [("from", from.unwrap_or_default()), ("agent", &self.agent), ("site", &self.site)] {
            if !one.is_empty() || key == "from" && from.is_some() {
                out.set(key, one);
            }
        }
        if !self.others.is_empty() {
            out.set("others", self.others.iter().map(|it| Json::from(it.json(None))).collect::<Vec<_>>());
        }
        out
    }
    /// This one and the others, each on its own.
    fn each(&self) -> impl Iterator<Item = Self> {
        std::iter::once(Self { others: vec![], ..self.clone() }).chain(self.others.iter().cloned())
    }
    /// Whether `other` signs in to the same, whenever each was made.
    pub fn same(&self, other: &Self) -> bool {
        (&self.cookies, &self.agent, &self.site, self.others.len()) == (&other.cookies, &other.agent, &other.site, other.others.len())
            && self.others.iter().zip(&other.others).all(|(a, b)| a.same(b))
    }
    /// Whether this one, of the same session as `other`, says all that it does and something more: its browser, its site or
    /// another workspace. Older apps kept the cookies alone.
    pub fn completes(&self, other: &Self) -> bool {
        let fits = |theirs: &str, ours: &str| theirs.is_empty() || theirs == ours;
        let token = |it: &Self| it.cookies.get("token").cloned();
        fits(&other.agent, &self.agent)
            && fits(&other.site, &self.site)
            && other.others.iter().all(|one| self.others.iter().any(|mine| token(mine) == token(one)))
            && (self.agent != other.agent || self.site != other.site || self.others.len() > other.others.len())
    }
    /// A short fingerprint of its cookies, to know them again without keeping them.
    pub fn mark(&self) -> String {
        mark(self.cookies.iter().map(|(name, one)| (name.as_str(), one.as_str())).collect())
    }
    /// The same of its token alone, which tells one workspace from another.
    fn workspace(&self) -> String {
        mark(vec![("token", self.cookies.get("token").map_or("", String::as_str))])
    }
}

fn mark(mut cookies: Vec<(&str, &str)>) -> String {
    cookies.sort_by(|a, b| units::order(a.0, b.0));
    let words = Json::List(cookies.into_iter().map(|(name, one)| Json::List(vec![name.into(), one.into()])).collect());
    hex(&sha256(words.to_string().as_bytes())[..8])
}

/// The sign-in the account keeps for a network that only the person signs in to, as Google's.
pub fn entry(record: Json, id: &str) -> Option<SignIn> {
    SignIn::read(known(Some(record))?.get("entries")?.get(id)?)
}

/// The entries of a record. None where they are something else than a list by name.
fn entries(record: &Map) -> Option<Map> {
    match record.get("entries") {
        None | Some(Json::Null) => Some(Map(vec![])),
        Some(entries) => entries.map().cloned(),
    }
}

/// When an entry was signed out of: 0 for one that was not.
fn gone(entry: Option<&Json>) -> i64 {
    entry.and_then(|it| it.get("gone")).and_then(whole).unwrap_or(0)
}

fn sign_ins(entries: Option<&Map>) -> impl Iterator<Item = (String, SignIn)> {
    entries.into_iter().flat_map(|all| &all.0).filter_map(|(id, one)| Some((id.clone(), SignIn::read(one)?)))
}

names! {
    pub enum NetworkState {
        /// Its helper doesn't run: switched off, not started yet, or not in this build.
        Unavailable,
        SignedOut,
        SigningIn,
        Ready,
    }
    /// Whether a network is switched off on this device.
    pub enum NetworkOff {
        No,
        /// The app settled it off by itself, as it does each one it finds no session of the first time it starts. That is
        /// nothing the person chose.
        Settled,
        ByHand,
    }
}
pub use NetworkOff as Off;
pub use NetworkState as State;

/// How a network is on this device now.
#[derive(Clone)]
pub struct Network {
    pub id: String,
    pub state: State,
    pub on: bool,
    pub off: Off,
    /// This build has it, or can fetch what it runs on.
    pub can_connect: bool,
    /// It asks for a passcode besides its cookies.
    pub passcode: bool,
    /// The sign-in it holds. None for one that is this device's alone, made here with a code.
    pub held: Option<SignIn>,
}

/// What is to be done, in order.
pub enum Do {
    /// Read the account's record, for `read`.
    Read,
    /// Write it in place of the one just read, for `written`.
    Write(Json),
    /// Tell the phone this computer follows of the sign-ins here and ask for the ones there, for `phone_said`.
    AskPhone(Json),
    /// Say this to every computer that asked and has no answer yet.
    Answer(Json),
    /// Switch the network on, fetch what it runs on where it isn't here and start it, for `started`.
    SwitchOn(String),
    /// The network has all it needs but its passcode, which its screen asks the person for.
    AskPasscode(String),
    /// Sign in to the network with this, for `signed_in`. Where the person signs in or out there meanwhile, it is let go of.
    SignIn(String, SignIn),
    /// Keep this word under this name on the device, for `SignIns::new` the next time.
    Keep(String, String),
}

/// A sign-in that could be used here.
struct Offer {
    id: String,
    one: SignIn,
    /// It came over the link between a computer and its phone, and not from the account.
    link: bool,
    /// The person has the network on on another device, and when they switched it on.
    asked: bool,
    on: i64,
    /// They switched it off, by this device's own list.
    off: bool,
}

/// The one being signed in with. There is one at a time.
struct Turn {
    id: String,
    one: SignIn,
    stage: Stage,
}

#[derive(PartialEq)]
enum Stage {
    Starting(Use),
    ComingUp(i64),
    SigningIn,
    /// Adding the workspace with this fingerprint.
    Adding(String),
}

#[derive(Default, PartialEq)]
enum Step {
    #[default]
    Idle,
    Reading,
    Writing,
}

/// This device's part in keeping the sign-ins the same.
#[derive(Default)]
pub struct SignIns {
    /// How each network is here. It is to be right whenever something is told.
    pub networks: Vec<Network>,
    /// An Android phone, which signs in by itself to what the person's other devices are signed in to.
    pub phone: bool,
    /// A computer that follows a phone. It may not have the account's words, and then reads nothing but what the phone says.
    pub follows: bool,
    pub name: String,
    /// The relay tells when the record has changed.
    pub told: bool,
    /// Who waits until nothing is under way, by the work.
    pub askers: Vec<u32>,
    /// What is kept on this device, each under `curl_…`.
    kept: HashMap<String, String>,
    /// When each network's sign-in was made, and when each was signed out of, as the record last had it.
    made: HashMap<String, i64>,
    gone: HashMap<String, i64>,
    step: Step,
    again: bool,
    tries: u32,
    /// What the writing under way tells the account: the networks signed out of, and those signed in to.
    telling: [Vec<(String, i64)>; 2],
    asking_phone: bool,
    answer_by: Option<i64>,
    pulled: Option<i64>,
    offers: Vec<Offer>,
    turn: Option<Turn>,
    out: Vec<Do>,
}

impl SignIns {
    /// `kept` is what this device keeps under every name that begins with `curl_`.
    pub fn new(kept: impl IntoIterator<Item = (String, String)>) -> Self {
        Self { kept: kept.into_iter().collect(), ..Self::default() }
    }
    pub fn todo(&mut self) -> Vec<Do> {
        take(&mut self.out)
    }
    /// Whether nothing is under way.
    pub fn rests(&self) -> bool {
        self.step == Step::Idle && self.turn.is_none() && !self.asking_phone && self.offers.is_empty()
    }
    /// When `tick` is to be called next.
    pub fn wake(&self) -> Option<i64> {
        let up = self.turn.as_ref().and_then(|it| if let Stage::ComingUp(until) = it.stage { Some(until) } else { None });
        [up, self.answer_by, self.pulled.map(|at| at + every(self.told))].into_iter().flatten().min()
    }
    pub fn tick(&mut self, now: i64) {
        if self.answer_by.is_some_and(|by| by <= now) {
            self.answer(None, now);
        }
        if self.pulled.is_some_and(|at| at + every(self.told) <= now) {
            self.pull(now);
        }
        self.changed(now);
    }

    /// Brings this device and the account's others into step: as the relay says hello or that the record changed, and as
    /// the app comes to the front. By itself it is done again every few minutes.
    pub fn pull(&mut self, now: i64) {
        self.pulled = Some(now);
        self.ask_phone(now);
        self.meet();
    }
    /// The person signed in to a network here, which now holds that. One of several workspaces signed out of is the same:
    /// what is left is the sign-in.
    pub fn share(&mut self, id: &str, now: i64) {
        let Some(mark) = self.network(id).and_then(|it| it.held.as_ref()).map(SignIn::mark) else { return };
        let at = self.later(id, now).to_string();
        for (kind, word) in [("mine", &at), ("seen", &mark), ("done", &mark), ("due", &at), ("applied", &at)] {
            self.keep(kind, id, word.clone());
        }
        self.ask_phone(now);
        self.meet();
    }
    /// The person signed out of a network here. The account stops keeping its sign-in, and the other devices stay signed in.
    pub fn unshare(&mut self, id: &str, now: i64) {
        let at = self.later(id, now);
        let mut leaving = self.leaving();
        leaving.retain(|it| it.0 != id);
        leaving.push((id.into(), at));
        self.keep_leaving(&leaving);
        self.meet();
    }

    /// The record, as it was asked for: none where nothing is kept yet.
    pub fn read(&mut self, record: Result<Option<Json>, No>, switches: &Switches, now: i64) {
        if self.step != Step::Reading {
            return;
        }
        self.step = Step::Idle;
        let record = record.ok().and_then(known).and_then(|it| Some((entries(&it)?, it)));
        self.tries = if record.is_some() { self.tries } else { 0 };
        if let Some((entries, record)) = &record {
            self.gone = entries.0.iter().map(|(id, one)| (id.clone(), gone(Some(one)))).filter(|it| it.1 > 0).collect();
            self.made = sign_ins(Some(entries)).map(|(id, one)| (id, one.at)).collect();
            let on = |id: &str| switches.said_on_at(&format!("net{id}"), record.get("plugins"));
            self.offers.iter_mut().for_each(|it| it.on = on(&it.id));
            for (id, one) in sign_ins(Some(entries)) {
                let on = on(&id);
                self.offer(id, one, false, on > 0, on, switches);
            }
        }
        if self.answer_by.is_some() {
            self.answer(record.as_ref().map(|it| &it.0), now);
        }
        if let Some((before, mut record)) = record {
            let entries = self.join(&before, now);
            if entries == before {
                self.settle();
            } else {
                record.set("entries", entries);
                self.step = Step::Writing;
                self.out.push(Do::Write(record.into()));
            }
        }
        self.rest(now);
    }
    /// What became of the writing. Where another device wrote in between, it is read, joined and written again.
    pub fn written(&mut self, how: Result<(), No>, now: i64) {
        if self.step != Step::Writing {
            return;
        }
        self.step = Step::Idle;
        match how {
            Ok(()) => self.settle(),
            Err(No::Changed) if self.tries + 1 < TRIES => {
                self.tries += 1;
                self.again = true;
            }
            // It stays to be told, at the next reading.
            Err(_) => self.tries = 0,
        }
        self.rest(now);
    }

    /// On a computer that follows a phone: what it answered. None where it is away, or too old to say.
    pub fn phone_said(&mut self, answer: Option<&Json>, switches: &Switches, now: i64) {
        self.asking_phone = false;
        for (id, one) in sign_ins(answer.and_then(|it| it.get("entries")?.map())) {
            self.offer(id, one, true, false, 0, switches);
        }
        self.rest(now);
    }
    /// On a phone: a computer that follows it asks, in `{"what": {"held": {…}}}`, and says which sign-ins it holds itself.
    pub fn asked(&mut self, question: &Json, switches: &Switches, now: i64) {
        let what = question.get("what").filter(|it| it.map().is_some()).unwrap_or(question);
        for (id, one) in sign_ins(what.get("held").and_then(Json::map)) {
            let on = switches.said_on_at(&format!("net{id}"), None);
            self.offer(id, one, true, switches.is_on(), on, switches);
        }
        self.answer_by.get_or_insert(now + ANSWER);
        self.meet();
    }

    /// The network that was to be switched on was started, or can't be.
    pub fn started(&mut self, id: &str, now: i64) {
        let Some(turn) = self.turn.as_mut().filter(|it| it.id == id) else { return };
        let Stage::Starting(how) = turn.stage else { return };
        if how == Use::AskPasscode {
            self.turn = None;
            self.out.push(Do::AskPasscode(id.into()));
        } else {
            turn.stage = Stage::ComingUp(now + COMING_UP);
        }
        self.changed(now);
    }
    /// How a network is has changed.
    pub fn changed(&mut self, now: i64) {
        if let Some(Turn { id, one, stage: Stage::ComingUp(until) }) = &self.turn {
            let network = self.network(id);
            let state = network.map_or(State::Unavailable, |it| it.state);
            if state == State::SignedOut && network.is_some_and(|it| it.off != Off::ByHand) && !self.ended(id, one.at) {
                self.sign_in();
            } else if state != State::Unavailable || *until <= now {
                self.turn = None;
            }
        }
        self.next(now);
    }
    pub fn signed_in(&mut self, id: &str, how: bool, now: i64) {
        let Some(turn) = self.turn.take_if(|it| it.id == id) else { return };
        match &turn.stage {
            Stage::SigningIn if how => {
                self.took(id, &turn.one);
                // It came over the link, and the account has nothing as new.
                if turn.one.at > self.made.get(id).copied().unwrap_or(0) {
                    self.meet();
                }
                self.add_others(turn, now);
            }
            Stage::SigningIn => self.failed("failed", id, &turn.one.mark(), now),
            Stage::Adding(mark) => {
                if how {
                    self.keep("others", &format!("{id}_{mark}"), String::new());
                    self.dealt_with(id, [mark.clone()]);
                } else {
                    self.failed("others", &format!("{id}_{mark}"), mark, now);
                }
                self.add_others(turn, now);
            }
            _ => self.turn = Some(turn),
        }
        self.next(now);
    }
    /// This device was signed in with `one`, by itself or by the person. It counts as made when it was made and not now, so
    /// that this device's copy never takes the place of the one it came from.
    pub fn took(&mut self, id: &str, one: &SignIn) {
        let (mark, at) = (one.mark(), one.at.to_string());
        for (kind, word) in [("tried", &mark), ("done", &mark), ("applied", &at), ("failed", &String::new())] {
            self.keep(kind, id, word.clone());
        }
        if one.at > 0 {
            for (kind, word) in [("mine", &at), ("seen", &mark), ("took", &at)] {
                self.keep(kind, id, word.clone());
            }
        }
        if self.phone && one.cookies.contains_key("token") {
            self.dealt_with(id, [one.workspace()]);
        }
    }

    // --- the record

    fn meet(&mut self) {
        if self.step == Step::Idle {
            self.step = Step::Reading;
            self.out.push(Do::Read);
        } else {
            self.again = true;
        }
    }
    fn rest(&mut self, now: i64) {
        if self.step == Step::Idle && take(&mut self.again) {
            self.meet();
        }
        self.next(now);
    }
    /// The entries as they should be: what was signed out of here since is gone, and what this device holds is there where
    /// the account has nothing as new.
    fn join(&mut self, before: &Map, now: i64) -> Map {
        let mut out = before.clone();
        let leaving = self.leaving();
        for (id, at) in &leaving {
            let there = out.get(id);
            if there.and_then(SignIn::read).map_or_else(|| gone(there) < *at, |it| it.at <= *at) {
                out.set(id, json!({"gone": *at}));
            }
        }
        let held = self.held(now);
        for (id, mine) in &held {
            let entry = out.get(id);
            let there = entry.and_then(SignIn::read);
            if let Some(there) = &there {
                if there.same(mine) {
                    continue;
                }
                // The session the account keeps, whole here. What is missing is added, and it stays made when it was. It is
                // known by its cookies, and where they have changed since, by its time on the device that made it.
                let alike = there.cookies == mine.cookies;
                let made_here = there.at == mine.at && self.word("took", id) != there.at.to_string();
                if (alike || made_here) && mine.completes(there) {
                    let mut whole = entry.and_then(Json::map).cloned().unwrap_or_default();
                    for (key, one) in (SignIn { at: there.at, ..mine.clone() }).json(Some(&self.name)).0 {
                        whole.set(&key, one);
                    }
                    out.set(id, whole);
                    continue;
                }
                // Less of it is known here. That is no reason to take it away, unless a workspace was signed out of here and
                // the account was not told.
                if alike && self.word("due", id) != mine.at.to_string() {
                    continue;
                }
            }
            if mine.at > there.map_or_else(|| gone(entry), |it| it.at) {
                out.set(id, mine.json(Some(&self.name)));
            }
        }
        let due = held.into_iter().map(|(id, one)| (id, one.at)).filter(|(id, at)| self.word("due", id) == at.to_string()).collect();
        self.telling = [leaving, due];
        out
    }
    /// The account has what it was to be told, but for what the person did meanwhile.
    fn settle(&mut self) {
        self.tries = 0;
        let [left, due] = take(&mut self.telling);
        let mut leaving = self.leaving();
        leaving.retain(|it| !left.contains(it));
        self.keep_leaving(&leaving);
        for (id, at) in left {
            let gone = self.gone.entry(id).or_default();
            *gone = at.max(*gone);
        }
        for (id, at) in due {
            if self.word("due", &id) == at.to_string() {
                self.keep("due", &id, String::new());
            }
        }
    }

    // --- the phone and the computer that follows it

    fn ask_phone(&mut self, now: i64) {
        if self.follows {
            self.asking_phone = true;
            let held = Map(self.held(now).into_iter().map(|(id, one)| (id, one.json(None).into())).collect());
            self.out.push(Do::AskPhone(held.into()));
        }
    }
    /// What the account keeps and what this phone holds, the newer of each. Not a sign-in that is no use without a passcode.
    fn answer(&mut self, entries: Option<&Map>, now: i64) {
        self.answer_by = None;
        let mut found: Vec<_> = sign_ins(entries).filter(|(id, one)| !self.ended(id, one.at)).collect();
        for (id, mine) in self.held(now) {
            match found.iter_mut().find(|it| it.0 == id) {
                Some((_, had)) if mine.at < had.at || mine.same(had) => {}
                Some((_, had)) => *had = mine,
                None if self.ended(&id, mine.at) => {}
                None => found.push((id, mine)),
            }
        }
        found.retain(|(id, _)| !self.network(id).is_some_and(|it| it.passcode));
        let found = Map(found.into_iter().map(|(id, one)| (id, one.json(None).into())).collect());
        self.out.push(Do::Answer(json!({"entries": found})));
    }

    // --- signing in here

    fn offer(&mut self, id: String, one: SignIn, link: bool, asked: bool, on: i64, switches: &Switches) {
        if self.network(&id).is_none() {
            return;
        }
        let off = switches.said_off(&format!("net{id}"));
        self.offers.retain(|it| it.id != id || it.link != link);
        self.offers.push(Offer { id, one, link, asked, on, off });
    }
    /// Looks at the offers one by one, once all that were asked for are here. Of two for one network the newer is first.
    fn next(&mut self, now: i64) {
        while self.turn.is_none() && !self.asking_phone && self.step != Step::Reading && !self.offers.is_empty() {
            let id = &self.offers[0].id;
            let of_it = self.offers.iter().enumerate().filter(|(_, it)| it.id == *id);
            let newest = of_it.rev().max_by_key(|(_, it)| it.one.at).map_or(0, |it| it.0);
            let offer = self.offers.remove(newest);
            self.consider(offer, now);
        }
    }
    fn consider(&mut self, Offer { id, one, asked, on, off, .. }: Offer, now: i64) {
        let Some(network) = self.networks.iter().find(|it| it.id == id) else { return };
        let (state, mark, applied) = (network.state, one.mark(), self.time("applied", &id));
        if state == State::SigningIn || self.ended(&id, one.at) {
            return;
        }
        // The session there is stays as it is. Signed out of it later, this same sign-in is not used again.
        if state == State::Ready {
            for (kind, word) in [("applied", applied.max(one.at).to_string()), ("tried", mark.clone()), ("done", mark)] {
                self.keep(kind, &id, word);
            }
            return self.add_others(Turn { id, one, stage: Stage::SigningIn }, now);
        }
        let how = choose(Case {
            mark: &mark,
            at: one.at,
            now,
            phone: self.phone,
            on: network.on,
            can_connect: network.can_connect,
            always: id == "discord",
            passcode: network.passcode,
            switched_off: network.off == Off::ByHand || network.off == Off::Settled && off,
            asked,
            // On before the list of switches began is no decision.
            asked_at: if on > Switches::SEED_ON { on } else { 0 },
            // Also what was held here last, whichever the account had by then.
            done: ["done", "seen"].map(|kind| self.word(kind, &id)).into_iter().find(|it| *it == mark).unwrap_or_default(),
            tried: self.word("tried", &id),
            applied,
            failed: &self.failure("failed", &id, &mark),
        });
        if how == Use::Leave {
            return;
        }
        if state == State::Unavailable {
            self.out.push(Do::SwitchOn(id.clone()));
            self.turn = Some(Turn { id, one, stage: Stage::Starting(how) });
        } else if how == Use::AskPasscode {
            self.out.push(Do::AskPasscode(id));
        } else {
            self.turn = Some(Turn { id, one, stage: Stage::SigningIn });
            self.sign_in();
        }
    }
    fn sign_in(&mut self) {
        if let Some(turn) = &mut self.turn {
            turn.stage = Stage::SigningIn;
            self.out.push(Do::SignIn(turn.id.clone(), turn.one.clone()));
        }
    }
    /// On a phone signed in to the network: adds the next of the sign-in's workspaces that isn't here. Each is added once, so
    /// that one signed out of here stays away.
    fn add_others(&mut self, turn: Turn, now: i64) {
        let Turn { id, one, .. } = turn;
        let adds = self.phone && !one.others.is_empty() && !self.ended(&id, one.at);
        let Some(network) = self.network(&id).filter(|it| adds && it.state == State::Ready) else { return };
        let here: Vec<_> = network.held.iter().flat_map(SignIn::each).map(|it| it.workspace()).collect();
        self.dealt_with(&id, here);
        let done = self.word("others", &id);
        let next = one.each().map(|it| (it.workspace(), it)).find(|(mark, _)| {
            let failed = self.failure("others", &format!("{id}_{mark}"), mark);
            !done.split(',').any(|it| it == mark) && (failed.times == 0 || failed.due(now))
        });
        if let Some((mark, workspace)) = next {
            self.out.push(Do::SignIn(id.clone(), workspace));
            self.turn = Some(Turn { id, one, stage: Stage::Adding(mark) });
        }
    }
    fn dealt_with(&mut self, id: &str, marks: impl IntoIterator<Item = String>) {
        let mut all: Vec<_> = self.word("others", id).split(',').filter(|it| !it.is_empty()).map(String::from).collect();
        for mark in marks {
            if !all.contains(&mark) {
                all.push(mark);
            }
        }
        self.keep("others", id, all.join(","));
    }
    /// Notes that it failed once more. The account and the link may each have one that does, so the last two are kept, a comma
    /// between: tried in turn, neither is taken for new.
    fn failed(&mut self, kind: &str, id: &str, mark: &str, now: i64) {
        let failed = self.failure(kind, id, mark).again(mark, now).words();
        let others = self.word(kind, id).split(',').filter(|it| !it.is_empty() && Failed::read(it).mark != mark);
        let all: Vec<_> = std::iter::once(failed.as_str()).chain(others).take(2).collect();
        self.keep(kind, id, all.join(","));
    }
    fn failure(&self, kind: &str, id: &str, mark: &str) -> Failed {
        self.word(kind, id).split(',').map(Failed::read).find(|it| it.mark == mark).unwrap_or_default()
    }

    // --- what is known

    fn network(&self, id: &str) -> Option<&Network> {
        self.networks.iter().find(|it| it.id == id)
    }
    /// The sign-ins this device holds, each with when it was made. One from before that was kept is given the moment it is
    /// first met.
    fn held(&mut self, now: i64) -> Vec<(String, SignIn)> {
        let held: Vec<_> =
            self.networks.iter().filter(|it| it.state == State::Ready).filter_map(|it| Some((it.id.clone(), it.held.clone()?))).collect();
        let with_time = |(id, mut one): (String, SignIn)| {
            let made = self.time("mine", &id);
            one.at = if made == 0 { now } else { made };
            self.keep("mine", &id, one.at.to_string());
            self.keep("seen", &id, one.mark());
            if self.phone && one.cookies.contains_key("token") {
                self.dealt_with(&id, one.each().map(|it| it.workspace()));
            }
            (id, one)
        };
        held.into_iter().map(with_time).collect()
    }
    /// Whether a sign-in made at `at` was signed out of since, here or on another device: then it is used no more.
    fn ended(&self, id: &str, at: i64) -> bool {
        self.gone_at(id).is_some_and(|gone| at <= gone)
    }
    fn gone_at(&self, id: &str) -> Option<i64> {
        let here = self.leaving().into_iter().find(|it| it.0 == id).map(|it| it.1);
        here.max(self.gone.get(id).copied())
    }
    /// When what the person does now is said to have been: later than all that is known of the network, even where another
    /// device's clock is ahead of this one's.
    fn later(&self, id: &str, now: i64) -> i64 {
        let known = [self.time("mine", id), self.time("applied", id), self.made.get(id).copied().unwrap_or(0), self.gone_at(id).unwrap_or(0)];
        known.into_iter().fold(now, |at, known| at.max(known.saturating_add(1)))
    }
    /// The networks signed out of here of which the account was not told yet, and when: `<network>:<ms>`, a comma between.
    fn leaving(&self) -> Vec<(String, i64)> {
        let words = self.kept.get("curl_gone").map_or("", String::as_str);
        words.split(',').filter_map(|it| it.split_once(':')).filter_map(|(id, at)| Some((id.to_owned(), at.parse().ok()?))).collect()
    }
    fn keep_leaving(&mut self, all: &[(String, i64)]) {
        let words: Vec<_> = all.iter().map(|(id, at)| format!("{id}:{at}")).collect();
        self.keep_as("curl_gone".into(), words.join(","));
    }
    fn word(&self, kind: &str, id: &str) -> &str {
        self.kept.get(&format!("curl_{kind}_{id}")).map_or("", String::as_str)
    }
    fn time(&self, kind: &str, id: &str) -> i64 {
        self.word(kind, id).parse().unwrap_or(0)
    }
    fn keep(&mut self, kind: &str, id: &str, word: String) {
        self.keep_as(format!("curl_{kind}_{id}"), word);
    }
    fn keep_as(&mut self, name: String, word: String) {
        if self.kept.get(&name).map_or("", String::as_str) != word {
            self.out.push(Do::Keep(name.clone(), word.clone()));
            self.kept.insert(name, word);
        }
    }
}
