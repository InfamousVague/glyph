//! What else goes with a topic, and what of it may change what was planned: found by the words, times and places in it, here on
//! the device and by no model.
use super::topics::{Ref, Topics, may_be_in};
pub mod watch;
use crate::text::letters::is_word;
use crate::text::{is_gap, small, units};
use crate::{names, patterns};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

/// How many are suggested for a topic, and how many messages of a chat are looked at, the newest.
pub const MOST: usize = 12;
pub const RECENT: usize = 100;

/// Words that say nothing about what a message is about.
const COMMON: &str = " the this that those with and but our you your they them from for are was were will can what where when how any here \
    there now let just have has had not all its about could would new old meet see got get out into still time today tomorrow please thanks \
    sure instead moved changed updated tonight everyone load more back later also only yes okay really going should ";

patterns! {
    /// 7 pm, 7:30 pm and 19:30.
    CLOCK = r"\b(?:(0?[1-9]|1[0-2])(?::([0-5]\d))?\s*([ap])\.?m\.?\b|([01]?\d|2[0-3]):([0-5]\d)\b)";
    /// "At 7", which may be either.
    BARE = r"\b(?:at|to|by|now|until)\s+(?:[0-9]|1[0-2])\b";
    HALF = r"^(?::|\s*[ap]\.?m)";
    DATE = r"\b(?:monday|tuesday|wednesday|thursday|friday|saturday|sunday|\d{1,4}[-/]\d{1,2}[-/]\d{1,4}|(?:jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sep(?:tember)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\s+\d{1,2})\b";
    PLACE = r"\b(?:(?:north|south|east|west|front|back|rear|main|side|upper|lower)\s+(?:gate|entrance|door|lobby|hall|stage|exit|lot)|(?:room|gate|platform|terminal|table|floor|stage|hall|building)\s+(?:[a-z]?\d+[a-z]?|[a-z]))\b";
    TENTATIVE = r"\?|？|\b(?:maybe|might|could|would|suggest|suggestion|possibly|propose|proposal|if|tentative|thinking|perhaps|what about|how about|not sure)\b";
    CORRECTION = r"\b(?:moved|rescheduled|postponed|cancelled|canceled|delayed|changed|instead|correction|scratch that|new time|new location|no longer|pushed back)\b";
    NEGATED = r"\b(?:not|never|isn(?:'|’)t|wasn(?:'|’)t|hasn(?:'|’)t|unchanged|same as)\b";
}

/// The words of a text that tell what it is about.
fn terms(small: &str) -> HashSet<String> {
    let number = |word: &str| {
        let word = word.strip_suffix("am").or(word.strip_suffix("pm")).unwrap_or(word);
        !word.is_empty() && word.bytes().all(|c| c.is_ascii_digit())
    };
    let words = small.split(|c| !is_word(c)).filter(|word| units::length(word) >= 3 && !number(word));
    words.filter(|word| !COMMON.contains(&format!(" {word} "))).map(str::to_owned).collect()
}

#[derive(Clone, Copy)]
struct Time {
    hour: u32,
    minute: u32,
    /// "At 7" may be in the morning or in the evening.
    either: bool,
}

/// The time a text names last.
fn time(words: &str) -> Option<Time> {
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).fold(0, |sum, c| sum * 10 + u32::from(c - b'0'));
    let clock = CLOCK.all(words).pop().map(|at| {
        let text = &words[at.clone()];
        let minute = text.split_once(':').map_or(0, |(_, minute)| digits(minute));
        let half = text.bytes().find(|c| matches!(c, b'a' | b'p'));
        let hour = half.map_or(digits(text), |half| digits(text) % 12 + if half == b'p' { 12 } else { 0 });
        (at.start, Time { hour, minute, either: false })
    });
    let bare = BARE.all(words).into_iter().rfind(|at| !HALF.is_in(&words[at.end..])).map(|at| {
        let hour = words[at.clone()].rsplit(' ').next().map_or(0, digits);
        (at.start, Time { hour, minute: 0, either: true })
    });
    clock.into_iter().chain(bare).max_by_key(|(at, _)| *at).map(|(_, time)| time)
}

names! {
/// What was changed, as far as the words tell.
pub enum TopicDifference {
    TimeAndPlace,
    Time,
    Place,
    Date,
    Plan,
}
}
pub type Changed = TopicDifference;

/// What a text says that a topic is compared by.
struct Details {
    words: String,
    terms: HashSet<String>,
    time: Option<Time>,
    date: Option<String>,
    place: Option<String>,
    tentative: bool,
    negated: bool,
    correction: bool,
}

impl Details {
    fn of(text: &str) -> Self {
        // The patterns only know ASCII gaps. Keep repeated spaces: the exact
        // wording and a matched place are compared to earlier messages.
        let words: String = text.chars().map(|c| if is_gap(c) { ' ' } else { small(c) }).collect();
        let last = |pattern: &crate::text::patterns::Pattern| pattern.all(&words).pop().map(|at| words[at].to_owned());
        let negated = NEGATED.is_in(&words);
        Self {
            terms: terms(&words),
            time: time(&words),
            date: last(&DATE),
            place: last(&PLACE),
            tentative: TENTATIVE.is_in(&words),
            negated,
            correction: CORRECTION.is_in(&words) && !negated,
            words,
        }
    }

    /// What this says is changed since `before`. A question and a denial change nothing.
    fn changed(&self, before: &Self) -> Option<Changed> {
        if self.tentative || self.negated {
            return None;
        }
        let differ = |a: &Option<String>, b: &Option<String>| a.is_some() && b.is_some() && a != b;
        let time = self.time.zip(before.time).is_some_and(|(b, a)| {
            let of = if a.either || b.either { 12 } else { 24 };
            a.minute != b.minute || a.hour % of != b.hour % of
        });
        let place = differ(&self.place, &before.place);
        Some(match (time, place) {
            (true, true) => Changed::TimeAndPlace,
            (true, false) => Changed::Time,
            (false, true) => Changed::Place,
            _ if differ(&self.date, &before.date) => Changed::Date,
            _ => {
                let again = before.correction && (self.time.is_some() || self.place.is_some());
                return (self.correction && before.words != self.words && !again).then_some(Changed::Plan);
            }
        })
    }

    /// Whether both tell of a time at a place of the same kind: one gate, and another.
    fn same_landmark(&self, other: &Self) -> bool {
        let kind = |it: &Self| it.place.as_ref().filter(|_| it.time.is_some()).and_then(|place| place.rsplit(' ').next().map(str::to_owned));
        kind(self).is_some() && kind(self) == kind(other)
    }
}

/// Something that goes with a topic.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub it: Ref,
    /// What it may change, and how.
    pub changes: Option<(Ref, Changed)>,
    pub score: usize,
}

/// The most telling first.
fn best(hits: &mut Vec<Hit>) {
    hits.sort_by_key(|hit| (hit.changes.is_none(), Reverse(hit.it.at), Reverse(hit.score)));
    hits.truncate(MOST);
}

struct Followed {
    name: String,
    title: HashSet<String>,
    /// Its own messages and those that were not wanted, by id and by version.
    not: HashSet<String>,
    /// What its messages say, the newest first, and the one that was confirmed last.
    examples: Vec<(Ref, Details)>,
    confirmed: Option<usize>,
    edited: usize,
    /// What goes with it, by provider and chat.
    found: HashMap<(String, String), Vec<Hit>>,
}

/// A message to be held against the topics. Which one it is takes four hashes, and is worked out only where its words fit.
pub struct Said<'a> {
    pub at: i64,
    pub words: &'a str,
    pub named: &'a dyn Fn() -> Option<Ref>,
}

/// The topics that ask for more, and what was found for them. It is made anew when they change, or what they are made of
/// does, and then every chat is read again.
#[derive(Default)]
pub struct Suggestions(Vec<Followed>);

impl Suggestions {
    /// `now` is what each of their messages is now and says, where it may be shown.
    pub fn new(topics: &Topics, now: &dyn Fn(&Ref) -> Option<(Ref, String)>) -> Self {
        let followed = topics.0.iter().filter(|topic| topic.suggests).map(|topic| {
            let mut examples: Vec<(Ref, Details)> = topic.refs.iter().filter_map(now).map(|(it, words)| (it, Details::of(&words))).collect();
            examples.reverse();
            let known = |it: &Ref| topic.refs.iter().any(|had| had.version == it.version);
            let later = topic.change.as_ref().map(|(_, later)| later);
            Followed {
                name: topic.name.clone(),
                title: terms(&topic.name.chars().map(small).collect::<String>()),
                not: topic.refs.iter().map(|it| it.id.clone()).chain(topic.dismissed.iter().cloned()).collect(),
                confirmed: examples.iter().position(|(it, _)| Some(&it.version) == later),
                edited: examples.iter().filter(|(it, _)| !known(it)).count(),
                examples,
                found: HashMap::new(),
            }
        });
        Self(followed.collect())
    }

    /// Reads a chat, its newest message first, in place of what was found in it before.
    pub fn read<'a>(&mut self, provider: &str, chat: &str, said: impl Iterator<Item = Said<'a>>) {
        self.forget(provider, chat);
        if self.0.iter().all(|topic| topic.examples.is_empty()) {
            return;
        }
        for said in said.take(RECENT) {
            let details = Details::of(said.words);
            let fits: Vec<_> = self.0.iter().map(|topic| topic.fits(provider, chat, said.at, &details)).collect();
            if fits.iter().all(Option::is_none) || !may_be_in(said.words) {
                continue;
            }
            let Some(it) = (said.named)() else { continue };
            for (topic, (score, changes)) in self.0.iter_mut().zip(fits).filter_map(|(topic, fit)| Some((topic, fit?))) {
                if !topic.not.contains(&it.id) && !topic.not.contains(&it.version) {
                    let hits = topic.found.entry((provider.into(), chat.into())).or_default();
                    hits.push(Hit { it: it.clone(), changes, score });
                    best(hits);
                }
            }
        }
    }

    pub fn forget(&mut self, provider: &str, chat: &str) {
        for topic in &mut self.0 {
            topic.found.remove(&(provider.into(), chat.into()));
        }
    }

    /// What is suggested for a topic.
    pub fn of(&self, name: &str) -> Vec<Hit> {
        let found = self.0.iter().filter(|topic| topic.name == name).flat_map(|topic| topic.found.values());
        let mut hits: Vec<Hit> = found.flatten().cloned().collect();
        // In the same order each time, whichever chat was read first.
        hits.sort_by(|a, b| a.it.id.cmp(&b.it.id));
        best(&mut hits);
        hits
    }

    /// How much there is to look at in a topic: what of it was edited, and what may change it.
    pub fn changes(&self, name: &str) -> usize {
        let edited: usize = self.0.iter().filter(|topic| topic.name == name).map(|topic| topic.edited).sum();
        edited + self.of(name).iter().filter(|hit| hit.changes.is_some()).count()
    }
}

impl Followed {
    /// Whether a message goes with this topic: how well, and what it may change.
    fn fits(&self, provider: &str, chat: &str, at: i64, next: &Details) -> Option<(usize, Option<(Ref, Changed)>)> {
        if self.examples.iter().any(|(it, old)| it.at == at && old.words == next.words) {
            return None;
        }
        let long = |word: &String, least: usize| units::length(word) >= least && !DATE.is_in(word);
        let named = self.title.intersection(&next.terms).count();
        let exact = named > 0 && named == self.title.len() && (named > 1 || self.title.iter().all(|word| long(word, 4)));
        let (mut score, mut changes, mut compared) = (0, None, false);
        for (sample, old) in &self.examples {
            let common: Vec<&String> = old.terms.intersection(&next.terms).collect();
            let same_chat = sample.provider == provider && sample.chat == chat;
            let landmark = next.same_landmark(old);
            // A time or a day alone is in many chats.
            let strong = common.iter().any(|word| long(word, 5)) && (same_chat || next.correction);
            let both = next.time.is_some() && old.time.is_some() || next.place.is_some() && old.place.is_some();
            let together = common.len() + self.title.intersection(&next.terms).filter(|word| !old.terms.contains(*word)).count();
            if !(exact || together >= 2 || strong || landmark || same_chat && next.correction && both) {
                continue;
            }
            score = score.max(named * 3 + common.len() * 2 + usize::from(same_chat) + if landmark { 2 } else { 0 });
            // What comes late may only be context, and a question is no fact: neither replaces what was confirmed.
            let (it, baseline) = self.confirmed.map_or((sample, old), |at| (&self.examples[at].0, &self.examples[at].1));
            if !compared && !baseline.tentative {
                compared = true;
                if at > it.at {
                    changes = next.changed(baseline).map(|how| (it.clone(), how));
                }
            }
        }
        (score > 0).then_some((score, changes))
    }
}
