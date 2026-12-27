//! The list of all of a person's chats, whatever they came by: texts and friends, other apps' chats, and spaces.
//!
//! Whoever has some of them hands over a [`Row`] for each, and again when it changes. The [`List`] keeps them in order, and
//! cuts what is drawn of a [`Tab`] out of it. What was read under the hand stays where it is for a while ([`hold`]); a chat
//! is in the section that its words or the person put it in ([`sections`]); and those of one person are one row
//! ([`people`]).
pub(crate) mod display;
mod engine;
mod pages;
pub(crate) mod screens;
pub(crate) mod timeline;
pub use engine::{CALLS, Lists};
mod hold;
pub mod people;
#[cfg(test)]
mod recorded;
pub(crate) mod sections;
#[cfg(test)]
mod tests;

use crate::text::{fold, units};
use hold::Hold;
use memchr::memmem::Finder;
use people::Links;
pub use sections::Section;
use sections::Sections;
use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A chat, as whoever has it hands it over.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// Its name here: `t:` and the number of a conversation of texts or with a friend, `n:`, the network and the id of
    /// another app's chat, or `s:` and a space's room.
    pub key: String,
    /// What it is linked to the person's other chats by ([`Links`]). Empty for a group, a space, and what else is no one's.
    pub address: String,
    pub title: String,
    /// What else it is found by: what the people in it are called, and their numbers.
    pub names: Vec<String>,
    pub numbers: Vec<String>,
    /// The last words, without who said them.
    pub said: String,
    /// Whether they are the person's own.
    pub mine: bool,
    /// They could not be sent.
    pub failed: bool,
    pub draft: String,
    /// When the newest message was written.
    pub at: i64,
    /// Someone is in its call: it stands as the newest there is.
    pub live: bool,
    pub unread: u32,
    pub picture: Option<String>,
    pub pinned: bool,
    pub muted: bool,
    pub archived: bool,
    /// Archived only on this device. The network still lists it among its own chats.
    pub local_archive: bool,
    /// The person blocked whom it is with.
    pub blocked: bool,
    /// It is out of the list until then, and from then on at its top until it is opened, when this is none again.
    pub snoozed: Option<i64>,
    /// Kept back until its sender has answered the Human check: in no tab, and not counted, unless it was put in the Archive.
    pub held: bool,
    /// A channel of a workspace, which has a place of its own: here it is found, and is in its network's tab.
    pub workspace: bool,
    /// The sections whose own rules take it.
    pub tags: Vec<String>,
    /// It looks like a scam, or its network says it is one; and the person said that it is no spam.
    pub scam: bool,
    pub trusted: bool,
    /// Whether another developer's plugin may act on it. Not where there is a sign-in code in it, or on someone they know.
    pub packs: bool,
    /// One of the phone's own, which are read from it in lots (in phone pages).
    pub phone: bool,
}

/// What the list can show.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    #[default]
    Messages,
    /// A section, by its id.
    Section(String),
    /// All that the filter hides.
    Hidden,
    /// The chats no section has.
    Others,
    /// Another app's own, by its id.
    Network(String),
    Archive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Count {
    pub chats: u32,
    /// How many of them have something unread.
    pub unread: u32,
}

/// Some of a tab's rows.
#[derive(Debug, PartialEq)]
pub struct Window<'a> {
    /// How many there are.
    pub total: usize,
    /// Where the pinned ones begin and end, in Messages and the Archive.
    pub pinned: (usize, usize),
    pub rows: Vec<Shown<'a>>,
}

#[derive(Debug, PartialEq)]
pub struct Shown<'a> {
    /// Another number whenever something of it changed that is drawn. No other row has had it.
    pub rev: u32,
    pub row: &'a Row,
    pub section: Option<&'a str>,
    /// For a person: the keys of their chats, in the order they were linked.
    pub chats: &'a [String],
}

/// The most that is kept of each text of a row, by its UTF-16 units.
const LONGEST: usize = 2000;

#[derive(Default)]
struct Line {
    row: Row,
    rev: u32,
    chats: Vec<String>,
    /// What it is found by, folded, and the digits of its numbers.
    words: String,
    digits: String,
    section: Option<String>,
    /// Other tabs it is shown in besides.
    besides: Vec<String>,
    /// It is drawn in a person's row, and not by itself.
    folded: bool,
    /// Brought up for what is unread in it.
    up: bool,
    asleep: bool,
    /// The reading of the phone's texts that it was in last.
    read: u32,
}

/// What a row's place goes by: those back from a snooze, then the pinned, in each what is up before what is not, and the
/// newest first. Two of one moment stand by their keys.
#[derive(Clone, PartialEq, Eq)]
struct Place {
    back: bool,
    pinned: bool,
    up: bool,
    at: i64,
    key: String,
}

impl Place {
    fn order(&self, other: &Self, pins: bool) -> Ordering {
        let parts = |it: &Self| Reverse((it.back, pins && it.pinned, it.up, it.at));
        parts(self).cmp(&parts(other)).then_with(|| units::order(&self.key, &other.key))
    }
}
impl Ord for Place {
    fn cmp(&self, other: &Self) -> Ordering {
        self.order(other, true)
    }
}
impl PartialOrd for Place {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// What was typed to be found.
struct Asked {
    words: Finder<'static>,
    /// Three digits or more are looked for in the numbers too.
    digits: Option<Finder<'static>>,
}

impl Asked {
    /// None where nothing is looked for.
    fn new(find: &str) -> Option<Self> {
        let words: String = fold(units::trim(find)).collect();
        let digits = digits(&words);
        let finder = |it: &str| Finder::new(it).into_owned();
        (!words.is_empty()).then(|| Self { words: finder(&words), digits: (digits.len() >= 3).then(|| finder(&digits)) })
    }

    fn finds(&self, line: &Line) -> bool {
        let is_in = |it: &Finder, text: &str| it.find(text.as_bytes()).is_some();
        is_in(&self.words, &line.words) || self.digits.as_ref().is_some_and(|it| is_in(it, &line.digits))
    }
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

impl Row {
    fn is_space(&self) -> bool {
        self.key.starts_with("s:")
    }
    fn is_kept_back(&self) -> bool {
        self.held && !self.archived
    }
    /// The app it is from, for a chat of another.
    fn network(&self) -> Option<&str> {
        self.key.strip_prefix("n:")?.split_once(':').map(|(network, _)| network)
    }
}

#[derive(Default)]
pub struct List {
    lines: BTreeMap<Place, Line>,
    places: HashMap<String, Place>,
    /// The chats that may be linked, by their addresses.
    addresses: HashMap<String, String>,
    links: Links,
    sections: Sections,
    counts: HashMap<Tab, Count>,
    hold: Hold,
    /// The tab being looked at, and whether something is being looked for in it.
    look: (Tab, bool),
    /// The chat that is open beside the list.
    open: Option<String>,
    /// Those out of the list, by when they come back.
    asleep: BTreeSet<(i64, String)>,
    /// The number of the last reading of the phone's texts, and whether one ever went through.
    reading: u32,
    #[cfg(test)]
    whole: bool,
    floor: Option<i64>,
    rev: u32,
}

/// What is handed over.
impl List {
    /// A chat as it is now. False where nothing in it is new.
    pub fn put(&mut self, row: Row, now: i64) -> bool {
        self.tick(now);
        self.take_in(row, vec![], now)
    }

    /// A chat that is no longer there.
    pub fn remove(&mut self, key: &str, now: i64) {
        self.tick(now);
        self.leave(key, now);
    }

    /// The phone's texts begin to be read from it, the newest first and the archived ones too.
    #[cfg(test)]
    pub fn read_begin(&mut self) {
        self.reading += 1;
    }

    /// Some of them, and how far back every one was read by now. Until all were once, a chat older than that waits, or it
    /// would stand where the texts still to come go. One that changed since the reading began, and is newer, stays.
    #[cfg(test)]
    pub fn read_lot(&mut self, rows: Vec<Row>, floor: i64, now: i64) {
        self.tick(now);
        self.next_rev();
        self.floor = (!self.whole).then_some(floor);
        for row in rows {
            let is_older = self.line(&row.key).is_some_and(|it| it.read == self.reading && it.row.at > row.at);
            if !is_older {
                self.take_in(row, vec![], now);
            }
        }
    }

    /// The reading ended. Where it went through, a text it did not have is gone.
    #[cfg(test)]
    pub fn read_end(&mut self, whole: bool, now: i64) {
        self.tick(now);
        self.next_rev();
        self.floor = None;
        if whole {
            self.whole = true;
            let gone = self.lines.values().filter(|it| it.row.phone && it.read != self.reading);
            let gone: Vec<_> = gone.map(|it| it.row.key.clone()).collect();
            gone.iter().for_each(|key| self.leave(key, now));
        }
    }

    /// The sections of the plugins that are on, in the order they are asked; whether Messages shows the chats that none has;
    /// and where the person filed chats by hand, as it is kept.
    pub fn set_sections(&mut self, sections: Vec<Section>, others: bool, filed: &str, now: i64) {
        self.tick(now);
        self.sections = Sections::new(sections, others, filed);
        self.file_all(now);
    }

    /// Files a chat in a section by hand, or in Messages. The text that all filings are then kept as; none for what can't be
    /// filed.
    #[cfg(test)]
    pub fn file(&mut self, key: &str, section: Option<&str>, now: i64) -> Option<String> {
        self.tick(now);
        let row = &self.lines.get(self.places.get(key)?)?.row;
        let filed = self.sections.file(row, section)?;
        self.file_all(now);
        Some(filed)
    }

    /// The chats filed by hand, by their numbers, and whether the list hides them there.
    #[cfg(test)]
    pub fn hushed(&self) -> Vec<(i64, bool)> {
        self.sections.hushed()
    }
}

/// The person's chats that are one.
impl List {
    /// The links as they are kept.
    pub fn read_links(&mut self, text: &str, now: i64) {
        self.relink(now, |it, _| it.read(text));
    }

    #[cfg(test)]
    pub fn links(&self) -> &Links {
        &self.links
    }

    #[cfg(test)]
    pub fn link(&mut self, one: &str, other: &str, now: i64) -> String {
        self.relink(now, |it, at| it.link(one, other, at))
    }
    #[cfg(test)]
    pub fn unlink(&mut self, address: &str, now: i64) {
        self.relink(now, |it, at| it.unlink(address, at));
    }

    /// The person's next messages go to this chat of theirs. False where they do already, and nothing is to be kept.
    #[cfg(test)]
    pub fn choose(&mut self, person: &str, address: &str, now: i64) -> bool {
        let is_new = self.target(person) != Some(address);
        if is_new {
            self.links.choose(person, address, now.saturating_mul(1000));
        }
        is_new
    }

    /// The address of the chat a person's next message goes to.
    #[cfg(test)]
    pub fn target(&self, person: &str) -> Option<&str> {
        let chats: Vec<_> = self.here(person).filter_map(|key| Some(&self.line(key)?.row)).collect();
        people::target(self.links.chosen(person), &chats)
    }

    /// The keys of a person's chats that are here.
    fn here(&self, person: &str) -> impl Iterator<Item = &String> {
        let keys = self.links.chats_of(person).iter().filter_map(|it| self.addresses.get(it));
        keys.filter(|key| self.line(key).is_some_and(|it| !it.row.is_kept_back()))
    }

    fn relink<T>(&mut self, now: i64, change: impl FnOnce(&mut Links, i64) -> T) -> T {
        self.tick(now);
        let before = self.links.clone();
        let made = change(&mut self.links, now.saturating_mul(1000));
        for person in before.people() {
            for address in before.chats_of(person) {
                if self.links.person_of(address).is_none() {
                    self.fold(&self.addresses.get(address).cloned().unwrap_or_default(), false, now);
                }
            }
            self.gather(person, now);
        }
        let people: Vec<_> = self.links.people().cloned().collect();
        people.iter().for_each(|it| self.gather(it, now));
        made
    }

    fn fold(&mut self, key: &str, folded: bool, now: i64) {
        if self.line(key).is_some_and(|it| it.folded != folded) {
            self.change(key, now, |it| it.folded = folded);
        }
    }

    /// Makes a person's row anew.
    fn gather(&mut self, person: &str, now: i64) {
        let chats: Vec<_> = self.here(person).cloned().collect();
        let rows: Vec<_> = chats.iter().filter_map(|key| Some(&self.line(key)?.row)).collect();
        let row = people::row_of(person, &rows);
        chats.iter().for_each(|key| self.fold(key, row.is_some(), now));
        match row {
            Some(row) => _ = self.take_in(row, chats, now),
            None => self.leave(&people::key_of(person), now),
        }
    }

    fn gather_of(&mut self, address: &str, now: i64) {
        if let Some(person) = self.links.person_of(address).map(str::to_owned) {
            self.gather(&person, now);
        }
    }
}

/// How the list is looked at.
impl List {
    /// The tab the person looks at, and whether they look for something in it. Where either is another than before, what
    /// was held goes to its place.
    pub fn look(&mut self, tab: Tab, finding: bool, now: i64) {
        self.tick(now);
        if self.look != (tab.clone(), finding) {
            self.look = (tab, finding);
            self.settle(now);
        }
    }

    /// Whether the list is in front of the person. Until it is said that it is, it isn't.
    pub fn watch(&mut self, watched: bool, now: i64) {
        self.tick(now);
        self.hold.watched = watched;
        if !watched {
            self.settle(now);
        }
        self.open_changed(self.open.clone(), now);
    }

    /// The chat that is open beside the list. While the list is in front its messages are read as they come.
    pub fn open(&mut self, key: Option<&str>, now: i64) {
        self.tick(now);
        let before = std::mem::replace(&mut self.open, key.map(Into::into));
        if self.hold.watched {
            self.open_changed(before.into_iter().chain(self.open.clone()), now);
        }
    }

    /// The host highlights the open row. Its place here can change only
    /// where being open affects whether it stands among the unread.
    fn open_changed(&mut self, keys: impl IntoIterator<Item = String>, now: i64) {
        for key in keys {
            if self.line(&key).is_some_and(|line| line.row.unread > 0 && !line.row.muted) {
                self.change(&key, now, |_| ());
            }
        }
    }

    /// A row was pressed, or marked as read here: once it comes back read it stays where it is.
    pub fn press(&mut self, key: &str, now: i64) {
        self.tick(now);
        self.hold.press(key, now);
    }

    pub fn touch(&mut self, now: i64) {
        self.tick(now);
        self.hold.touch(now);
    }

    /// A finger came down on the list, or went up.
    pub fn finger(&mut self, down: bool, now: i64) {
        self.tick(now);
        self.hold.finger(down, now);
    }

    /// Puts all in its place, as when the list is pulled down to be read again.
    pub fn settle(&mut self, now: i64) {
        let held = self.hold.settle();
        self.stand_again(held, now);
    }

    /// What the time alone changes. To be called at [`Self::wake`].
    pub fn tick(&mut self, now: i64) {
        let held = self.hold.let_go(now);
        self.stand_again(held, now);
        while let Some((_, key)) = self.asleep.first().filter(|(until, _)| *until <= now).cloned() {
            self.change(&key, now, |_| ());
        }
    }

    pub fn wake(&self) -> Option<i64> {
        self.hold.ends().into_iter().chain(self.asleep.first().map(|it| it.0)).min()
    }
}

/// What is drawn.
impl List {
    /// Another number whenever something in the list may have changed.
    pub fn rev(&self) -> u32 {
        self.rev
    }

    /// How many chats a tab has, with the snoozed ones and those that wait.
    #[cfg(test)]
    pub fn count(&self, tab: &Tab) -> Count {
        self.counts.get(tab).copied().unwrap_or_default()
    }

    /// `count` rows of a tab from the place `from` on. Where `find` says something, of those it is found in.
    pub fn window(&self, tab: &Tab, find: &str, from: usize, count: usize) -> Window<'_> {
        let all = self.shown(tab, find);
        let is_pinned = |(_, line): &(&Place, &Line)| line.row.pinned && matches!(tab, Tab::Messages | Tab::Archive);
        let first = all.iter().position(is_pinned).unwrap_or(0);
        let last = all.iter().rposition(is_pinned).map_or(0, |it| it + 1);
        let rows =
            all.iter().skip(from).take(count).map(|(_, it)| Shown { rev: it.rev, row: &it.row, section: it.section.as_deref(), chats: &it.chats });
        Window { total: all.len(), pinned: (first, last), rows: rows.collect() }
    }

    /// Where a chat stands in a tab.
    #[cfg(test)]
    pub fn position(&self, tab: &Tab, find: &str, key: &str) -> Option<usize> {
        self.shown(tab, find).iter().position(|(_, line)| line.row.key == key)
    }

    /// The keys of all a tab has, in its order.
    pub fn keys(&self, tab: &Tab, find: &str) -> Vec<&str> {
        self.shown(tab, find).iter().map(|(_, line)| line.row.key.as_str()).collect()
    }

    fn shown(&self, tab: &Tab, find: &str) -> Vec<(&Place, &Line)> {
        let asked = Asked::new(find);
        let is_shown = |(place, line): &(&Place, &Line)| {
            self.is_in(tab, line, asked.is_some())
                && !(line.asleep && asked.is_none())
                && !self.waits(tab, place, line)
                && asked.as_ref().is_none_or(|it| it.finds(line))
        };
        let mut all: Vec<_> = self.lines.iter().filter(is_shown).collect();
        // They are in order but for the pinned, and nearly sorted takes hardly longer than sorted.
        match tab {
            Tab::Messages | Tab::Archive => {}
            Tab::Network(_) => all.sort_by(|(a, _), (b, _)| b.at.cmp(&a.at).then_with(|| units::order(&a.key, &b.key))),
            _ => all.sort_by(|(a, _), (b, _)| a.order(b, false)),
        }
        all
    }

    /// Whether a chat is one of a tab's. Where something is looked for, that is also what is otherwise not shown there.
    fn is_in(&self, tab: &Tab, line: &Line, finding: bool) -> bool {
        let (row, section) = (&line.row, line.section.as_deref());
        let local = row.local_archive && !row.held && matches!(tab, Tab::Network(_));
        if (row.archived != (*tab == Tab::Archive) && !local) || row.is_kept_back() {
            return false;
        }
        let is_sorted = line.chats.is_empty() && !row.is_space() && !row.workspace;
        match tab {
            Tab::Archive => !line.folded,
            Tab::Messages => !line.folded && (finding || row.is_space() || !row.workspace && self.sections.shows(section)),
            Tab::Others => is_sorted && section.is_none(),
            Tab::Hidden => is_sorted && self.sections.hides(section),
            Tab::Section(id) => section == Some(id) || line.besides.contains(id),
            Tab::Network(id) => line.chats.is_empty() && row.network() == Some(id) && (finding || section.is_none() || self.sections.shows(section)),
        }
    }

    /// Whether an unread chat is counted for a tab.
    fn counts_in(&self, tab: &Tab, line: &Line) -> bool {
        match tab {
            // What the filter hides is counted with the other apps' chats: marking all as read there reads it too.
            Tab::Messages if line.row.network().is_some() => !line.row.workspace && self.is_in(tab, line, true),
            Tab::Network(_) => !line.row.archived && self.is_in(tab, line, true),
            Tab::Section(id) => line.section.as_ref() == Some(id) && self.is_in(tab, line, false),
            Tab::Archive if line.row.is_space() => false,
            _ => self.is_in(tab, line, false),
        }
    }

    /// Whether another app's chat waits for the older texts that are still being read.
    fn waits(&self, tab: &Tab, place: &Place, line: &Line) -> bool {
        *tab == Tab::Messages && !line.row.phone && !place.pinned && !line.up && self.floor.is_some_and(|floor| place.at < floor)
    }
}

/// How it is kept.
impl List {
    fn line(&self, key: &str) -> Option<&Line> {
        self.lines.get(self.places.get(key)?)
    }

    fn next_rev(&mut self) -> u32 {
        self.rev = self.rev.wrapping_add(1);
        self.rev
    }

    fn take_in(&mut self, mut row: Row, chats: Vec<String>, now: i64) -> bool {
        for text in row.names.iter_mut().chain([&mut row.title, &mut row.said, &mut row.draft]) {
            text.truncate(units::cut(text, LONGEST).len());
        }
        let reading = self.reading;
        if let Some(line) = self.places.get(&row.key).and_then(|it| self.lines.get_mut(it))
            && (&line.row, &line.chats) == (&row, &chats)
        {
            line.read = reading;
            return false;
        }
        let (before, mut line) = self.lift(&row.key).map_or_else(Default::default, |(at, line)| (Some(at), line));
        let was = std::mem::replace(&mut line.row, row.clone());
        let names = row.names.iter().chain([&row.title, &row.said, &row.draft]);
        line.words = names.flat_map(|it| fold(it).chain(['\n'])).collect();
        line.digits = row.numbers.iter().flat_map(|it| [digits(it), "\n".into()]).collect();
        (line.section, line.besides) = self.sections.of(&row);
        (line.chats, line.read, line.rev) = (chats, reading, self.next_rev());
        self.stand(line, before, now);
        if was.address != row.address {
            self.fold(&row.key, false, now);
            self.lose(&was.address, &row.key, now);
        }
        if !row.address.is_empty() {
            let other = self.addresses.insert(row.address.clone(), row.key.clone()).filter(|it| *it != row.key);
            other.iter().for_each(|it| self.fold(it, false, now));
            self.gather_of(&row.address, now);
        }
        true
    }

    fn leave(&mut self, key: &str, now: i64) {
        let Some((_, line)) = self.lift(key) else { return };
        self.hold.forget(key);
        self.next_rev();
        self.lose(&line.row.address, key, now);
        let held = self.hold.let_go(now);
        self.stand_again(held, now);
    }

    /// A chat has another address, or is gone.
    fn lose(&mut self, address: &str, key: &str, now: i64) {
        if self.addresses.get(address).is_some_and(|it| it == key) {
            self.addresses.remove(address);
            self.gather_of(address, now);
        }
    }

    /// Changes a line, and puts it where it then belongs.
    fn change(&mut self, key: &str, now: i64, change: impl FnOnce(&mut Line)) {
        if let Some((at, mut line)) = self.lift(key) {
            change(&mut line);
            line.rev = self.next_rev();
            self.stand(line, Some(at), now);
        }
    }

    fn stand_again(&mut self, keys: impl IntoIterator<Item = String>, now: i64) {
        keys.into_iter().for_each(|key| self.change(&key, now, |_| ()));
    }

    /// Takes a line out, with the date it stood by.
    fn lift(&mut self, key: &str) -> Option<(i64, Line)> {
        let place = self.places.remove(key)?;
        let line = self.lines.remove(&place)?;
        self.tally(&line, |count, by| *count -= by);
        if line.asleep {
            self.asleep.remove(&(line.row.snoozed.unwrap_or_default(), place.key));
        }
        Some((place.at, line))
    }

    /// Puts a line in; `before` is the date it stood by.
    fn stand(&mut self, mut line: Line, before: Option<i64>, now: i64) {
        let row = &line.row;
        let key = row.key.clone();
        let at = if row.live { i64::MAX } else { row.at };
        let is_open = self.hold.watched && self.open.as_ref() == Some(&key);
        let was_up = std::mem::replace(&mut line.up, row.unread > 0 && !row.muted && !is_open);
        let until = row.snoozed.filter(|_| !row.archived);
        let is_asleep = until.is_some_and(|it| it > now);
        if std::mem::replace(&mut line.asleep, is_asleep) != is_asleep {
            line.rev = self.next_rev();
        }
        if is_asleep {
            self.asleep.insert((until.unwrap_or_default(), key.clone()));
        }
        if self.is_in(&self.look.0, &line, self.look.1) {
            self.hold.follow(&key, (was_up, before), (line.up, at), now);
        } else {
            self.hold.forget(&key);
        }
        let back = until.is_some() && !line.asleep;
        let place = Place { back, pinned: line.row.pinned, up: line.up || self.hold.has(&key), at, key };
        self.tally(&line, |count, by| *count += by);
        self.places.insert(place.key.clone(), place.clone());
        self.lines.insert(place, line);
        // With the last that was held, those that rose with it go to their places.
        let risen = self.hold.let_go(now);
        self.stand_again(risen, now);
    }

    /// Adds a line to the counts, or takes it off them.
    fn tally(&mut self, line: &Line, change: impl Fn(&mut u32, u32)) {
        let sections = line.section.iter().chain(&line.besides).cloned().map(Tab::Section);
        let network = line.row.network().map(|it| Tab::Network(it.into()));
        for tab in [Tab::Messages, Tab::Others, Tab::Hidden, Tab::Archive].into_iter().chain(sections).chain(network) {
            let (is_in, is_counted) = (self.is_in(&tab, line, false), self.counts_in(&tab, line));
            let count = self.counts.entry(tab).or_default();
            change(&mut count.chats, is_in.into());
            change(&mut count.unread, (is_counted && line.row.unread > 0).into());
        }
    }

    /// Finds every chat's section anew.
    fn file_all(&mut self, now: i64) {
        self.counts.clear();
        let mut lines = std::mem::take(&mut self.lines);
        for line in lines.values_mut() {
            let of = self.sections.of(&line.row);
            if of != (line.section.take(), std::mem::take(&mut line.besides)) {
                line.rev = self.next_rev();
            }
            (line.section, line.besides) = of;
            self.tally(line, |count, by| *count += by);
        }
        self.lines = lines;
        self.next_rev();
        // One that is held may have left the tab.
        let held = self.hold.held();
        self.stand_again(held, now);
    }
}
