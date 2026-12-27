//! A short talk with a relay this app is not signed in to: whether there is one, or who a username is there.
use super::address::Hosted;
use super::wire::{self, Hello, Said, WORDS_MOST, Word};
use crate::crypto::{name_of, public_key, sign};
use crate::json;
use crate::json::Json;
use crate::text::{base64, units};

/// Why a talk came to nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Unreached,
    /// Something is there, and it is no relay.
    NoRelay,
    /// Another relay than the one the address names.
    WrongRelay,
    /// A relay in someone's app, which has all the connections from this device that it takes.
    Full,
    Refused,
    Closed,
    Silent,
    /// It does not know, in its own words where it had any.
    Unknown(Option<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// There is one, and this is what it says of itself.
    Relay(Box<Hello>),
    /// Nobody has that name there, or this one: a name, a key, and the record of where they live, still to be checked.
    /// `talks` where the relay passes packets on to others.
    Found(Option<Found>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub id: String,
    pub key: String,
    pub home: Option<Json>,
    pub talks: bool,
}

/// What comes of something the relay said.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Say(Said),
    /// It is over, and the connection is to be closed.
    Done(Result<Answer, Why>),
}

#[derive(PartialEq)]
enum Stage {
    Dialled,
    Open,
    Signed,
    Asked,
}

pub struct Visit {
    named: Option<Hosted>,
    /// Who is asked about, and a private key that is nobody's, made for this alone: all the relay can do with its signature
    /// is sign in as nobody.
    about: Option<(String, Vec<u8>)>,
    stage: Stage,
    talks: bool,
}

impl Visit {
    pub fn check(address: &str) -> Self {
        Self { named: Hosted::read(address), about: None, stage: Stage::Dialled, talks: false }
    }

    pub fn whois(address: &str, name: &str, key: &[u8]) -> Self {
        Self { about: Some((name.into(), key.into())), ..Self::check(address) }
    }

    pub fn opened(&mut self) {
        self.stage = Stage::Open;
    }

    /// Why it came to nothing: the connection ended, or it took too long.
    pub fn over(&self, late: bool) -> Why {
        match (&self.stage, &self.about) {
            (Stage::Dialled, _) => Why::Unreached,
            (_, None) => Why::NoRelay,
            _ if late => Why::Silent,
            _ => Why::Closed,
        }
    }

    pub fn heard(&mut self, said: &Said) -> Option<Next> {
        match (&self.about, said) {
            (None, _) => Some(Next::Done(self.is_relay(said))),
            (_, Said::Words(words)) => self.ask(words),
            // Nothing a strange relay hands over is this account's.
            _ => None,
        }
    }

    /// Whether the first thing it says is a relay's hello, and that of the relay its address names.
    fn is_relay(&self, said: &Said) -> Result<Answer, Why> {
        let Said::Words(words) = said else { return Err(Why::NoRelay) };
        let said = Json::read(words).ok_or(Why::NoRelay)?;
        if said.get("door").and_then(Json::str) == Some("full") {
            return Err(Why::Full);
        }
        let hello = Hello::read(&said).ok_or(Why::NoRelay)?;
        if self.named.as_ref().is_some_and(|named| !hello.is_from(named)) {
            return Err(Why::WrongRelay);
        }
        Ok(Answer::Relay(hello.into()))
    }

    fn ask(&mut self, words: &str) -> Option<Next> {
        let (name, key) = self.about.as_ref()?;
        match (&self.stage, wire::read(words, self.stage == Stage::Asked)?) {
            (Stage::Open, Word::Hello(hello)) => {
                self.talks = hello.relay.as_ref().is_some_and(|card| card.talks);
                // Bound to no host: a key that is thrown away has nothing to lose, and a relay remembers those that are bound.
                let message = Hello { bound: false, ..*hello }.to_sign("");
                let (public, signature) = (public_key(key)?, sign(key, &message)?);
                self.stage = Stage::Signed;
                let (id, public, signature) = (name_of(&public)?, base64::encode(&public), base64::encode(&signature));
                Some(Next::Say(json!({"id": id, "key": public, "sig": signature, "mode": "invisible"}).into()))
            }
            (Stage::Signed, Word::Welcome(_)) => {
                self.stage = Stage::Asked;
                Some(Next::Say(json!({"dir": "whois", "name": &**name}).into()))
            }
            (_, Word::Refused(_)) => Some(Next::Done(Err(Why::Refused))),
            (Stage::Asked, Word::Directory) => self.found(&Json::read(words)?).map(Next::Done),
            _ => None,
        }
    }

    /// What it says of the name: none for an answer to something else.
    fn found(&self, said: &Json) -> Option<Result<Answer, Why>> {
        if said.get_str("dir") == Some("err") {
            let asked = said.get_str("about") == Some("whois");
            return asked.then(|| Err(Why::Unknown(said.get_str("err").map(|it| units::cut(it, WORDS_MOST).into()))));
        }
        if said.get_str("dir") != Some("whois") || said.get("at").is_some_and(|at| !at.is_null()) {
            return None;
        }
        let one = said.get_str("id").zip(said.get_str("key")).filter(|_| said.get("none") != Some(&Json::Bool(true)));
        let Some((id, key)) = one else { return Some(Ok(Answer::Found(None))) };
        if base64::decode(key).and_then(|key| name_of(&key)).as_deref() != Some(id) {
            return Some(Err(Why::Unknown(None)));
        }
        let home = said.get("home").filter(|it| !it.is_null()).cloned();
        Some(Ok(Answer::Found(Some(Found { id: id.into(), key: key.into(), home, talks: self.talks }))))
    }
}
