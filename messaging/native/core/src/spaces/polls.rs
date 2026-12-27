//! Polls: a message's words are the question, and everyone who may write there votes. Each device counts the votes it has.
use super::{put, start};
use crate::json::{Json, Map};
use crate::text::units;
use crate::time::HOUR;
use std::collections::HashMap;

pub const LEAST: usize = 2;
pub const MOST: usize = 10;
/// The most units of an answer, and of the question.
const ANSWER_MOST: usize = 80;
pub const QUESTION_MOST: usize = 300;
/// What a poll that gathers people asks, word for word: an app that knows no gathering shows it as a poll.
const GATHERING: [&str; 2] = ["Count me in", "Can’t make it"];
/// How long a gathering is waited for.
pub(super) const WAIT_MOST: i64 = 4 * HOUR;

#[derive(Clone, Debug, PartialEq)]
pub struct Poll {
    pub options: Vec<String>,
    /// Whether more than one may be chosen.
    pub multi: bool,
    /// How many people it waits for, and until when, as it came.
    pub gathering: Option<(i64, i64)>,
    /// Whether everyone sees who chose what, as whoever votes is told. The message says it, not the poll.
    pub shown: bool,
}

/// What one person chose, by the answers' places, and when.
#[derive(Clone, Debug, PartialEq)]
pub struct Vote {
    pub choices: Vec<i64>,
    pub at: i64,
}

#[derive(Debug, Default, PartialEq)]
pub struct Tally {
    /// Who chose each answer, the first to do so first: by the id they last voted under, and this device's person by `me`.
    pub people: Vec<Vec<String>>,
    pub voters: usize,
    /// What this device's person chose.
    pub mine: Vec<usize>,
}

impl Poll {
    pub fn read(j: &Json, shown: bool) -> Option<Self> {
        let options = j.get("o")?.list()?.iter().take(MOST).filter_map(|it| answer(&it.text()?)).collect();
        let gathering = match j.get("g").and_then(Json::list) {
            Some([needed, until]) => needed.int().zip(until.int()),
            _ => None,
        };
        Self { options, multi: j.get("m").is_some_and(Json::is_one), gathering, shown }.whole()
    }

    pub fn write(&self) -> Json {
        let mut out = Map::default();
        out.set("o", self.options.iter().map(|it| &**it).collect::<Vec<_>>());
        put(&mut out, "m", self.multi.then_some(1));
        put(&mut out, "g", self.gathering.map(|(needed, until)| vec![needed, until]));
        out.into()
    }

    fn whole(self) -> Option<Self> {
        (self.options.len() >= LEAST).then_some(self)
    }

    /// The people it waits for and until when, where a poll posted at `posted` is a gathering.
    pub fn gathering_at(&self, posted: i64) -> Option<(i64, i64)> {
        let asks = !self.multi && self.options == GATHERING;
        self.gathering.filter(|(needed, until)| asks && (2..=12).contains(needed) && *until > posted && until.saturating_sub(posted) <= WAIT_MOST)
    }

    /// `choices` as this poll allows them: each an answer it has, once, and one alone where no more may be chosen.
    pub fn allowed(&self, choices: &[i64]) -> Vec<usize> {
        let mut out = Vec::new();
        for choice in choices.iter().filter_map(|it| usize::try_from(*it).ok()) {
            if choice < self.options.len() && !out.contains(&choice) && (self.multi || out.is_empty()) {
                out.push(choice);
            }
        }
        out.sort_unstable();
        out
    }

    /// Counts `votes`, each with the id it was given under. A person's latest is theirs, whichever of their devices they
    /// voted on (`person_of` says whose an id is), and one for nothing takes theirs back.
    pub fn tally<'a>(&self, votes: impl IntoIterator<Item = (&'a str, &'a Vote)>, person_of: impl Fn(&str) -> String, me: &str) -> Tally {
        let mut latest: HashMap<String, (&str, &Vote)> = HashMap::new();
        for (id, vote) in votes {
            latest
                .entry(person_of(id))
                .and_modify(|had| {
                    if vote.at > had.1.at {
                        *had = (id, vote)
                    }
                })
                .or_insert((id, vote));
        }
        let own = person_of(me);
        let mine = latest.get(&own).map_or_else(Vec::new, |(_, vote)| self.allowed(&vote.choices));
        let mut latest: Vec<_> = latest.into_iter().collect();
        latest.sort_by(|(a, (_, x)), (b, (_, y))| x.at.cmp(&y.at).then_with(|| units::order(a, b)));
        let mut out = Tally { people: vec![Vec::new(); self.options.len()], voters: 0, mine };
        for (person, (id, vote)) in latest {
            let chosen = self.allowed(&vote.choices);
            out.voters += usize::from(!chosen.is_empty());
            for choice in chosen {
                out.people[choice].push(if person == own { me } else { id }.into());
            }
        }
        out
    }
}

/// An answer as it is kept; none for a blank one.
fn answer(text: &str) -> Option<String> {
    let it = units::trim(text);
    (!it.is_empty()).then(|| start(it, ANSWER_MOST))
}
