//! One end of a link between a phone and its computer. A line belongs to one socket and is never reused.
//! Writes to the device's key store are acknowledged before the next message goes out.
pub mod client;
pub mod desktop;
pub mod mirror;
pub mod outside;
pub mod phone;
pub mod services;
pub mod session;
pub mod storage;
pub mod texts;
pub mod tools;
pub mod voice;
pub mod writes;

use crate::crypto::{new_key, public_key, random};
use crate::json::Json;
use crate::running::{Core, Engine};
use crate::text::base64::{decode, encode};
use crate::time::SECOND;
use crate::{calls, json, names, wire};
use outside::{Channel, Offer, Secret, code, event, generation, greeting, hello, id, mode, reply, request};
use std::collections::{BTreeMap, HashMap};
use zeroize::Zeroizing;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub struct Pair {
    offer: Option<Pending>,
    lines: HashMap<u32, Line>,
    texts: texts::Texts,
    mirror: mirror::Mirror,
    phone: phone::Phone,
}

impl Engine for Pair {
    fn settle(&mut self) {
        self.texts.settle();
    }
}

struct Pending {
    offer: Offer,
    own: Secret,
    until: i64,
    phone: bool,
}

names! {
    /// Which part of the key store has to change before this line may continue.
    pub enum PairSave { None, Paired, Hold, Promote, Link, Forget }
}

wire! {
    /// Which key store, if any, a phone should consult for this first frame.
    pub struct PairPhoneLookup {
        pub id: String,
        pub pairing: bool,
        pub pending: bool,
        pub saved: bool,
        pub label: Option<String>,
    }
    /// What one end says about itself when opening a line. Keep this order:
    /// Android's DeskSession writes these four fields after the line number.
    pub struct PairEndpoint<'a> {
        pub local: bool,
        pub name: &'a str,
        pub app: &'a str,
        pub how: &'a str,
    }
    /// The state of a single connection. The code is shown only while both sides are comparing it.
    pub struct PairState {
        pub id:String,
        pub live:bool,
        pub pairing:bool,
        pub code:String,
        pub name:String,
        pub mode:String,
        pub mine:bool,
        pub theirs:bool,
        pub save:PairSave,
    }
    /// Send the frames in order. A nonempty message is a ready, event, answer or request for the device.
    pub struct PairStep {
        pub frames:Vec<Vec<u8>>,
        pub message:Option<String>,
        pub state:Option<PairState>,
        pub refused:bool,
        pub timed_out:Vec<i64>,
        pub wake:Option<i64>,
    }
}

impl PairStep {
    fn end() -> Self {
        Self { frames: vec![], message: None, state: None, refused: false, timed_out: vec![], wake: None }
    }
    fn refuse(why: &str) -> Self {
        Self { frames: vec![hello(json!({"v":1,"err":why}))], ..Self::end() }
    }
}

struct Line {
    phone: bool,
    local: bool,
    name: String,
    app: String,
    state: PairState,
    key: Secret,
    under: Secret,
    own: Secret,
    nonce: [u8; 16],
    channel: Option<Channel>,
    next: Option<Secret>,
    recover: bool,
    hello_until: i64,
    expires: Option<i64>,
    ping: i64,
    waiting: BTreeMap<i64, i64>,
    ping_id: Option<i64>,
    last: i64,
}

impl Line {
    fn new(phone: bool, endpoint: PairEndpoint<'_>, now: i64) -> Self {
        let PairEndpoint { local, name, app, how } = endpoint;
        Self {
            phone,
            local,
            name: name.into(),
            app: app.into(),
            state: PairState {
                id: String::new(),
                live: false,
                pairing: false,
                code: String::new(),
                name: String::new(),
                mode: how.into(),
                mine: false,
                theirs: false,
                save: PairSave::None,
            },
            key: Secret::default(),
            under: Secret::default(),
            own: Zeroizing::new(new_key()),
            nonce: random(),
            channel: None,
            next: None,
            recover: false,
            hello_until: now.saturating_add(desktop::HELLO),
            expires: None,
            ping: now.saturating_add(desktop::HEARTBEAT),
            waiting: BTreeMap::new(),
            ping_id: None,
            last: 0,
        }
    }

    fn say(&mut self, out: &mut PairStep, m: Json) -> Option<()> {
        out.frames.push(self.channel.as_mut()?.seal(&m)?);
        Some(())
    }

    fn until(&self) -> Option<i64> {
        let next = if !self.state.live || self.phone && self.local {
            Some(self.hello_until)
        } else if !self.phone && !self.state.pairing {
            Some(self.ping)
        } else {
            None
        };
        next.into_iter().chain(self.expires).chain(self.waiting.values().copied()).min()
    }

    fn step(&self, mut out: PairStep) -> PairStep {
        out.state = Some(self.state.clone());
        out.wake = self.until();
        out
    }

    fn ready(&mut self, out: &mut PairStep) -> Option<()> {
        let msg = json!({"t":"ready","name":self.name.as_str(),"app":self.app.as_str(),"proto":1})
            .and("mode", self.phone.then_some(self.state.mode.as_str()))
            .and("r", self.next.is_some().then_some(1i64));
        self.say(out, msg)
    }

    fn channel(&mut self, m: &Json) -> Option<()> {
        let nonce = decode(m.get_str("n")?)?;
        let peer = decode(m.get_str("e")?)?;
        let (desk, phone) = if self.phone { (&nonce[..], &self.nonce[..]) } else { (&self.nonce[..], &nonce[..]) };
        let (channel, next) = Channel::open(self.phone, &self.under, &self.own, &peer, desk, phone)?;
        if !self.state.pairing && m.get("r").is_some_and(Json::is_one) {
            self.next = Some(next)
        }
        self.channel = Some(channel);
        self.own = Secret::default();
        Some(())
    }

    fn established(&mut self, now: i64) {
        self.state.live = true;
        self.hello_until = now.saturating_add(90 * SECOND);
        self.ping = now.saturating_add(desktop::HEARTBEAT);
        if self.state.pairing {
            self.state.code = code(&self.key)
        }
    }

    fn prove(&mut self, now: i64, m: Json, out: &mut PairStep, message: &mut Option<Json>) -> Option<()> {
        if self.state.live || self.state.save != PairSave::None {
            return None;
        }
        let name = m.get_str("name").unwrap_or_default();
        self.state.name = if self.phone { outside::short(name) } else { name.into() };
        if !self.phone
            && let Some(how) = m.get_str("mode").filter(|it| mode(it))
        {
            self.state.mode = how.into()
        }
        if !m.get("r").is_some_and(Json::is_one) {
            self.next = None
        }
        *message = Some(m);
        if self.recover {
            self.state.save = PairSave::Promote;
        } else if self.next.is_some() {
            self.state.save = if self.phone { PairSave::Hold } else { PairSave::Link };
        } else {
            if self.phone {
                self.ready(out)?
            }
            self.established(now);
        }
        Some(())
    }

    fn confirmed(&mut self) {
        if self.state.mine && self.state.theirs {
            self.state.id = id(&self.key);
            self.state.save = PairSave::Paired;
        }
    }

    fn stored(&mut self, now: i64, out: &mut PairStep, ok: bool) -> Option<()> {
        let was = self.state.save;
        if was == PairSave::None {
            return None;
        }
        self.state.save = PairSave::None;
        if was == PairSave::Forget {
            if !ok {
                return Some(());
            }
            if self.state.mine {
                self.say(out, event("unpaired", None))?
            }
            return None;
        }
        if !ok {
            return None;
        }
        match was {
            PairSave::Paired => {
                self.state.pairing = false;
                self.state.code.clear();
                self.state.mine = false;
                self.state.theirs = false;
                self.expires = None;
                self.established(now);
            }
            PairSave::Promote if self.recover => {
                self.recover = false;
                if self.next.is_some() {
                    self.state.save = PairSave::Hold
                } else {
                    self.ready(out)?;
                    self.established(now)
                }
            }
            PairSave::Promote => self.next = None,
            PairSave::Hold => {
                self.ready(out)?;
                self.established(now)
            }
            PairSave::Link => {
                self.say(out, json!({"t":"rekeyed"}))?;
                self.next = None;
                self.established(now)
            }
            _ => return None,
        }
        Some(())
    }

    fn heard(&mut self, now: i64, frame: &[u8], out: &mut PairStep, message: &mut Option<Json>) -> Option<()> {
        if self.state.save != PairSave::None {
            return None;
        }
        let m = self.channel.as_mut()?.read(frame)?;
        if m.get_str("t")? == "ready" {
            return self.prove(now, m, out, message);
        }
        if !self.state.live {
            return None;
        }
        self.hello_until = now.saturating_add(90 * SECOND);
        match m.get_str("t")? {
            "rekeyed" if self.phone && self.next.is_some() => self.state.save = PairSave::Promote,
            "ev" => {
                let name = m.get_str("m")?;
                match name {
                    "confirmed" if self.state.pairing => {
                        self.state.theirs = true;
                        self.confirmed()
                    }
                    "cancel" if self.state.pairing => {
                        *message = Some(m);
                        return None;
                    }
                    "bye" if self.phone => return None,
                    "mode" => {
                        if let Some(how) = m.get("a").and_then(|v| v.get_str("mode")).filter(|s| mode(s)) {
                            self.state.mode = how.into();
                            *message = Some(m);
                        }
                    }
                    "unpaired" if !self.state.pairing => {
                        self.state.mine = false;
                        self.state.save = PairSave::Forget;
                    }
                    _ if !self.state.pairing => *message = Some(m),
                    _ => {}
                }
            }
            "res" if !self.phone => {
                let n = m.get("id")?.int()?;
                if self.waiting.remove(&n).is_some() {
                    if Some(n) == self.ping_id {
                        self.ping_id = None;
                        if m.get("ok")?.bool() != Some(true) {
                            return None;
                        }
                    } else {
                        *message = Some(m)
                    }
                }
            }
            "req" if self.phone => {
                let n = m.get("id")?.int()?;
                if self.state.pairing {
                    self.say(out, reply(n, Err("Not paired yet")))?
                } else if m.get_str("m")? == "ping" {
                    self.say(out, reply(n, Ok(Json::Null)))?
                } else {
                    *message = Some(m)
                }
            }
            _ => return None,
        }
        Some(())
    }

    fn ask(&mut self, now: i64, out: &mut PairStep, method: &str, args: Option<Json>, timeout: i64) -> Option<i64> {
        if self.phone || !self.state.live || self.state.pairing || self.state.save != PairSave::None || self.waiting.len() >= 4096 {
            return None;
        }
        self.last = self.last.checked_add(1)?;
        self.say(out, request(self.last, method, args))?;
        self.waiting.insert(self.last, now.saturating_add(timeout));
        Some(self.last)
    }
}

// Keep the decoded envelope until the caller chooses its representation.
// Android consumes the complete message. The desktop needs only its body.
fn receive(core: &mut Core, line: u32, frame: &[u8], message: &mut Option<Json>) -> PairStep {
    let now = core.now;
    let Some(it) = core.pair.lines.get(&line) else { return PairStep::end() };
    let pairing = it.state.pairing;
    let secret = if pairing && it.channel.is_none() {
        let Some(p) = core.pair.offer.as_ref() else { return PairStep::end() };
        Some((&p.own, &p.offer.secret))
    } else {
        None
    };
    let key = if let Some((own, s)) = secret { greeting(frame).and_then(|m| outside::agree(own, &decode(m.get_str("k")?)?, s)) } else { None };
    let out = change(core, line, |it, out| {
        if it.channel.is_some() {
            return it.heard(now, frame, out, message);
        }
        let m = greeting(frame)?;
        if let Some(err) = m.get_str("err") {
            out.refused = !it.local && !it.state.pairing && err == "unknown";
            *message = Some(m);
            return None;
        }
        if it.state.pairing {
            it.key = key?;
            it.under = it.key.clone();
        }
        it.channel(&m)?;
        it.hello_until = now.saturating_add(desktop::HELLO);
        it.ready(out)
    });
    if out.state.as_ref().is_some_and(|s| s.live && s.pairing) {
        core.pair.lines.retain(|&number, other| number == line || !other.state.pairing);
    }
    out
}

fn change(core: &mut Core, line: u32, what: impl FnOnce(&mut Line, &mut PairStep) -> Option<()>) -> PairStep {
    let mut out = PairStep::end();
    let Some(session) = core.pair.lines.get_mut(&line) else { return out };
    if session.expires.is_none_or(|end| core.now < end) && what(session, &mut out).is_some() {
        session.step(out)
    } else {
        core.pair.lines.remove(&line);
        out
    }
}

fn begin(core: &mut Core, line: u32, it: Line, frame: Vec<u8>) -> PairStep {
    if core.pair.lines.len() >= 128 || core.pair.lines.contains_key(&line) {
        return PairStep::end();
    }
    let out = it.step(PairStep { frames: vec![frame], ..PairStep::end() });
    core.pair.lines.insert(line, it);
    out
}

fn offer(core: &mut Core, pending: Pending) {
    core.pair.lines.retain(|_, line| !line.state.pairing);
    core.pair.offer = Some(pending);
}

fn choose<'a>(key: &'a [u8], link: Option<&'a [u8]>, next: Option<&'a [u8]>, label: Option<&str>) -> Option<(&'a [u8], bool)> {
    let current = link.unwrap_or(key);
    if current.len() != 32 || key.len() != 32 {
        return None;
    }
    let Some(label) = label else { return link.is_none().then_some((key, false)) };
    if generation(current) == label {
        return Some((current, false));
    }
    next.filter(|v| v.len() == 32 && generation(v) == label).map(|v| (v, true))
}

calls! {
    now {
        /// Read the same greeting as pair_admit. A different version gets a refusal without a lookup.
        pub fn pair_phone_lookup(frame: &[u8]) -> Option<PairPhoneLookup> {
            let hello = greeting(frame)?;
            let id = hello.get_text("id").unwrap_or_default();
            let pairing = hello.get("pair").and_then(Json::bool) == Some(true);
            let valid = !id.is_empty() && hello.get("v").is_some_and(Json::is_one);
            let saved = valid && !pairing && hello.get("g").is_none_or(|it| it.str().is_some());
            Some(PairPhoneLookup { id, pairing, pending: valid && pairing, saved, label: hello.get_text("g") })
        }
        /// None declines the lookup. True asks the holder to promote the next key before returning it.
        pub fn pair_phone_key(key: &[u8], link: Option<&[u8]>, next: Option<&[u8]>, label: Option<&str>) -> Option<bool> {
            choose(key, link, next, label).map(|(_, promote)| promote)
        }
    }
    turn {
        /// Starts over. End the sockets belonging to the previous device before starting this one.
        pub fn pair_begin(core: &mut Core) {
            *core.pair = Pair::default();
        }
        /// Makes a code to show on a computer. The private key stays in this core.
        pub fn pair_offer(core: &mut Core, name: &str, how: &str, relay: &str) -> Option<String> {
            if !mode(how) {
                return None;
            }
            let own = Zeroizing::new(new_key());
            let shown = Offer {
                public: public_key(&own)?,
                secret: Zeroizing::new(random::<16>().to_vec()),
                name: name.into(),
                mode: if relay.trim().is_empty() { "local" } else { how }.into(),
                relay: relay.trim().into(),
            };
            let text = shown.as_text(false);
            offer(core, Pending { offer: shown, own, until: core.now.saturating_add(desktop::OFFER_LIFE), phone: false });
            Some(text)
        }
        /// Adopt the same offer on a second connection attempt. A retry cannot extend its life.
        pub fn pair_show(core: &mut Core, own: &[u8], text: &str) -> bool {
            let Some(shown) = Offer::read(text) else { return false };
            if public_key(own).as_deref() != Some(shown.public.as_slice()) {
                return false;
            }
            if let Some(p) = core.pair.offer.as_ref().filter(|p| !p.phone && p.offer.public == shown.public && p.offer.secret == shown.secret) {
                return core.now < p.until;
            }
            offer(core, Pending { offer: shown, own: Zeroizing::new(own.to_vec()), until: core.now.saturating_add(desktop::OFFER_LIFE), phone: false });
            true
        }
        /// A phone takes a code. The relay channel is temporary until both confirm.
        pub fn pair_scan(core: &mut Core, text: &str, how: Option<&str>) -> bool {
            let Some(mut shown) = Offer::read(text) else { return false };
            if let Some(how) = how.filter(|m| mode(m) && (*m == "local" || !shown.relay.is_empty())) {
                shown.mode = how.into()
            }
            offer(core, Pending { offer: shown, own: Zeroizing::new(new_key()), until: core.now.saturating_add(desktop::OFFER_LIFE), phone: true });
            true
        }
        /// The QR code and the two ways to meet, until it expires.
        pub fn pair_pending(core: &mut Core) -> Option<String> {
            let p = core.pair.offer.as_ref().filter(|p| core.now < p.until)?;
            let o = &p.offer;
            let relay = outside::pair_relay(&o.secret, p.phone, &o.relay)?;
            Some(json!({"text":o.as_text(false),"link":o.as_text(true),"name":o.name.as_str(),"mode":o.mode.as_str(),"relay":o.relay.as_str(),"channel":Json::read(&relay)?,"until":p.until}).to_string())
        }
        /// Opens the computer's end. No saved key means this is the offer on screen.
        pub fn pair_dial(core: &mut Core, line: u32, endpoint: PairEndpoint<'_>, key: Option<&[u8]>, link: Option<&[u8]>) -> PairStep {
            let mut it = Line::new(false, endpoint, core.now);
            let mut m = json!({"v":1});
            if let Some(key) = key {
                let under = link.unwrap_or(key);
                if key.len() != 32 || under.len() != 32 {
                    return PairStep::end();
                }
                it.key = Zeroizing::new(key.to_vec());
                it.under = Zeroizing::new(under.to_vec());
                it.state.id = id(key);
                m = m.and("id", Some(it.state.id.as_str())).and("r", Some(1i64)).and("g", link.map(generation));
            } else {
                let Some(p) = core.pair.offer.as_ref().filter(|p| !p.phone && core.now < p.until) else { return PairStep::end() };
                it.state.id = id(&p.offer.secret);
                it.expires = Some(p.until);
                it.state.pairing = true;
                it.state.mode = p.offer.mode.clone();
                m = m.and("id", Some(it.state.id.as_str())).and("pair", Some(true));
            }
            m = m.and("n", Some(encode(&it.nonce))).and("e", public_key(&it.own).map(|v| encode(&v)));
            begin(core, line, it, hello(m))
        }
        /// A phone service that already holds a pending offer supplies the agreed key and its public half.
        /// The service looks them up by the offer id. A saved connection still has to prove its own id.
        pub fn pair_admit(
            core: &mut Core,
            line: u32,
            endpoint: PairEndpoint<'_>,
            frame: &[u8],
            key: Option<&[u8]>,
            under: Option<&[u8]>,
            public: Option<&[u8]>,
        ) -> PairStep {
            let Some(m) = greeting(frame) else { return PairStep::end() };
            if !m.get("v").is_some_and(Json::is_one) {
                return PairStep::refuse("version");
            }
            if m.get("pair").and_then(Json::bool) != Some(true) {
                let Some(under) = under else { return PairStep::refuse("unknown") };
                let link = m.get_str("g").map(|_| under);
                if link.is_none() && key != Some(under) {
                    return PairStep::refuse("unknown");
                }
                return pair_accept(core, line, endpoint, frame, key, link, None);
            }
            let Some((key, public)) = key.zip(public).filter(|(k, p)| k.len() == 32 && crate::crypto::p256::public_point(p).is_some()) else {
                return PairStep::refuse("unknown");
            };
            let mut it = Line::new(true, endpoint, core.now);
            it.state.id = m.get_str("id").unwrap_or_default().into();
            it.state.pairing = true;
            it.expires = Some(core.now.saturating_add(desktop::OFFER_LIFE));
            it.under = Zeroizing::new(key.to_vec());
            it.key = it.under.clone();
            let back = outside::keys(&it.nonce, &it.own).expect("new key").and("k", Some(encode(public)));
            if it.channel(&m).is_none() {
                return PairStep::end();
            }
            begin(core, line, it, hello(back))
        }
        /// The phone's key store recorded the matching code and stable id for this connection.
        pub fn pair_kept(core: &mut Core, line: u32, who: &str) -> PairStep {
            let now = core.now;
            change(core, line, |it, out| {
                if !it.phone || !it.state.live || !it.state.pairing || !it.state.theirs || id(&it.key) != who {
                    return None;
                }
                it.state.mine = true;
                it.confirmed();
                it.stored(now, out, true)
            })
        }
        /// A phone received a hello. Give the stored keys for the id named in it, if any.
        pub fn pair_accept(
            core: &mut Core,
            line: u32,
            endpoint: PairEndpoint<'_>,
            frame: &[u8],
            key: Option<&[u8]>,
            link: Option<&[u8]>,
            next: Option<&[u8]>,
        ) -> PairStep {
            let Some(m) = greeting(frame) else { return PairStep::end() };
            if !m.get("v").is_some_and(Json::is_one) {
                return PairStep::refuse("version");
            }
            let who = m.get_str("id").unwrap_or_default();
            let mut it = Line::new(true, endpoint, core.now);
            let mut back = outside::keys(&it.nonce, &it.own).expect("new key");
            it.state.id = who.into();
            if m.get("pair").and_then(Json::bool) == Some(true) {
                let Some(p) = core.pair.offer.as_ref().filter(|p| p.phone && core.now < p.until && id(&p.offer.secret) == who) else {
                    return PairStep::refuse("unknown");
                };
                let Some(key) = outside::agree(&p.own, &p.offer.public, &p.offer.secret) else { return PairStep::end() };
                it.under = key.clone();
                it.key = key;
                it.state.pairing = true;
                it.state.mode = p.offer.mode.clone();
                it.expires = Some(p.until);
                back = back.and("k", public_key(&p.own).map(|v| encode(&v)));
            } else {
                let Some(key) = key.filter(|k| k.len() == 32 && id(k) == who) else { return PairStep::refuse("unknown") };
                let Some((under, recover)) = choose(key, link, next, m.get_str("g")) else { return PairStep::refuse("unknown") };
                it.recover = recover;
                it.key = Zeroizing::new(key.to_vec());
                it.under = Zeroizing::new(under.to_vec());
            }
            if it.channel(&m).is_none() {
                return PairStep::end();
            }
            back = back.and("r", it.next.is_some().then_some(1i64));
            begin(core, line, it, hello(back))
        }
        /// One complete frame arrived, without a TCP length. None for state means the socket closes.
        pub fn pair_frame(core: &mut Core, line: u32, frame: &[u8]) -> PairStep {
            let mut message = None;
            let mut step = receive(core, line, frame, &mut message);
            step.message = message.map(|m| m.to_string());
            step
        }
        /// The digits match here. No requests go through before both confirmations.
        pub fn pair_confirm(core: &mut Core, line: u32) -> PairStep {
            change(core, line, |it, out| {
                if it.state.live && it.state.pairing && !it.state.mine {
                    it.state.mine = true;
                    if it.phone {
                        it.say(out, event("mode", Some(json!({"mode":it.state.mode.as_str()}))))?
                    }
                    it.say(out, event("confirmed", None))?;
                    it.confirmed();
                }
                Some(())
            })
        }
        /// What must be saved by the key store, only for the pending write.
        pub fn pair_material(core: &mut Core, line: u32) -> Option<Vec<u8>> {
            let it = core.pair.lines.get(&line)?;
            Some(match it.state.save {
                PairSave::Paired => it.key.to_vec(),
                PairSave::Promote if it.recover => it.under.to_vec(),
                PairSave::Hold | PairSave::Link | PairSave::Promote => it.next.as_ref()?.to_vec(),
                _ => return None,
            })
        }
        /// The device completed the requested key-store change.
        pub fn pair_stored(core: &mut Core, line: u32, ok: bool) -> PairStep {
            let now = core.now;
            let paired = core.pair.lines.get(&line).is_some_and(|it| it.state.save == PairSave::Paired);
            let out = change(core, line, |it, out| it.stored(now, out, ok));
            if paired && ok && out.state.is_some() {
                core.pair.offer = None
            }
            out
        }
        /// Called when the line's next deadline comes. Closes a silent phone or a handshake that did not finish.
        pub fn pair_due(core: &mut Core, line: u32) -> PairStep {
            let now = core.now;
            change(core, line, |it, out| {
                if (!it.state.live || it.phone && it.local) && now >= it.hello_until {
                    return None;
                }
                out.timed_out = it.waiting.extract_if(.., |_, at| *at <= now).map(|(id, _)| id).collect();
                if it.ping_id.is_some_and(|n| out.timed_out.contains(&n)) {
                    return None;
                }
                if it.state.live && !it.phone && !it.state.pairing && now >= it.ping {
                    it.ping_id = Some(it.ask(now, out, "ping", None, desktop::HELLO)?);
                    it.ping = now.saturating_add(desktop::HEARTBEAT);
                }
                Some(())
            })
        }
        /// Sends a request. Its assigned number is in message.
        pub fn pair_request(core: &mut Core, line: u32, method: &str, args: Option<&str>, timeout: i64) -> PairStep {
            let now = core.now;
            change(core, line, |it, out| {
                if !it.state.live || it.state.pairing || it.state.save != PairSave::None || it.phone {
                    return Some(());
                }
                let args = match args {
                    Some(s) => Some(Json::read(s)?),
                    None => None,
                };
                let id = it.ask(now, out, method, args, timeout.max(1))?;
                out.message = Some(id.to_string());
                Some(())
            })
        }
        /// The phone's answer, or its existing refusal in words.
        pub fn pair_answer(core: &mut Core, line: u32, number: i64, result: &str, error: Option<&str>) -> PairStep {
            change(core, line, |it, out| {
                if !it.phone || !it.state.live || it.state.pairing {
                    return None;
                }
                let value = match error {
                    Some(e) => Err(e),
                    None => Ok(Json::read(result)?),
                };
                it.say(out, reply(number, value))
            })
        }
        /// Says what happened here. A local unpair waits for the key store before sending its last event.
        pub fn pair_event(core: &mut Core, line: u32, name: &str, args: Option<&str>) -> PairStep {
            let out = change(core, line, |it, out| {
                if !it.state.live || it.state.save != PairSave::None {
                    return Some(());
                }
                let args = match args {
                    Some(a) => Some(Json::read(a)?),
                    None => None,
                };
                match name {
                    "unpaired" if !it.state.pairing => {
                        it.state.mine = true;
                        it.state.save = PairSave::Forget;
                        return Some(());
                    }
                    "mode" => {
                        let Some(how) = args.as_ref().and_then(|a| a.get_str("mode")).filter(|m| mode(m)) else { return Some(()) };
                        it.state.mode = how.into()
                    }
                    "cancel" if it.state.pairing => {}
                    "confirmed" | "cancel" | "unpaired" => return Some(()),
                    _ if it.state.pairing => return Some(()),
                    _ => {}
                }
                it.say(out, event(name, args))?;
                (!matches!(name, "bye" | "cancel")).then_some(())
            });
            if name == "cancel" && out.state.is_none() {
                core.pair.offer = None
            }
            out
        }
        /// Releases one transport's keys, counters and pending calls.
        pub fn pair_close(core: &mut Core, line: u32) {
            core.pair.lines.remove(&line);
        }
        /// The code is no longer on screen.
        pub fn pair_cancel(core: &mut Core) {
            core.pair.offer = None;
            core.pair.lines.retain(|_, it| !it.state.pairing);
        }
    }
    watch {
        /// What the two ends have confirmed on this connection.
        pub fn pair_state(core: &Core, line: u32) -> Option<PairState> {
            core.pair.lines.get(&line).map(|it| it.state.clone())
        }
    }
}
