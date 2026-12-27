//! The agents a person made on this device, each with the token by which a program speaks for it here, and which agents, of
//! anyone's, may no longer write. What an agent may read and write is found here, as what others' agents say is.
use super::papers::{Paper, Revocation};
#[cfg(test)]
use super::papers::{Proof, Said};
use crate::circles::{CircleRight as Right, Record, Space, SpaceKind as Kind, SpaceWriters as Writers};
#[cfg(test)]
use crate::crypto::public_key;
use crate::crypto::{random, same};
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::spaces::put;
use crate::text::units;
use crate::time::MINUTE;
use std::cmp::Reverse;
use std::collections::HashMap;
use zeroize::Zeroizing;

/// How many messages one agent sends in a minute at the most: two that answer each other would never end.
pub(super) const MOST_A_MINUTE: usize = 30;
/// The most of others' revocations that are kept, and that a newcomer is told.
const MOST_REVOKED: usize = 4096;
const PER_PERSON: usize = 100;
const MOST_TOLD: usize = 100;
/// The most messages an agent reads at once.
const MOST_READ: usize = 200;

/// What whoever runs this is to do.
pub enum Do {
    /// Keep these texts, `agents_records_v2` and `agents_revoked_v2`.
    KeepAgents(String),
    KeepRevoked(String),
    /// Keep the secrets of a new agent where the device keeps its own: its private key in hex under `agent_key_` and its id,
    /// and its token under `agent_tok_` and its id.
    #[cfg(test)]
    KeepSecrets {
        agent: String,
        key: Zeroizing<String>,
        token: Zeroizing<String>,
    },
    /// Wipe both of these, and take the agent out of any room it is in.
    Forget(String),
    /// Tell this (`agrev`) in every open space that agents may write in.
    Tell(Json),
}

/// One of them. Its key is not here: it is read when the agent is to sign.
pub struct Agent {
    pub paper: Paper,
    /// Empty where it can't be read, and once the agent is revoked.
    token: Zeroizing<String>,
    pub made: i64,
    pub revoked: bool,
    pub revoked_at: Option<i64>,
    pub used: Option<i64>,
    /// What a later version keeps besides.
    rest: Map,
}

impl Agent {
    fn read(j: &Json) -> Option<Self> {
        let number = |key| j.get(key).and_then(Json::int);
        let known = ["del", "at", "rev", "rat", "lu"];
        Some(Self {
            paper: Paper::read(j.get("del")?)?,
            token: Zeroizing::default(),
            made: number("at")?,
            revoked: j.get("rev") == Some(&true.into()),
            revoked_at: number("rat"),
            used: number("lu"),
            rest: Map(j.members().iter().filter(|(key, _)| !known.contains(&&**key)).cloned().collect()),
        })
    }

    pub(super) fn json(&self) -> Json {
        let mut out = json!({"del": self.paper.to_json(), "at": self.made}).into_map();
        put(&mut out, "rev", self.revoked.then_some(true));
        put(&mut out, "rat", self.revoked_at);
        put(&mut out, "lu", self.used);
        out.0.extend(self.rest.0.iter().cloned());
        out.into()
    }

    /// Whether it may still speak: it wasn't revoked, its token is here, and its paper hasn't run out.
    pub fn is_active(&self, now: i64) -> bool {
        super::agent_active(self.revoked, !self.token.is_empty(), self.paper.ends, now)
    }
    /// What a program shows to speak for it, for the person to copy.
    #[cfg(test)]
    pub fn token(&self) -> &str {
        &self.token
    }
}

/// Where a message is, or would be: a circle by its seed and its record, and a space of it that no other circle shares.
pub struct Place<'a> {
    pub circle: &'a str,
    pub record: &'a Record,
    pub space: &'a Space,
}

impl Place<'_> {
    /// Whether agents write there at all, the circle's own assistant among them.
    pub fn takes_agents(&self) -> bool {
        self.space.writers() != Writers::People && !self.space.read_only()
    }

    pub(super) fn for_agent(&self, paper: &Paper, same: &str, is_out: impl Fn(&str) -> bool) -> bool {
        !self.space.is_blend() && self.space.kind != Kind::Files && self.takes(paper, same, is_out)
    }

    /// Whether this one does. Its person has to have the right to write there and to let others; `same` is the account they
    /// go by now, who may have it in their place. `is_out` says who has left the circle or was put out.
    pub(super) fn takes(&self, paper: &Paper, same: &str, is_out: impl Fn(&str) -> bool) -> bool {
        let seed = &*self.space.seed;
        let may = |right| self.record.may(&paper.person, Some(seed), right) || self.record.may(same, Some(seed), right);
        // Nobody can pay for an agent.
        let is_free = self.record.rest.get("pay").is_none_or(Json::is_null);
        let is_in = !is_out(&paper.agent) && !is_out(&paper.person);
        self.takes_agents() && is_free && is_in && paper.covers(self.circle, seed) && may(Right::Write) && may(Right::Delegate)
    }
}

#[derive(Default)]
pub struct Agents {
    agents: Vec<Agent>,
    /// By when they were first heard.
    revoked: Vec<Revocation>,
    /// When each agent sent something in the last minute.
    sent: HashMap<String, Vec<i64>>,
    /// Whether the first two are to be kept anew.
    changed: [bool; 2],
    out: Vec<Do>,
}

impl Agents {
    /// What is kept of both. The token of each that [wants one](Self::without_token) is to be read next.
    pub fn read(agents: &str, revoked: &str) -> Self {
        let read = |text| Json::read(text).map(|it| it.list().unwrap_or_default().to_vec()).unwrap_or_default();
        let agents = read(agents).iter().filter_map(Agent::read).collect();
        Self::from_records(agents, read(revoked).iter().filter_map(Revocation::check))
    }

    pub(super) fn from_records(agents: Vec<Agent>, notices: impl Iterator<Item = Revocation>) -> Self {
        let mut it = Self { agents, ..Self::default() };
        // Earlier versions kept every record. Wait for the circle list before choosing which to keep.
        let mut positions = HashMap::new();
        for one in notices {
            let at = *positions.entry((one.agent.clone(), one.person.clone())).or_insert(it.revoked.len());
            if let Some(had) = it.revoked.get_mut(at) {
                if one.at > had.at {
                    *had = one;
                }
            } else {
                it.revoked.push(one);
            }
        }
        it
    }

    pub(super) fn needs_room(&self) -> bool {
        self.revoked.len() > PER_PERSON
    }

    /// Keep earlier entries in book order. Records for this account have no limit.
    pub(super) fn keep_for(&mut self, me: &str, knows: impl Fn(&str) -> bool) -> bool {
        if me.is_empty() {
            return false;
        }
        let had = self.revoked.len();
        let mut counts = HashMap::new();
        self.revoked.retain(|one| {
            if one.person == me {
                return true;
            }
            let n = counts.entry(one.person.clone()).or_insert(0);
            *n += 1;
            *n <= PER_PERSON
        });
        self.make_room(me, knows);
        let changed = self.revoked.len() != had;
        self.changed[1] |= changed;
        changed
    }

    pub(super) fn make_room(&mut self, me: &str, knows: impl Fn(&str) -> bool) {
        let extra = self.revoked.len().saturating_sub(MOST_REVOKED);
        if extra > 0 {
            self.remove_earlier(me, knows, true, extra);
        }
    }

    /// Strangers first, then the most represented person, oldest first on a tie. Counting backwards
    /// gives each entry the number its person would still have after the earlier ones went.
    fn remove_earlier(&mut self, me: &str, knows: impl Fn(&str) -> bool, allow_known: bool, count: usize) -> bool {
        if me.is_empty() {
            return false;
        }
        let mut counts = HashMap::new();
        let mut choices = Vec::new();
        for (i, one) in self.revoked.iter().enumerate().rev() {
            if one.person == me {
                continue;
            }
            let (known, n) = counts.entry(one.person.as_str()).or_insert_with(|| (knows(&one.person), 0usize));
            if allow_known || !*known {
                *n += 1;
                choices.push((*known, Reverse(*n), i));
            }
        }
        if choices.is_empty() {
            return false;
        }
        if count == 1 {
            let (_, _, i) = choices.into_iter().min().unwrap();
            self.revoked.remove(i);
        } else {
            if count < choices.len() {
                choices.select_nth_unstable(count);
                choices.truncate(count);
            }
            let mut keep = vec![true; self.revoked.len()];
            for (_, _, i) in choices {
                keep[i] = false;
            }
            let mut keep = keep.into_iter();
            self.revoked.retain(|_| keep.next().unwrap());
        }
        true
    }

    pub fn without_token(&self) -> impl Iterator<Item = &str> {
        self.agents.iter().filter(|it| !it.revoked && it.token.is_empty()).map(|it| &*it.paper.agent)
    }
    pub fn token_is(&mut self, agent: &str, token: &str) {
        if let Some(it) = self.find(agent).filter(|it| !it.revoked) {
            it.token = units::trim(token).to_owned().into();
        }
    }

    /// In the order it is to be done: an agent's secrets are there before it is, and are wiped once it is known to be revoked.
    pub fn todo(&mut self) -> Vec<Do> {
        #[cfg(test)]
        let is_new = |one: &Do| matches!(one, Do::KeepSecrets { .. });
        #[cfg(not(test))]
        let is_new = |_: &Do| false;
        let (mut out, after): (Vec<_>, Vec<_>) = std::mem::take(&mut self.out).into_iter().partition(is_new);
        let [agents, revoked] = std::mem::take(&mut self.changed);
        out.extend(agents.then(|| Do::KeepAgents(list(&self.agents, Agent::json))));
        out.extend(revoked.then(|| Do::KeepRevoked(list(&self.revoked, Revocation::to_json))));
        out.extend(after);
        out
    }
    /// All of them, the newest first.
    pub fn all(&self) -> &[Agent] {
        &self.agents
    }
    pub fn get(&self, agent: &str) -> Option<&Agent> {
        self.agents.iter().find(|it| it.paper.agent == agent)
    }
    fn find(&mut self, agent: &str) -> Option<&mut Agent> {
        self.agents.iter_mut().find(|it| it.paper.agent == agent)
    }
    pub fn by_token(&self, token: &str, now: i64) -> Option<&Agent> {
        self.agents.iter().rev().find(|it| it.is_active(now) && same(it.token.as_bytes(), token.as_bytes()))
    }

    /// A new agent, by the paper its person has signed and its private key. False where the two don't go together.
    #[cfg(test)]
    pub fn add(&mut self, paper: Paper, key: &[u8], now: i64) -> bool {
        let fits = paper.holds() && public_key(key).is_some_and(|key| hex(&key) == paper.agent_key);
        if fits {
            let token = Self::new_token();
            self.out.push(Do::KeepSecrets { agent: paper.agent.clone(), key: hex(key).into(), token: token.clone() });
            self.insert(paper, token, now);
        }
        fits
    }

    pub(super) fn new_token() -> Zeroizing<String> {
        Zeroizing::new(format!("agt_{}", hex(&*Zeroizing::new(random::<24>()))))
    }

    pub(super) fn insert(&mut self, paper: Paper, token: Zeroizing<String>, now: i64) {
        self.agents.insert(0, Agent { paper, token, made: now, revoked: false, revoked_at: None, used: None, rest: Map::default() });
        self.changed[0] = true;
    }

    pub(super) fn revoked(&self) -> impl Iterator<Item = &Revocation> {
        self.revoked.iter()
    }

    /// Lets one write no more, here and at once. The notice, for whoever holds its person's key to sign and hand to
    /// [`Self::notice`], tells the others; none where there is no such agent.
    pub fn revoke(&mut self, agent: &str, now: i64) -> Option<Revocation> {
        let it = self.find(agent)?;
        if !it.revoked {
            (it.revoked, it.revoked_at, it.token) = (true, Some(now), Zeroizing::default());
        }
        let key = crate::files::unhex(&it.paper.person_key)?;
        self.changed[0] = true;
        self.out.push(Do::Forget(agent.into()));
        Revocation::unsigned(agent, &key, now)
    }
    pub fn notice(&mut self, notice: Revocation, me: &str, knows: impl Fn(&str) -> bool) -> bool {
        let holds = notice.holds();
        if holds {
            self.out.push(Do::Tell(notice.to_json()));
            self.hear(notice, me, knows);
        }
        holds
    }

    /// Takes one out of the list, once it may write no more.
    pub fn remove(&mut self, agent: &str, now: i64) -> bool {
        let gone = self.get(agent).is_some_and(|it| !it.is_active(now));
        if gone {
            self.agents.retain(|it| it.paper.agent != agent);
            self.out.push(Do::Forget(agent.into()));
            self.changed[0] = true;
        }
        gone
    }

    /// What was heard of an agent, already [checked](Revocation::check): whether it is news. `knows` says whether a person
    /// is one of this device's circles: when there are too many, those of strangers are let go of first.
    pub fn hear(&mut self, notice: Revocation, me: &str, knows: impl Fn(&str) -> bool) -> bool {
        let (agent, person, at) = (notice.agent.clone(), notice.person.clone(), notice.at);
        if !self.put(notice, me, knows) {
            return false;
        }
        if let Some(it) = self.find(&agent).filter(|it| it.paper.person == person && !it.revoked) {
            (it.revoked, it.revoked_at, it.token) = (true, Some(at), Zeroizing::default());
            self.out.push(Do::Forget(agent));
            self.changed[0] = true;
        }
        self.changed[1] = true;
        true
    }

    fn put(&mut self, notice: Revocation, me: &str, knows: impl Fn(&str) -> bool) -> bool {
        if let Some(had) = self.revoked.iter_mut().find(|it| it.agent == notice.agent && it.person == notice.person) {
            let is_news = notice.at > had.at;
            if is_news {
                *had = notice;
            }
            return is_news;
        }
        let mine = notice.person == me;
        if !mine && self.revoked.iter().filter(|it| it.person == notice.person).nth(PER_PERSON - 1).is_some() {
            return false;
        }
        if self.revoked.len() >= MOST_REVOKED {
            let eligible = mine || knows(&notice.person);
            if !self.remove_earlier(me, knows, eligible, 1) && !mine {
                return false;
            }
        }
        self.revoked.push(notice);
        true
    }

    /// What someone who comes into a space is told (`agrevs`), in the order first heard.
    pub fn told(&self, knows: impl Fn(&str) -> bool) -> Vec<Json> {
        self.revoked.iter().filter(|it| knows(&it.person)).take(MOST_TOLD).map(Revocation::to_json).collect()
    }

    /// Whether an agent may no longer write for a person: at all, or already at some time.
    pub fn is_revoked(&self, agent: &str, person: &str, at: Option<i64>) -> bool {
        let here = self.get(agent).filter(|it| it.paper.person == person && it.revoked);
        let heard = self.revoked.iter().find(|it| it.agent == agent && it.person == person);
        super::agent_revoked(here.is_some(), here.and_then(|it| it.revoked_at), heard.map(|it| it.at), at)
    }

    /// Whether an agent's message stands where it was said. One that is just being said comes with the time it is `now`, and
    /// has to hold then too, whatever time it gives itself. `same` and `is_out` are as the circle has them: the account the
    /// person goes by now, and who is out of the circle.
    #[cfg(test)]
    pub fn lets(&self, proof: &Proof, said: &Said, place: &Place, same: &str, is_out: impl Fn(&str) -> bool, now: Option<i64>) -> bool {
        let paper = &proof.paper;
        let then = if now.is_some() { None } else { Some(said.at) };
        let in_time = paper.is_on(said.at) && now.is_none_or(|now| paper.is_on(now));
        in_time
            && !self.is_revoked(&paper.agent, &paper.person, then)
            && place.takes(paper, same, is_out)
            && proof.is_of(said, place.circle, &place.space.seed)
    }

    /// Whether an agent of this device may read and write there now. A space it may not, it isn't told of.
    #[cfg(test)]
    pub fn reaches(&self, agent: &Agent, place: &Place, same: &str, is_out: impl Fn(&str) -> bool, now: i64) -> bool {
        let paper = &agent.paper;
        let is_on = agent.is_active(now) && paper.is_on(now) && !self.is_revoked(&paper.agent, &paper.person, None);
        is_on && place.for_agent(paper, same, is_out) && paper.holds()
    }

    /// Whether an agent may send one more now, which is then counted.
    pub fn may_send(&mut self, agent: &str, now: i64) -> bool {
        let sent = self.sent.entry(agent.into()).or_default();
        sent.retain(|at| (0..=MINUTE).contains(&(now - at)));
        let may = sent.len() < MOST_A_MINUTE;
        if may {
            sent.push(now);
        }
        may
    }
    pub fn has_sent(&mut self, agent: &str, now: i64) {
        if let Some(it) = self.find(agent) {
            it.used = Some(now);
            self.changed[0] = true;
        }
    }
}

fn list<T>(all: &[T], json: fn(&T) -> Json) -> String {
    Json::from(all.iter().map(json).collect::<Vec<_>>()).to_string()
}

/// What an agent asks to read of a space.
#[derive(Default)]
pub struct Reading<'a> {
    pub most: usize,
    /// Only what came after this time, or after the message with this id at it: then the first of them, so that whoever asks
    /// on from there misses none. The last ones otherwise.
    pub after: Option<(i64, &'a str)>,
    /// One more than `most`, which tells that there are more.
    pub ahead: bool,
    pub thread: Option<&'a str>,
    /// None that this one wrote.
    pub but: Option<&'a str>,
}

/// A message, as much as such a reading goes by.
pub struct Line<'a> {
    pub id: &'a str,
    pub by: &'a str,
    pub at: i64,
    pub thread: Option<&'a str>,
}

impl Reading<'_> {
    #[cfg(test)]
    pub fn of<'b>(&self, all: impl Iterator<Item = Line<'b>>) -> Vec<&'b str> {
        self.select(all, |_, it| it.id)
    }

    /// Filter and page the original rows. An id alone does not identify a position in the host's list.
    pub fn select<'b, T>(&self, all: impl Iterator<Item = Line<'b>>, take: impl Fn(usize, Line<'b>) -> T) -> Vec<T> {
        let is_later = |it: &Line| self.after.is_none_or(|(at, id)| it.at > at || it.at == at && !id.is_empty() && units::order(it.id, id).is_gt());
        let is_there = |it: &Line| self.thread.is_none_or(|root| it.thread == Some(root) || it.id == root);
        let fits = all.enumerate().filter(|(_, it)| self.but != Some(it.by) && is_later(it) && is_there(it)).map(|(index, it)| take(index, it));
        let most = self.most.clamp(1, MOST_READ);
        if self.after.is_some() {
            return fits.take(most + usize::from(self.ahead)).collect();
        }
        let mut all: Vec<_> = fits.collect();
        all.drain(..all.len().saturating_sub(most));
        all
    }
}
