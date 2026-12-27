//! An agent's papers: the paper a person signs to let an agent write for them, the agent's own signature over each message
//! it writes, and the person's word that it may no longer. None of them says a circle's or a space's seed, which would let
//! whoever reads it in: they are named by handles, which are made from the seeds and lead nowhere.
use crate::circles::HUES;
use crate::crypto::{is_key, name_of, sha256};
use crate::files::{hex, is_hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::spaces::{holds, put};
use crate::text::units;
use crate::time::MINUTE;
use std::collections::BTreeSet;

/// The most circles a paper names, and the most spaces.
const MOST_PLACES: usize = 32;
/// The longest a name in a paper is as it is made, and as a person's is read.
const NAME: usize = 40;
const PERSON: usize = 60;
/// How far behind another's clock may be.
const EARLY: i64 = MINUTE;

/// What a circle, or a space in one, goes by in papers, from its seed.
pub fn circle_handle(seed: &str) -> String {
    handle("circle", seed)
}
pub fn space_handle(seed: &str) -> String {
    handle("space", seed)
}
fn handle(what: &str, seed: &str) -> String {
    hex(&sha256(format!("uplink-agent-{what}-id v1|{seed}").as_bytes())[..16])
}

/// That a person lets an agent write for them, signed by the person's key.
#[derive(Clone, PartialEq)]
pub struct Paper {
    /// The agent's id and its public key in hex, and then the person's.
    pub agent: String,
    pub agent_key: String,
    pub person: String,
    pub person_key: String,
    /// Their names, as they are signed: one that was cut may end in half a letter.
    pub agent_name: Json,
    pub person_name: Json,
    pub kind: String,
    pub hue: String,
    /// The circles it may write in, or the spaces, by their handles. In all of them where neither names any.
    pub circles: Vec<String>,
    pub spaces: Vec<String>,
    pub at: i64,
    pub ends: Option<i64>,
    /// In hex.
    pub signature: String,
}

/// What a person settles about an agent as they make it. Circles and spaces are named by their seeds or their handles.
pub struct Wish<'a> {
    pub name: &'a str,
    pub kind: &'a str,
    pub hue: &'a str,
    /// The person's own name.
    pub person: &'a str,
    /// That it may write in all of their circles, which has to be said and leaves nothing to name.
    pub everywhere: bool,
    pub circles: &'a [&'a str],
    pub spaces: &'a [&'a str],
    pub ends: Option<i64>,
}

impl Paper {
    /// One the person is still to sign. None for what no paper can say.
    pub fn unsigned(agent_key: &[u8], person_key: &[u8], wish: &Wish, at: i64) -> Option<Self> {
        let (circles, spaces) = (handles(wish.circles, circle_handle)?, handles(wish.spaces, space_handle)?);
        let it = Self {
            agent: name_of(agent_key)?,
            agent_key: hex(agent_key),
            person: name_of(person_key)?,
            person_key: hex(person_key),
            agent_name: clean(wish.name, "Agent").into(),
            person_name: clean(wish.person, "Member").into(),
            kind: Some(wish.kind).filter(|it| is_kind(it))?.into(),
            hue: Some(wish.hue).filter(|it| HUES.contains(it))?.into(),
            circles,
            spaces,
            at,
            ends: wish.ends,
            signature: String::new(),
        };
        (it.is_everywhere() == wish.everywhere && it.fits()).then_some(it)
    }

    /// What is written of one, as far as this version knows it. Whether it was signed is another question ([`Self::holds`]).
    pub fn read(j: &Json) -> Option<Self> {
        let key = |key| j.get_text(key).filter(|it| is_key(it));
        let or = |key, usual: &str, holds: &dyn Fn(&str) -> bool| match j.maybe_str(key)? {
            Some(word) => Some(word).filter(|it| holds(it)),
            None => Some(usual.into()),
        };
        let handles = |key| match j.get(key).filter(|it| !it.is_null()) {
            Some(all) => {
                all.list().filter(|all| all.len() <= MOST_PLACES)?.iter().map(|it| it.str().filter(|it| is_hex(it, 32)).map(Into::into)).collect()
            }
            None => Some(Vec::new()),
        };
        let it = Self {
            agent: j.get_text("aid")?,
            agent_key: key("ak")?,
            person: j.get_text("pid")?,
            person_key: key("pk")?,
            agent_name: name(j.get("an")?, NAME)?,
            person_name: name(j.get("pn")?, PERSON)?,
            kind: or("k", "custom", &is_kind)?,
            hue: or("h", "purple", &|it| HUES.contains(&it))?,
            circles: handles("c")?,
            spaces: handles("sp")?,
            at: j.get("at")?.int()?,
            ends: j.get("ex").filter(|it| !it.is_null()).map(|it| it.int().ok_or(())).transpose().ok()?,
            signature: j.get_text("s").filter(|it| is_hex(it, 128))?,
        };
        (it.is_everywhere() == (j.get("all") == Some(&true.into()))).then_some(it)
    }

    pub fn to_json(&self) -> Json {
        let mut out = json!({"aid": &*self.agent, "ak": &*self.agent_key, "an": self.agent_name.clone()}).into_map();
        put(&mut out, "k", Some(&*self.kind).filter(|it| *it != "custom"));
        put(&mut out, "h", Some(&*self.hue).filter(|it| *it != "purple"));
        out.set("pid", &*self.person);
        out.set("pk", &*self.person_key);
        out.set("pn", self.person_name.clone());
        put(&mut out, "all", self.is_everywhere().then_some(true));
        put(&mut out, "c", Some(self.circles.clone()).filter(|all| !all.is_empty()));
        put(&mut out, "sp", Some(self.spaces.clone()).filter(|all| !all.is_empty()));
        out.set("at", self.at);
        put(&mut out, "ex", self.ends);
        out.set("s", &*self.signature);
        out.into()
    }

    /// What the person signs.
    pub fn words_to_sign(&self) -> Vec<u8> {
        let sorted = |all: &[String]| {
            let mut all = all.to_vec();
            all.sort();
            all
        };
        json!([
            "uplink-agent-delegation v2",
            &*self.agent,
            &*self.agent_key,
            self.agent_name.clone(),
            &*self.kind,
            &*self.hue,
            &*self.person,
            &*self.person_key,
            self.person_name.clone(),
            i64::from(self.is_everywhere()),
            sorted(&self.circles),
            sorted(&self.spaces),
            self.at,
            self.ends.unwrap_or(0),
        ])
        .to_string()
        .into_bytes()
    }

    /// What the agent signs of a message, so that its paper can't be put to another.
    pub fn words_for(&self, room: &str, id: &str, at: i64) -> Vec<u8> {
        json!(["uplink-agent-msg-bind v1", room, id, at, &*self.agent, &*self.person, &*self.signature]).to_string().into_bytes()
    }

    pub fn is_everywhere(&self) -> bool {
        self.circles.is_empty() && self.spaces.is_empty()
    }
    fn fits(&self) -> bool {
        self.agent != self.person && self.ends.is_none_or(|ends| ends > self.at)
    }

    /// Whether the person signed it, and the agent is who it says.
    pub fn holds(&self) -> bool {
        let is_agent = || unhex(&self.agent_key).and_then(|key| name_of(&key)).is_some_and(|name| name == self.agent);
        self.fits() && is_agent() && holds(&self.person, &self.person_key, &self.signature, &self.words_to_sign())
    }

    pub fn is_on(&self, at: i64) -> bool {
        at >= self.at.saturating_sub(EARLY) && !self.is_over(at)
    }
    pub fn is_over(&self, at: i64) -> bool {
        self.ends.is_some_and(|ends| at >= ends)
    }

    /// Whether it is for this space of this circle, by their seeds.
    pub fn covers(&self, circle: &str, space: &str) -> bool {
        let named = |all: &[String], handle: String| all.is_empty() || all.contains(&handle);
        named(&self.circles, circle_handle(circle)) && named(&self.spaces, space_handle(space))
    }

    /// The name its messages go under, for a version that knows nothing of agents.
    #[cfg(test)]
    pub fn shown_name(&self) -> String {
        let [agent, person] = [&self.agent_name, &self.person_name].map(|it| it.text().unwrap_or_default());
        format!("{agent} (via {person})")
    }
}

/// A message, as much of it as a proof is over: who wrote it, in which room, its id and when.
#[derive(Clone, Copy)]
pub struct Said<'a> {
    pub by: &'a str,
    pub room: &'a str,
    pub id: &'a str,
    pub at: i64,
}

/// What goes with an agent's message: its paper, and its signature over the message, in hex.
#[derive(Clone, PartialEq)]
pub struct Proof {
    pub paper: Paper,
    pub over: Option<String>,
}

impl Proof {
    pub fn read(j: &Json) -> Option<Self> {
        let over = j.maybe_str("ms")?;
        let fits = over.as_ref().is_none_or(|it| is_hex(it, 128));
        Some(Self { paper: Paper::read(j.get("d")?)?, over }).filter(|_| fits)
    }

    pub fn to_json(&self) -> Json {
        let mut out = Map(vec![("d".into(), self.paper.to_json())]);
        put(&mut out, "ms", self.over.as_deref());
        out.into()
    }

    /// Whether the agent wrote this message in this space, and its person let it. Whether it was let when it was said is
    /// told by [`Paper::is_on`]: someone's message stays theirs to delete after its paper ran out.
    pub fn is_of(&self, said: &Said, circle: &str, space: &str) -> bool {
        let paper = &self.paper;
        let signed = |over: &String| holds(&paper.agent, &paper.agent_key, over, &paper.words_for(said.room, said.id, said.at));
        said.by == paper.agent && paper.covers(circle, space) && paper.holds() && self.over.as_ref().is_some_and(signed)
    }
}

/// A person's word, signed, that an agent of theirs may no longer write for them.
#[derive(Clone, Debug, PartialEq)]
pub struct Revocation {
    pub agent: String,
    pub person: String,
    pub key: String,
    pub at: i64,
    pub signature: String,
}

impl Revocation {
    pub fn unsigned(agent: &str, person_key: &[u8], at: i64) -> Option<Self> {
        let (person, key) = (name_of(person_key)?, hex(person_key));
        is_hex(agent, 32).then(|| Self { agent: agent.into(), person, key, at, signature: String::new() })
    }

    /// The one `j` is, where the person signed it.
    pub fn check(j: &Json) -> Option<Self> {
        Self::read(j).filter(Self::holds)
    }

    pub fn read(j: &Json) -> Option<Self> {
        let of = |key| Some(j.get_str(key)?.to_owned());
        Some(Self { agent: of("a")?, person: of("p")?, key: of("k")?, at: j.get("at")?.int()?, signature: of("s")? })
    }

    pub fn holds(&self) -> bool {
        let fits = is_hex(&self.agent, 32) && is_key(&self.key) && is_hex(&self.signature, 128);
        fits && holds(&self.person, &self.key, &self.signature, &self.words_to_sign())
    }

    pub fn words_to_sign(&self) -> Vec<u8> {
        format!("uplink-agent-revoke v1|{}|{}|{}", self.agent, self.person, self.at).into_bytes()
    }

    pub fn to_json(&self) -> Json {
        json!({"a": &*self.agent, "p": &*self.person, "k": &*self.key, "at": self.at, "s": &*self.signature})
    }
}

/// Each once and in order, whether it was named by its seed or its handle.
fn handles(all: &[&str], of: fn(&str) -> String) -> Option<Vec<String>> {
    let one = |it: &&str| match units::trim(it).to_lowercase() {
        it if is_hex(&it, 32) => Some(it),
        it if is_hex(&it, 64) => Some(of(&it)),
        _ => None,
    };
    let all: BTreeSet<_> = Some(all).filter(|all| all.len() <= MOST_PLACES)?.iter().map(one).collect::<Option<_>>()?;
    Some(all.into_iter().collect())
}

/// A name on one line, with whole letters and no gap at its end, since whoever reads the paper takes that away.
fn clean(name: &str, or: &str) -> String {
    let line = name.split(['\r', '\n', '\t']).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
    let name = units::trim(units::cut(units::trim(&line), NAME));
    if name.is_empty() { or } else { name }.into()
}

/// A name that was written, without the gaps around it, where it is 1 to `most` long.
fn name(j: &Json, most: usize) -> Option<Json> {
    let text = j.text()?;
    let (from, long) = (units::length(&text) - units::length(units::trim_start(&text)), units::length(units::trim(&text)));
    let name = if let Json::Halves(all) = j { Json::Halves(all[from..from + long].into()) } else { units::trim(&text).into() };
    (1..=most).contains(&long).then_some(name)
}

fn is_kind(kind: &str) -> bool {
    (1..=24).contains(&kind.len()) && kind.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-".contains(&c))
}
