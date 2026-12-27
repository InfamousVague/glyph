//! Which plugins and networks are switched on, the same on each of a person's devices.
//!
//! What the person switches is a line, on or off and when: `{"v": 1, "list": {"spam": {"on": true, "at": ms, "ver": "1.2.0"}}}`,
//! kept with the account and whole on every device. What the app settles by itself is none. A sign-in is never in it, and
//! switching a network off here leaves the others signed in.
use super::{MINUTE, No, SECOND, TRIES, every, known, whole};
use crate::json;
use crate::json::{Json, Map};
use std::collections::{BTreeMap, VecDeque};
use std::mem::take;

/// How long after a switch it is told, so that a few at once are told together.
const SOON: i64 = 3 * SECOND;
/// How many lines of a record are looked at. A device has tens of plugins.
const MOST: usize = 1_000;

/// The switch of one plugin: when the person moved it, and which version of a pack was on.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub on: bool,
    pub at: i64,
    pub version: Option<String>,
}

impl Line {
    pub fn read(line: &Json) -> Option<Self> {
        let version = line.get("ver").and_then(Json::text).filter(|it| !it.is_empty()).map(Into::into);
        Some(Self { on: line.get("on")?.bool()?, at: whole(line.get("at")?)?, version })
    }
    fn json(&self) -> Map {
        let mut out = Map(vec![("on".into(), self.on.into()), ("at".into(), self.at.into())]);
        if let Some(version) = &self.version {
            out.set("ver", version.as_str());
        }
        out
    }
    /// What a device remembers of the line that it applied.
    pub fn mark(&self) -> String {
        format!("{}{}{}", self.at, if self.on { '+' } else { '-' }, self.version.as_deref().unwrap_or_default())
    }
    /// Whether it stands over another of the same plugin: the newer one. Two of one moment have an order too, so that all
    /// devices agree: on before off, and then the higher version.
    pub fn wins(&self, other: &Self) -> bool {
        let order = |it: &Self| (it.at, it.on, it.version.as_deref().map(|it| (numbers(it), it.to_owned())));
        order(self) > order(other)
    }
}

/// A version is three numbers with dots between.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let number = |it: &str| {
        let plain = it.len() <= 5 && it.bytes().all(|c| c.is_ascii_digit()) && (it == "0" || !it.starts_with('0'));
        plain.then(|| it.parse().ok()).flatten()
    };
    let mut parts = version.split('.').map(number);
    let three = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(three)
}

/// Whether a pack listed at one version is what a line that names another asks for: that one or a newer. An older listing is
/// one not read again yet.
#[allow(dead_code)] // until the packs are asked here
pub fn will_do(listed: &str, asked: Option<&str>) -> bool {
    asked.is_none_or(|asked| (numbers(listed), listed) >= (numbers(asked), asked))
}

type List = Vec<(String, Line)>;

/// Whether a plugin has a line at all. The profiler had one in older apps.
pub fn has_line(id: &str) -> bool {
    (1..=40).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase()) && id != "performance"
}

/// The list in the account's record. None for one of a version this app does not know, which is left as it is.
fn read(section: Option<&Json>) -> Option<List> {
    let Some(section) = section.and_then(Json::map) else { return Some(vec![]) };
    section.get("v").and_then(Json::real).filter(|v| *v == 1.0)?;
    let lines = section.get("list").and_then(Json::map).into_iter().flat_map(|it| &it.0);
    Some(lines.filter(|(id, _)| has_line(id)).filter_map(|(id, line)| Some((id.clone(), Line::read(line)?))).take(MOST).collect())
}

fn line<'a>(list: &'a List, id: &str) -> Option<&'a Line> {
    list.iter().find(|it| it.0 == id).map(|it| &it.1)
}

fn put(list: &mut List, id: &str, line: Line) {
    match list.iter_mut().find(|it| it.0 == id) {
        Some((_, had)) => *had = line,
        None => list.push((id.into(), line)),
    }
}

fn join(list: &mut List, other: List) {
    for (id, one) in other {
        if line(list, &id).map_or(list.len() < MOST, |had| one.wins(had)) {
            put(list, &id, one);
        }
    }
}

/// A plugin as it is on this device now.
#[derive(Clone, Debug, Default)]
pub struct Here {
    pub id: String,
    pub on: bool,
    /// A network that is signed in to.
    pub signed_in: bool,
    /// A pack's.
    pub version: Option<String>,
    /// The person switched it by hand, or it is a pack or a network that is on: it is told as the list begins.
    pub chosen: bool,
}

/// What is to be done, in order. The record has sign-ins in it, so this has no `Debug`.
pub enum Do {
    /// Read the account's record, for `read`.
    Read,
    /// Write it in place of the one just read, for `written`.
    Write(Json),
    /// Switch a plugin on or off here, for `done`. A network that has yet to fetch what it runs on is left off: a sign-in
    /// that comes for it has it fetched.
    Turn(String, bool),
    /// Fetch a pack from the Marketplace, at this version or a newer, and switch it on, for `done`.
    Fetch(String, Option<String>),
    /// Keep this word under this name on the device, for `Switches::new` the next time.
    Keep(&'static str, String),
}

#[derive(Default, PartialEq)]
enum Step {
    #[default]
    Idle,
    Reading,
    Writing,
}

/// This device's part in keeping the switches the same.
#[derive(Default)]
pub struct Switches {
    /// The plugins on this device, but for those in development, which are its own. It is to be right whenever something is
    /// told.
    pub here: Vec<Here>,
    /// The relay tells when the record has changed.
    pub told: bool,
    /// Who waits until nothing is under way, by the work.
    pub askers: Vec<u32>,
    /// Random bytes. A test has its own.
    pub dice: Option<fn(&mut [u8])>,
    off: bool,
    list: List,
    /// The mark of the last line of each plugin that was applied here.
    applied: BTreeMap<String, String>,
    seeded: bool,
    account: String,
    step: Step,
    again: bool,
    tries: u32,
    soon: Option<i64>,
    synced: Option<i64>,
    /// The lines yet to be looked at, the one being applied by its mark, and whether one has to wait.
    left: VecDeque<String>,
    applying: Option<(String, String)>,
    waiting: bool,
    retry: Option<i64>,
    retries: u32,
    /// The list as it was last kept.
    kept: String,
    out: Vec<Do>,
}

impl Switches {
    /// The names what this device keeps is under: whether it takes part, and its own copy of the list.
    pub const ON: &str = "plugins_sync_on";
    pub const LIST: &str = "plugins_sync";
    /// The times of what was on or off before the list began: older than any switch the person moved, and on over off.
    const SEED_OFF: i64 = 1;
    pub const SEED_ON: i64 = 2;

    /// `account` is the one signed in to, and `on` and `list` what was kept. A list kept for another account is not carried
    /// into this one. One kept before there was an account is.
    pub fn new(account: &str, on: &str, list: &str) -> Self {
        let kept = Json::read(list).unwrap_or(Json::Null);
        let of = kept.get("account").and_then(Json::str).unwrap_or_default();
        let mut it = Self { off: on == "off", account: account.into(), kept: list.into(), ..Self::default() };
        if of.is_empty() || of == account {
            let applied = kept.get("applied").and_then(Json::map).into_iter().flat_map(|it| &it.0);
            it.applied = applied.filter_map(|(id, mark)| Some((id.clone(), mark.text()?.into()))).collect();
            it.list = read(Some(&kept)).unwrap_or_default();
            it.seeded = kept.get("seeded").and_then(Json::bool) == Some(true);
        }
        it
    }
    pub fn todo(&mut self) -> Vec<Do> {
        take(&mut self.out)
    }
    /// Whether nothing is under way.
    pub fn rests(&self) -> bool {
        self.step == Step::Idle && self.applying.is_none() && self.left.is_empty()
    }
    /// When `tick` is to be called next.
    pub fn wake(&self) -> Option<i64> {
        [self.soon, self.retry, self.synced.map(|at| at + every(self.told))].into_iter().flatten().min().filter(|_| !self.off)
    }
    pub fn tick(&mut self, now: i64) {
        let past = |at: Option<i64>| at.is_some_and(|at| at <= now);
        if past(self.soon) || past(self.synced.map(|at| at + every(self.told))) {
            self.sync(now);
        }
        if past(self.retry) {
            self.look_again(now);
        }
    }

    pub fn account(&self) -> &str {
        &self.account
    }
    /// The list as this device has it.
    pub fn lines(&self) -> &[(String, Line)] {
        &self.list
    }
    pub fn is_on(&self) -> bool {
        !self.off
    }
    /// Whether the person switched it off last, here or on another device.
    pub fn said_off(&self, id: &str) -> bool {
        line(&self.list, id).is_some_and(|it| !it.on)
    }
    /// When the person switched it on, here or on another device, by this device's list and by the account's (`plugins` in
    /// its record): 0 where the last they did was not that. [`Self::SEED_ON`] is no press of a switch.
    pub fn said_on_at(&self, id: &str, account: Option<&Json>) -> i64 {
        let there = read(account).unwrap_or_default();
        let newest = match (line(&self.list, id), line(&there, id)) {
            (Some(a), Some(b)) => Some(if b.wins(a) { b } else { a }),
            (a, b) => a.or(b),
        };
        newest.filter(|it| it.on && !self.off).map_or(0, |it| it.at.max(1))
    }

    /// The person moved a switch here, or signed in to a network, which is switching it on.
    pub fn switched(&mut self, id: &str, on: bool, version: Option<&str>, now: i64) {
        let had = line(&self.list, id);
        // The switch the list itself is moving.
        let own = self.applying.as_ref().is_some_and(|it| it.0 == id) && had.is_some_and(|had| had.on == on);
        if self.off || own || !has_line(id) {
            return;
        }
        let at = had.map_or(now, |had| now.max(had.at.saturating_add(1)));
        let version = version.map(String::from).or_else(|| had.filter(|_| !on)?.version.clone());
        self.choose(id, Line { on, at, version });
        self.save();
        self.soon = Some(now + SOON);
    }
    /// Whether this device takes part. What was switched here while it did not is told as it does again.
    pub fn set_on(&mut self, on: bool, now: i64) {
        self.off = !on;
        self.out.push(Do::Keep(Self::ON, if on { "on" } else { "off" }.into()));
        if !on {
            return;
        }
        for here in self.here.clone().into_iter().filter(|it| it.chosen) {
            let Some(had) = line(&self.list, &here.id) else { continue };
            if had.on != here.on && self.applied.get(&here.id) == Some(&had.mark()) {
                let line = Line { on: here.on, at: now.max(had.at.saturating_add(1)), version: here.version.or(had.version.clone()) };
                self.choose(&here.id, line);
            }
        }
        self.seeded = false;
        self.sync(now);
    }

    /// Brings this device and the account's others into step: as the relay says hello or that the record changed. By itself
    /// it is done again every few minutes.
    pub fn sync(&mut self, now: i64) {
        if self.off {
            return;
        }
        self.soon = None;
        self.synced = Some(now);
        if self.step != Step::Idle {
            self.again = true;
            return;
        }
        if !take(&mut self.seeded) {
            for here in self.here.clone().into_iter().filter(|it| it.chosen && has_line(&it.id)) {
                if line(&self.list, &here.id).is_none() {
                    let at = if here.on { Self::SEED_ON } else { Self::SEED_OFF };
                    self.choose(&here.id, Line { on: here.on, at, version: here.version });
                }
            }
        }
        self.seeded = true;
        self.save();
        self.step = Step::Reading;
        self.out.push(Do::Read);
    }
    /// The app came to the front.
    pub fn front(&mut self, now: i64) {
        if self.synced.is_none_or(|at| now - at >= MINUTE) {
            self.sync(now);
        }
    }
    /// The record, as it was asked for: none where nothing is kept yet.
    pub fn read(&mut self, record: Result<Option<Json>, No>, now: i64) {
        if self.step != Step::Reading {
            return;
        }
        self.step = Step::Idle;
        let record = record.ok().and_then(known).filter(|_| !self.off).and_then(|it| Some((read(it.get("plugins"))?, it)));
        self.tries = if record.is_some() { self.tries } else { 0 };
        if let Some((there, mut record)) = record {
            join(&mut self.list, there);
            self.save();
            if let Some(plugins) = self.section(record.get("plugins")) {
                if record.get("entries").is_none_or(Json::is_null) {
                    record.set("entries", Map(vec![]));
                }
                record.set("plugins", plugins);
                self.step = Step::Writing;
                self.out.push(Do::Write(record.into()));
            }
            self.look_again(now);
        }
        self.rest(now);
    }
    /// What became of the writing. Where another device wrote in between, it is read, joined and written again.
    pub fn written(&mut self, how: Result<(), No>, now: i64) {
        if self.step != Step::Writing {
            return;
        }
        self.step = Step::Idle;
        self.tries = if how == Err(No::Changed) { self.tries + 1 } else { 0 };
        if (1..TRIES).contains(&self.tries) {
            self.again = true;
        } else {
            self.tries = 0;
        }
        self.rest(now);
    }

    /// Applies the lines this device has not yet: also when what one waited for may be there, as the Marketplace's listings.
    pub fn look_again(&mut self, now: i64) {
        if self.off {
            return;
        }
        self.retry = None;
        if self.applying.is_none() && self.left.is_empty() {
            self.waiting = false;
        }
        for (id, one) in &self.list {
            let known = self.left.contains(id) || self.applying.as_ref().is_some_and(|it| it.0 == *id);
            if self.applied.get(id) != Some(&one.mark()) && !known {
                self.left.push_back(id.clone());
            }
        }
        self.next(now);
    }
    /// A plugin was switched, or fetched, or never can be here. Where not `done`, it is tried again later.
    pub fn done(&mut self, id: &str, done: bool, now: i64) {
        let Some((_, mark)) = self.applying.take_if(|it| it.0 == id) else { return };
        // It was moved again meanwhile.
        if line(&self.list, id).is_some_and(|it| it.mark() != mark) {
            self.left.push_back(id.into());
        }
        if !done {
            self.waiting = true;
        } else {
            self.applied.insert(id.into(), mark);
            self.save();
        }
        self.next(now);
    }

    fn next(&mut self, now: i64) {
        if self.off {
            return;
        }
        let mut applied = false;
        while self.applying.is_none()
            && let Some(id) = self.left.pop_front()
        {
            let Some(one) = line(&self.list, &id) else { continue };
            let mark = one.mark();
            match self.here.iter().find(|it| it.id == id) {
                // A pack is fetched. Anything else is a network that is not started yet, or a plugin of a newer app.
                None if one.on && id.starts_with('x') => self.out.push(Do::Fetch(id.clone(), one.version.clone())),
                None if one.on => {
                    self.waiting = true;
                    continue;
                }
                Some(here) if here.on != one.on && !(here.on && here.signed_in) => self.out.push(Do::Turn(id.clone(), one.on)),
                // It is so already, or it is a network that is signed in to here. No list signs one out.
                _ => {
                    self.applied.insert(id, mark);
                    applied = true;
                    continue;
                }
            }
            self.applying = Some((id, mark));
        }
        if applied {
            self.save();
        }
        if self.applying.is_none() {
            self.over(now);
        }
    }
    /// All were looked at. Those that wait are tried again, less often each time.
    fn over(&mut self, now: i64) {
        self.retry = None;
        if !take(&mut self.waiting) {
            self.retries = 0;
            return;
        }
        let mut byte = [0];
        self.dice.unwrap_or(crate::door::random)(&mut byte);
        self.retry = Some(now + (MINUTE << self.retries.min(4)) + i64::from(byte[0] % 30) * SECOND);
        self.retries = self.retries.saturating_add(1);
    }
    fn rest(&mut self, now: i64) {
        if self.step == Step::Idle && take(&mut self.again) {
            self.sync(now);
        }
    }
    fn choose(&mut self, id: &str, line: Line) {
        self.applied.insert(id.into(), line.mark());
        put(&mut self.list, id, line);
    }
    /// The list as the account is to keep it: none where it has all of this one. What is there and this app knows nothing of
    /// stays.
    fn section(&self, there: Option<&Json>) -> Option<Map> {
        let mut out = there.and_then(Json::map).cloned().unwrap_or_default();
        let mut list = out.get("list").and_then(Json::map).cloned().unwrap_or_default();
        let new: Vec<_> = self.list.iter().filter(|(id, one)| list.get(id).and_then(Line::read).as_ref() != Some(one)).collect();
        if new.is_empty() {
            return None;
        }
        new.into_iter().for_each(|(id, one)| list.set(id, one.json()));
        out.set("v", 1);
        out.set("list", list);
        Some(out)
    }
    fn save(&mut self) {
        let list = Map(self.list.iter().map(|(id, one)| (id.clone(), one.json().into())).collect());
        let applied = Map(self.applied.iter().map(|(id, mark)| (id.clone(), mark.as_str().into())).collect());
        let kept = json!({"v": 1, "list": list, "applied": applied, "seeded": self.seeded, "account": self.account.as_str()}).to_string();
        if kept != self.kept {
            self.kept.clone_from(&kept);
            self.out.push(Do::Keep(Self::LIST, kept));
        }
    }
}
