//! The rows of a chat, out of its messages. A text that corrects, tips or reacts to another message is put on that message
//! and has no row of its own; where the message is not found it stays a row, so nothing is hidden that is not shown
//! elsewhere. What changed is told ([`Rows::change`]), and only the rows that it touches are made again.
use super::words::{CORRECTION, Forms, Quote, ScreenEffect, effect_for, reacted_effect, read_reaction, read_tip, sent_with};
use crate::text::format::Named;
use crate::text::units;
use crate::time::{Calendar, MINUTE};
use crate::{names, wire};
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Bound::{Excluded, Unbounded};
use std::ops::RangeBounds;

/// How far back the message is looked for that a text is about.
const LOOK_BACK: usize = 400;
/// How long a message is shown as on its way that never comes back as sent, and one with files.
const SENDING: i64 = 2 * MINUTE;
const SENDING_FILES: i64 = 5 * MINUTE;
/// How much earlier than it was written here a message may be dated that was sent.
const CLOCKS: i64 = MINUTE;
/// A reaction plays its effect when it is no older than this.
const JUST_NOW: u64 = 45_000;

names! {
    pub enum ChatKind {
        /// Texts, and groups.
        Texts,
        /// A friend by username, who can be tipped.
        Friend,
        /// Chats of linked networks, of one or more of them.
        Network,
        /// The answers under a message of a linked network.
        Thread,
        Space,
    }
    /// How far a message is. `Came` is somebody else's.
    pub enum Stage { Came, Sending, Waiting, Sent, Delivered, Read, Failed }
    pub enum RowStatus { Time, Stage, Waiting, Failed }
}

wire! {
    /// A reaction on a message.
    pub struct Reaction {
        pub emoji: String,
        /// Empty for the person's own, and `?` where nobody says whose it is.
        pub by: String,
        pub at: i64,
        pub count: u32,
    }
    /// A tip a chat says was given. Whether it was paid is the relay's to say.
    pub struct Tip {
        pub id: String,
        /// Empty for the person's own.
        pub by: String,
        pub amount: u32,
    }
    /// A message, of any chat, or a line about something that is none.
    pub struct Said {
        /// What it is known by, in this chat.
        pub key: String,
        pub at: i64,
        pub who: String,
        /// Which of the chats it came by, where more than one is shown together.
        pub via: String,
        /// Drawn as a line under a name, and not in a bubble.
        pub flat: bool,
        pub stage: Stage,
        pub words: String,
        pub files: bool,
        /// It is no message: a call, a key, a change to the group.
        pub line: bool,
        pub read: bool,
        pub edited: bool,
        /// The reactions that are kept with it, and not sent as texts.
        pub reactions: Vec<Reaction>,
    }
    /// What a row has by the others round it and by what was put on it.
    pub struct RowLook {
        /// The first of its day.
        pub day: bool,
        /// The first and the last that one person said in one go.
        pub first: bool,
        pub last: bool,
        /// The new messages begin with it.
        pub new_from: bool,
        /// What stands under it: when it was written, how far it is beside that, that it waits for the phone, or that it was
        /// not sent.
        pub status: Option<RowStatus>,
        /// A correction was sent after it was edited.
        pub corrected: bool,
        pub reactions: Vec<Reaction>,
        pub tips: Vec<Tip>,
    }
}

impl Said {
    fn mine(&self) -> bool {
        self.stage != Stage::Came
    }
    /// Whose a reaction or a tip said by it is.
    fn by(&self) -> &str {
        if self.mine() { "" } else { &self.who }
    }
    fn corrects(&self) -> Option<&str> {
        self.words.strip_prefix(CORRECTION).filter(|_| self.mine()).map(units::trim)
    }
    /// Whether it counts where corrections are put on what they correct.
    fn edits(&self) -> bool {
        self.mine() && (self.edited || self.corrects().is_some())
    }
    /// Whether it is about the same message, and found by the same words, as `other`.
    fn as_before(&self, other: &Self) -> bool {
        (&self.words, &self.who, self.files, self.edited, self.mine()) == (&other.words, &other.who, other.files, other.edited, other.mine())
    }
    /// How long it is shown as on its way.
    fn until(&self) -> i64 {
        self.at.saturating_add(if self.files { SENDING_FILES } else { SENDING })
    }
}

/// A message as it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// What the row is known by: it stays that of the message on its way when that was sent.
    pub key: String,
    pub said: Said,
    pub look: RowLook,
}

/// What came of a change besides its rows.
#[derive(Debug, Default, PartialEq)]
pub struct News {
    /// The messages that are no longer on their way: they were sent, or nothing was heard of them.
    pub settled: Vec<String>,
    /// The row that just came, whose bubble comes with its effect.
    pub fresh: Option<String>,
    /// The effects to play over the chat, with the words they play on.
    pub play: Vec<(ScreenEffect, String)>,
}

/// Where a message stands: those on their way after all others, then in the order the caller has them in, which is that
/// of when they were written where it says no other, and as they came.
type Place = (bool, i64, u64);
const START: Place = (false, i64::MIN, 0);
const SENDS: Place = (true, i64::MIN, 0);
const END: Place = (true, i64::MAX, u64::MAX);

/// What a text is, once read.
enum Reads {
    Words,
    /// It corrects an edited message.
    Correction,
    Tip {
        id: String,
        amount: u32,
        quote: Option<Quote>,
    },
    Reaction {
        emoji: String,
        quote: Option<Quote>,
        removed: bool,
    },
}

struct Held {
    row: Row,
    /// The day it was written on by the calendar here.
    day: i64,
    /// Whoever draws the chat has a row of its key.
    known: bool,
    reads: Reads,
    forms: OnceCell<Forms>,
    /// The message this one is put on. It has no row of its own then.
    on: Option<Place>,
    /// What is put on this one.
    under: BTreeSet<Place>,
}

/// What a change leaves to be done: the messages it touched, and the first from where on it is looked for again what each
/// text is about.
#[derive(Default)]
struct Work {
    touched: BTreeSet<Place>,
    from: Option<Place>,
    edits: bool,
    tips: bool,
}

impl Work {
    fn again_from(&mut self, place: Place) {
        self.from = Some(self.from.map_or(place, |it| it.min(place)));
    }
}

pub struct Rows {
    kind: ChatKind,
    /// Reactions and tips are put on their messages, as the person has it set.
    folds: bool,
    calendar: Calendar,
    all: BTreeMap<Place, Held>,
    places: HashMap<String, Place>,
    names: HashMap<String, Vec<Named>>,
    /// The first text that says each tip: one paid tip counts on one message.
    tips: HashMap<String, Place>,
    /// The newest message of the person's.
    newest_mine: Option<Place>,
    /// Where the new messages begin, once it was looked at.
    new: Option<Option<String>>,
    /// The reactions whose effect had its turn.
    played: HashSet<(String, String, String)>,
    /// The lines that are to stand among the messages of their time, and are none of the chat's.
    pub lines: Vec<Said>,
    opened: bool,
    count: u64,
    /// The rows that are new or not as they were since [`Rows::settle`], and the keys of those that are gone.
    changed: BTreeSet<Place>,
    gone: Vec<String>,
}

impl Rows {
    pub fn new(kind: ChatKind, folds: bool, calendar: Calendar) -> Self {
        Self {
            kind,
            folds,
            calendar,
            all: BTreeMap::new(),
            places: HashMap::new(),
            names: HashMap::new(),
            tips: HashMap::new(),
            newest_mine: None,
            new: None,
            played: HashSet::new(),
            lines: Vec::new(),
            opened: false,
            count: 0,
            changed: BTreeSet::new(),
            gone: Vec::new(),
        }
    }

    pub(super) fn name(&mut self, key: String, names: Vec<Named>) {
        let Some(place) = self.places.get(&key) else { return };
        if self.named(&key) == names {
            return;
        }
        if names.is_empty() {
            self.names.remove(&key);
        } else {
            self.names.insert(key, names);
        }
        if self.all[place].on.is_none() {
            self.changed.insert(*place);
        }
    }

    pub(super) fn named(&self, key: &str) -> &[Named] {
        self.names.get(key).map_or(&[], Vec::as_slice)
    }

    /// The rows, the newest first.
    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        self.shown(..).rev().map(|it| &it.1.row)
    }

    /// Those that are new or not as they were, or all where whoever draws them has none yet, each with how many are newer.
    /// And the keys of those that are no longer there, among which may be some that are again.
    pub fn changed(&self, all: bool) -> (Vec<(usize, &Row)>, &[String]) {
        let is = |place| all || self.changed.contains(place);
        let most = if all { usize::MAX } else { self.changed.len() };
        (self.shown(..).rev().enumerate().filter(|(_, it)| is(it.0)).map(|(i, it)| (i, &it.1.row)).take(most).collect(), &self.gone)
    }

    /// Whoever draws them has been told.
    pub fn settle(&mut self) {
        for place in std::mem::take(&mut self.changed) {
            if let Some(it) = self.all.get_mut(&place) {
                it.known = true;
            }
        }
        self.gone.clear();
    }

    /// The keys of all messages; where one stands, if it is here; and where the oldest does.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.places.keys().map(String::as_str)
    }
    pub fn stands(&self, key: &str) -> Option<i64> {
        self.places.get(key).map(|it| it.1)
    }
    pub fn oldest(&self) -> Option<i64> {
        self.messages().next().map(|it| it.0)
    }

    /// The messages that are not on their way, by where they stand, and none of the lines.
    fn messages(&self) -> impl DoubleEndedIterator<Item = (i64, &Said)> {
        let all = self.all.range(..SENDS).map(|(place, it)| (place.1, &it.row.said));
        all.filter(|(_, it)| self.lines.iter().all(|line| line.key != it.key))
    }

    /// Puts each line after the last message from before it. One from before all of them has no place yet, where there are
    /// `older` ones than those here.
    pub fn place_lines(&mut self, older: bool, now: i64) {
        let place = |line: &Said| {
            let before = self.messages().rev().find(|it| it.1.at <= line.at).map(|it| it.0);
            before.or(self.oldest().map_or(Some(-1), |it| (!older).then(|| it.saturating_sub(1))))
        };
        let lines = self.lines.iter().filter(|it| !self.places.contains_key(&it.key));
        let lines: Vec<_> = lines.filter_map(|it| Some((place(it)?, it.clone()))).collect();
        self.change_at(lines, &[], now);
    }

    /// Takes in messages that came or are not as they were, and leaves out those that are gone, by their keys. The first of
    /// these is the chat as it is opened. Messages of one moment stand as they are handed over.
    pub fn change(&mut self, put: Vec<Said>, gone: &[&str], now: i64) -> News {
        self.change_at(put.into_iter().map(|it| (it.at, it)).collect(), gone, now)
    }

    /// The same, of messages that stand in an order of their own.
    pub fn change_at(&mut self, put: Vec<(i64, Said)>, gone: &[&str], now: i64) -> News {
        let mut work = Work::default();
        let mut news = News::default();
        for key in gone {
            self.names.remove(*key);
            if let Some(place) = self.places.get(*key).copied() {
                self.take(place, &mut work);
            }
        }
        let mut came = Vec::new();
        for (at, said) in put {
            self.put(at, said, &mut came, &mut work);
        }
        self.confirm(&came, now, &mut work, &mut news);
        self.fold(&mut work);
        self.remake(&work.touched);
        self.play(&work.touched, &came, now, &mut news);
        self.opened = true;
        news
    }

    /// The chat is found to be of another kind, or the person set otherwise what is put on its messages.
    pub fn become_kind(&mut self, kind: ChatKind, folds: bool) {
        if (self.kind, self.folds) == (kind, folds) {
            return;
        }
        (self.kind, self.folds) = (kind, folds);
        let mut work = Work { touched: self.all.keys().copied().collect(), from: Some(START), edits: true, tips: true };
        for place in work.touched.clone() {
            self.unhook(place, &mut work);
            if !place.0 {
                let reads = self.read_as(&self.all[&place].row.said);
                self.all.get_mut(&place).expect("one of them").reads = reads;
            }
        }
        self.fold(&mut work);
        self.remake(&work.touched);
    }

    /// Shows a message that is on its way, until it comes as sent or is not heard of.
    pub fn send(&mut self, said: Said) {
        let mut work = Work::default();
        if let Some(place) = self.places.get(&said.key).copied() {
            self.take(place, &mut work);
        }
        let place = (true, said.at, self.next());
        self.insert(place, said.key.clone(), said, &mut work);
        self.remake(&work.touched);
    }

    /// When one that is on its way is no longer shown: [`Rows::change`] is asked then, with nothing.
    pub fn wake(&self) -> Option<i64> {
        self.on_the_way().map(|it| it.1.row.said.until().saturating_add(1)).min()
    }

    /// The chat is in front, and what is in it read. Where the new messages begin is noted the first time, before they are
    /// told read: the answer is whether there is anything to tell.
    pub fn read(&mut self) -> bool {
        if self.new.is_none() {
            let new = self.shown(..).find(|(_, it)| !it.row.said.line && !it.row.said.mine() && !it.row.said.read);
            let (place, key) = new.map(|(place, it)| (*place, it.row.said.key.clone())).unzip();
            self.new = Some(key);
            self.remake(&place.into_iter().collect());
        }
        self.all.values().any(|it| !it.row.said.mine())
    }

    fn next(&mut self) -> u64 {
        self.count += 1;
        self.count
    }

    fn on_the_way(&self) -> impl Iterator<Item = (&Place, &Held)> {
        self.all.range(SENDS..)
    }

    /// The rows between two places, the oldest first.
    fn shown(&self, range: impl RangeBounds<Place>) -> impl DoubleEndedIterator<Item = (&Place, &Held)> {
        self.all.range(range).filter(|(_, it)| it.on.is_none())
    }

    /// Takes in one message, and notes its place where it was not here.
    fn put(&mut self, at: i64, said: Said, came: &mut Vec<Place>, work: &mut Work) {
        let Some(place) = self.places.get(&said.key).copied() else {
            let place = (false, at, self.next());
            came.push(place);
            return self.insert(place, said.key.clone(), said, work);
        };
        let Some(held) = self.all.get_mut(&place).filter(|it| it.row.said != said || place.1 != at) else { return };
        if held.row.said.words != said.words {
            self.names.remove(&said.key);
        }
        if place.1 == at && held.row.said.as_before(&said) {
            held.day = self.calendar.day(said.at);
            held.row.said = said;
            self.changed.insert(place);
            work.touched.insert(place);
            return;
        }
        let Some(row) = self.take(place, work) else { return };
        let moved = if place.1 == at { place } else { (false, at, self.next()) };
        came.iter_mut().filter(|it| **it == place).for_each(|it| *it = moved);
        self.insert(moved, row.key, said, work);
    }

    fn insert(&mut self, place: Place, key: String, said: Said, work: &mut Work) {
        let reads = if place.0 { Reads::Words } else { self.read_as(&said) };
        work.edits |= said.edits();
        work.tips |= matches!(reads, Reads::Tip { .. });
        work.touched.insert(place);
        work.again_from(place);
        self.places.insert(said.key.clone(), place);
        let look =
            RowLook { day: false, first: false, last: false, new_from: false, status: None, corrected: false, reactions: vec![], tips: vec![] };
        let day = self.calendar.day(said.at);
        let row = Row { key, said, look };
        self.all.insert(place, Held { row, day, known: false, reads, forms: OnceCell::new(), on: None, under: BTreeSet::new() });
    }

    fn take(&mut self, place: Place, work: &mut Work) -> Option<Row> {
        self.unhook(place, work);
        let held = self.all.remove(&place)?;
        for one in &held.under {
            if let Some(it) = self.all.get_mut(one) {
                it.on = None;
            }
            work.touched.insert(*one);
        }
        self.places.remove(&held.row.said.key);
        self.changed.remove(&place);
        if held.known {
            self.gone.push(held.row.key.clone());
        }
        work.edits |= held.row.said.edits();
        work.tips |= matches!(held.reads, Reads::Tip { .. });
        work.touched.insert(place);
        work.again_from(place);
        Some(held.row)
    }

    fn read_as(&self, said: &Said) -> Reads {
        let texts = matches!(self.kind, ChatKind::Texts | ChatKind::Friend);
        if texts && said.corrects().is_some() {
            return Reads::Correction;
        }
        if !texts || !self.folds || said.files {
            return Reads::Words;
        }
        if let Some(it) = read_tip(&said.words).filter(|_| self.kind == ChatKind::Friend) {
            return Reads::Tip { id: it.id.into(), amount: it.amount, quote: it.quote.map(Quote::of) };
        }
        match read_reaction(&said.words) {
            Some(it) => Reads::Reaction { emoji: it.emoji.into(), quote: it.quote.map(Quote::of), removed: it.removed },
            None => Reads::Words,
        }
    }

    /// Finds the messages that were on their way among those that came, the oldest first, so that two of the same words each
    /// keep their row; and gives up those not heard of for too long.
    fn confirm(&mut self, came: &[Place], now: i64, work: &mut Work, news: &mut News) {
        let sent = |it: &&Place| self.all.get(it).is_some_and(|it| it.row.said.mine());
        let mut sent: Vec<Place> = came.iter().filter(sent).copied().collect();
        sent.sort_unstable();
        let on_the_way: Vec<Place> = self.on_the_way().map(|it| *it.0).collect();
        for place in on_the_way {
            let one = &self.all[&place].row.said;
            let is_it =
                |it: &Said| units::trim(&it.words) == units::trim(&one.words) && (it.files || !one.files) && it.at >= one.at.saturating_sub(CLOCKS);
            let found = sent.iter().position(|it| self.all.get(it).is_some_and(|it| is_it(&it.row.said)));
            if found.is_none() && now <= one.until() {
                continue;
            }
            let Some(row) = self.take(place, work) else { continue };
            if let Some(held) = found.and_then(|at| self.all.get_mut(&sent.remove(at))) {
                held.row.key = row.key;
            }
            news.settled.push(row.said.key);
        }
    }

    /// Puts each correction, tip and reaction on its message, in that order.
    fn fold(&mut self, work: &mut Work) {
        if work.edits {
            self.fold_corrections(work);
        }
        let Some(from) = work.from else { return };
        let tips = work.tips || !self.tips.is_empty();
        self.tips.retain(|_, place| *place < from);
        // A text looks no further back than this, so those that much later than all that changed stay on theirs.
        let mut left = LOOK_BACK;
        let mut last = work.touched.last().copied();
        let mut next = self.all.range(from..).next().map(|it| *it.0);
        while let Some(place) = next {
            next = self.all.range((Excluded(place), Unbounded)).next().map(|it| *it.0);
            let held = &self.all[&place];
            if matches!(held.reads, Reads::Tip { .. } | Reads::Reaction { .. }) {
                let (had, target) = (held.on, self.target(place));
                if had != target {
                    self.unhook(place, work);
                    if let Some(target) = target {
                        self.hook(place, target, work);
                    }
                    last = last.max(Some(place));
                }
                if let (Reads::Tip { id, .. }, Some(target)) = (&self.all[&place].reads, target) {
                    self.tips.entry(id.clone()).or_insert(place);
                    work.touched.insert(target);
                }
            }
            left = if last >= Some(place) { LOOK_BACK } else { left.saturating_sub(1) };
            if left == 0 && !tips {
                break;
            }
        }
    }

    /// Each correction, the newest first, belongs to the nearest edited message before it that says the same and has none
    /// yet. One of a message that was edited again stays a row, for the other person still has it.
    fn fold_corrections(&mut self, work: &mut Work) {
        let mine: Vec<Place> = self.all.iter().rev().filter(|(place, it)| !place.0 && it.row.said.edits()).map(|it| *it.0).collect();
        let mut taken = HashSet::new();
        for (i, place) in mine.iter().enumerate() {
            let held = &self.all[place];
            let says = |other: &Said, words| units::trim(&other.words) == words || units::trim(sent_with(&other.words).text) == words;
            let corrected = |it: &&Place| {
                let other = &self.all[it].row.said;
                other.edited && !taken.contains(*it) && held.row.said.corrects().is_some_and(|words| says(other, words))
            };
            let target = Some(&held.reads).filter(|it| matches!(it, Reads::Correction)).and_then(|_| mine[i + 1..].iter().find(corrected)).copied();
            taken.extend(target);
            if held.on != target {
                self.unhook(*place, work);
                if let Some(target) = target {
                    self.hook(*place, target, work);
                }
                work.again_from(*place);
            }
        }
    }

    /// The message that a tip or a reaction is about: the nearest before it with the words it quotes, or with a file where it
    /// is to a picture. What is itself put on another is none, nor is a tip to a tip.
    fn target(&self, place: Place) -> Option<Place> {
        let (Reads::Tip { quote, .. } | Reads::Reaction { quote, .. }) = &self.all[&place].reads else { return None };
        let tip = matches!(self.all[&place].reads, Reads::Tip { .. });
        let named = |it: &Held| match quote {
            None => it.row.said.files,
            Some(quote) => {
                let forms = it.forms.get_or_init(|| Forms::of(&it.row.said.words));
                if tip { forms.named_by(quote) } else { forms.said_by(quote) }
            }
        };
        let open = |it: &Held| it.on.is_none() && !(tip && matches!(it.reads, Reads::Tip { .. }));
        self.all.range(..place).rev().take(LOOK_BACK).find(|(_, it)| open(it) && named(it)).map(|it| *it.0)
    }

    fn hook(&mut self, place: Place, target: Place, work: &mut Work) {
        if let Some(it) = self.all.get_mut(&place) {
            it.on = Some(target);
        }
        if let Some(it) = self.all.get_mut(&target) {
            it.under.insert(place);
        }
        work.touched.extend([place, target]);
    }

    fn unhook(&mut self, place: Place, work: &mut Work) {
        let Some(target) = self.all.get_mut(&place).and_then(|it| it.on.take()) else { return };
        if let Some(it) = self.all.get_mut(&target) {
            it.under.remove(&place);
        }
        work.touched.extend([place, target]);
    }

    /// Makes the rows again of what was touched, and of those next to it.
    fn remake(&mut self, touched: &BTreeSet<Place>) {
        let had = self.newest_mine;
        self.newest_mine = self.newest_mine_of(touched);
        let mut again: BTreeSet<Place> = had.into_iter().chain(self.newest_mine).filter(|_| had != self.newest_mine).collect();
        // Up to where the rows next to those before were looked for: however many without a row lie together, none is passed
        // twice.
        let mut upto = START;
        for place in touched.iter().copied() {
            again.insert(place);
            if upto > place {
                continue;
            }
            again.extend(self.shown(upto..place).next_back().map(|it| *it.0));
            upto = self.shown((Excluded(place), Unbounded)).next().map_or(END, |it| *it.0);
            again.insert(upto);
        }
        for place in again {
            let Some(held) = self.all.get(&place) else { continue };
            let look = held.on.is_none().then(|| self.look(place, held));
            let held = self.all.get_mut(&place).expect("it was there");
            match look {
                Some(look) if held.known && look == held.row.look => {}
                Some(look) => {
                    held.row.look = look;
                    self.changed.insert(place);
                }
                None => {
                    self.changed.remove(&place);
                    if std::mem::take(&mut held.known) {
                        self.gone.push(held.row.key.clone());
                    }
                }
            }
        }
    }

    fn newest_mine_of(&self, touched: &BTreeSet<Place>) -> Option<Place> {
        let is = |held: &Held| held.on.is_none() && held.row.said.mine() && !held.row.said.line;
        let still = self.newest_mine.filter(|it| self.all.get(it).is_some_and(is));
        if still != self.newest_mine {
            return self.all.iter().rev().find(|it| is(it.1)).map(|it| *it.0);
        }
        still.max(touched.iter().rev().find(|it| self.all.get(it).is_some_and(is)).copied())
    }

    fn look(&self, place: Place, held: &Held) -> RowLook {
        let said = &held.row.said;
        let older = self.shown(..place).next_back().map(|it| it.1);
        let newer = self.shown((Excluded(place), Unbounded)).next().map(|it| it.1);
        let last = !newer.is_some_and(|it| self.goes_on(held, it)) && !said.line;
        let under = || held.under.iter().filter_map(|it| self.all.get_key_value(it));
        let tip = |(place, it): (&Place, &Held)| match &it.reads {
            Reads::Tip { id, amount, .. } if self.tips.get(id) == Some(place) => {
                Some(Tip { id: id.clone(), by: it.row.said.by().into(), amount: *amount })
            }
            _ => None,
        };
        RowLook {
            day: older.is_none_or(|it| it.day != held.day),
            first: !older.is_some_and(|it| self.goes_on(it, held)) && !said.line,
            last,
            new_from: self.is_new(said),
            status: self.status(place, said, last),
            corrected: under().any(|(_, it)| matches!(it.reads, Reads::Correction)),
            reactions: reactions(said, under().map(|it| it.1)),
            tips: under().filter_map(tip).collect(),
        }
    }

    fn is_new(&self, said: &Said) -> bool {
        self.new.as_ref().is_some_and(|it| it.as_ref() == Some(&said.key))
    }

    /// Whether `next` goes on where the same person left off with `said`. How long after it may be differs by how the chat
    /// is drawn.
    fn goes_on(&self, one: &Held, next_one: &Held) -> bool {
        let (said, next) = (&one.row.said, &next_one.row.said);
        let (within, one_day) = match self.kind {
            ChatKind::Texts | ChatKind::Friend => (3 * MINUTE - 1, true),
            ChatKind::Network if !next.flat => (11 * MINUTE - 1, false),
            ChatKind::Network | ChatKind::Space => (5 * MINUTE, true),
            ChatKind::Thread => (5 * MINUTE - 1, false),
        };
        let same = (said.mine(), &said.via, said.flat) == (next.mine(), &next.via, next.flat) && (said.mine() || said.who == next.who);
        let split = one_day && one.day != next_one.day || self.kind == ChatKind::Network && next.flat && self.is_new(next);
        same && !split && !said.line && !next.line && said.at.abs_diff(next.at) <= within.unsigned_abs()
    }

    fn status(&self, place: Place, said: &Said, last: bool) -> Option<RowStatus> {
        let newest = self.newest_mine == Some(place) && matches!(self.kind, ChatKind::Texts | ChatKind::Friend);
        match said.stage {
            _ if said.line => None,
            Stage::Failed => Some(RowStatus::Failed),
            Stage::Waiting => Some(RowStatus::Waiting),
            Stage::Sending if newest => Some(RowStatus::Time),
            Stage::Sent | Stage::Delivered | Stage::Read if newest => Some(RowStatus::Stage),
            _ => (last && !said.flat).then_some(RowStatus::Time),
        }
    }

    /// What plays: the latest reaction that is an effect and just came, and then the newest message, where that just came.
    fn play(&mut self, touched: &BTreeSet<Place>, came: &[Place], now: i64, news: &mut News) {
        let mut latest: Option<(i64, ScreenEffect, &str)> = None;
        for held in touched.iter().filter_map(|it| self.all.get(it)).filter(|it| it.on.is_none()) {
            let said = &held.row.said;
            for it in &held.row.look.reactions {
                let Some(effect) = reacted_effect(&it.emoji) else { continue };
                let first = self.played.insert((said.key.clone(), it.by.clone(), it.emoji.clone()));
                if first && it.at.abs_diff(now) <= JUST_NOW && latest.is_none_or(|had| had.0 <= it.at) {
                    latest = Some((it.at, effect, &said.words));
                }
            }
        }
        news.play.extend(latest.map(|(_, effect, words)| (effect, sent_with(words).text.into())));
        let newest = self.shown(..SENDS).next_back().filter(|(place, _)| self.opened && came.contains(place));
        if let Some((_, held)) = newest.filter(|(_, it)| !it.row.said.line && it.row.said.stage != Stage::Failed) {
            let words = &held.row.said.words;
            news.fresh = Some(held.row.key.clone());
            news.play.extend(effect_for(words).map(|effect| (effect, sent_with(words).text.into())));
        }
    }
}

/// The reactions on a message, as they were given: those sent as texts, one of each kind from one person, and those kept
/// with the message that are not among them.
fn reactions<'a>(said: &Said, texts: impl Iterator<Item = &'a Held>) -> Vec<Reaction> {
    let mut all = Vec::new();
    let mut given = HashMap::new();
    for one in texts {
        let Reads::Reaction { emoji, removed, .. } = &one.reads else { continue };
        let by = one.row.said.by();
        if let Some(at) = given.remove(&(person(by), emoji)) {
            all[at] = None;
        }
        if !removed {
            given.insert((person(by), emoji), all.len());
            all.push(Some(Reaction { emoji: emoji.clone(), by: by.into(), at: one.row.said.at, count: 1 }));
        }
    }
    let mut all: Vec<Reaction> = all.into_iter().flatten().collect();
    for kept in &said.reactions {
        if !all.iter().any(|it| it.emoji == kept.emoji && (kept.by == "?" || kept.by == it.by)) {
            all.push(kept.clone());
        }
    }
    all
}

/// Who that is: a number by its last ten digits, so that one written without its country is the same.
fn person(who: &str) -> Cow<'_, str> {
    let digits: String = who.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() || who.chars().any(char::is_alphabetic) {
        return who.into();
    }
    digits[digits.len().saturating_sub(10)..].to_string().into()
}
