//! Short talks with relays this app is not signed in to: whether there is one at an address, and who a username is there.
//! Each is a [`Visit`] on a connection of its own.
use super::own_number;
use crate::relays::visit::{Answer, Next, Visit, Why};
use crate::relays::wire::{RelayAt, RelayIs, Said};
use crate::running::{Core, link_close, link_dial, link_given, link_say, relay_met};
use crate::{calls, names, wire};
use std::collections::BTreeMap;

wire! {
    /// What a relay said of itself when it was asked, or why it could not be.
    pub struct RelayMet {
        /// How long it took, in milliseconds.
        pub took: i64,
        pub why: Option<RelayWhy>,
        /// Why it was not reached, in the words of the way there.
        pub said: Option<String>,
        pub relay: Option<RelayIs>,
        pub place: Option<RelayAt>,
        /// It runs in someone's app.
        pub hosted: bool,
        pub asks_pass: bool,
    }
}

names! {
    /// Why a talk with a relay came to nothing.
    pub enum RelayWhy {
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
        /// It does not know.
        Unknown,
    }
}

calls! {
    turn {
        /// Asks whether a relay is at this address, over the link with this number: `relay_met` says it. It is given nothing of
        /// this account. `within`: how long it is given to be reached, and then to answer.
        pub fn relay_visit(core: &mut Core, link: u32, address: &str, within: i64) {
            let then = move |core: &mut Core, met: Met| relay_met(core, link, (&met).into());
            begin(core, link, address, Visit::check(address), within, Box::new(then));
        }
    }
}

/// How long a relay is given to be reached, and then to answer.
const CHECK: i64 = 8_000;
const WHOIS: i64 = 10_000;

/// What came of a talk.
pub struct Met {
    pub took: i64,
    pub what: Result<Answer, Why>,
    /// Why it was not reached, in the words of the way there.
    pub said: Option<String>,
}

type Then = Box<dyn FnOnce(&mut Core, Met) + Send>;

struct Visiting {
    visit: Visit,
    began: i64,
    /// How long each part of it may take, and until when the one it is at may.
    within: i64,
    until: i64,
    then: Then,
}

/// Those there are, by the number of their link.
#[derive(Default)]
pub struct Visits(BTreeMap<u32, Visiting>);

impl Visits {
    pub fn has(&self, link: u32) -> bool {
        self.0.contains_key(&link)
    }

    pub fn wake(&self) -> Option<i64> {
        self.0.values().map(|it| it.until).min()
    }
}

/// Whether there is a relay, and what it says of itself.
pub fn check(core: &mut Core, address: &str, then: impl FnOnce(&mut Core, Met) + Send + 'static) {
    begin_own(core, address, Visit::check(address), CHECK, Box::new(then));
}

/// Who has a username there. `key`: a private key that is nobody's, made for this alone.
pub fn whois(core: &mut Core, address: &str, name: &str, key: &[u8], then: impl FnOnce(&mut Core, Met) + Send + 'static) {
    begin_own(core, address, Visit::whois(address, name, key), WHOIS, Box::new(then));
}

fn begin_own(core: &mut Core, address: &str, visit: Visit, within: i64, then: Then) {
    let url = address.to_owned();
    link_given(core, address, within, move |core, given| {
        let link = own_number(core);
        begin(core, link, &url, visit, given.unwrap_or(within), then);
    });
}

fn begin(core: &mut Core, link: u32, address: &str, visit: Visit, within: i64, then: Then) {
    let began = core.now;
    core.net.visits.0.insert(link, Visiting { visit, began, within, until: began + within, then });
    link_dial(core, link, 0, address);
}

fn over(core: &mut Core, link: u32, what: Result<Answer, Why>, said: Option<String>) {
    if let Some(it) = core.net.visits.0.remove(&link) {
        link_close(core, link, 0);
        (it.then)(core, Met { took: core.now - it.began, what, said });
    }
}

pub fn opened(core: &mut Core, link: u32) {
    let now = core.now;
    if let Some(it) = core.net.visits.0.get_mut(&link) {
        it.visit.opened();
        it.until = now + it.within;
    }
}

pub fn closed(core: &mut Core, link: u32, said: Option<&str>) {
    if let Some(why) = core.net.visits.0.get(&link).map(|it| it.visit.over(false)) {
        over(core, link, Err(why), said.map(Into::into));
    }
}

pub fn heard(core: &mut Core, link: u32, said: &Said) {
    match core.net.visits.0.get_mut(&link).and_then(|it| it.visit.heard(said)) {
        Some(Next::Say(Said::Words(words))) => link_say(core, link, 0, &words),
        Some(Next::Done(what)) => over(core, link, what, None),
        _ => {}
    }
}

/// Gives up on those that take too long.
pub fn woke(core: &mut Core) {
    let late: Vec<_> = core.net.visits.0.iter().filter(|(_, it)| it.until <= core.now).map(|(link, it)| (*link, it.visit.over(true))).collect();
    late.into_iter().for_each(|(link, why)| over(core, link, Err(why), None));
}

impl From<&Why> for RelayWhy {
    fn from(it: &Why) -> Self {
        match it {
            Why::Unreached => Self::Unreached,
            Why::NoRelay => Self::NoRelay,
            Why::WrongRelay => Self::WrongRelay,
            Why::Full => Self::Full,
            Why::Refused => Self::Refused,
            Why::Closed => Self::Closed,
            Why::Silent => Self::Silent,
            Why::Unknown(_) => Self::Unknown,
        }
    }
}

impl From<&Met> for RelayMet {
    fn from(it: &Met) -> Self {
        let met = Self { took: it.took, why: None, said: it.said.clone(), relay: None, place: None, hosted: false, asks_pass: false };
        match &it.what {
            Ok(Answer::Relay(it)) => Self { relay: it.relay.clone(), place: it.place.clone(), hosted: it.hosted, asks_pass: it.asks_pass, ..met },
            Ok(Answer::Found(_)) => met,
            Err(why) => Self { why: Some(why.into()), ..met },
        }
    }
}
