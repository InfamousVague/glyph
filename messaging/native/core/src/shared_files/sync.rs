//! A folder on a computer kept the same as My files, or as a space's files. A pass goes by three lists: what is here, what
//! is there, and the record of what was the same on both sides when they were last in step. These are people's own
//! folders, so it is careful:
//!
//! - A removal is followed only for a file that the record has, and where the other side's is still the one recorded. What
//!   goes from here goes into a hidden folder in it, never away. Many gone at once, as when a disk was taken out, wait for
//!   the person to say.
//! - A file here is written over only where what is in it is what was recorded. Anything else keeps both.
//! - What is recorded is on the disk before the next step is taken.
//!
//! Whoever runs this reads and writes the folder, never through a link, and what comes down under a name of its own that
//! begins with [`PART`] until it is whole and checked.
use super::list::DEEPEST;
use crate::crypto::random;
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::spaces::file::{clean_folder, clean_name};
use crate::spaces::{put, said};
use crate::text::units;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

/// The hidden folder that what was removed goes into, and what the names of files on their way begin with.
pub const BIN: &str = ".ghost-deleted";
pub const PART: &str = ".ghost-sync-";
/// How many files one pass moves, and how many it looks at.
pub(super) const MOVES_MOST: usize = 2_000;
pub const LOOKS_MOST: usize = 20_000;
/// More gone at once than this waits for the person, and so does more than half of all, past three.
pub(super) const GONE_MOST: usize = 20;
/// One changed more recently than this is taken to be still being written.
pub const QUIET: i64 = 5_000;
/// How often a folder is gone through, and how long after its files changed elsewhere it is.
pub(super) const EVERY: i64 = 4 * 60_000;
pub(super) const SETTLE: i64 = 1_000;

/// Whether a file or folder of this name is left out as hidden.
pub fn is_hidden(name: &str) -> bool {
    const NAMES: [&str; 6] = ["desktop.ini", "thumbs.db", "ehthumbs.db", "$recycle.bin", "system volume information", "icon\r"];
    name.starts_with('.') || name.starts_with("~$") || NAMES.contains(&&*name.to_lowercase())
}

/// Whether every system can have this name as it is, and the space keeps it unchanged.
fn is_plain(name: &str) -> bool {
    !name.is_empty() && clean_name(name) == name && units::length(name) <= 200
}

/// Whether a path from the space may be written here: no hidden name in it, none of dots, and no way out of the folder.
pub(super) fn is_safe(path: &str) -> bool {
    path.split('/').count() <= DEEPEST + 1 && path.split('/').all(|it| is_plain(it) && !is_hidden(it))
}

/// Why a file is left out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Left {
    Unreadable,
    Link,
    TooDeep,
    /// It has a name that the space can't keep; and one that this computer can't.
    NameHere,
    NameThere,
    StillWritten,
    /// Another has the same name but for its capitals.
    Capitals,
    TooBig,
    NoRoom,
    /// It is another now than when it was looked at.
    Changed,
    UnderLink,
    InUse,
    NotWhole,
    /// There are too many copies beside it, or too many that were removed.
    TooManyCopies,
    TooManyRemoved,
    NotSent,
    NotBrought,
    NotRemoved,
    /// It is someone else's in the space, so it comes back.
    NotYours,
    /// Only an older copy of it is left there: someone else's, or not to be removed just now.
    OlderNotYours,
    OlderNotRemoved,
}

/// What is found at a place in the folder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Found {
    Folder,
    File(Stamp),
    Link,
}

/// What to do with something found `deep` folders down: whether it counts, and otherwise why not; nothing is said of what
/// is hidden. A folder that counts is gone into.
pub fn counts(name: &str, found: Found, deep: usize, now: i64) -> Result<(), Option<Left>> {
    counts_before(name, found, deep, now.saturating_sub(QUIET))
}

pub(super) fn counts_before(name: &str, found: Found, deep: usize, latest: i64) -> Result<(), Option<Left>> {
    match found {
        _ if is_hidden(name) => Err(None),
        Found::Link => Err(Some(Left::Link)),
        Found::Folder if deep >= DEEPEST => Err(Some(Left::TooDeep)),
        Found::Folder if !is_plain(name) || units::length(name) > 80 => Err(Some(Left::NameHere)),
        Found::File(_) if !is_plain(name) => Err(Some(Left::NameHere)),
        Found::File(it) if it.modified > latest => Err(Some(Left::StillWritten)),
        _ => Ok(()),
    }
}

/// Why a folder can't be kept the same as a space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Never {
    WholeDisk,
    Home,
    /// The app keeps its own files there.
    Own,
    Hidden,
    /// It is in, around or the same as one that is kept the same as another space.
    Taken,
}

fn is_within(inner: &str, outer: &str, folds: bool) -> bool {
    let plain = |it: &str| (if folds { it.to_lowercase() } else { it.into() }).replace('\\', "/");
    let (inner, outer) = (plain(inner), plain(outer));
    inner == outer || inner.starts_with(&format!("{}/", outer.trim_end_matches('/')))
}

pub(super) fn overlaps(a: &str, b: &str, folds: bool) -> bool {
    is_within(a, b, folds) || is_within(b, a, folds)
}

/// Whether the folder at `path` may be, where `folds` says that this system's names are the same in capitals. The paths are
/// whole, with links worked out.
pub fn why_not(path: &str, home: Option<&str>, own: &[&str], others: &[&str], folds: bool) -> Option<Never> {
    let meets = |other: &&str| overlaps(path, other, folds);
    match () {
        () if is_disk(&path.replace('\\', "/")) => Some(Never::WholeDisk),
        () if home.is_some_and(|it| is_within(it, path, folds)) => Some(Never::Home),
        () if own.iter().any(meets) => Some(Never::Own),
        () if is_hidden(path.rsplit(['/', '\\']).next().unwrap_or_default()) => Some(Never::Hidden),
        () if others.iter().any(meets) => Some(Never::Taken),
        () => None,
    }
}

/// `/`, `C:/`, `//server/share`, and where a Mac and Linux have their other disks: `/Volumes/Name`, `/media/me/Name`.
fn is_disk(path: &str) -> bool {
    let names: Vec<_> = path.split('/').filter(|it| !it.is_empty()).collect();
    match names[..] {
        [] => true,
        [drive] => {
            drive.len() == 2 && drive.ends_with(':') && drive.as_bytes()[0].is_ascii_alphabetic() || matches!(drive, "Volumes" | "mnt" | "media")
        }
        [_, _] if path.starts_with("//") => true,
        ["Volumes" | "mnt" | "media", _] | ["media", _, _] => true,
        _ => false,
    }
}

/// How large a file here is, and when it was last changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamp {
    pub size: i64,
    pub modified: i64,
}

/// A file in the space, by its path from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct There {
    pub id: String,
    pub path: String,
    pub size: i64,
    /// In small letters.
    pub sha: String,
    pub at: i64,
}

/// What a path was when both sides were last in step.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// The file here, as it was; -1 where there was none.
    pub here: Stamp,
    /// The file there, and what was in both. With no id it was removed, and a copy there that is no newer than `at` is one
    /// left from before.
    pub id: String,
    pub sha: String,
    pub at: i64,
    /// One from there that is written beside it already.
    pub beside: Option<String>,
}

const NOTHING: Stamp = Stamp { size: -1, modified: -1 };

impl Step {
    fn removed(at: i64) -> Self {
        Self { here: NOTHING, id: String::new(), sha: String::new(), at, beside: None }
    }

    /// The outer none is for what no version writes, the inner one for a path that is let go.
    fn read(j: &Json) -> Option<Option<Self>> {
        if j.map().is_none() {
            return Some(None);
        }
        let number = |key| j.get(key).filter(|it| !it.is_null()).map_or(Some(-1), Json::whole);
        let words = |key| j.get(key).filter(|it| !it.is_null()).map(said).unwrap_or_default();
        let beside = j.get("k").filter(|it| !it.is_null()).map_or(Some(None), |it| Some(Some(it.text()?.into())))?;
        let here = Stamp { size: number("z")?, modified: number("m")? };
        Some(Some(Self { here, id: words("id"), sha: words("h"), at: number("a")?, beside }))
    }

    fn write(&self) -> Json {
        let mut out = Map::default();
        out.set("z", self.here.size);
        out.set("m", self.here.modified);
        out.set("id", &*self.id);
        out.set("h", &*self.sha);
        put(&mut out, "k", self.beside.as_deref());
        put(&mut out, "a", (self.at >= 0).then_some(self.at));
        out.into()
    }
}

/// The record of a folder, in two files: the record itself, and while a pass moves files a journal beside it (`.log`), with
/// a line for each time something changed. A journal begins with the mark of the record it goes on from, and beside any
/// other it says nothing: the record has all of it already, or an older version wrote it since.
#[derive(Debug, Default)]
pub struct Record {
    root: String,
    steps: BTreeMap<String, Step>,
    changed: BTreeSet<String>,
    /// None where the next write is the record itself.
    mark: Option<String>,
    /// Whether the journal has a line from this pass.
    begun: bool,
    /// Whether the record is written at the end though nothing changed: there is no good one, or a journal beside it.
    due: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Write {
    /// The record, in place of the one before, and then the journal goes.
    Record(String),
    /// A journal in place of any before it; and at its end.
    Journal(String),
    More(String),
}

impl Record {
    /// What the two files of the folder at `root` hold. Unreadable, it is a folder that was never in step: then nothing is
    /// written over, and what differs is kept twice.
    pub fn read(root: &str, record: Option<&str>, journal: Option<&[u8]>) -> Self {
        let none = Self { root: root.into(), due: true, ..Self::default() };
        record.and_then(|it| Self::kept(root, it, journal)).unwrap_or(none)
    }

    /// The name both files go by, for a space's room.
    pub fn name(room: &str, root: &str) -> String {
        hex(&crate::crypto::sha256(format!("{room}\n{root}").as_bytes()))[..32].into()
    }

    fn kept(root: &str, record: &str, journal: Option<&[u8]>) -> Option<Self> {
        let record = Json::read(record)?;
        let mut steps = BTreeMap::new();
        let mut take = |changed: &Map| {
            for (path, step) in &changed.0 {
                match Step::read(step)? {
                    Some(step) => steps.insert(path.clone(), step),
                    None => steps.remove(path),
                };
            }
            Some(())
        };
        take(record.get("files")?.map()?)?;
        let mark = record.get("n").and_then(Json::text).map(String::from);
        if let Some(journal) = journal {
            let journal = String::from_utf8_lossy(journal);
            // What was cut short has no end of line.
            let mut lines: Vec<_> = journal.split('\n').collect();
            lines.pop();
            if mark.is_some() && lines.first() == mark.as_deref().as_ref() {
                for (i, line) in lines.iter().enumerate().skip(1) {
                    match Json::read(line) {
                        Some(Json::Map(changed)) => take(&changed)?,
                        // The last may be broken where the power went as it was written; no other can be.
                        _ if i + 1 == lines.len() => {}
                        _ => return None,
                    }
                }
            }
        }
        let due = journal.is_some();
        Some(Self { root: root.into(), steps, mark: mark.filter(|_| !due), due, ..Self::default() })
    }

    pub fn get(&self, path: &str) -> Option<&Step> {
        self.steps.get(path)
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.steps.keys().map(|it| &**it)
    }

    pub fn shown(&self) -> Json {
        Map(self.steps.iter().map(|(path, step)| (path.clone(), step.write())).collect()).into()
    }

    /// Whether a journal may go on from it, and whether it is written though nothing changes.
    #[cfg(test)]
    pub fn goes_on(&self) -> (bool, bool) {
        (self.mark.is_some(), self.due)
    }

    fn set(&mut self, path: &str, step: Option<Step>) {
        let is_new = step.is_some();
        let before = match step {
            Some(step) => self.steps.insert(path.into(), step),
            None => self.steps.remove(path),
        };
        if is_new || before.is_some() {
            self.changed.insert(path.into());
        }
    }

    /// What has changed since the last write.
    fn save(&mut self) -> Option<Write> {
        let mark = match &self.mark {
            _ if self.changed.is_empty() => return None,
            None => return Some(self.whole()),
            Some(mark) => mark,
        };
        let mut line = Map::default();
        for path in std::mem::take(&mut self.changed) {
            let step = self.steps.get(&path).map_or(Json::Null, Step::write);
            line.set(&path, step);
        }
        let line = format!("{}\n", Json::from(line));
        let write = if self.begun { Write::More(line) } else { Write::Journal(format!("{mark}\n{line}")) };
        (self.begun, self.due) = (true, true);
        Some(write)
    }

    pub(super) fn whole(&mut self) -> Write {
        let mark = hex(&random::<12>());
        let files = Map(self.steps.iter().map(|(path, step)| (path.clone(), step.write())).collect());
        let record = json!({"v": 1, "root": &*self.root, "n": &*mark, "files": files});
        (self.mark, self.begun, self.due) = (Some(mark), false, false);
        self.changed.clear();
        Write::Record(record.to_string())
    }
}

/// What the person said of the removals that were held: those that may go, however many, and those to keep, which then
/// are as if they had never been in step.
#[derive(Clone, Debug, Default)]
pub struct Said {
    pub allow: HashSet<String>,
    pub keep: HashSet<String>,
}

/// What a pass goes by.
#[derive(Debug, Default)]
pub struct Seen {
    pub here: HashMap<String, Stamp>,
    pub there: Vec<There>,
    /// Those paths, of the ones there and of the record's, that have something here which doesn't count.
    pub blocked: HashSet<String>,
    /// Why something here was left out, for each that was.
    pub left: Vec<Left>,
    /// Whether there was more here than is looked at.
    pub capped: bool,
    /// The largest file that the space takes and the room left in it, in unsealed bytes, where they are known.
    pub largest: Option<i64>,
    pub free: Option<i64>,
}

/// The largest unsealed file there may be, and the room for one, where so many sealed bytes may be: a little is left for
/// what sealing adds.
pub fn unsealed(sealed: i64) -> i64 {
    (sealed - (sealed >> 10) - 4096).max(0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Up,
    Down,
    Replace,
    Both,
    RemoveThere,
    RemoveHere,
}

/// What a pass came to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub up: usize,
    pub down: usize,
    pub both: usize,
    pub removed_there: usize,
    pub removed_here: usize,
    /// Gone from here, and gone from there: too many at once, so nothing is done to them until the person says.
    pub held_here: Vec<String>,
    pub held_there: Vec<String>,
    /// Why files were left out, and how many of each.
    pub left: Vec<(Left, usize)>,
    /// More to move than one pass takes, or more files than one looks at.
    pub capped: bool,
    /// Whether it ended before all was done.
    pub stopped: bool,
}

impl Report {
    fn leave(&mut self, why: Left) {
        match self.left.iter_mut().find(|it| it.0 == why) {
            Some(it) => it.1 += 1,
            None => self.left.push((why, 1)),
        }
    }
}

/// What is to be done with each path, before anything moves. What is new of the record is set in it.
fn plan(seen: &Seen, record: &mut Record, said: &Said, report: &mut Report, hold: usize) -> (Vec<(String, What)>, HashMap<String, There>) {
    said.keep.iter().for_each(|it| record.set(it, None));
    seen.left.iter().for_each(|it| report.leave(*it));
    report.capped = seen.capped;
    // Where a folder couldn't be read its files look gone, so nothing is removed there.
    let unread = seen.left.contains(&Left::Unreadable);
    let (there, stale) = newest(seen, record, report);
    let here_low: HashMap<_, _> = in_order(seen.here.keys()).into_iter().map(|it| (it.to_lowercase(), it)).collect();
    let (mut there_low, mut clash) = (HashMap::new(), HashSet::new());
    for path in in_order(there.keys()) {
        let low = path.to_lowercase();
        if here_low.get(&low).or(there_low.get(&low)).is_some_and(|it| *it != path) {
            clash.insert(path);
            report.leave(Left::Capitals);
        }
        there_low.entry(low).or_insert(path);
    }
    let (mut todo, mut gone_here, mut gone_there) = (Vec::new(), Vec::new(), Vec::new());
    for path in in_order(seen.here.keys().chain(there.keys().filter(|it| !seen.here.contains_key(*it)))) {
        let (here, that, step) = (seen.here.get(path), there.get(path), record.get(path));
        let in_step = step.is_some_and(|it| !it.id.is_empty());
        let changed_here = step.map(|it| &it.here) != here;
        let changed_there = step.map(|it| &it.id) != that.map(|it| &it.id);
        let what = match (here, that) {
            _ if clash.contains(path) => continue,
            (Some(_), None) if there_low.contains_key(&path.to_lowercase()) => continue,
            (None, Some(_)) if seen.blocked.contains(path) => continue,
            (Some(_), None) if in_step && !changed_here => {
                gone_there.push(path.clone());
                continue;
            }
            (Some(_), None) => What::Up,
            (None, Some(_)) if in_step && !changed_there => {
                gone_here.extend((!unread).then(|| path.clone()));
                continue;
            }
            (None, _) => What::Down,
            (Some(_), Some(_)) => match (changed_here, changed_there) {
                (false, false) => continue,
                (true, false) => What::Up,
                (false, true) if step.is_some_and(|it| !it.sha.is_empty()) => What::Replace,
                _ => What::Both,
            },
        };
        todo.push((path.clone(), what));
    }
    let in_step = record.steps.values().filter(|it| !it.id.is_empty()).count();
    for (gone, held, what) in [(gone_here, &mut report.held_here, What::RemoveThere), (gone_there, &mut report.held_there, What::RemoveHere)] {
        let (allowed, asked): (Vec<_>, Vec<_>) = gone.iter().cloned().partition(|it| said.allow.contains(it));
        let too_many = asked.len() > hold || (asked.len() > 3 && asked.len() * 2 > in_step);
        todo.extend(if too_many { &allowed } else { &gone }.iter().map(|it| (it.clone(), what)));
        if too_many {
            *held = asked;
        }
    }
    // One gone from both sides is forgotten, but for one that keeps an older copy there from coming down.
    let is_kept = |it: &str| seen.here.contains_key(it) || there.contains_key(it) || stale.contains(it) || seen.blocked.contains(it);
    let over: Vec<_> = record.paths().filter(|it| !is_kept(it)).map(String::from).collect();
    over.iter().for_each(|it| record.set(it, None));
    (todo, there)
}

/// The newest file there of each path that can be here, and the paths with a copy left from before: one that isn't the one
/// recorded, and is no newer.
fn newest(seen: &Seen, record: &mut Record, report: &mut Report) -> (HashMap<String, There>, HashSet<String>) {
    let (mut newest, mut stale, mut refused) = (HashMap::<String, There>::new(), HashSet::new(), HashSet::new());
    for file in &seen.there {
        let step = record.get(&file.path).cloned();
        // A record kept before the time was learns it here.
        if let Some(step) = step.as_ref().filter(|it| it.id == file.id && !it.id.is_empty() && it.at != file.at) {
            record.set(&file.path, Some(Step { at: file.at, ..step.clone() }));
        }
        if !is_safe(&file.path) {
            if refused.insert(&file.path) {
                report.leave(Left::NameThere);
            }
        } else if step.is_some_and(|it| it.at >= 0 && file.id != it.id && file.at <= it.at) {
            stale.insert(file.path.clone());
        } else if newest.get(&file.path).is_none_or(|it| (file.at, &file.id) > (it.at, &it.id)) {
            newest.insert(file.path.clone(), file.clone());
        }
    }
    (newest, stale)
}

fn in_order<'a>(paths: impl Iterator<Item = &'a String>) -> Vec<&'a String> {
    let mut paths: Vec<_> = paths.collect();
    paths.sort_by(|a, b| units::order(a, b));
    paths
}

/// What is to be done, one at a time and in this order.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Write to the record's files, and to the disk itself; [`Pass::not_kept`] where a journal can't be written.
    Keep(Write),
    /// The SHA-256 of the file here, for [`Pass::hashed`].
    Hash(String),
    /// Put the file here in the space, for [`Pass::sent`].
    Send(String),
    /// Bring a file down, for [`Pass::brought`]: to the first of these paths that nothing is at, or over the one file that
    /// is still exactly as given.
    Bring {
        id: String,
        to: Vec<String>,
        over: Option<Stamp>,
    },
    /// Remove a file from the space, for [`Pass::removed`].
    Remove(String),
    /// Move the file here, where it is still as given, to the first of these paths that nothing is at, for [`Pass::moved`].
    Aside {
        path: String,
        stamp: Stamp,
        to: Vec<String>,
    },
    Over,
}

/// Why something was not done.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Not {
    /// This file is left out, and the rest go on.
    Left(Left),
    /// Something is at every path it might have gone to.
    Taken,
    /// The space can't be reached, or the person stopped it.
    Stop,
}

/// What a file here was as it was sent, or is now that it came.
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub stamp: Stamp,
    pub sha: String,
}

/// What is awaited for the path that is being done.
enum Waits {
    Nothing,
    Hash,
    Sent {
        beside: Option<String>,
        over: Option<There>,
    },
    Brought,
    /// The one from there, beside the one here.
    Beside,
    Removed,
    /// An older copy there, which goes now that the newer is recorded.
    Older,
    Moved,
}

/// One pass over a folder.
pub struct Pass {
    /// What ends the name of a second copy.
    mark: String,
    seen: Seen,
    there: HashMap<String, There>,
    pub record: Record,
    todo: VecDeque<(String, What)>,
    now: (String, What),
    waits: Waits,
    older: Vec<String>,
    count: usize,
    most: usize,
    is_over: bool,
    pub report: Report,
    out: Vec<Do>,
}

impl Pass {
    /// `name` is what the space is called in the name of a second copy.
    pub fn new(name: &str, seen: Seen, record: Record, said: &Said) -> Self {
        Self::limited(name, seen, record, said, MOVES_MOST, GONE_MOST)
    }

    pub(super) fn limited(name: &str, seen: Seen, mut record: Record, said: &Said, most: usize, hold: usize) -> Self {
        let mut report = Report::default();
        let (todo, there) = plan(&seen, &mut record, said, &mut report, hold);
        let name = if is_plain(name) && units::length(name) <= 40 { name } else { "the space" };
        Self {
            mark: format!(" (from {name}"),
            seen,
            there,
            record,
            todo: todo.into(),
            now: (String::new(), What::Up),
            waits: Waits::Nothing,
            older: Vec::new(),
            count: 0,
            most,
            is_over: false,
            report,
            out: Vec::new(),
        }
    }

    pub fn todo(&mut self) -> Vec<Do> {
        while !self.is_over && matches!(self.waits, Waits::Nothing) {
            self.next();
        }
        std::mem::take(&mut self.out)
    }

    /// How many are still to be done.
    pub fn left(&self) -> usize {
        self.todo.len() + usize::from(!matches!(self.waits, Waits::Nothing))
    }

    /// A journal that can't be written: the record is instead.
    pub fn not_kept(&mut self) {
        let whole = self.record.whole();
        self.out.insert(0, Do::Keep(whole));
    }

    fn save(&mut self) {
        self.out.extend(self.record.save().map(Do::Keep));
    }

    /// Ends it, wherever it is: the next pass goes on from the record and its journal.
    pub fn stop(&mut self) {
        self.save();
        self.todo.clear();
        (self.waits, self.is_over, self.report.stopped) = (Waits::Nothing, true, true);
        self.out.retain(|it| matches!(it, Do::Keep(_)));
        self.out.push(Do::Over);
    }

    fn step(&self) -> Option<&Step> {
        self.record.get(&self.now.0)
    }

    fn here(&self) -> Stamp {
        self.seen.here.get(&self.now.0).copied().unwrap_or(NOTHING)
    }

    fn that(&self) -> Option<&There> {
        self.there.get(&self.now.0)
    }

    /// Whether what is there is what is recorded.
    fn is_same_there(&self) -> bool {
        self.that().is_some_and(|it| self.step().is_some_and(|step| step.id == it.id))
    }

    /// Nothing more is awaited for this path.
    fn done(&mut self) {
        self.waits = Waits::Nothing;
    }

    /// Begins with the next one, or ends the pass.
    fn next(&mut self) {
        self.save();
        if let Some(id) = self.older.pop() {
            self.waits = Waits::Older;
            return self.out.push(Do::Remove(id));
        }
        self.report.capped |= self.count >= self.most && !self.todo.is_empty();
        let Some(next) = self.todo.pop_front().filter(|_| self.count < self.most) else {
            if self.record.due {
                let whole = self.record.whole();
                self.out.push(Do::Keep(whole));
            }
            self.is_over = true;
            return self.out.push(Do::Over);
        };
        self.now = next;
        let (path, size) = (self.now.0.clone(), self.here().size);
        let sha_there = self.that().filter(|it| it.size == size && !it.sha.is_empty());
        let sha_kept = self.step().is_some_and(|it| !it.sha.is_empty());
        let hash = match self.now.1 {
            // Its time changed, but perhaps not what is in it.
            What::Up => self.is_same_there() && sha_kept && self.step().is_some_and(|it| it.here.size == size),
            What::Replace => true,
            What::Both => sha_there.is_some(),
            What::RemoveHere => sha_kept,
            What::Down | What::RemoveThere => false,
        };
        match self.now.1 {
            _ if hash => {
                self.waits = Waits::Hash;
                self.out.push(Do::Hash(path));
            }
            What::Up => self.send_over(),
            What::RemoveHere => self.send(None, None),
            What::Both | What::Replace => self.keep_both(),
            What::Down => self.bring(vec![path], None),
            What::RemoveThere => {
                self.waits = Waits::Removed;
                self.out.push(Do::Remove(self.that().map(|it| it.id.clone()).unwrap_or_default()));
            }
        }
    }

    fn not(&mut self, why: Not) {
        match why {
            Not::Stop => return self.stop(),
            Not::Left(why) => self.report.leave(why),
            Not::Taken => self.report.leave(match self.waits {
                Waits::Beside => Left::TooManyCopies,
                Waits::Moved => Left::TooManyRemoved,
                _ => Left::Changed,
            }),
        }
        self.done();
    }

    /// The file's hash in hex; none where it can't be read.
    pub fn hashed(&mut self, sha: Option<&str>) {
        if !matches!(self.waits, Waits::Hash) {
            return;
        }
        let Some(sha) = sha else { return self.not(Not::Left(Left::Unreadable)) };
        let (path, stamp) = (self.now.0.clone(), self.here());
        let is_recorded = self.step().is_some_and(|it| it.sha == sha);
        let same_there = self.that().filter(|it| it.size == stamp.size && it.sha == sha).cloned();
        match (self.now.1, self.step().cloned(), same_there) {
            (What::Up, Some(step), _) if is_recorded => {
                self.record.set(&path, Some(Step { here: stamp, ..step }));
                self.done();
            }
            (What::Up, ..) => self.send_over(),
            (What::Replace, ..) if is_recorded => self.bring(vec![path], Some(stamp)),
            (What::Replace | What::Both, _, Some(that)) => {
                self.record.set(&path, Some(Step { here: stamp, id: that.id, sha: that.sha, at: that.at, beside: None }));
                self.done();
            }
            (What::RemoveHere, ..) if is_recorded => {
                self.waits = Waits::Moved;
                self.out.push(Do::Aside { to: aside(&path), path, stamp });
            }
            (What::RemoveHere, ..) => self.send(None, None),
            _ => self.keep_both(),
        }
    }

    /// Sends the file here, over the one there where that is the one recorded.
    fn send_over(&mut self) {
        let over = self.that().filter(|_| self.is_same_there()).cloned();
        self.send(None, over);
    }

    fn send(&mut self, beside: Option<String>, over: Option<There>) {
        let (path, size) = (self.now.0.clone(), self.here().size);
        let folder = path.rsplit_once('/').map(|it| it.0);
        match () {
            () if self.seen.largest.is_some_and(|it| size > it) => self.not(Not::Left(Left::TooBig)),
            () if self.seen.free.is_some_and(|it| size > it) => self.not(Not::Left(Left::NoRoom)),
            () if folder.is_some_and(|it| clean_folder(it).as_deref() != Some(it)) => self.not(Not::Left(Left::NameHere)),
            () => {
                self.waits = Waits::Sent { beside, over };
                self.out.push(Do::Send(path));
            }
        }
    }

    fn bring(&mut self, to: Vec<String>, over: Option<Stamp>) {
        self.waits = Waits::Brought;
        self.out.push(Do::Bring { id: self.that().map(|it| it.id.clone()).unwrap_or_default(), to, over });
    }

    /// Both changed, or were never in step. The one from there is put beside the one here, once, and the one here goes up as
    /// the newest.
    fn keep_both(&mut self) {
        let Some(that) = self.that().cloned() else { return self.done() };
        if self.step().is_some_and(|it| it.beside.as_ref() == Some(&that.id)) {
            return self.send_both();
        }
        let (stem, end) = parts(&self.now.0);
        let names = (1..=50).map(|n| format!("{stem}{}{}{end}", self.mark, if n == 1 { ")".into() } else { format!(" {n})") }));
        let names = names.filter(|it| is_plain(it.rsplit('/').next().unwrap_or_default())).collect();
        self.waits = Waits::Beside;
        self.out.push(Do::Bring { id: that.id, to: names, over: None });
    }

    fn send_both(&mut self) {
        let that = self.that().cloned();
        let in_step = self.step().is_some_and(|it| !it.id.is_empty());
        self.send(that.as_ref().map(|it| it.id.clone()), that.filter(|_| in_step));
    }

    /// The file is in the space, by the name its list has for it where that can be told, or why it isn't. `made` is what was
    /// sent; none where the file is another now.
    pub fn sent(&mut self, done: Result<(Option<There>, Option<Made>), Not>) {
        let Waits::Sent { beside, over } = &mut self.waits else { return };
        let (beside, over) = (beside.take(), over.take());
        let here = self.here();
        let (found, made) = match done {
            Err(no) => return self.not(no),
            Ok((found, Some(made))) if made.stamp == here => (found, made),
            Ok(_) => return self.not(Not::Left(Left::Changed)),
        };
        self.seen.free = self.seen.free.map(|it| it - here.size);
        let before = self.step().map(|it| it.id.clone()).unwrap_or_default();
        let (id, at) = found.map_or((String::new(), -1), |it| (it.id, it.at));
        // What it takes the place of goes, once the newer is known to be there and is recorded.
        let over = over.map(|it| it.id).unwrap_or_default();
        self.older = [&before, &over].iter().filter(|it| self.now.1 != What::RemoveHere && self.is_older(it, &id)).map(|it| it.to_string()).collect();
        self.older.dedup();
        self.record.set(&self.now.0, Some(Step { here, id, sha: made.sha, at, beside }));
        self.report.up += 1;
        self.count += 1;
        self.done();
    }

    /// Whether `id` is a copy of this path that is still there, now that `new` is.
    fn is_older(&self, id: &str, new: &str) -> bool {
        !new.is_empty() && id != new && self.seen.there.iter().any(|it| it.id == id && it.path == self.now.0)
    }

    /// The file came down and is what it was said to be, or why not.
    pub fn brought(&mut self, done: Result<Made, Not>) {
        let is_beside = matches!(self.waits, Waits::Beside);
        if !is_beside && !matches!(self.waits, Waits::Brought) {
            return;
        }
        let (made, that) = match (done, self.that().cloned()) {
            (Ok(made), Some(that)) => (made, that),
            (Err(no), _) => return self.not(no),
            (_, None) => return self.done(),
        };
        let path = self.now.0.clone();
        self.report.down += 1;
        if is_beside {
            self.report.both += 1;
            let step = self.step().cloned().unwrap_or(Step::removed(-1));
            self.record.set(&path, Some(Step { beside: Some(that.id), ..step }));
            self.save();
            return self.send_both();
        }
        let before = self.step().map(|it| it.id.clone()).filter(|it| self.is_older(it, &that.id));
        self.older.extend(before);
        self.record.set(&path, Some(Step { here: made.stamp, id: that.id, sha: made.sha, at: that.at, beside: None }));
        self.count += 1;
        self.done();
    }

    /// Whether a file is gone from the space, or was already; not where this person may not remove it.
    pub fn removed(&mut self, done: Result<bool, Not>) {
        match (&self.waits, done) {
            (Waits::Older, Ok(true)) => self.done(),
            (Waits::Older, Ok(false)) => self.not(Not::Left(Left::OlderNotYours)),
            // The newer is there: a relay out of reach for the older alone ends nothing.
            (Waits::Older, Err(Not::Left(why))) => self.not(Not::Left(why)),
            (Waits::Older, Err(_)) => self.not(Not::Left(Left::OlderNotRemoved)),
            (Waits::Removed, Err(no)) => self.not(no),
            (Waits::Removed, Ok(is_gone)) => {
                let at = self.that().map_or(-1, |it| it.at).max(self.step().map_or(-1, |it| it.at));
                self.record.set(&self.now.0, is_gone.then(|| Step::removed(at)));
                self.count += 1;
                if is_gone {
                    self.report.removed_there += 1;
                    self.done();
                } else {
                    self.not(Not::Left(Left::NotYours));
                }
            }
            _ => {}
        }
    }

    /// Whether the file here was moved aside.
    pub fn moved(&mut self, done: Result<(), Not>) {
        match (&self.waits, done) {
            (Waits::Moved, Ok(())) => {
                let at = self.step().map_or(-1, |it| it.at);
                self.record.set(&self.now.0, Some(Step::removed(at)));
                self.report.removed_here += 1;
                self.count += 1;
                self.done();
            }
            (Waits::Moved, Err(no)) => self.not(no),
            _ => {}
        }
    }
}

/// A path without its ending, and that.
fn parts(path: &str) -> (&str, &str) {
    let name = path.rfind('/').map_or(0, |it| it + 1);
    match path[name..].rfind('.') {
        Some(dot) if dot > 0 => path.split_at(name + dot),
        _ => (path, ""),
    }
}

/// Where a file that was removed may go.
fn aside(path: &str) -> Vec<String> {
    let (stem, end) = parts(path);
    (1..=100).map(|n| format!("{BIN}/{stem}{}{end}", if n == 1 { String::new() } else { format!(" ({n})") })).collect()
}

/// When a chosen folder is gone through, and what waits for the person. One pass runs at a time.
#[derive(Debug, Default)]
pub struct Folder {
    /// Those held in the last pass.
    pub held_here: Vec<String>,
    pub held_there: Vec<String>,
    said: Said,
    next: i64,
    running: bool,
    /// Whether something changed while a pass ran, which may have looked before that.
    again: bool,
}

impl Folder {
    pub fn wake(&self) -> Option<i64> {
        (!self.running).then_some(self.next)
    }

    /// Its files changed elsewhere: soon, so that several changes close together are one pass.
    pub fn changed(&mut self, now: i64) {
        (self.again, self.next) = (self.running, self.next.min(now + SETTLE));
    }

    /// Whether a pass begins now, and what the person said for it. It is for that pass alone.
    pub fn begin(&mut self, now: i64) -> Option<Said> {
        if self.running || now < self.next {
            return None;
        }
        self.running = true;
        Some(self.said.clone())
    }

    /// A pass that began with `said` is over; none for one that couldn't begin at all.
    pub fn over(&mut self, said: &Said, report: Option<&Report>, now: i64) {
        self.running = false;
        self.next = now + if std::mem::take(&mut self.again) { SETTLE } else { EVERY };
        self.said.allow.retain(|it| !said.allow.contains(it));
        self.said.keep.retain(|it| !said.keep.contains(it));
        if let Some(report) = report.filter(|it| !it.stopped) {
            (self.held_here, self.held_there) = (report.held_here.clone(), report.held_there.clone());
        }
    }

    /// The person's answer to all that is held: they may go, or are to be kept.
    pub fn answer(&mut self, may_go: bool, now: i64) {
        let held = self.held_here.drain(..).chain(self.held_there.drain(..));
        if may_go {
            self.said.allow.extend(held)
        } else {
            self.said.keep.extend(held)
        }
        (self.again, self.next) = (self.running, now);
    }
}

/// Whose turn it is to write to the relay, which takes six hundred writes a minute from one key and refuses the rest. A few
/// go as quickly as it answers, and then each waits its turn.
#[derive(Debug, Default)]
pub struct Turns(i64);

impl Turns {
    const EACH: i64 = 110;
    const AHEAD: i64 = 4_000;

    /// Counts so many writes more, and says how long to wait before they are made.
    pub fn take(&mut self, writes: i64, now: i64) -> i64 {
        self.count(writes, now, 1).max(0)
    }

    fn count(&mut self, writes: i64, now: i64, units: i64) -> i64 {
        self.0 = self.0.max(now).saturating_add(Self::EACH * units * writes);
        self.0.saturating_sub(now).saturating_sub(Self::AHEAD * units)
    }

    /// The host's monotonic clock is in microseconds. Deletion uses spare room
    /// only. Uploads reserve three writes together before the transfer starts.
    pub(super) fn pause(&mut self, deleting: bool, now: i64) -> i64 {
        if deleting {
            if self.count(0, now, 1000) < 0 {
                self.count(1, now, 1000);
            }
            0
        } else {
            self.count(3, now, 1000).max(0)
        }
    }
}

#[cfg(test)]
#[test]
fn a_write_reservation_retains_the_devices_microsecond_precision() {
    let rows = Json::read(include_str!("../../vectors/file_adapters_v1.json")).unwrap();
    for row in rows.get("wait").unwrap().list().unwrap() {
        let number = |key| row.get(key).unwrap().int().unwrap();
        let mut counter = Turns(number("turn"));
        assert_eq!(counter.count(number("writes"), number("now"), 1000), number("wait"));
    }
}
