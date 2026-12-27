//! A call on one of this account's devices, seen and worked from the others. The device in it says how it stands (`rcs`),
//! again each time that changes and as long as it lasts; another asks it to mute or to leave (`rcc`); and one that has just
//! come asks whether any is in a call (`rcq`).
use super::names::Channel;
use super::ringing::Came;
use crate::json;
use crate::json::Json;
use crate::names;
use std::collections::{HashMap, HashSet};

/// How often a call says that it is still on, and how long one is believed without that.
const BEAT: i64 = 20_000;
pub(super) const STALE: i64 = 55_000;
/// A run of changes is said once, this long after the last of them.
const PAUSE: i64 = 150;
/// The longest a beat, which has a way of its own, comes behind what was said after it.
const BEHIND: i64 = 10_000;
/// When the others are asked after a start: once the relay is likely there, and once more.
const ASKS: [i64; 2] = [3_000, 12_000];
const LOUDEST: i64 = 200;

names! {
    /// What a device in a call can be asked to do.
    pub enum RemoteCommand { Mute, Deafen, Volume, Leave }
}
pub use RemoteCommand as Command;

/// How a call stands.
#[derive(Clone, Debug, PartialEq)]
pub struct Stands {
    pub channel: Channel,
    pub muted: bool,
    pub deafened: bool,
    /// Muted for everyone by who may: it stays so whatever is asked.
    pub locked: bool,
    /// Of what it plays, in percent.
    pub volume: i64,
}

/// A call on another of this account's devices, as that device last said.
#[derive(Clone, Debug, PartialEq)]
pub struct There {
    pub device: String,
    /// What that device is called. Empty where it does not say.
    pub name: String,
    pub is: Stands,
    pub heard: i64,
}

/// What is to be done, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// A `voice` packet for this account's other devices. A `live` one is for those that are there now, and is kept nowhere.
    Say { body: Json, live: bool },
    /// Do this to the call here, and with what: whether it is to be on, or how loud.
    Turn(Command, i64),
    /// What is known of calls elsewhere is something else now.
    Changed,
}

#[derive(Default)]
pub struct Elsewhere {
    device: String,
    name: String,
    here: Option<Stands>,
    pub there: Vec<There>,
    /// When each device last said anything of its call, by its own clock.
    newest: HashMap<String, i64>,
    /// Calls that were put away from this screen, by device and room.
    hidden: HashSet<(String, String)>,
    /// What was last said of the call here.
    told: Option<Json>,
    say_at: Option<i64>,
    beat_at: Option<i64>,
    asks: Vec<i64>,
    out: Vec<Do>,
}

impl Elsewhere {
    /// `name`: what this device is called on the others.
    pub fn new(device: &str, name: &str, now: i64) -> Self {
        Self { device: device.into(), name: name.into(), asks: ASKS.map(|after| now + after).into(), ..Self::default() }
    }

    pub(super) fn no_probes(&mut self) {
        self.asks.clear();
    }

    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }

    /// The call to show here: the one heard last that this device is not in itself.
    pub fn shown(&self) -> Option<&There> {
        let here = self.here.as_ref().map(|it| it.channel.room());
        let shows = |it: &&There| {
            let room = it.is.channel.room();
            here.as_ref() != Some(&room) && !self.hidden.contains(&(it.device.clone(), room))
        };
        self.there.iter().filter(shows).max_by_key(|it| it.heard)
    }
    pub fn wake(&self) -> Option<i64> {
        let stale = self.there.iter().map(|it| it.heard + STALE + 1).min();
        [self.say_at, self.beat_at, stale].into_iter().chain(self.asks.iter().map(|at| Some(*at))).flatten().min()
    }

    pub fn tick(&mut self, now: i64) {
        if self.say_at.take_if(|at| *at <= now).is_some() {
            self.say(false, false, now);
        }
        if self.beat_at.is_some_and(|at| at <= now) {
            self.beat_at = Some(now + BEAT);
            self.say(true, true, now);
        }
        if self.asks.iter().any(|at| *at <= now) {
            self.asks.retain(|at| *at > now);
            self.ask_all(false);
        }
        self.forget(now);
    }

    /// How the call here stands; none where this device is in none.
    pub fn stands(&mut self, here: Option<Stands>, now: i64) {
        if here != self.here {
            self.here = here;
            self.say_at = Some(now + PAUSE);
            self.out.push(Do::Changed);
        }
    }

    /// This device is back among the account's others, some of which are there: what they said meanwhile went by it.
    pub fn back(&mut self) {
        self.ask_all(true);
    }
    fn ask_all(&mut self, live: bool) {
        self.out.push(Do::Say { body: json!({"t": "rcq", "d": self.device.as_str()}), live });
    }

    /// `again`: also where nothing has changed. `beat`: it says no more than that the call is still on.
    fn say(&mut self, again: bool, beat: bool, now: i64) {
        let Some(here) = &self.here else {
            self.beat_at = None;
            if self.told.take().is_some() {
                self.out.push(Do::Say { body: json!({"t": "rcs", "d": self.device.as_str(), "e": 1}), live: false });
            }
            return;
        };
        let [muted, deafened] = [here.muted, here.deafened].map(i64::from);
        let mut body = json!({
            "t": "rcs", "d": self.device.as_str(), "n": self.name.as_str(),
            "c": here.channel.whole_json(), "m": muted, "f": deafened, "o": here.volume,
        });
        if let (Json::Map(body), true) = (&mut body, here.locked) {
            body.set("l", 1);
        }
        let news = self.told.as_ref() != Some(&body);
        if news || again {
            self.told = Some(body.clone());
            self.beat_at.get_or_insert(now + BEAT);
            self.out.push(Do::Say { body, live: beat && !news });
        }
    }

    fn forget(&mut self, now: i64) {
        self.drop_if(|it| now - it.heard > STALE);
    }
    fn drop_if(&mut self, gone: impl Fn(&There) -> bool) {
        let before = self.there.len();
        self.there.retain(|it| !gone(it));
        if self.there.len() < before {
            self.out.push(Do::Changed);
        }
    }

    /// One of the account's own devices is heard, and nobody else.
    pub fn received(&mut self, came: &Came, now: i64) {
        let j = came.body;
        let word = |key| j.get(key).and_then(Json::str).unwrap_or_default();
        let device = word("d");
        if !came.mine || device.is_empty() || device == self.device {
            return;
        }
        match word("t") {
            "rcq" if self.here.is_some() => self.say(true, false, now),
            "rcs" => self.heard(device, came, now),
            "rcc" if word("to") == self.device && self.here.is_some() => {
                let on = i64::from(j.get("v") == Some(&Json::Bool(true)));
                match word("c") {
                    "mute" => self.out.push(Do::Turn(Command::Mute, on)),
                    "deafen" => self.out.push(Do::Turn(Command::Deafen, on)),
                    "leave" => self.out.push(Do::Turn(Command::Leave, 1)),
                    "volume" => self.out.extend(j.get("v").and_then(Json::whole).map(|to| Do::Turn(Command::Volume, to.clamp(0, LOUDEST)))),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn heard(&mut self, device: &str, came: &Came, now: i64) {
        let newest = self.newest.entry(device.into()).or_default();
        // Far behind the last, that device's clock was set back.
        if (1..BEHIND).contains(&newest.saturating_sub(came.at)) {
            return;
        }
        *newest = came.at;
        self.forget(now);
        let j = came.body;
        if j.get("e").is_some_and(Json::is_one) {
            return self.drop_if(|it| it.device == device);
        }
        let Some(channel) = j.get("c").and_then(Channel::read_whole) else { return };
        let volume = j.get("o").and_then(Json::whole).unwrap_or(100);
        let is = Stands {
            channel,
            muted: j.get("m").is_some_and(Json::is_one),
            deafened: j.get("f").is_some_and(Json::is_one),
            locked: j.get("l").is_some_and(Json::is_one),
            volume,
        };
        let it = There { device: device.into(), name: j.get_text("n").unwrap_or_default(), is, heard: now };
        match self.there.iter_mut().find(|it| it.device == device) {
            Some(had) => {
                // One that was put away comes up again with the next call.
                if had.is.channel.room() != it.is.channel.room() {
                    self.hidden.retain(|(of, _)| of != device);
                }
                *had = it;
            }
            None => self.there.push(it),
        }
        self.out.push(Do::Changed);
    }

    /// Asks a device in a call to turn something. Here it shows as done at once, and that device's next word puts it right.
    pub fn ask(&mut self, device: &str, what: Command, to: i64) {
        let (word, value) = match what {
            Command::Mute => ("mute", Some(Json::Bool(to != 0))),
            Command::Deafen => ("deafen", Some(Json::Bool(to != 0))),
            Command::Volume => ("volume", Some(to.into())),
            Command::Leave => ("leave", None),
        };
        if let Some(it) = self.there.iter_mut().find(|it| it.device == device) {
            match what {
                Command::Mute => it.is.muted = to != 0 || it.is.locked && it.is.muted,
                Command::Deafen => it.is.deafened = to != 0,
                Command::Volume => it.is.volume = to,
                Command::Leave => {}
            }
            self.out.push(Do::Changed);
        }
        if what == Command::Leave {
            self.drop_if(|it| it.device == device);
        }
        let mut body = json!({"t": "rcc", "d": self.device.as_str(), "to": device, "c": word});
        if let (Json::Map(body), Some(value)) = (&mut body, value) {
            body.set("v", value);
        }
        self.out.push(Do::Say { body, live: false });
    }

    /// The call of this device was come into here, which moves it. Until that is done it stays on the screen.
    pub fn moved_here(&mut self, device: &str, room: &str) {
        self.drop_if(|it| it.device == device && it.is.channel.room() == room);
    }
    /// Puts a device's call away from this screen until its next one.
    pub fn hide(&mut self, device: &str) {
        if let Some(it) = self.there.iter().find(|it| it.device == device) {
            let one = (device.to_owned(), it.is.channel.room());
            self.hidden.insert(one);
            self.out.push(Do::Changed);
        }
    }
}
