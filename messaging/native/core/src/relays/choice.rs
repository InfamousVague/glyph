//! Which relays there are, how far each one is, and which is to be used: Uplink's own, and those the person added. Where the
//! person leaves the choice to the app it moves between Uplink's own, and only for a clear gain. The host does the
//! asking, over connections of its own.
use super::address::{bare_host, tidy, written};
use super::visit::Why;
use super::wire::{Hello, RelayAt};
use crate::json::Json;
use crate::time::MINUTE;
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

wire! {
    /// One of Uplink's own relays, as a face shows it. The first is the one that keeps the rooms, the files and the names of
    /// them all.
    pub struct OfficialIs {
        /// The airport's.
        pub code: String,
        pub city: String,
        /// By its two letters.
        pub country: String,
        pub lat: f64,
        pub lon: f64,
        pub hub: String,
        /// Where it says how it stands with the others.
        pub mesh: String,
    }
}

calls! {
    now {
        pub fn relays_official() -> Vec<OfficialIs> {
            let one = |it: &Official| {
                let (code, city, country) = (it.code.into(), it.city.into(), it.country.into());
                OfficialIs { code, city, country, lat: it.lat, lon: it.lon, hub: it.hub(), mesh: it.mesh() }
            };
            OFFICIAL.iter().map(one).collect()
        }
        /// The code of the one of Uplink's own relays that is at this address, under any of its names.
        pub fn relay_official(address: &str) -> Option<String> {
            official(address).map(|it| it.code.into())
        }
        /// Whether a host name by itself is one of the site's names, now or before.
        pub fn is_site_host(host: &str) -> bool {
            let host = crate::text::units::trim(host).to_lowercase();
            HOME_HOSTS.contains(&host.strip_prefix("www.").unwrap_or(&host))
        }
        /// Whether it is the first of them.
        pub fn relay_is_home(address: &str) -> bool {
            is_home(address)
        }
        /// The host that a link or a username made on this relay names. None for Uplink's own, which goes without saying.
        pub fn relay_for_links(address: &str) -> Option<String> {
            for_links(address)
        }
        /// How far the first of Uplink's relays is from another, by what that says at `/mesh`; none where they have no link.
        pub fn relay_onward(mesh: &str) -> Option<i64> {
            onward(&links(mesh))
        }
        /// The least version a feed asks everyone for. None for one it does not offer itself, or that is no version.
        pub fn version_required(least: &str, offered: &str) -> Option<String> {
            required(least, offered).map(Into::into)
        }
        pub fn version_behind(installed: &str, least: &str) -> bool {
            is_behind(installed, least)
        }
    }
}

/// One of Uplink's own relays.
#[derive(Debug, PartialEq)]
pub struct Official {
    pub code: &'static str,
    pub city: &'static str,
    pub country: &'static str,
    pub lat: f64,
    pub lon: f64,
}

const fn at(code: &'static str, city: &'static str, country: &'static str, lat: f64, lon: f64) -> Official {
    Official { code, city, country, lat, lon }
}

/// The first is the one that keeps the rooms, the files and the names of them all.
pub static OFFICIAL: [Official; 20] = [
    at("sea", "Seattle", "US", 47.6, -122.3),
    at("mex", "Mexico City", "MX", 19.4, -99.1),
    at("yto", "Toronto", "CA", 43.7, -79.4),
    at("ewr", "New Jersey", "US", 40.7, -74.2),
    at("scl", "Santiago", "CL", -33.4, -70.7),
    at("sao", "São Paulo", "BR", -23.5, -46.6),
    at("mad", "Madrid", "ES", 40.4, -3.7),
    at("lhr", "London", "GB", 51.5, -0.1),
    at("cdg", "Paris", "FR", 48.9, 2.4),
    at("ams", "Amsterdam", "NL", 52.4, 4.9),
    at("fra", "Frankfurt", "DE", 50.1, 8.7),
    at("sto", "Stockholm", "SE", 59.3, 18.1),
    at("waw", "Warsaw", "PL", 52.2, 21.0),
    at("jnb", "Johannesburg", "ZA", -26.2, 28.0),
    at("tlv", "Tel Aviv", "IL", 32.1, 34.8),
    at("bom", "Mumbai", "IN", 19.1, 72.9),
    at("sgp", "Singapore", "SG", 1.4, 103.8),
    at("icn", "Seoul", "KR", 37.6, 126.9),
    at("nrt", "Tokyo", "JP", 35.7, 139.7),
    at("syd", "Sydney", "AU", -33.9, 151.2),
];

const BACKEND: &str = "deepspaceshipping.co";
/// The first relay's hub, and the other names it answers to, now and from before.
pub const HOME: &str = "wss://deepspaceshipping.co/hub";
const HOME_HOSTS: [&str; 6] = [BACKEND, "sea.deepspaceshipping.co", "uplinkmessenger.com", "satellite.im", "gogho.st", "ghost-sms.com"];

impl Official {
    pub fn is_home(&self) -> bool {
        *self == OFFICIAL[0]
    }

    fn host(&self) -> String {
        if self.is_home() { BACKEND.into() } else { format!("{}.{BACKEND}", self.code) }
    }

    pub fn hub(&self) -> String {
        format!("wss://{}/hub", self.host())
    }

    /// Where it says how it stands with the others. How long that takes is how far it is.
    pub fn mesh(&self) -> String {
        format!("https://{}/mesh", self.host())
    }
}

/// Whether an address is the first of Uplink's relays, under any of its names.
pub fn is_home(address: &str) -> bool {
    is_site_host(&bare_host(address))
}

pub fn official(address: &str) -> Option<&'static Official> {
    let host = bare_host(address);
    if is_home(address) { OFFICIAL.first() } else { OFFICIAL[1..].iter().find(|it| it.host() == host) }
}

/// The hub whose rooms, files and names a relay shares: the first's for all of Uplink's, its own for any other.
pub fn shared_hub(address: &str) -> &str {
    if official(address).is_some() { HOME } else { address }
}

/// The host that a link or a username made on this relay names. None for Uplink's own, which goes without saying.
pub fn for_links(address: &str) -> Option<String> {
    written(address).filter(|_| official(address).is_none())
}

/// How a relay stands, as it was last asked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reach {
    pub up: bool,
    pub ms: Option<i64>,
    /// For Uplink's own: its links to the others.
    pub links: Vec<Link>,
    /// For one that was added: whether it passes packets on to other relays, and where it says it is.
    pub talks: bool,
    pub place: Option<RelayAt>,
}

/// One relay's link to another.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub to: &'static str,
    pub up: bool,
    pub ms: Option<i64>,
}

/// The links to Uplink's own relays, in what a relay says at `/mesh`.
pub fn links(mesh: &str) -> Vec<Link> {
    let said = Json::read(mesh);
    let all = said.as_ref().and_then(|it| it.get("links")?.list()).unwrap_or_default();
    let one = |it: &Json| {
        let ms = it.get("ms").and_then(Json::int).filter(|ms| *ms >= 0);
        Some(Link { to: official(it.get("url")?.str()?)?.code, up: it.get("up") == Some(&Json::Bool(true)), ms })
    };
    all.iter().filter_map(one).collect()
}

/// How far the first relay is from the one with these links, where that says so.
fn onward(links: &[Link]) -> Option<i64> {
    links.iter().rfind(|link| link.to == OFFICIAL[0].code && link.up).map(|link| link.ms.unwrap_or(0))
}

/// How much faster another relay has to be, in milliseconds, for a move from one that is `ms` away.
fn margin(ms: i64) -> i64 {
    (ms / 4).max(25)
}

/// The one of Uplink's relays to move to from `address`: the nearest, where it is clearly nearer. None for a relay of the
/// person's own, which is never left.
///
/// What is asked of a relay goes on to the first, so a relay is as far as both ways together, and one with no link to the
/// first is no use: its rooms hear nobody.
pub fn faster<'a>(address: &str, reach: impl Fn(&Official) -> Option<&'a Reach>) -> Option<&'static Official> {
    let here = official(address)?;
    let cost = |it: &Official| {
        let reach = reach(it).filter(|it| it.up)?;
        if it.is_home() {
            return reach.ms;
        }
        reach.ms?.checked_add(onward(&reach.links)?)
    };
    let (best, ms) = OFFICIAL.iter().filter_map(|it| Some((it, cost(it)?))).min_by_key(|(_, ms)| *ms)?;
    let gains = cost(here).is_none_or(|now| ms.saturating_add(margin(now)) < now);
    (best != here && gains).then_some(best)
}

/// The least version a feed asks everyone for. None for one it does not offer itself, or that is no version: nobody is held
/// to what they cannot get.
pub fn required<'a>(least: &'a str, offered: &str) -> Option<&'a str> {
    (version(offered)? >= version(least)?).then_some(least)
}

pub fn is_behind(installed: &str, least: &str) -> bool {
    version(installed).zip(version(least)).is_some_and(|(installed, least)| installed < least)
}

fn version(text: &str) -> Option<[u64; 3]> {
    let part = |it: &str| if it.bytes().all(|c| c.is_ascii_digit()) { it.parse().ok() } else { None };
    text.split('.').map(part).collect::<Option<Vec<_>>>()?.try_into().ok()
}

/// How many relays the person may add.
const ADDED_MOST: usize = 20;
/// The first look for a nearer relay after a start, and those that follow; and how old an answer may be to go by.
const LOOK_FIRST: i64 = 8_000;
const LOOK_EVERY: i64 = 15 * MINUTE;
const FRESH: i64 = 8_000;

names! {
    /// Which relays someone is looking at, on the screen.
    pub enum Shown { None, InUse, All }
}

/// What is to be asked, kept or done. Everything that is asked is answered, if only by saying that no answer came in time.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Measure how far one of Uplink's own is, by its hub's address, for `measured`.
    Measure(String),
    /// Whether a relay answers at this address, for `checked`.
    Check(String),
    /// The list of those that were added changed: keep it as `net_relays`.
    Keep(String),
    /// What came of an `add`.
    Added(String, Result<(), NotAdded>),
    /// It is time to look for a nearer relay, where the app may move by itself.
    Look,
    /// Move to this one, where it still may.
    Use(&'static Official),
}

/// What came of measuring one of Uplink's own.
#[derive(Clone, Debug, PartialEq)]
pub enum Measured<'a> {
    /// How long it took, in milliseconds, and what it says at `/mesh`.
    Took(i64, &'a str),
    Silent,
    /// It could not be asked, which says nothing of the relay.
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NotAdded {
    NoAddress,
    /// It is one of Uplink's own, which are there already.
    Official,
    TooMany,
    Why(Why),
}

pub struct Relays {
    /// The relay in use; empty where there is none.
    pub using: String,
    added: Vec<String>,
    reach: HashMap<String, Reach>,
    /// Those of whom something changed since this was last asked, and whether the list of those that were added did.
    changed: HashSet<String>,
    listed: bool,
    /// What was asked and has not answered, and what is to be added once it does.
    asked: HashSet<String>,
    adding: HashSet<String>,
    shown: Shown,
    in_sight: bool,
    asked_all: Option<i64>,
    asked_one: Option<i64>,
    look_at: Option<i64>,
    looking: bool,
    out: Vec<Do>,
}

/// The relays that were kept as added, each once, tidied; none where the list can't be read.
pub fn read_added(kept: &str) -> Vec<String> {
    let mut all = Vec::new();
    for one in Json::read(kept).as_ref().and_then(Json::list).unwrap_or_default().iter().filter_map(|it| tidy(it.str()?)) {
        if !one.is_empty() && !all.contains(&one) {
            all.push(one);
        }
    }
    all
}

impl Relays {
    /// Begins, with the list that was kept. `picks`: it is time now and then to look for a nearer one.
    pub fn new(now: i64, added: &str, picks: bool) -> Self {
        let (using, reach, changed, asked, adding, out) = Default::default();
        let (shown, asked_all, asked_one, looking) = (Shown::None, None, None, false);
        let look_at = picks.then_some(now + LOOK_FIRST);
        Self {
            using,
            added: read_added(added),
            reach,
            changed,
            listed: true,
            asked,
            adding,
            shown,
            in_sight: true,
            asked_all,
            asked_one,
            look_at,
            looking,
            out,
        }
    }

    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }

    pub fn added(&self) -> &[String] {
        &self.added
    }

    pub fn reach(&self, address: &str) -> Option<&Reach> {
        official(address).map_or_else(|| self.reach.get(address), |it| self.reach.get(&it.hub()))
    }

    /// Which of them changed since this was last asked, and whether some were added or removed.
    pub fn changed(&mut self) -> (HashSet<String>, bool) {
        (std::mem::take(&mut self.changed), std::mem::take(&mut self.listed))
    }

    pub fn wake(&self) -> Option<i64> {
        self.ask_at().into_iter().chain(self.look_at).min()
    }

    /// When what is shown is asked again: all of them often, the one in use now and then, and nothing that nobody sees.
    fn ask_at(&self) -> Option<i64> {
        match self.shown {
            _ if !self.in_sight => None,
            Shown::None => None,
            Shown::InUse => self.using_known().then(|| self.asked_all.max(self.asked_one).map_or(0, |at| at + 120_000)),
            Shown::All => Some(self.asked_all.map_or(0, |at| at + 20_000)),
        }
    }

    pub fn show(&mut self, now: i64, shown: Shown) {
        if std::mem::replace(&mut self.shown, shown) != shown {
            self.ask_added();
        }
        self.woke(now);
    }

    /// The app came into sight, or went.
    pub fn sight(&mut self, now: i64, in_sight: bool) {
        self.in_sight = in_sight;
        self.woke(now);
    }

    pub fn woke(&mut self, now: i64) {
        if self.look_at.is_some_and(|at| at <= now) {
            self.look_at = Some(now + LOOK_EVERY);
            self.out.push(Do::Look);
        }
        if self.ask_at().is_some_and(|at| at <= now) {
            if self.shown == Shown::All {
                self.ask_all(now);
            } else {
                self.ask_one(now);
            }
        }
    }

    /// Whether the relay in use is one of those that are asked at all.
    fn using_known(&self) -> bool {
        official(&self.using).is_some() || self.added.contains(&self.using)
    }

    fn ask_one(&mut self, now: i64) {
        if self.using_known() {
            self.asked_one = Some(now);
            match official(&self.using) {
                Some(it) => self.ask(it.hub(), Do::Measure),
                None => self.ask(self.using.clone(), Do::Check),
            }
        }
    }

    /// Asks the relay in use now, where anyone sees how it stands.
    pub fn ask_now(&mut self, now: i64) {
        if self.shown != Shown::None && self.in_sight {
            self.ask_one(now);
        }
    }

    /// Has all of Uplink's own asked, where that was not done just now. True once all of them have answered.
    pub fn is_asked(&mut self, now: i64) -> bool {
        if self.asked_all.is_none_or(|at| now - at >= FRESH) {
            self.ask_all(now);
        }
        self.all_said()
    }

    pub fn all_said(&self) -> bool {
        !OFFICIAL.iter().any(|it| self.asked.contains(&it.hub()))
    }

    fn ask(&mut self, address: String, how: fn(String) -> Do) {
        if self.asked.insert(address.clone()) {
            self.out.push(how(address));
        }
    }

    fn ask_all(&mut self, now: i64) {
        self.asked_all = Some(now);
        OFFICIAL.iter().for_each(|it| self.ask(it.hub(), Do::Measure));
        self.ask_added();
    }

    fn ask_added(&mut self) {
        if self.shown == Shown::All && self.in_sight {
            self.added.clone().into_iter().for_each(|it| self.ask(it, Do::Check));
        }
    }

    // Which to use.

    /// Looks for a nearer relay: `Use` says which, once all have answered. The person's own is never left.
    pub fn look(&mut self, now: i64) {
        if official(&self.using).is_some() {
            self.looking = true;
            self.is_asked(now);
            self.pick();
        }
    }

    fn pick(&mut self) {
        if self.looking && self.all_said() {
            self.looking = false;
            let to = faster(&self.using, |it| self.reach.get(&it.hub()));
            self.out.extend(to.map(Do::Use));
        }
    }

    pub fn measured(&mut self, hub: &str, answer: &Measured) {
        if !self.asked.remove(hub) {
            return;
        }
        let reach = match answer {
            Measured::Took(ms, mesh) => Some(Reach { up: true, ms: Some(*ms), links: links(mesh), ..Reach::default() }),
            Measured::Silent => Some(Reach::default()),
            Measured::Unknown => None,
        };
        match reach {
            Some(reach) => _ = self.reach.insert(hub.into(), reach),
            None => _ = self.reach.remove(hub),
        }
        self.changed.insert(hub.into());
        self.pick();
    }

    // Those that are added.

    /// Adds a relay the person typed, once one answers there: `Added` says what came of it, of the address this gives.
    pub fn add(&mut self, typed: &str) -> String {
        let address = tidy(typed).unwrap_or_default();
        let no = match () {
            () if address.is_empty() => NotAdded::NoAddress,
            () if official(&address).is_some() => NotAdded::Official,
            () if self.added.contains(&address) => {
                self.out.push(Do::Added(address.clone(), Ok(())));
                return address;
            }
            () if self.added.len() >= ADDED_MOST => NotAdded::TooMany,
            () => {
                self.adding.insert(address.clone());
                self.ask(address.clone(), Do::Check);
                return address;
            }
        };
        self.out.push(Do::Added(address.clone(), Err(no)));
        address
    }

    /// How long a relay that was added, or is to be, took to say hello, and what it said.
    pub fn checked(&mut self, address: &str, answer: Result<(i64, &Hello), Why>) {
        if !self.asked.remove(address) {
            return;
        }
        if self.adding.remove(address) && !self.added.iter().any(|it| it == address) {
            // Others may have been added while this one was asked.
            let no = match &answer {
                Err(why) => Some(NotAdded::Why(why.clone())),
                Ok(_) => (self.added.len() >= ADDED_MOST).then_some(NotAdded::TooMany),
            };
            self.out.push(Do::Added(address.into(), no.clone().map_or(Ok(()), Err)));
            if no.is_some() {
                return;
            }
            self.added.push(address.into());
            self.keep();
        }
        let reach = self.reach.entry(address.into()).or_default();
        // One that is away for now is still where it was.
        *reach = match answer {
            Ok((ms, hello)) => {
                let talks = hello.relay.as_ref().is_some_and(|card| card.talks);
                Reach { up: true, ms: Some(ms), talks, place: hello.place.clone(), ..Reach::default() }
            }
            Err(_) => Reach { place: reach.place.take(), ..Reach::default() },
        };
        self.changed.insert(address.into());
    }

    pub fn remove(&mut self, address: &str) {
        if let Some(at) = self.added.iter().position(|it| it == address) {
            self.added.remove(at);
            self.reach.remove(address);
            self.asked.remove(address);
            self.keep();
        }
    }

    fn keep(&mut self) {
        self.listed = true;
        self.out.push(Do::Keep(Json::from(self.added.iter().map(String::as_str).collect::<Vec<_>>()).to_string()));
    }
}
