//! One space's list kept the same as its relay's: read a page at a time, and written to one entry at a time, each signed
//! for the very place it goes to. Where someone else wrote there first it is read on and signed again for the next.
//!
//! One thing is under way at a time. What is to be done stands in [`Space::todo`], and what came of it is told back under
//! the same number.
use super::Place;
use super::client::{Answer, Info, Page, Refusal, Request, Why, number};
use super::kept::{Files, Kept, Write};
use super::list::{Entry, List, Op, Replay, Rules, roster_entry, signed, to_sign};
use crate::circles::keys::{CircleKeys, Purpose};
use crate::crypto::{BOUND, name_of, random, seal, sha256, unseal};
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::spaces::put;
use crate::spaces::roster::{ADMIN, Roster};
use crate::text::base64;
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

pub(super) fn needs_proof(me: Option<&str>, by: &str, owner: Option<&str>) -> bool {
    me != Some(by) && me != owner
}

pub(super) fn proof(roster: &Roster) -> Json {
    json!({"r": base64::encode(&roster.words_to_sign()), "s": roster.signature.clone().unwrap_or_default()})
}

/// How often a list that is shown is read again, with nobody saying that it has grown.
pub(super) const EVERY: i64 = 45_000;
/// How long a relay that couldn't answer is left alone.
pub(super) const REST: i64 = 10_000;
/// How often one entry is signed again, after others got there first.
const TRIES: u32 = 16;
/// The most of a log that is held: far more than any relay keeps of one.
pub(super) const ENTRIES_MOST: usize = 100_000;
const BYTES_MOST: usize = 64 << 20;
/// The longest that a relay may ask to be left alone, in seconds.
const PAUSE_MOST: i64 = 300;

/// The hour, and the keys of the circle the space is in, where it is in one, with the circle's seed.
#[derive(Clone, Copy)]
pub struct With<'a> {
    pub now: i64,
    /// A circle can be known before its key store has opened.
    pub circle: Option<(&'a str, Option<&'a CircleKeys>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Ask the relay, for [`Space::answered`].
    Ask { number: u64, request: Request },
    /// Sign this with the key that this device writes here with, for [`Space::signed`].
    Sign { number: u64, words: Vec<u8> },
    /// Write what is kept, in the order given; [`Space::not_kept`] where that fails.
    Keep(Write),
    /// The list, what the relay says of the space, or how the reading goes is another now.
    Changed,
    /// The room is open on the relay, as [`Space::open`] asked, or why it can't be.
    Opened(Result<(), Refusal>),
    /// An entry is in the log, and in the list too where the relay could be read on.
    Written(u64),
    /// It is not, and why.
    NotWritten(u64, Refusal),
    /// Tell the others in the space that its log has got to here.
    Tell(i64),
    /// A key of the circle isn't here yet: ask for it, and [`Space::read`] once it has come.
    NeedsKey,
}

/// An entry waiting to be written; with none, only a newer roster is.
struct Writing {
    number: u64,
    op: Option<Op>,
    tries: u32,
    /// Whether the relay had to be asked to make the room again.
    reopened: bool,
    /// The entry it has become.
    at: Option<i64>,
    /// What lets the file go from the relay, once the entry that takes it off the list is in.
    after: Option<Request>,
}

enum Step {
    /// Finding or making the room, with what this device says of its roster or, where a relay takes no such thing, without.
    Open {
        said: bool,
    },
    Read(Reading),
    /// What a relay from before its pages said so says of the space, asked for alone.
    Info(Reading),
    Sign {
        op: Json,
        roster: Option<i64>,
    },
    Write {
        roster: Option<i64>,
    },
}

/// A reading under way. Nothing of it counts before all of it is here.
#[derive(Default)]
struct Reading {
    fresh: Vec<Entry>,
    bytes: usize,
    needs_key: bool,
    /// Whether the relay's log had begun again.
    again: bool,
}

/// A first reading that has been checked in full. Neither the list nor the disk
/// record is published until the last part has reached the host.
struct First {
    reading: Reading,
    info: Info,
    replay: Replay,
    next: usize,
    text: String,
}

impl First {
    fn new(reading: Reading, info: Info, owner: &str, rules: &Rules) -> Self {
        let replay = Replay::new(&reading.fresh, owner, rules);
        let text = Files::start(reading.fresh.len());
        Self { reading, info, replay, next: 0, text }
    }
}

pub(super) struct Batch {
    pub from: usize,
    pub entries: Vec<super::model::FileLogEntry>,
    pub more: bool,
}

pub struct Space {
    place: Place,
    /// The public key of the space's owner in hex; empty in one with none.
    owner: String,
    /// The public key that this device writes here with, and the name it goes by.
    key: Vec<u8>,
    pub me: String,
    /// The hash of the circle's room, where the space is in one.
    circle: Option<String>,
    pub rules: Rules,
    pub kept: Kept,
    pub(super) files: Files,
    pub list: Arc<List>,
    /// Why the relay couldn't be read, as of the last time.
    pub trouble: Option<Refusal>,
    /// Whether the log is read no further for want of a key.
    pub needs_key: bool,
    /// Whether it is on a screen, and so read now and again.
    shown: bool,
    /// The roster's revision that the relay was told as it opened the room; none before that.
    told: Option<i64>,
    /// The last revision that was put in the log, or that the relay wouldn't have there. It is not tried again.
    tried: Option<i64>,
    step: Option<(u64, Step)>,
    /// A relay page stays private until every entry in it has been checked.
    pending: Option<(Reading, Page, usize, i64)>,
    first: Option<First>,
    pub(super) batch: Option<Batch>,
    pub(super) slice: usize,
    numbers: u64,
    /// Whether someone waits for the room to be open, and whether the log is to be read on.
    opening: bool,
    wanted: bool,
    /// Whether the room was opened again for that already.
    reopened: bool,
    /// How far others say that the log has got.
    heard: i64,
    /// Whether something came that isn't kept yet.
    unkept: bool,
    read_at: i64,
    /// Nothing is asked before this.
    rests_until: i64,
    writes: VecDeque<Writing>,
    /// The requests that let a part of a file go.
    parts: HashSet<u64>,
    out: Vec<Do>,
}

impl Space {
    /// `key` is the public key this device writes with: the person's own, or that of an account's own files. `kept` is what
    /// was read from this device.
    pub fn new(place: Place, owner: &str, key: Vec<u8>, circle: Option<String>, rules: Rules, kept: Option<(Kept, Files)>) -> Self {
        let unkept = kept.is_none();
        let (kept, files) = kept.unwrap_or_default();
        let mut space = Self {
            place,
            owner: owner.into(),
            me: name_of(&key).unwrap_or_default(),
            key,
            circle,
            rules,
            kept,
            files,
            list: Arc::default(),
            trouble: None,
            needs_key: false,
            shown: false,
            told: None,
            tried: None,
            step: None,
            pending: None,
            first: None,
            batch: None,
            slice: usize::MAX,
            numbers: 0,
            opening: false,
            wanted: false,
            reopened: false,
            heard: 0,
            unkept,
            read_at: 0,
            rests_until: 0,
            writes: VecDeque::new(),
            parts: HashSet::new(),
            out: Vec::new(),
        };
        space.make_list();
        space
    }

    /// What is to be done, in order.
    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }

    /// The number of the last entry read.
    pub fn seq(&self) -> i64 {
        self.kept.log.len() as i64
    }

    pub fn info(&self) -> Option<&Info> {
        self.kept.info.as_ref()
    }

    fn make_list(&mut self) {
        self.list = List::read(&self.kept.log, &self.owner, &self.rules, self.kept.strict_after).into();
    }

    fn roster(&self) -> Option<&Arc<Roster>> {
        self.rules.held(&self.owner)
    }

    fn revision(&self) -> i64 {
        self.roster().map_or(0, |it| it.version)
    }

    /// The space's roster is another. Where this person signs rosters, the relay and the log hear of it at once: until then
    /// someone put down could still write under the one before, and be judged by it for good.
    pub(super) fn revise(&mut self, rules: Rules) {
        self.rules = rules;
        if let Some(first) = self.first.take() {
            self.first = Some(First::new(first.reading, first.info, &self.owner, &self.rules));
        }
        self.make_list();
        self.out.push(Do::Changed);
    }

    pub fn rules(&mut self, rules: Rules, with: With) {
        let before = self.revision();
        self.revise(rules);
        if self.revision() > before && self.roster().is_some_and(|it| it.can_manage(&self.me)) {
            self.wanted = true;
            self.line_up(None, None);
        }
        self.go(with);
    }

    /// Put on a screen, or taken off it.
    pub fn show(&mut self, shown: bool, with: With) {
        self.shown = shown;
        if shown {
            self.read(with);
        }
    }

    /// Has the room open on the relay, for [`Do::Opened`]; `again` where the relay said that it has none.
    pub fn open(&mut self, again: bool, with: With) {
        self.opening = true;
        if again {
            self.told = None;
        }
        self.go(with);
    }

    fn is_open(&self) -> bool {
        self.told.is_some_and(|it| it >= self.revision())
    }

    /// Reads the log on: it is opened, the relay is there again, or a key has come.
    pub fn read(&mut self, with: With) {
        // A signer can be waiting for this very reading. Sign again for where it leaves the log.
        if matches!(self.step, Some((_, Step::Sign { .. }))) {
            self.step = None;
        }
        self.wanted = true;
        self.go(with);
    }

    /// Someone says that the log has got to `seq`.
    pub fn heard(&mut self, seq: i64, with: With) {
        if seq > self.seq() {
            match self.step {
                // What is being asked for just now may have been answered before that.
                Some((_, Step::Read(_) | Step::Info(_))) => self.heard = self.heard.max(seq),
                _ => self.wanted = true,
            }
            self.go(with);
        }
    }

    pub fn wake(&self) -> Option<i64> {
        if self.pending.is_some() || self.first.is_some() {
            return Some(0);
        }
        let work = self.opening || self.wanted || !self.writes.is_empty();
        let next = if work { self.rests_until } else { self.next_read() };
        ((work || self.shown) && self.step.is_none()).then_some(next)
    }

    fn next_read(&self) -> i64 {
        let wait = if self.trouble.as_ref().is_some_and(Refusal::passes) { REST } else { EVERY };
        self.rests_until.max(self.read_at.saturating_add(wait))
    }

    /// The hour it wanted to be woken at.
    pub fn pass(&mut self, with: With) {
        if let Some(first) = self.first.take() {
            self.more(first);
            self.go(with);
            return;
        }
        if let Some((reading, page, from, before)) = self.pending.take() {
            if let Err(why) = self.check_page(reading, page, from, before, with) {
                self.failed(why.into(), with);
            }
            self.go(with);
            return;
        }
        self.wanted |= self.shown && with.now >= self.next_read();
        self.go(with);
    }

    /// Writes an entry, after those that wait already. Its number, for [`Do::Written`].
    pub fn write(&mut self, op: Op, with: With) -> u64 {
        let after = if let Op::Delete(id) = &op { self.list.get(id).map(|it| self.removal(id, &it.by)) } else { None };
        let number = self.line_up(Some(op), after.flatten());
        self.go(with);
        number
    }

    pub(super) fn reading(&self) -> bool {
        self.pending.is_some() || self.first.is_some() || self.wanted || matches!(self.step, Some((_, Step::Read(_) | Step::Info(_))))
    }

    pub(super) fn push_roster(&mut self, with: With) -> u64 {
        let number = self.line_up(None, None);
        self.go(with);
        number
    }

    fn line_up(&mut self, op: Option<Op>, after: Option<Request>) -> u64 {
        self.numbers += 1;
        self.writes.push_back(Writing { number: self.numbers, op, tries: 0, reopened: false, at: None, after });
        self.numbers
    }

    /// What lets a file that `by` added go from the relay, where this person may ask it to: whoever added it and the
    /// space's owner by who they are, anyone else by the roster that gives them the right.
    fn removal(&self, id: &str, by: &str) -> Option<Request> {
        let by_name = !needs_proof(Some(&self.me), by, self.owner_name().as_deref());
        let proof = self.roster().map(|it| proof(it));
        (by_name || proof.is_some()).then(|| Request::remove(id, proof.filter(|_| !by_name)))
    }

    fn owner_name(&self) -> Option<String> {
        name_of(&crate::spaces::unhex(&self.owner)?)
    }

    /// The files that the relay has only a part of, and that nothing here is sending: `going` are those that are.
    #[cfg(test)]
    pub fn unfinished(&self, going: &HashSet<&str>) -> Vec<&super::client::Part> {
        let parts = self.info().into_iter().flat_map(|it| &it.parts);
        parts.filter(|it| !going.contains(&*it.id)).collect()
    }

    /// Lets one go, where this person may.
    pub fn let_go(&mut self, part: &str) {
        let found = self.info().and_then(|it| it.parts.iter().find(|it| it.id == part));
        let request = found.filter(|it| self.rules.may_change(&self.me, &it.by)).and_then(|it| self.removal(part, &it.by));
        if let Some(request) = request {
            let number = self.ask(request);
            self.parts.insert(number);
        }
    }

    fn ask(&mut self, request: Request) -> u64 {
        self.numbers += 1;
        self.out.push(Do::Ask { number: self.numbers, request });
        self.numbers
    }

    fn begin(&mut self, step: Step, request: Request) {
        let number = self.ask(request);
        self.step = Some((number, step));
    }

    /// Begins what comes next, where nothing is under way.
    fn go(&mut self, with: With) {
        if self.opening && self.is_open() {
            self.opening = false;
            self.out.push(Do::Opened(Ok(())));
        }
        if self.pending.is_some() || self.first.is_some() || self.step.is_some() || with.now < self.rests_until {
            return;
        }
        // An entry that is in the log is told once the list has it.
        while !self.wanted && self.writes.front().is_some_and(|it| it.at.is_some()) {
            self.written();
        }
        if !self.opening && !self.wanted && self.writes.is_empty() {
            return;
        }
        if !self.is_open() {
            self.find_room(true);
        } else if std::mem::take(&mut self.wanted) {
            self.read_at = with.now;
            self.read_on(Reading::default());
        } else {
            self.sign();
        }
    }

    fn written(&mut self) {
        let Some(write) = self.writes.pop_front() else { return };
        self.out.push(Do::Written(write.number));
        if let Some(seq) = write.at.filter(|it| *it > 0) {
            self.out.push(Do::Tell(seq));
        }
        if let Some(request) = write.after {
            self.ask(request);
        }
    }

    fn find_room(&mut self, said: bool) {
        let statement = self.roster().filter(|_| said).and_then(|it| statement(it, &self.me));
        let step = Step::Open { said: statement.is_some() };
        self.begin(step, Request::open(&self.owner, statement, self.circle.as_deref()));
    }

    fn read_on(&mut self, reading: Reading) {
        let after = self.seq() + reading.fresh.len() as i64;
        self.begin(Step::Read(reading), Request::log(after));
    }

    /// Makes the next entry for the place right after the last one read. A roster that the log hasn't goes first, so that
    /// everyone can judge the entry by the one it was written under.
    fn sign(&mut self) {
        let Some(write) = self.writes.front() else { return };
        let held = self.revision();
        let is_new = held > self.list.revision && self.tried.is_none_or(|it| it < held);
        let entry = self.roster().filter(|_| is_new).and_then(|it| roster_entry(it));
        let roster = entry.is_some().then_some(held);
        // The revision it says is one that the log has: never one that no reader can see.
        let op = match (entry, &write.op) {
            (Some(entry), _) => entry,
            (None, Some(op)) => op.write(),
            (None, None) => return self.written(),
        };
        let revision = roster.unwrap_or(held.min(self.list.revision));
        let hash = self.kept.log.last().and_then(|it| it.hash.clone()).unwrap_or_default();
        let (op, words) = to_sign(op, &self.place.room, self.seq(), &hash, revision, &self.key);
        self.numbers += 1;
        self.step = Some((self.numbers, Step::Sign { op, roster }));
        self.out.push(Do::Sign { number: self.numbers, words });
    }

    /// The signature asked for; none where it couldn't be made.
    pub fn signed(&mut self, number: u64, signature: Option<&[u8]>, with: With) {
        let Some((_, Step::Sign { op, roster })) = self.step.take_if(|it| it.0 == number && matches!(it.1, Step::Sign { .. })) else { return };
        let sealed = signature.map(|it| signed(op, it).to_string()).and_then(|it| {
            let sealed = match with.circle {
                Some((circle, keys)) => keys.and_then(|keys| keys.seal(circle, &self.place.key, Purpose::Files, it.as_bytes())),
                None => Some(seal(&self.place.key, BOUND, it.as_bytes())),
            };
            if sealed.is_none() {
                self.out.push(Do::NeedsKey);
            }
            sealed
        });
        match sealed {
            Some(sealed) => self.begin(Step::Write { roster }, Request::write(sealed, self.seq())),
            // As when the relay is out of reach: whoever wrote it tries again.
            None => self.not_written(Why::Unreached.into()),
        }
        self.go(with);
    }

    fn not_written(&mut self, why: Refusal) {
        if let Some(write) = self.writes.pop_front() {
            self.out.push(Do::NotWritten(write.number, why));
        }
    }

    /// What the relay answered.
    pub fn answered(&mut self, number: u64, answer: &Answer, with: With) {
        let said = answer.read();
        if self.parts.remove(&number) {
            // One that is gone already is as good.
            self.wanted |= said.is_ok() || answer.status == 404;
        } else if let Some((_, step)) = self.step.take_if(|it| it.0 == number) {
            if let Err(no) = &said
                && let Some(pause) = no.pause.filter(|_| no.passes())
            {
                self.rests_until = with.now + pause.clamp(0, PAUSE_MOST) * 1000;
            }
            match step {
                Step::Open { said: true } if matches!(&said, Err(no) if matches!(no.why, Why::TooBig | Why::Unreached)) => self.find_room(false),
                Step::Open { .. } => self.opened(said, with),
                Step::Read(reading) => self.page(reading, said, with),
                Step::Info(reading) => match said {
                    Ok(said) => self.finish(reading, Info::read(&said)),
                    Err(no) => self.failed(no, with),
                },
                Step::Write { roster } => self.wrote(roster, said, with),
                Step::Sign { .. } => {}
            }
        }
        self.go(with);
    }

    fn opened(&mut self, said: Result<Json, Refusal>, with: With) {
        if said.as_ref().is_ok_and(|json| ["seq", "used", "maxFile", "quota", "files"].iter().any(|k| json.get(k).is_some_and(|v| v.int().is_none())))
        {
            return self.failed(Why::Strange.into(), with);
        }
        let info = match said.as_ref().map(Info::read) {
            Err(no) => return self.failed(no.clone(), with),
            Ok(it) if ![&*it.owner, &*self.owner].contains(&"") && it.owner != self.owner => {
                return self.failed(Why::Refused("This space's files are held by someone else.".into()).into(), with);
            }
            Ok(it) => it,
        };
        if info.seq < self.seq() {
            self.start_over();
        }
        self.wanted |= info.seq > self.seq();
        self.told = Some(self.revision());
        self.unkept |= self.kept.info.as_ref() != Some(&info);
        self.kept.info = Some(info);
        self.out.push(Do::Changed);
    }

    /// The relay's list has begun again, behind what was kept here: a space nobody opened for months was let go. What was
    /// kept goes too, or every entry would be sent after one that the relay no longer has.
    fn start_over(&mut self) {
        self.kept.log.clear();
        self.kept.strict_after = None;
        (self.files, self.tried, self.unkept) = (Files::default(), None, true);
        self.make_list();
    }

    /// The relay couldn't be read, or won't open the room. Nothing that waits can be written then; what is in the log
    /// already is, though the list here doesn't show it yet.
    fn failed(&mut self, why: Refusal, with: With) {
        (self.read_at, self.wanted, self.reopened) = (with.now, false, false);
        if std::mem::take(&mut self.opening) {
            self.out.push(Do::Opened(Err(why.clone())));
        }
        while let Some(write) = self.writes.front() {
            if write.at.is_some() { self.written() } else { self.not_written(why.clone()) }
        }
        self.trouble = Some(why);
        self.out.push(Do::Changed);
    }

    fn page(&mut self, reading: Reading, said: Result<Json, Refusal>, with: With) {
        let taken = match said {
            // The room was let go meanwhile: it is opened again, once.
            Err(no) if matches!(no.why, Why::NoRoom | Why::NoFile) && !self.reopened => {
                (self.told, self.wanted, self.reopened) = (None, true, true);
                return;
            }
            Err(no) => Err(no),
            Ok(said) => self.take(reading, &said, with).map_err(Into::into),
        };
        if let Err(no) = taken {
            self.failed(no, with);
        }
    }

    /// Takes in a page. An answer that no relay gives, such as one with an entry missing, counts for nothing.
    fn take(&mut self, reading: Reading, said: &Json, with: With) -> Result<(), Why> {
        let page = Page::read(said).map_err(|it| it.why)?;
        let before = self.seq() + reading.fresh.len() as i64;
        if page.seq < before {
            if reading.again {
                return Err(Why::Strange);
            }
            self.start_over();
            // The replacement page can be slow. Stop showing the old list now.
            self.out.push(Do::Changed);
            self.read_on(Reading { again: true, ..Reading::default() });
            return Ok(());
        }
        self.check_page(reading, page, 0, before, with)
    }

    fn check_page(&mut self, mut reading: Reading, page: Page, from: usize, before: i64, with: With) -> Result<(), Why> {
        let mut at = self.seq() + reading.fresh.len() as i64;
        let until = page.lines.len().min(from.saturating_add(self.slice));
        for line in &page.lines[from..until] {
            let seq = line.get("s").and_then(Json::whole).ok_or(Why::Strange)?;
            // One from before pages hands over the whole log each time.
            if seq <= at {
                continue;
            }
            let sealed = Page::sealed(line);
            reading.bytes += sealed.len();
            if seq != at + 1 || self.kept.log.len() + reading.fresh.len() >= ENTRIES_MOST || reading.bytes > BYTES_MOST {
                return Err(Why::Strange);
            }
            // What is sealed with a key that isn't here yet is where the reading ends for now, so that nothing after it is
            // taken out of its order.
            let Some(body) = self.opened_entry(&sealed, with) else {
                reading.needs_key = true;
                break;
            };
            reading.fresh.push(Entry::of(line, &sealed, body, &self.place.room).ok_or(Why::Strange)?);
            at = seq;
        }
        if !reading.needs_key && until < page.lines.len() {
            self.pending = Some((reading, page, until, before));
            return Ok(());
        }
        match (page.more && !reading.needs_key, page.info) {
            (true, _) if at == before => return Err(Why::Strange),
            (true, _) => self.read_on(reading),
            (false, Some(info)) => self.finish(reading, info),
            (false, None) => self.begin(Step::Info(reading), Request::info()),
        }
        Ok(())
    }

    /// What an entry says: nothing for one that doesn't open. None while the key it was sealed with is on its way. One
    /// sealed with a key that no list the circle's owner signed names is passed over, or anyone with the space's link could
    /// stop the reading for good.
    fn opened_entry(&self, sealed: &[u8], with: With) -> Option<Option<Json>> {
        let clear = match with.circle {
            Some((circle, keys)) => {
                let keys = keys?;
                let opened = keys.open(circle, &self.place.key, Purpose::Files, sealed, with.now);
                if opened.clear.is_none() && opened.unknown && keys.lacking(circle) {
                    return None;
                }
                opened.clear
            }
            None => unseal(&self.place.key, BOUND, sealed),
        };
        let words = |it: Vec<u8>| Json::read(std::str::from_utf8(it.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&it)).ok()?);
        let said = clear.and_then(words);
        Some(said.filter(|it| it.map().is_some()))
    }

    fn finish(&mut self, reading: Reading, info: Info) {
        if self.slice != usize::MAX && self.kept.log.is_empty() && reading.fresh.len() > 256 {
            self.first = Some(First::new(reading, info, &self.owner, &self.rules));
            return;
        }
        self.publish(reading, info, None);
    }

    fn more(&mut self, mut first: First) {
        let from = first.next;
        let log = &first.reading.fresh;
        let mut entries = Vec::new();
        let start = first.text.len();
        for entry in log[from..].iter().take(128) {
            let text = entry.write().to_string();
            if first.next > 0 {
                first.text.push(',');
            }
            first.text.push_str(&text);
            entries.push(entry.into());
            first.next += 1;
            if first.text.len() - start >= 256 << 10 {
                break;
            }
        }
        first.replay.add(&log[from..first.next], &self.owner, &self.rules, self.kept.strict_after, from);
        let more = first.next < log.len();
        self.batch = Some(Batch { from, entries, more });
        if more {
            self.first = Some(first);
        } else {
            self.publish(first.reading, first.info, Some((first.replay.finish(), first.text)));
        }
    }

    fn publish(&mut self, reading: Reading, info: Info, built: Option<(List, String)>) {
        self.unkept |= !reading.fresh.is_empty() || self.kept.info.as_ref() != Some(&info);
        if self.kept.log.is_empty() {
            self.kept.log = reading.fresh;
        } else {
            self.kept.log.extend(reading.fresh);
        }
        if info.exact && self.kept.strict_after.is_none() {
            (self.kept.strict_after, self.unkept) = (Some(self.seq()), true);
        }
        self.kept.info = Some(info);
        let mark = self.read_at.saturating_mul(1000);
        if let Some((list, text)) = built {
            self.list = list.into();
            self.out.push(Do::Keep(self.files.whole(&self.kept, mark, text)));
            self.unkept = false;
        } else {
            self.make_list();
        }
        (self.trouble, self.reopened, self.needs_key) = (None, false, reading.needs_key);
        self.wanted |= std::mem::take(&mut self.heard) > self.seq() && !reading.needs_key;
        if reading.needs_key {
            self.out.push(Do::NeedsKey);
        }
        if std::mem::take(&mut self.unkept) {
            self.out.push(Do::Keep(self.files.next(&self.kept, mark)));
        }
        self.out.push(Do::Changed);
    }

    /// Something kept couldn't be written: the next time all of it is.
    pub fn not_kept(&mut self) {
        (self.files, self.unkept) = (Files::default(), true);
    }

    /// What came of writing an entry, or the roster that goes before it.
    fn wrote(&mut self, roster: Option<i64>, said: Result<Json, Refusal>, with: With) {
        let no = match said.and_then(|it| number(&it, "seq")) {
            Ok(seq) => {
                self.wanted = seq > self.seq();
                match (roster, self.writes.front_mut()) {
                    (Some(_), _) => self.tried = roster,
                    (None, Some(write)) => write.at = Some(seq),
                    (None, None) => {}
                }
                return;
            }
            Err(no) => no,
        };
        let seq = self.seq();
        let Some(write) = self.writes.front_mut() else { return };
        match &no.why {
            Why::Moved if write.tries < TRIES => {
                write.tries += 1;
                if write.tries > 1 {
                    // Others write at the same moment: each waits a while of its own, so that they don't meet again.
                    let longest = 40 * i64::from(write.tries);
                    self.rests_until = with.now + i64::from(u16::from_be_bytes(random::<2>())) % longest;
                }
                if no.seq.is_some_and(|it| it < seq) {
                    self.start_over();
                    self.out.push(Do::Changed);
                }
                self.wanted = true;
            }
            Why::NoRoom | Why::NoFile if !write.reopened => {
                write.reopened = true;
                self.told = None;
                self.wanted = true;
            }
            // A roster that the relay won't have is left out until there is a newer one.
            Why::Moved | Why::NoRoom | Why::NoFile => self.not_written(no),
            _ if roster.is_some() && !no.passes() => self.tried = roster,
            _ => self.not_written(no),
        }
    }
}

/// What the device of someone who signs rosters tells the relay of the one it holds: its revision, the hash of its signed
/// words, who its admins are and, from an admin, the owner's word that they are one. Not the roster itself: who the others
/// are is no matter of the relay's.
fn statement(roster: &Roster, me: &str) -> Option<Json> {
    if !roster.can_manage(me) {
        return None;
    }
    let mut admins: Vec<_> = roster.assigned.iter().filter(|it| it.1 == ADMIN).map(|it| &**it.0).collect();
    admins.sort_unstable();
    let mut out = Map::default();
    out.set("v", roster.version);
    out.set("h", hex(&sha256(&roster.words_to_sign())));
    out.set("ad", admins);
    put(&mut out, "g", roster.grants.get(me).filter(|_| !roster.is_owner(me)).map(|it| &**it));
    Some(out.into())
}

/// What a space is told that the others in it are told as its log grows, and what they read it back as.
pub fn told(seq: i64) -> Json {
    json!({"t": "files", "seq": seq})
}

pub fn read_told(said: &Json) -> Option<i64> {
    (said.get("t")?.str()? == "files").then(|| said.get("seq").and_then(Json::int).unwrap_or(i64::MAX))
}
