//! Three devices of one account, a relay that keeps its record, and what happens to them, a step at a time.
use super::super::kept::{Do, Network, Off, SignIn, SignIns, State};
use super::super::switches::{self, Here, Switches};
use super::super::{MINUTE, No};
use crate::json::Json;
use std::collections::BTreeMap;

pub const SERVICES: [&str; 4] = ["slack", "instagram", "discord", "twitter"];
pub const PHONE: usize = 0;
/// The computer that follows the phone.
pub const PAIRED: usize = 1;
pub const OWN: usize = 2;

pub fn sign_in(token: &str, agent: &str) -> SignIn {
    SignIn { cookies: BTreeMap::from([("token".into(), token.into())]), agent: agent.into(), ..SignIn::default() }
}
pub fn token(one: &SignIn) -> String {
    one.cookies.get("token").cloned().unwrap_or_default()
}

/// A network on a device: the sign-ins in it, one for each workspace, the first the one it goes by.
pub struct Net {
    pub state: State,
    pub inside: Vec<SignIn>,
    pub on: bool,
    pub off: Off,
    pub asks_passcode: bool,
}
impl Default for Net {
    fn default() -> Self {
        Self { state: State::Unavailable, inside: vec![], on: false, off: Off::No, asks_passcode: false }
    }
}

#[derive(Default)]
pub struct Device {
    pub ins: SignIns,
    pub switches: Switches,
    pub nets: BTreeMap<String, Net>,
    pub plugins: BTreeMap<String, bool>,
    /// Whether it has the account's words, and whether the relay is out of its reach.
    pub words: bool,
    pub away: bool,
    /// The services turn those away whose token begins with "bad".
    pub refused: bool,
    /// Every sign-in it was asked to make.
    pub did: Vec<String>,
    /// What it keeps, by name.
    pub kept: BTreeMap<String, String>,
    read: Option<u32>,
}

impl Device {
    fn new(phone: bool, follows: bool, words: bool) -> Self {
        let mut it = Self { words, ..Self::default() };
        (it.ins.phone, it.ins.follows, it.ins.name) = (phone, follows, "a device".into());
        for id in SERVICES {
            it.nets.insert(id.into(), Net::default());
            it.plugins.insert(format!("net{id}"), false);
        }
        it.restart();
        it
    }
    /// The app started again: it knows what it kept, and no more.
    pub fn restart(&mut self) {
        let kept = self.kept.iter().filter(|it| it.0.starts_with("curl_")).map(|(name, word)| (name.clone(), word.clone())).collect::<Vec<_>>();
        let before = std::mem::replace(&mut self.ins, SignIns::new(kept));
        (self.ins.phone, self.ins.follows, self.ins.name, self.ins.told) = (before.phone, before.follows, before.name, true);
        let word = |name| self.kept.get(name).map_or("", String::as_str);
        self.switches = Switches::new("me", word(Switches::ON), word(Switches::LIST));
        self.switches.told = true;
        self.switches.dice = Some(|bytes| bytes.fill(0));
        self.show();
    }
    /// What it tells its sign-ins and its switches of how it is.
    fn show(&mut self) {
        let held = |net: &Net| {
            let (first, others) = net.inside.split_first()?;
            Some(SignIn { others: others.to_vec(), ..first.clone() })
        };
        let network = |(id, net): (&String, &Net)| Network {
            id: id.clone(),
            state: net.state,
            on: net.on || net.state == State::Ready,
            off: net.off,
            can_connect: true,
            passcode: id == "twitter",
            held: held(net),
        };
        self.ins.networks = self.nets.iter().map(network).collect();
        let here =
            |(id, on): (&String, &bool)| Here { id: id.clone(), on: *on, signed_in: self.nets[&id[3..]].state == State::Ready, ..Here::default() };
        self.switches.here = self.plugins.iter().map(here).collect();
    }
    pub fn net(&mut self, id: &str) -> &mut Net {
        self.nets.get_mut(id).unwrap()
    }
    fn switch(&mut self, id: &str, on: bool, now: i64) {
        self.plugins.insert(format!("net{id}"), on);
        self.switches.switched(&format!("net{id}"), on, None, now);
    }
}

pub struct World {
    pub devices: [Device; 3],
    pub record: Option<Json>,
    pub writes: u32,
    pub now: i64,
    pub link_away: bool,
    /// The device that writes between the next reading and the writing after it.
    pub between: Option<usize>,
    answer: Option<Json>,
}

impl World {
    /// `words` is whether the computer that follows the phone has the account's words too.
    pub fn new(words: bool, now: i64) -> Self {
        let devices = [Device::new(true, false, true), Device::new(false, true, words), Device::new(false, false, true)];
        Self { devices, record: None, writes: 0, now, link_away: false, between: None, answer: None }
    }
    pub fn entry(&self, id: &str) -> Option<&Json> {
        self.record.as_ref()?.get("entries")?.get(id)
    }
    /// What the account keeps for a network: its tokens and when they were made, or when it was signed out of.
    pub fn kept(&self, id: &str) -> Option<(i64, Vec<String>)> {
        let entry = self.entry(id)?;
        let one = SignIn::read(entry);
        let others = one.iter().flat_map(|it| &it.others).map(token);
        Some((entry.get("at").or(entry.get("gone"))?.int()?, one.iter().map(token).chain(others).collect()))
    }

    // What the person does.

    pub fn signs_in(&mut self, i: usize, id: &str, one: SignIn) {
        let (now, device) = (self.now, &mut self.devices[i]);
        let net = device.net(id);
        net.inside.insert(0, one);
        (net.state, net.on, net.off) = (State::Ready, true, Off::No);
        device.switch(id, true, now);
        device.show();
        device.ins.share(id, now);
        self.settle(i);
        self.sync(i);
    }
    pub fn signs_out(&mut self, i: usize, id: &str) {
        let now = self.now;
        let device = &mut self.devices[i];
        let net = device.net(id);
        net.inside.clear();
        let was = net.state;
        if was != State::Unavailable {
            net.state = State::SignedOut;
        }
        device.show();
        if was == State::Ready {
            device.ins.unshare(id, now);
        }
        self.settle(i);
    }
    /// Switches it off and signs out, as the app does.
    pub fn switches_off(&mut self, i: usize, id: &str) {
        let now = self.now;
        let net = self.devices[i].net(id);
        (net.on, net.off) = (false, Off::ByHand);
        self.devices[i].switch(id, false, now);
        self.signs_out(i, id);
        self.sync(i);
    }
    pub fn switches_on(&mut self, i: usize, id: &str) {
        let now = self.now;
        self.devices[i].switch(id, true, now);
        self.start(i, id);
        if i == PHONE {
            self.devices[i].ins.pull(now);
            self.settle(i);
        }
        self.sync(i);
    }
    fn start(&mut self, i: usize, id: &str) {
        let net = self.devices[i].net(id);
        (net.on, net.off) = (true, Off::No);
        if net.state == State::Unavailable {
            net.state = State::SignedOut;
        }
        self.devices[i].show();
    }

    /// Its networks are all switched on.
    pub fn start_all(&mut self, i: usize) {
        SERVICES.iter().for_each(|id| self.start(i, id));
    }

    // What comes by itself.

    pub fn sync(&mut self, i: usize) {
        self.devices[i].switches.sync(self.now);
        self.settle(i);
    }
    pub fn pull(&mut self, i: usize) {
        self.sync(i);
        self.pull_sign_ins(i);
    }
    pub fn pull_sign_ins(&mut self, i: usize) {
        self.devices[i].ins.pull(self.now);
        self.settle(i);
    }
    /// Everything is within reach, and each device looks a few times.
    pub fn comes_level(&mut self) {
        self.link_away = false;
        for device in &mut self.devices {
            (device.away, device.refused) = (false, false);
        }
        self.now += 30 * 60 * MINUTE;
        for i in [0, 1, 2].repeat(4) {
            self.now += MINUTE;
            self.pull(i);
        }
    }

    fn reach(&self, i: usize) -> bool {
        self.devices[i].words && !self.devices[i].away
    }
    fn read(&mut self, i: usize) -> Result<Option<Json>, No> {
        if !self.reach(i) {
            return Err(No::Away);
        }
        self.devices[i].read = Some(self.writes);
        Ok(self.record.clone())
    }
    fn write(&mut self, i: usize, whole: Json) -> Result<(), No> {
        if let Some(other) = self.between.take() {
            self.pull_sign_ins(other);
        }
        if !self.reach(i) {
            return Err(No::Away);
        }
        if self.devices[i].read.take() != Some(self.writes) {
            return Err(No::Changed);
        }
        self.writes += 1;
        self.record = Some(Json::read(&whole.to_string()).unwrap());
        Ok(())
    }
    /// Does what a device says is to be done, until there is no more.
    pub fn settle(&mut self, i: usize) {
        let now = self.now;
        loop {
            let (signs, switches) = (self.devices[i].ins.todo(), self.devices[i].switches.todo());
            if signs.is_empty() && switches.is_empty() {
                return;
            }
            for one in signs {
                match one {
                    Do::Read => {
                        let record = self.read(i);
                        let device = &mut self.devices[i];
                        device.ins.read(record, &device.switches, now);
                    }
                    Do::Write(whole) => {
                        let how = self.write(i, whole);
                        self.devices[i].ins.written(how, now);
                    }
                    Do::AskPhone(held) => {
                        self.answer = None;
                        if !self.link_away {
                            let phone = &mut self.devices[PHONE];
                            phone.ins.asked(&crate::json!({"what": crate::json!({"held": held})}), &phone.switches, now);
                            self.settle(PHONE);
                        }
                        let device = &mut self.devices[i];
                        device.ins.phone_said(self.answer.take().as_ref(), &device.switches, now);
                    }
                    Do::Answer(answer) => self.answer = Some(answer),
                    Do::SwitchOn(id) => {
                        self.start(i, &id);
                        self.devices[i].ins.started(&id, now);
                    }
                    Do::AskPasscode(id) => self.devices[i].net(&id).asks_passcode = true,
                    Do::SignIn(id, one) => {
                        let device = &mut self.devices[i];
                        device.did.push(format!("{id} {}", token(&one)));
                        let taken = !(device.refused && token(&one).starts_with("bad"));
                        if taken {
                            let net = device.net(&id);
                            net.state = State::Ready;
                            net.inside.push(SignIn { others: vec![], ..one });
                        }
                        device.show();
                        device.ins.signed_in(&id, taken, now);
                    }
                    Do::Keep(name, word) => {
                        self.devices[i].kept.insert(name, word);
                    }
                }
            }
            for one in switches {
                match one {
                    switches::Do::Read => {
                        let record = self.read(i);
                        self.devices[i].switches.read(record, now);
                    }
                    switches::Do::Write(whole) => {
                        let how = self.write(i, whole);
                        self.devices[i].switches.written(how, now);
                    }
                    switches::Do::Turn(id, on) => {
                        let device = &mut self.devices[i];
                        device.plugins.insert(id.clone(), on);
                        device.switches.switched(&id, on, None, now);
                        device.show();
                        device.switches.done(&id, true, now);
                    }
                    switches::Do::Fetch(id, _) => self.devices[i].switches.done(&id, false, now),
                    switches::Do::Keep(name, word) => {
                        self.devices[i].kept.insert(name.into(), word);
                    }
                }
            }
        }
    }
}
