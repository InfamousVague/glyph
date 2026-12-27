//! What is kept of a room beside its messages: who put which emoji on one, votes, deletions, tips, what people go by,
//! what waits for a moderator or to be sent, and the signed papers the room is run by. Each is a book of lines, by what
//! they are about (a message, a poll, a person) and who said them. Whatever order words come in, the newest counts.
//!
//! Whose words are taken, and whether their seals hold, is found out before they come here.
use super::history::MOST;
use super::shelf::Message;
use crate::files::is_hex;
use crate::json;
use crate::json::{Json, Map};
use crate::text::units;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

crate::names! {
    /// The books of a room. Each is kept by its number here, so another goes at the end.
    pub enum Book {
        /// By message, and by who with which emoji.
        Reactions,
        /// By poll and voter.
        Votes,
        /// Messages that were taken away, by id.
        Deleted,
        /// By message, and by the tip's own id.
        Tips,
        /// The username each person goes by.
        Names,
        /// What each person's profile wears.
        Worn,
        /// The messages that are the circle's alone, in a space that is open to websites.
        Inside,
        /// Those there whose writer showed they are in the circle.
        Proved,
        /// Messages that wait for a moderator.
        Held,
        /// By message, and by the moderator who let it through.
        Approvals,
        /// Packets that went, and of which the relay has not said yet that it has them.
        Awaiting,
        /// Packets that wait for the relay.
        Unsent,
        /// Packets that wait for the space's key.
        Unsaid,
        /// Packets that wait for the person's signature.
        Signing,
        /// By [`Paper`].
        Papers,
        /// What is known of how the room was kept before (`carry`), by its parts.
        Before,
    }
}

/// A signed paper of the room.
#[derive(Clone, Copy)]
pub enum Paper {
    About,
    Pin,
    Rules,
    Roster,
    /// The roster that websites go by, and when it was last said.
    WebRoster,
}

impl Paper {
    pub const ALL: [Self; 5] = [Self::About, Self::Pin, Self::Rules, Self::Roster, Self::WebRoster];

    /// What it is kept under, here and among the app's choices.
    pub fn name(self) -> &'static str {
        match self {
            Self::About => "about",
            Self::Pin => "pin",
            Self::Rules => "amr",
            Self::Roster => "r",
            Self::WebRoster => ":w",
        }
    }
}

/// The most messages whose reactions are kept, polls whose votes are, and messages that wait for a moderator.
const REACTED: usize = 400;
const POLLS: usize = 200;
const HELD: usize = 500;
/// The most emoji one person puts on a message, and moderators whose word on one is kept.
const EMOJI: usize = 20;
const SIGNERS: usize = 8;
/// The most lines about one thing, the most in a book, and the most bytes of what a line goes by.
const LINES: usize = 5000;
const IN_ALL: usize = 100_000;
pub const LONGEST: usize = 1024;

impl Book {
    /// How much a book is about at most. Of more, what was touched longest ago goes.
    fn most(self, messages: usize) -> usize {
        match self {
            Self::Reactions => REACTED,
            Self::Deleted | Self::Names | Self::Worn => 500,
            Self::Approvals => 2000,
            Self::Tips => MOST,
            Self::Inside | Self::Proved => 2 * messages,
            Self::Awaiting | Self::Unsent | Self::Signing => 200,
            Self::Unsaid => 100,
            // The first two have an order of their own to go in, and of the rest there are few.
            Self::Votes | Self::Held | Self::Papers | Self::Before => usize::MAX,
        }
    }
}

/// What one person said about one thing, or all that is known of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub who: String,
    pub said: String,
    /// Its place among the lines of its book: when it first came, and when it was last written.
    pub first: i64,
    pub last: i64,
}

#[derive(Default)]
struct Lines {
    /// By what they are about, in the order they first came, and where that stands in `order`.
    about: HashMap<String, (i64, Vec<Line>)>,
    /// What there are lines about, that touched last at the end.
    order: BTreeMap<i64, String>,
    /// The last place given to a line.
    last: i64,
    /// How many lines there are.
    count: usize,
}

/// The books of one room.
#[derive(Default)]
pub struct Books {
    books: [Lines; Book::ALL.len()],
    /// The most messages kept of the room.
    messages: usize,
    /// The lines written or struck since they were last put on the shelf.
    changed: Vec<(Book, String, String)>,
}

/// Something said of something at some time: the newest counts, and comes again by many ways.
struct Word {
    what: Json,
    at: i64,
    /// Its sayer's signature. None where it came without.
    seal: Option<String>,
}

impl Word {
    fn of(line: &Line) -> Option<Self> {
        let it = Json::read(&line.said)?;
        let [what, at, seal @ ..] = it.list()? else { return None };
        Some(Self { what: what.clone(), at: at.int()?, seal: seal.first().and_then(Json::str).map(Into::into) })
    }
    fn text(&self) -> String {
        match &self.seal {
            Some(seal) => json!([self.what.clone(), self.at, seal.as_str()]).to_string(),
            None => self.without_seal().to_string(),
        }
    }
    /// As it is said beside its seal, for apps that read no more of it.
    fn without_seal(&self) -> Json {
        json!([self.what.clone(), self.at])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reaction {
    pub message: String,
    pub person: String,
    pub emoji: String,
    pub on: bool,
    pub at: i64,
    pub seal: Option<String>,
}

/// One emoji on a message, as it is drawn.
#[derive(Debug, PartialEq)]
pub struct Tally {
    pub emoji: String,
    /// Whether the person of this device put it there too.
    pub mine: bool,
    pub who: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Vote {
    pub poll: String,
    pub voter: String,
    pub choices: Vec<i64>,
    pub at: i64,
    pub seal: Option<String>,
}

/// That a message was taken away.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Deletion {
    pub id: String,
    pub by: String,
    /// Theirs. Only what is signed is handed on.
    pub seal: Option<String>,
    /// Who wrote the message, where that is known.
    pub writer: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Tip {
    pub id: String,
    pub by: String,
    pub n: i64,
}

/// Something this device says to the room, on its way.
#[derive(Clone, Debug, PartialEq)]
pub struct Packet {
    /// Which it is of its book.
    pub place: i64,
    pub what: Json,
    /// Whether the relay is to keep it for those who are away.
    pub keep: bool,
    /// Whether it goes the way of a reaction, which is open to those who may not write.
    pub reaction: bool,
}

/// What says which of two signed papers is the newer.
pub struct Rank<'a> {
    /// Only the room's owner begins another, and it goes before any version. 0 where a paper has none.
    pub epoch: i64,
    pub version: i64,
    /// Of two of one version the one whose signature sorts last, so that every device ends with the same.
    pub signature: &'a str,
}

impl Rank<'_> {
    fn is_over(&self, other: &Rank) -> bool {
        let by = (self.epoch, self.version).cmp(&(other.epoch, other.version));
        by.then_with(|| units::order(self.signature, other.signature)).is_gt()
    }
}

fn is_emoji(text: &str) -> bool {
    let is_part = |c: char| {
        let ranges = ['\u{2190}'..='\u{2bff}', '\u{1f000}'..=char::MAX];
        ranges.iter().any(|it| it.contains(&c)) || "\u{200d}\u{fe0f}\u{20e3}©®‼⁉".contains(c)
    };
    !text.is_empty() && text.chars().count() <= 12 && text.chars().all(is_part)
}

/// A map with its keys as they come, each of them another.
fn map_of(all: Vec<(String, Json)>) -> Json {
    Json::Map(Map(all))
}

/// A word as [`Word::without_seal`] has it, with the seal that was said beside it.
fn word_in(said: &Json, seal: Option<&Json>) -> Option<Word> {
    let [what, at] = said.list()? else { return None };
    Some(Word { what: what.clone(), at: at.int()?, seal: seal.and_then(Json::str).map(Into::into) })
}

/// The reactions that `said` tells of, as [`Books::reactions_said`] writes them, no more than would be kept.
pub fn reactions_in(said: &Json, seals: &Json) -> Vec<Reaction> {
    let mut all = Vec::new();
    for (message, people) in said.members().iter().take(REACTED) {
        for (person, on) in people.members() {
            let seals = seals.get(message).and_then(|it| it.get(person));
            for (emoji, word) in on.members().iter().take(EMOJI) {
                if let Some(Word { what, at, seal }) = word_in(word, seals.and_then(|it| it.get(emoji))) {
                    let on = what.is_one();
                    all.push(Reaction { message: message.clone(), person: person.clone(), emoji: emoji.clone(), on, at, seal });
                }
            }
        }
    }
    all
}

/// The same of votes ([`Books::votes_said`]).
pub fn votes_in(said: &Json, seals: &Json) -> Vec<Vote> {
    let mut all = Vec::new();
    for (poll, votes) in said.members().iter().take(POLLS) {
        let seals = seals.get(poll);
        for (voter, word) in votes.members() {
            if let Some(Word { what: Json::List(choices), at, seal }) = word_in(word, seals.and_then(|it| it.get(voter))) {
                let choices = choices.iter().filter_map(Json::int).collect();
                all.push(Vote { poll: poll.clone(), voter: voter.clone(), choices, at, seal });
            }
        }
    }
    all
}

/// Lines in general.
impl Books {
    pub fn of(lines: Vec<(Book, String, Line)>, messages: usize) -> Self {
        let mut it = Self { messages, ..Self::default() };
        for (book, about, line) in lines {
            let lines = &mut it.books[book as usize];
            lines.last = lines.last.max(line.last);
            let (at, of) = lines.about.entry(about).or_default();
            *at = line.last.max(*at);
            of.push(line);
            lines.count += 1;
        }
        for lines in &mut it.books {
            for (about, (at, of)) in &mut lines.about {
                of.sort_unstable_by_key(|line| line.first);
                lines.order.insert(*at, about.clone());
            }
        }
        it
    }

    /// What is to be put on the shelf, or to go from it.
    pub fn changed(&mut self) -> Vec<(Book, String, String)> {
        std::mem::take(&mut self.changed)
    }

    pub fn line(&self, book: Book, about: &str, who: &str) -> Option<&Line> {
        self.lines(book, about).iter().find(|line| line.who == who)
    }
    pub fn lines(&self, book: Book, about: &str) -> &[Line] {
        self.books[book as usize].about.get(about).map_or(&[], |it| &it.1)
    }
    /// What a book is about, that touched last at the end.
    pub fn all(&self, book: Book) -> impl DoubleEndedIterator<Item = &str> {
        self.books[book as usize].order.values().map(String::as_str)
    }
    /// Its lines in that order, where there is one about each thing.
    pub fn each(&self, book: Book) -> impl DoubleEndedIterator<Item = (&str, &Line)> {
        self.all(book).filter_map(move |about| Some((about, self.lines(book, about).first()?)))
    }

    /// Writes a line, in place of the one that was there, and has what it is about stand last. One that goes by
    /// something too long, or that is one too many about the same, is passed over.
    pub fn write(&mut self, book: Book, about: &str, who: &str, said: String) -> bool {
        let messages = self.messages;
        let of = &mut self.books[book as usize];
        let last = of.last + 1;
        let known = of.about.get(about);
        let full = known.is_some_and(|(_, lines)| lines.len() >= LINES && !lines.iter().any(|line| line.who == who));
        if full || about.len().max(who.len()) > LONGEST {
            return false;
        }
        let (at, lines) = of.about.entry(about.into()).or_default();
        of.order.remove(at);
        of.order.insert(last, about.into());
        (*at, of.last) = (last, last);
        match lines.iter_mut().find(|line| line.who == who) {
            Some(line) => (line.said, line.last) = (said, last),
            None => {
                lines.push(Line { who: who.into(), said, first: last, last });
                of.count += 1;
            }
        }
        self.changed.push((book, about.into(), who.into()));
        while self.books[book as usize].order.len() > book.most(messages) || self.books[book as usize].count > IN_ALL {
            self.drop_first(book);
        }
        true
    }

    /// Has a line say something else, where it stands.
    fn amend(&mut self, book: Book, about: &str, who: &str, said: String) {
        let lines = self.books[book as usize].about.get_mut(about).map(|it| &mut it.1);
        if let Some(line) = lines.into_iter().flatten().find(|line| line.who == who) {
            line.said = said;
            self.changed.push((book, about.into(), who.into()));
        }
    }

    /// Strikes a line out. Whether there was one.
    pub fn strike(&mut self, book: Book, about: &str, who: &str) -> bool {
        let of = &mut self.books[book as usize];
        let Some((at, lines)) = of.about.get_mut(about) else { return false };
        let Some(line) = lines.iter().position(|line| line.who == who) else { return false };
        lines.remove(line);
        of.count -= 1;
        if lines.is_empty() {
            of.order.remove(at);
            of.about.remove(about);
        }
        self.changed.push((book, about.into(), who.into()));
        true
    }

    fn drop_all(&mut self, book: Book, about: &str) {
        let of = &mut self.books[book as usize];
        let Some((at, lines)) = of.about.remove(about) else { return };
        of.order.remove(&at);
        of.count -= lines.len();
        self.changed.extend(lines.into_iter().map(|line| (book, about.to_owned(), line.who)));
    }
    fn drop_first(&mut self, book: Book) {
        let first = self.all(book).next().map(str::to_owned);
        first.iter().for_each(|about| self.drop_all(book, about));
    }
}

/// Reactions and votes.
impl Books {
    fn word(&self, book: Book, about: &str, who: &str) -> Option<Word> {
        self.line(book, about, who).and_then(Word::of)
    }

    /// Takes a word that is newer than the one held. The same one come again signed leaves its seal here, and is no news.
    fn hear(&mut self, book: Book, about: &str, who: &str, word: &Word) -> bool {
        match self.word(book, about, who) {
            Some(had) if had.at >= word.at => {
                if had.at == word.at && had.what == word.what && had.seal.is_none() && word.seal.is_some() {
                    self.amend(book, about, who, word.text());
                }
                false
            }
            _ => self.write(book, about, who, word.text()),
        }
    }

    /// Whether a word of that time says nothing new, so that its seal needs no looking at.
    fn has(&self, book: Book, about: &str, who: &str, at: i64, sealed: bool) -> bool {
        self.word(book, about, who).is_some_and(|had| had.at > at || (had.at == at && (!sealed || had.seal.is_some())))
    }

    fn next(&self, book: Book, about: &str, who: &str, now: i64) -> i64 {
        self.word(book, about, who).map_or(now, |had| now.max(had.at.saturating_add(1)))
    }

    /// Puts the seal on a word of this device's own, signed after it was taken, where it still is what is held.
    fn sign(&mut self, book: Book, about: &str, who: &str, at: i64, seal: &str) -> bool {
        let Some(mut had) = self.word(book, about, who).filter(|had| had.at == at && had.seal.as_deref() != Some(seal)) else { return false };
        had.seal = Some(seal.into());
        self.amend(book, about, who, had.text());
        true
    }

    /// Takes somebody's word on an emoji on a message. Whether that changed what is shown.
    pub fn react(&mut self, it: &Reaction) -> bool {
        if it.message.is_empty() || it.person.is_empty() || !is_emoji(&it.emoji) {
            return false;
        }
        let who = by_emoji(&it.person, &it.emoji);
        let had = self.word(Book::Reactions, &it.message, &who).map(|had| had.what);
        if had.is_none() && it.on {
            let lines = self.lines(Book::Reactions, &it.message).iter();
            if lines.filter(|line| person_and_emoji(&line.who).0 == it.person).count() >= EMOJI {
                return false;
            }
        }
        let word = Word { what: i64::from(it.on).into(), at: it.at, seal: it.seal.clone() };
        self.hear(Book::Reactions, &it.message, &who, &word) && had != Some(word.what)
    }
    pub fn has_reaction(&self, message: &str, person: &str, emoji: &str, at: i64, sealed: bool) -> bool {
        self.has(Book::Reactions, message, &by_emoji(person, emoji), at, sealed)
    }
    /// When a person's word on an emoji is said to be, said at `now`: after their last, though it was by another clock.
    pub fn next_reaction(&self, message: &str, person: &str, emoji: &str, now: i64) -> i64 {
        self.next(Book::Reactions, message, &by_emoji(person, emoji), now)
    }
    pub fn sign_reaction(&mut self, message: &str, person: &str, emoji: &str, at: i64, seal: &str) -> bool {
        self.sign(Book::Reactions, message, &by_emoji(person, emoji), at, seal)
    }

    /// The words on a message by who said them, each with its emoji. Both as they first came.
    fn by_person(&self, message: &str) -> Vec<(&str, Vec<(&str, Word)>)> {
        let mut people: Vec<(&str, Vec<_>)> = Vec::new();
        for line in self.lines(Book::Reactions, message) {
            let (person, emoji) = person_and_emoji(&line.who);
            let Some(word) = Word::of(line) else { continue };
            match people.iter_mut().find(|it| it.0 == person) {
                Some(it) => it.1.push((emoji, word)),
                None => people.push((person, vec![(emoji, word)])),
            }
        }
        people
    }

    /// What is on a message, in the order it was put there. `is_mine`: whether somebody is the person of this device.
    pub fn reactions(&self, message: &str, is_mine: impl Fn(&str) -> bool) -> Vec<Tally> {
        let mut all: Vec<(i64, Tally)> = Vec::new();
        for (person, words) in self.by_person(message) {
            for (emoji, word) in words.into_iter().filter(|it| it.1.what.int() == Some(1)) {
                let at = all.iter().position(|it| it.1.emoji == emoji).unwrap_or(all.len());
                if at == all.len() {
                    all.push((word.at, Tally { emoji: emoji.into(), mine: false, who: Vec::new() }));
                }
                let (first, tally) = &mut all[at];
                *first = word.at.min(*first);
                tally.mine |= is_mine(person);
                tally.who.push(person.into());
            }
        }
        all.sort_by_key(|it| it.0);
        all.into_iter().map(|it| it.1).collect()
    }

    /// Reactions as devices hand them to one another, and in a map of the same shape their seals, which older apps know
    /// nothing of. `of`: on which messages. `may`: whose, and whether signed.
    pub fn reactions_said(&self, of: impl Fn(&str) -> bool, may: impl Fn(&str, bool) -> bool) -> (Json, Json) {
        let (mut said, mut seals) = (Vec::new(), Vec::new());
        for message in self.all(Book::Reactions).filter(|it| of(it)) {
            let (mut said_here, mut seals_here) = (Vec::new(), Vec::new());
            for (person, mut words) in self.by_person(message) {
                words.retain(|(_, word)| may(person, word.seal.is_some()));
                let sealed = words.iter().filter_map(|(emoji, word)| Some(((*emoji).into(), word.seal.clone()?.into())));
                put(&mut seals_here, person, sealed.collect());
                put(&mut said_here, person, words.iter().map(|(emoji, word)| ((*emoji).into(), word.without_seal())).collect());
            }
            put(&mut said, message, said_here);
            put(&mut seals, message, seals_here);
        }
        (map_of(said), map_of(seals))
    }

    /// Takes somebody's vote. Whether it is newer than the one they had.
    pub fn vote(&mut self, it: &Vote) -> bool {
        let word = Word { what: it.choices.clone().into(), at: it.at, seal: it.seal.clone() };
        !it.poll.is_empty() && !it.voter.is_empty() && self.hear(Book::Votes, &it.poll, &it.voter, &word)
    }
    pub fn has_vote(&self, poll: &str, voter: &str, at: i64, sealed: bool) -> bool {
        self.has(Book::Votes, poll, voter, at, sealed)
    }
    pub fn sign_vote(&mut self, poll: &str, voter: &str, at: i64, seal: &str) -> bool {
        self.sign(Book::Votes, poll, voter, at, seal)
    }
    /// The same of a vote.
    pub fn next_vote(&self, poll: &str, voter: &str, now: i64) -> i64 {
        self.next(Book::Votes, poll, voter, now)
    }

    /// The votes of a poll, in the order people first voted.
    pub fn votes(&self, poll: &str) -> Vec<Vote> {
        let vote = |line: &Line| {
            let word = Word::of(line)?;
            let choices = word.what.list()?.iter().filter_map(Json::int).collect();
            Some(Vote { poll: poll.into(), voter: line.who.clone(), choices, at: word.at, seal: word.seal })
        };
        self.lines(Book::Votes, poll).iter().filter_map(vote).collect()
    }

    /// Votes as [`reactions_said`](Self::reactions_said) has reactions, in the order of `polls`.
    pub fn votes_said<'a>(&self, polls: impl Iterator<Item = &'a str>, may: impl Fn(&str, bool) -> bool) -> (Json, Json) {
        let (mut said, mut seals) = (Vec::new(), Vec::new());
        for poll in polls {
            let mut words: Vec<_> = self.lines(Book::Votes, poll).iter().filter_map(|line| Some((&line.who, Word::of(line)?))).collect();
            words.retain(|(voter, word)| may(voter, word.seal.is_some()));
            put(&mut said, poll, words.iter().map(|(voter, word)| ((*voter).clone(), word.without_seal())).collect());
            put(&mut seals, poll, words.into_iter().filter_map(|(voter, word)| Some((voter.clone(), word.seal?.into()))).collect());
        }
        (map_of(said), map_of(seals))
    }

    /// Lets go of the votes of more polls than are kept: first of those whose message is not here, the oldest first.
    pub(super) fn drop_polls(&mut self, mut is_here: impl FnMut(&str) -> bool) {
        while self.books[Book::Votes as usize].order.len() > POLLS {
            let gone = self.all(Book::Votes).find(|poll| !is_here(poll)).or_else(|| self.all(Book::Votes).next());
            gone.map(str::to_owned).iter().for_each(|poll| self.drop_all(Book::Votes, poll));
        }
    }
}

/// Adds a map to one, where there is anything in it.
fn put(to: &mut Vec<(String, Json)>, name: &str, all: Vec<(String, Json)>) {
    if !all.is_empty() {
        to.push((name.into(), map_of(all)));
    }
}

/// What a reaction's line goes by. No emoji has a space in it.
fn by_emoji(person: &str, emoji: &str) -> String {
    format!("{person} {emoji}")
}
fn person_and_emoji(who: &str) -> (&str, &str) {
    who.rsplit_once(' ').unwrap_or((who, ""))
}

/// Deletions, tips, names, and what is marked.
impl Books {
    /// Notes that a message was taken away. A deletion that is signed stays, whatever comes after it.
    pub fn bury(&mut self, it: &Deletion) {
        let had = self.deletion(&it.id).unwrap_or_default();
        if had.seal.is_some() {
            return;
        }
        let mut said = vec![("id".into(), it.id.as_str().into()), ("by".into(), it.by.as_str().into())];
        said.extend(it.seal.iter().map(|seal| ("sl".into(), seal.as_str().into())));
        said.extend(it.writer.iter().chain(&had.writer).take(1).map(|writer| ("of".into(), writer.as_str().into())));
        self.write(Book::Deleted, &it.id, "", map_of(said).to_string());
    }
    pub fn deletion(&self, id: &str) -> Option<Deletion> {
        deletion_in(&Json::read(&self.line(Book::Deleted, id, "")?.said)?)
    }
    /// The newest at the end.
    pub fn deletions(&self) -> Vec<Deletion> {
        self.all(Book::Deleted).filter_map(|id| self.deletion(id)).collect()
    }

    /// Whether this very message was taken away: by its writer too, for somebody else may give theirs the same id.
    pub fn took_away(&self, it: &Message) -> bool {
        self.deletion(&it.id).is_some_and(|gone| gone.writer.as_ref() == Some(&it.author))
    }

    /// Notes a tip that somebody said they made. Whether it is one, and was not here.
    pub fn tip(&mut self, message: &str, tip: &Tip) -> bool {
        is_hex(&tip.id, 32)
            && (1..=1_000_000).contains(&tip.n)
            && self.line(Book::Tips, message, &tip.id).is_none()
            && self.write(Book::Tips, message, &tip.id, json!({"id": tip.id.as_str(), "by": tip.by.as_str(), "n": tip.n}).to_string())
    }
    pub fn tips(&self, message: &str) -> Vec<Tip> {
        self.lines(Book::Tips, message).iter().filter_map(|line| tip_in(&Json::read(&line.said)?)).collect()
    }

    /// Notes the username a person goes by, for when they are not in the room. Whether it is another than before.
    pub fn name(&mut self, person: &str, name: &str) -> bool {
        let new = !name.is_empty() && name.len() <= LONGEST && self.name_of(person) != Some(name);
        new && self.write(Book::Names, person, "", name.into())
    }
    pub fn name_of(&self, person: &str) -> Option<&str> {
        self.line(Book::Names, person, "").map(|line| line.said.as_str())
    }
    /// Notes what a person's profile wears, a JSON map. Whether that is anything else than before.
    pub fn wear(&mut self, person: &str, worn: &str) -> bool {
        match self.worn_by(person) {
            had if worn == had.unwrap_or("{}") => false,
            _ if worn == "{}" => self.strike(Book::Worn, person, ""),
            _ => worn.len() <= LONGEST && self.write(Book::Worn, person, "", worn.into()),
        }
    }
    pub fn worn_by(&self, person: &str) -> Option<&str> {
        self.line(Book::Worn, person, "").map(|line| line.said.as_str())
    }

    /// Marks messages as the circle's own, or as written by someone who is in it.
    pub fn mark<'a>(&mut self, book: Book, ids: impl IntoIterator<Item = &'a str>) {
        for id in ids {
            if !self.is_marked(book, id) {
                self.write(book, id, "", String::new());
            }
        }
    }
    pub fn is_marked(&self, book: Book, id: &str) -> bool {
        self.line(book, id, "").is_some()
    }
    /// Has the messages the circle's alone be marked from now on, beginning with these. The first time a space is seen
    /// to be open to websites that is all it holds, for it is from before.
    pub fn know_inside<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) {
        self.mark(Book::Inside, std::iter::once("").chain(ids));
    }
    pub fn knows_inside(&self) -> bool {
        self.all(Book::Inside).next().is_some()
    }
}

pub fn deletion_in(it: &Json) -> Option<Deletion> {
    let text = |name| it.get_str(name).map(str::to_owned);
    Some(Deletion { id: text("id")?, by: text("by")?, seal: text("sl"), writer: text("of") })
}
pub fn tip_in(it: &Json) -> Option<Tip> {
    Some(Tip { id: it.get_str("id")?.into(), by: it.get_str("by")?.into(), n: it.get("n")?.int()? })
}

/// What waits for a moderator, and who let what through.
impl Books {
    /// Holds a message back, or has the one that is held say something else. Of too many the one written first goes: its id.
    pub fn hold(&mut self, message: &Message) -> Option<String> {
        let said = serde_json::to_string(message).expect("a message can be written");
        self.write(Book::Held, &message.id, "", said);
        let first = (self.books[Book::Held as usize].order.len() > HELD).then(|| self.held().swap_remove(0).id)?;
        self.strike(Book::Held, &first, "");
        Some(first)
    }
    /// What is held, by when it was written.
    pub fn held(&self) -> Vec<Message> {
        let mut all: Vec<_> = self.all(Book::Held).filter_map(|id| self.held_message(id)).collect();
        all.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| units::order(&a.id, &b.id)));
        all
    }
    pub fn held_message(&self, id: &str) -> Option<Message> {
        serde_json::from_str(&self.line(Book::Held, id, "")?.said).ok()
    }
    /// Holds a message no longer.
    pub fn let_go(&mut self, id: &str) -> Option<Message> {
        let it = self.held_message(id)?;
        self.strike(Book::Held, id, "");
        Some(it)
    }

    /// Takes a moderator's signed word that lets a message through, as it is said (`m` the message, `by` whom, `e` as
    /// edited when, `h` with which words). Whether it says more than the one held of them on that message.
    pub fn approve(&mut self, it: &Json) -> bool {
        let (Some(message), Some(by), Some(new)) = (it.get_str("m"), it.get_str("by"), approved(it)) else { return false };
        let had = self.line(Book::Approvals, message, by).and_then(|line| Json::read(&line.said));
        if had.as_ref().and_then(approved).is_some_and(|had| had.0 > new.0 || had == new) {
            return false;
        }
        // Theirs stands last now, and of too many the first goes.
        self.strike(Book::Approvals, message, by);
        if self.lines(Book::Approvals, message).len() >= SIGNERS {
            let first = self.lines(Book::Approvals, message)[0].who.clone();
            self.strike(Book::Approvals, message, &first);
        }
        self.write(Book::Approvals, message, by, it.to_string())
    }
    /// What lets a message through, the newest at the end.
    pub fn approvals(&self, message: &str) -> Vec<Json> {
        self.lines(Book::Approvals, message).iter().filter_map(|line| Json::read(&line.said)).collect()
    }
}

/// What an approval lets through: a message as it stood when edited then, with these words.
fn approved(it: &Json) -> Option<(i64, &str)> {
    Some((it.get("e")?.int()?, it.get("h")?.str()?))
}

/// What is on its way: [`Book::Awaiting`], [`Book::Unsent`], [`Book::Unsaid`] and [`Book::Signing`].
impl Books {
    /// Puts a packet at the end of those that wait, and says where. Of too many the first is given back.
    pub fn queue(&mut self, book: Book, what: &Json, keep: bool, reaction: bool) -> (i64, Option<Packet>) {
        let of = &self.books[book as usize];
        let (place, full) = (of.last + 1, of.order.len() >= book.most(self.messages));
        let first = self.each(book).next().filter(|_| full).and_then(|it| packet_in(book, it));
        let said = match book {
            Book::Awaiting => json!({"w": what.clone(), "receipt": true}),
            Book::Unsent => json!({"w": what.clone(), "r": reaction}),
            _ => json!({"w": what.clone(), "k": keep, "r": reaction}),
        };
        self.write(book, &place.to_string(), "", said.to_string());
        (place, first)
    }
    pub fn first(&self, book: Book) -> Option<Packet> {
        self.each(book).find_map(|it| packet_in(book, it))
    }
    /// All that wait, the first first.
    pub fn waiting(&self, book: Book) -> Vec<Packet> {
        self.each(book).filter_map(|it| packet_in(book, it)).collect()
    }
    /// One waits no longer. Whether it did.
    pub fn sent(&mut self, book: Book, place: i64) -> bool {
        self.strike(book, &place.to_string(), "")
    }
}

fn packet_in(book: Book, (place, line): (&str, &Line)) -> Option<Packet> {
    let Json::Map(mut it) = Json::read(&line.said)? else { return None };
    let is = |name: &str| it.get(name).and_then(Json::bool) == Some(true);
    // What went or waits for the relay is for it to keep, or it would not be here.
    let (keep, reaction) = (is("k") || matches!(book, Book::Awaiting | Book::Unsent), is("r"));
    Some(Packet { place: place.parse().ok()?, what: it.remove("w")?, keep, reaction })
}

/// Papers.
impl Books {
    /// Takes a signed paper, as it is written, where it is newer than the one held.
    pub fn take_paper(&mut self, paper: Paper, rank: &Rank, words: &str) -> bool {
        let held = self.line(Book::Papers, paper.name(), "").and_then(|line| Json::read(&line.said));
        if let Some([epoch, version, signature, _]) = held.as_ref().and_then(Json::list)
            && let (Some(epoch), Some(version), Some(signature)) = (epoch.int(), version.int(), signature.str())
            && !rank.is_over(&Rank { epoch, version, signature })
        {
            return false;
        }
        self.set_paper(paper, rank, words)
    }
    /// Takes a paper whatever is held: the one that is was signed by someone who may not any more.
    pub fn set_paper(&mut self, paper: Paper, rank: &Rank, words: &str) -> bool {
        let said = json!([rank.epoch, rank.version, rank.signature, words]);
        self.write(Book::Papers, paper.name(), "", said.to_string())
    }
    /// A paper as it was written.
    pub fn paper(&self, paper: Paper) -> Option<String> {
        let said = Json::read(&self.line(Book::Papers, paper.name(), "")?.said)?;
        said.list()?.last()?.str().map(Into::into)
    }
}
