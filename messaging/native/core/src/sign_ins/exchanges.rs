//! Two short talks between an account's own devices, for the networks whose sign-in can't be handed over. What is said goes
//! to the devices that are there now, sealed to the account's own key, and is kept nowhere. An older app that does not know
//! the words says nothing.
//!
//! A login link and a linking code each let a device in. They go into the one word that carries them and nowhere else: what
//! holds one here has no `Debug`.
use super::switches::Switches;
use super::{MINUTE, SECOND};
use crate::crypto::random;
use crate::files::hex;
use crate::json;
use crate::json::Json;
use crate::text::units;
use serde::{Deserialize, Serialize};
use std::mem::take;

/// A name for this run of the app, or for one linking, that nobody else has.
fn new_name() -> String {
    hex(&random::<16>())
}

fn word<'a>(body: &'a Json, key: &str) -> Option<&'a str> {
    body.get(key).and_then(Json::str)
}

// --- a phone let in to Telegram by a device that is

/// What Telegram asks for as someone signs in to it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Asks {
    #[default]
    Nothing,
    Number,
    /// The approval of another device.
    Elsewhere,
    /// A code or a password, which the person is giving it.
    More,
}

/// How Telegram is on this device now.
#[derive(Clone, Copy, Debug, Default)]
pub struct Telegram {
    pub ready: bool,
    pub signing_in: bool,
    pub asks: Asks,
    /// An Android phone that can have it.
    pub can: bool,
    /// The person switched it off on this device.
    pub off_by_hand: bool,
    /// When they last switched it on, or signed in to it, on any device, and 0 where they switched it off since
    /// ([`Switches::said_on_at`]). None where this device takes no part in the switches.
    pub on: Option<i64>,
}

/// What is to be done, in order.
pub enum LetIn {
    /// Say this to the account's other devices that are there now, and tell with `sent` whether it went.
    Say(Json),
    /// Say this too, once: a link is good for half a minute.
    SayLink(Json),
    /// Switch Telegram on here and begin signing in to it, for `begun`.
    Begin,
    /// Ask Telegram for a login link, for `link`.
    AskLink,
    /// Approve the login of this link: a phone of the same person asks.
    Approve(String),
    /// Keep this word under this name on the device, for `Approval::new` the next time.
    Keep(&'static str, String),
}

#[derive(Default, PartialEq, Serialize, Deserialize)]
enum Stage {
    #[default]
    Idle,
    Beginning,
    /// Until it asks who this is, which is when it gives a link.
    Coming(i64),
    Asked,
}

/// Telegram gives each device a session of its own, and has one that is signed in let another in: the new one asks for a
/// link, and the other approves it. A phone asks (`who`), a device that is signed in says so (`here`), and the phone sends
/// its link to that one alone (`link`).
///
/// A phone does so by itself where the last the person did with Telegram's switch was to turn it on, and until it was
/// signed in once. Signed out of after that, it stays so until they sign in to Telegram somewhere again.
#[derive(Serialize, Deserialize)]
pub struct Approval {
    /// How Telegram is here. It is to be right whenever something is told.
    #[serde(skip)]
    pub telegram: Telegram,
    me: String,
    was_in: bool,
    /// `Telegram::on` as it was when it was last signed in to here. None where an older app was, which did not say.
    in_on: Option<i64>,
    ready: bool,
    asked: bool,
    failed: u32,
    later: Option<i64>,
    /// The device that is to let this one in, and how far that is.
    by: String,
    stage: Stage,
    #[serde(skip)]
    out: Vec<LetIn>,
}

impl Approval {
    /// The names what this device keeps is under.
    pub const WAS_IN: &str = "tg_was_in";
    pub const IN_ON: &str = "tg_in_on";
    /// What a message of it is sent as.
    pub const KIND: &str = "telegram-mine";
    /// How soon what did not go is said again, and how many times: the network may not be up yet as the app starts.
    pub(crate) const AGAIN: i64 = 5 * SECOND;
    pub(crate) const TRIES: u32 = 24;
    /// How long Telegram has to ask who this is, once it runs.
    pub(crate) const PATIENCE: i64 = 20 * SECOND;

    pub fn new(was_in: &str, in_on: &str) -> Self {
        Self {
            telegram: Telegram::default(),
            me: new_name(),
            was_in: was_in == "on",
            in_on: in_on.parse().ok(),
            ready: false,
            asked: false,
            failed: 0,
            later: None,
            by: String::new(),
            stage: Stage::Idle,
            out: vec![],
        }
    }
    /// The app may see a newer switch record while the person is signing in.
    pub(super) fn context(&mut self, me: Option<&str>, telegram: Telegram, was_in: bool) {
        if let Some(name) = me {
            self.me = name.into();
        }
        self.telegram = telegram;
        self.was_in = was_in;
        self.in_on = if was_in { telegram.on } else { None };
    }
    pub(super) fn interrupted(&mut self) {
        self.stage = Stage::Idle;
    }
    pub fn todo(&mut self) -> Vec<LetIn> {
        take(&mut self.out)
    }
    /// When `tick` is to be called next.
    pub fn wake(&self) -> Option<i64> {
        let coming = if let Stage::Coming(until) = self.stage { Some(until) } else { None };
        self.later.into_iter().chain(coming).min()
    }
    pub fn tick(&mut self, now: i64) {
        if self.later.is_some_and(|at| at <= now) {
            self.say();
        }
        if matches!(self.stage, Stage::Coming(until) if until <= now) {
            self.stage = Stage::Idle;
        }
    }

    /// Whether another device should sign this one in. Not while the person is giving Telegram a code or a password.
    fn wants(&mut self) -> bool {
        let Telegram { ready, asks, can, off_by_hand, on, .. } = self.telegram;
        let on = on.is_some_and(|on| on > if off_by_hand { Switches::SEED_ON } else { 0 });
        !ready && !self.was_in_since() && can && on && asks != Asks::More
    }
    /// Whether it was signed in to here since the person last switched it on anywhere.
    fn was_in_since(&mut self) -> bool {
        if self.was_in && self.in_on.is_none() {
            self.note_on();
        }
        self.was_in && self.in_on.is_none_or(|then| self.telegram.on.unwrap_or(0) <= then)
    }
    fn note_on(&mut self) {
        if let Some(on) = self.telegram.on.filter(|on| self.in_on != Some(*on)) {
            self.in_on = Some(on);
            self.out.push(LetIn::Keep(Self::IN_ON, on.to_string()));
        }
    }

    /// Says that this device is signed in, or asks who is where it would be: as the app starts or comes to the front, and as
    /// another of the devices says hello.
    pub fn say(&mut self) {
        self.later = None;
        let body = match (self.telegram.ready, self.wants()) {
            (true, _) => json!({"dir": "here", "from": self.me.as_str()}),
            (_, true) => json!({"dir": "who"}),
            _ => return,
        };
        self.asked = true;
        self.out.push(LetIn::Say(body));
    }
    /// Whether the last word went.
    pub fn sent(&mut self, went: bool, now: i64) {
        if went {
            self.failed = 0;
        } else if self.failed < Self::TRIES {
            self.failed += 1;
            self.later = Some(now + Self::AGAIN);
        }
    }
    /// The account's switches were read, or changed: asks, once, where Telegram has come to be wanted here since.
    pub fn read(&mut self) {
        if !self.asked && self.wants() {
            self.say();
        }
    }
    /// What another device of the account said.
    pub fn heard(&mut self, body: &Json) {
        match (word(body, "dir"), word(body, "from"), word(body, "link")) {
            (Some("who"), ..) if self.telegram.ready => self.say(),
            (Some("here"), Some(from), _) if self.stage == Stage::Idle && self.wants() => {
                self.by = from.into();
                self.stage = Stage::Beginning;
                self.out.push(LetIn::Begin);
            }
            (Some("link"), _, Some(link)) if self.telegram.ready && word(body, "to") == Some(&self.me) && is_login(link) => {
                self.out.push(LetIn::Approve(link.into()));
            }
            _ => {}
        }
    }
    /// How Telegram is has changed.
    pub fn changed(&mut self) {
        let ready = self.telegram.ready;
        if ready != self.ready {
            self.ready = ready;
            // Signed in to, or signed in to until now.
            if !self.was_in {
                self.was_in = true;
                self.out.push(LetIn::Keep(Self::WAS_IN, "on".into()));
            }
            self.note_on();
            // Asked again, should they sign in to it on another device later.
            self.asked &= ready;
            if ready {
                self.say();
            }
        }
        if matches!(self.stage, Stage::Coming(_)) && (self.telegram.asks != Asks::Nothing || !self.telegram.signing_in) {
            let wants = self.wants();
            self.stage = if wants { Stage::Asked } else { Stage::Idle };
            if wants {
                self.out.push(LetIn::AskLink);
            }
        }
    }
    /// Telegram was switched on, and signing in to it begun.
    pub fn begun(&mut self, now: i64) {
        if self.stage == Stage::Beginning {
            self.stage = Stage::Coming(now + Self::PATIENCE);
            self.changed();
        }
    }
    /// The login link that was asked for. None where Telegram gave none: it is asked again as the app next comes to the front,
    /// and until then the person can give their number.
    pub fn link(&mut self, link: Option<&str>) {
        if self.stage != Stage::Asked {
            return;
        }
        self.stage = Stage::Idle;
        if let Some(link) = link.filter(|_| self.wants()) {
            self.out.push(LetIn::SayLink(json!({"dir": "link", "to": self.by.as_str(), "link": link})));
        }
    }
}

/// Whether a text is a link that asks to be let in to Telegram, and nothing else.
fn is_login(link: &str) -> bool {
    let token = link.strip_prefix("tg://login?token=").unwrap_or_default();
    !token.is_empty() && token.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-=".contains(&c))
}

// --- a code a phone can't scan off its own screen, on the person's computer

/// What each service's linking code begins with. A code is scanned by an app that then acts on it, so nothing else is drawn.
const CODES: [(&str, &str); 2] = [("signal", "sgnl://linkdevice?"), ("whatsapp", "https://wa.me/settings/linked_devices#")];
/// How long a code stays on a computer that hears no more of it. The services renew theirs well within that.
pub(super) const FORGOTTEN: i64 = 3 * MINUTE;
/// How long a computer has to say that it draws the code.
pub(super) const PATIENCE: i64 = 6 * SECOND;
/// How many linkings whose code was closed are remembered.
const CLOSED: usize = 32;

#[test]
fn sign_in_deadlines() {
    let times = Json::read(include_str!("../../vectors/signin_timing_v1.json")).unwrap();
    let ms = |key| times.get(key).unwrap().int().unwrap();
    assert_eq!(PATIENCE, ms("codeWait"));
    assert_eq!(FORGOTTEN, ms("codeForget"));
    assert_eq!(Approval::AGAIN, ms("approvalRetry"));
    assert_eq!(i64::from(Approval::TRIES), ms("approvalTries"));
    assert_eq!(Approval::PATIENCE, ms("approvalWait"));
}

/// A phone's code, for this computer to draw.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Code {
    /// The linking it is of. The service renews the code meanwhile.
    pub id: String,
    pub service: String,
    pub code: String,
    /// The phone, as it calls itself, or nothing.
    pub from: String,
}

/// The linking under way on this phone.
#[derive(Serialize, Deserialize)]
struct Mine {
    id: String,
    service: String,
    said: String,
    /// The computer the code is on, as it calls itself.
    on: Option<String>,
    until: Option<i64>,
}

/// What is to be done, in order.
pub enum Show {
    /// Say this to the account's other devices that are there now, and tell with `sent` whether it went.
    Ask(Json),
    /// Say this to them too.
    Say(Json),
    /// What `shown`, `on` or `asking` says is another.
    Changed,
}

/// The person presses for the code on the phone, and it is on their computer. The phone shows it and again each time it is
/// renewed (`show`), a computer says that it has it (`shown`) or that the person closed it there (`closed`), and the phone
/// takes it off (`end`).
#[derive(Default, Serialize, Deserialize)]
pub struct Codes {
    draws: bool,
    name: String,
    shown: Option<(Code, i64)>,
    closed: Vec<String>,
    mine: Option<Mine>,
    #[serde(skip)]
    out: Vec<Show>,
}

impl Codes {
    /// What a message of it is sent as.
    pub const KIND: &str = "code-mine";

    /// `draws` is whether this device draws the codes of the account's phones, as a computer does. `name` is what it is called.
    pub fn new(draws: bool, name: &str) -> Self {
        Self { draws, name: name.into(), ..Self::default() }
    }
    pub(super) fn device(&mut self, draws: bool, name: &str) {
        self.draws = draws;
        self.name = name.into();
    }
    pub(super) fn confirmed(&mut self, id: &str, went: bool) {
        if self.mine.as_ref().is_some_and(|request| request.id == id) {
            self.sent(went);
        }
    }
    pub fn todo(&mut self) -> Vec<Show> {
        take(&mut self.out)
    }
    /// When `tick` is to be called next.
    pub fn wake(&self) -> Option<i64> {
        let shown = self.shown.as_ref().map(|it| it.1);
        shown.into_iter().chain(self.mine.as_ref().and_then(|it| it.until)).min()
    }
    pub fn tick(&mut self, now: i64) {
        self.shown.take_if(|it| it.1 <= now).inspect(|_| self.out.push(Show::Changed));
        if self.mine.as_ref().is_some_and(|it| it.until.is_some_and(|until| until <= now)) {
            self.sent(false);
        }
    }

    /// On a computer: the code to draw now.
    pub fn shown(&self) -> Option<&Code> {
        self.shown.as_ref().map(|it| &it.0)
    }
    /// On a computer: the person closed the code. It is not opened again as it is renewed.
    pub fn put_away(&mut self) {
        let Some((code, _)) = self.shown.take() else { return };
        self.out.push(Show::Changed);
        self.out.push(Show::Say(json!({"dir": "closed", "id": code.id.as_str()})));
        self.closed.push(code.id);
        if self.closed.len() > CLOSED {
            self.closed.remove(0);
        }
    }

    /// On a phone: puts the code on the person's computer. While one was asked and has not answered it is not asked again.
    pub fn show(&mut self, service: &str, code: &str, now: i64) {
        if self.asking() {
            return;
        }
        // Under a new name: one closed on the computer is not opened there again under its old one.
        self.mine = Some(Mine { id: new_name(), service: service.into(), said: String::new(), on: None, until: Some(now + PATIENCE) });
        self.out.push(Show::Changed);
        self.say(code, Show::Ask);
    }
    /// The service renewed the code, and the computer's is renewed too.
    pub fn refresh(&mut self, code: &str) {
        self.say(code, Show::Say);
    }
    fn say(&mut self, code: &str, how: fn(Json) -> Show) {
        let Some(mine) = self.mine.as_mut().filter(|it| it.said != code) else { return };
        mine.said = code.into();
        let (id, service, name) = (mine.id.as_str(), mine.service.as_str(), self.name.as_str());
        self.out.push(how(json!({"dir": "show", "id": id, "service": service, "code": code, "from": name})));
    }
    /// Whether the word that asked went. Where it did not no computer is there. One that answers late is heard all the same.
    pub fn sent(&mut self, went: bool) {
        if !went && self.mine.as_mut().is_some_and(|it| it.until.take().is_some()) {
            self.out.push(Show::Changed);
        }
    }
    /// A computer was asked, and has not answered yet.
    pub fn asking(&self) -> bool {
        self.mine.as_ref().is_some_and(|it| it.until.is_some())
    }
    /// The computer this phone's code is on, as it calls itself. It may not say.
    pub fn on(&self) -> Option<&str> {
        self.mine.as_ref()?.on.as_deref()
    }
    /// On a phone: it is linked, has left the screen, or shows the code another way.
    pub fn end(&mut self) {
        if let Some(mine) = self.mine.take() {
            self.out.push(Show::Say(json!({"dir": "end", "id": mine.id})));
            self.out.push(Show::Changed);
        }
    }

    /// What another device of the account said.
    pub fn heard(&mut self, body: &Json, now: i64) {
        let Some(id) = word(body, "id").filter(|it| !it.is_empty() && units::length(it) <= 64) else { return };
        let named = |key| word(body, key).filter(|it| units::length(it) <= 80).map_or("", units::trim).to_owned();
        let mine = self.mine.as_mut().filter(|it| it.id == id);
        match (word(body, "dir"), mine) {
            (Some("show"), _) if self.draws => {
                let (Some(service), Some(code)) = (word(body, "service"), word(body, "code")) else { return };
                let good = CODES.iter().any(|it| it.0 == service && code.starts_with(it.1)) && units::length(code) <= 1024;
                if !good || self.closed.iter().any(|it| it == id) {
                    return;
                }
                let first = self.shown().is_none_or(|it| it.id != id);
                let code = Code { id: id.into(), service: service.into(), code: code.into(), from: named("from") };
                self.shown = Some((code, now + FORGOTTEN));
                self.out.push(Show::Changed);
                if first {
                    self.out.push(Show::Say(json!({"dir": "shown", "id": id, "name": self.name.as_str()})));
                }
            }
            (Some("end"), _) => {
                self.shown.take_if(|it| it.0.id == id).inspect(|_| self.out.push(Show::Changed));
            }
            (Some("shown"), Some(mine)) => {
                mine.on = Some(named("name"));
                mine.until = None;
                self.out.push(Show::Changed);
            }
            (Some("closed"), Some(_)) => {
                self.mine = None;
                self.out.push(Show::Changed);
            }
            _ => {}
        }
    }
}
