//! What the automod looks for, and how each letter is read. All of it is said in `lexicon.json`, the file every Uplink
//! library goes by, and made ready once.
use super::words::{Words, runs};
use super::{KINDS, Kind, LEVELS};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

pub static LEXICON: LazyLock<Lexicon> = LazyLock::new(|| Lexicon::of(serde_json::from_str(include_str!("lexicon.json")).expect("the lexicon")));

/// The file, as far as it is used as it stands.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Written {
    #[serde(flatten)]
    letters: Letters,
    hiders: String,
    levels: HashMap<String, Weights>,
    limits: Limits,
    suffixes: HashSet<String>,
    you: HashSet<String>,
    allow: HashSet<String>,
    allow_phrases: Vec<String>,
    negations: Vec<String>,
    negatable: Vec<String>,
    sets: HashMap<String, Vec<String>>,
    terms: Vec<WrittenTerm>,
    combos: Vec<WrittenScam>,
}

/// How letters are read. Of all of them only `loose` has small Latin letters to be read as others, and nothing of ASCII is
/// dropped or folded.
#[derive(Deserialize)]
pub struct Letters {
    /// Never seen: ranges, in order.
    pub drop: Vec<(u32, u32)>,
    /// What stands between words, of all that is no ASCII: ranges, in order.
    pub breaks: Vec<(u32, u32)>,
    /// Marks inside a word that may stand for a letter of it, all of them ASCII.
    pub symbols: String,
    /// Symbols that may stand between all the letters of a word.
    pub apart: String,
    /// The letters that digits and symbols stand for, first and second.
    pub leet: HashMap<char, char>,
    pub leet2: HashMap<char, char>,
    /// Letters that a word may be misspelled with, and those they are there for.
    pub loose: HashMap<char, char>,
    pub respell: Vec<(String, String)>,
    pub homoglyphs: HashMap<char, char>,
    pub fold: HashMap<char, String>,
}

/// From which severity a level holds a message, and from which it blocks it.
#[derive(Clone, Copy, Deserialize)]
pub struct Weights {
    pub hold: u8,
    pub block: u8,
}

#[derive(Deserialize)]
pub struct Limits {
    pub links: usize,
    pub mentions: usize,
    pub repeat: usize,
}

#[derive(Deserialize)]
struct WrittenTerm {
    /// The word, or a phrase: each word of it one word, a few of them between `|`, or a set's between braces.
    t: String,
    c: String,
    s: u8,
    /// Looked for inside longer words too.
    #[serde(default)]
    x: bool,
    n: Option<String>,
    #[serde(default)]
    sx: Vec<String>,
}

#[derive(Deserialize)]
struct WrittenScam {
    all: Vec<Vec<String>>,
    #[serde(default)]
    none: Vec<Vec<String>>,
    c: String,
    s: u8,
}

/// Something looked for: a word, or a phrase.
pub struct Term {
    pub kind: Kind,
    /// 0 to 4. What is 0 is fine to say, and no name.
    pub severity: u8,
    /// The words each word of a phrase may be, by their numbers, in order; none for a word alone.
    pub phrase: Vec<Vec<usize>>,
    /// The ends it may have besides those any word may.
    pub suffixes: Vec<String>,
    /// A "don't" before it takes it back.
    pub negatable: bool,
    /// In one word, and that with its middle hidden.
    pub flat: String,
    pub shown: String,
    /// Whether names are looked at for it, and whether inside their words too.
    pub names: Option<bool>,
}

/// Words that together make a scam: one of each of `all`, and none of `none`.
pub struct Scam {
    pub all: Vec<Vec<usize>>,
    pub none: Vec<Vec<usize>>,
    pub kind: Kind,
    pub severity: u8,
}

pub struct Lexicon {
    pub letters: Letters,
    /// Marks that only part the letters of a word, or stand for one of them: in order.
    pub hiders: Vec<char>,
    pub levels: [Weights; 4],
    pub limits: Limits,
    pub you: HashSet<String>,
    pub terms: Vec<Term>,
    pub scams: Vec<Scam>,
    pub negations: Vec<Vec<String>>,
    /// The phrases no word of which is looked for, by their first word: the words after it.
    pub cleared: HashMap<String, Vec<Vec<String>>>,
    /// Every word of the terms, the phrases and the scams. A term that is a word has the number of the term. The rest come
    /// after the terms, each once.
    pub words: Words,
    /// The same by how many letters they have, for a word with letters starred out.
    pub by_length: Vec<Vec<(usize, String)>>,
    /// For each word, the phrases that may begin with it.
    pub openers: Vec<Vec<usize>>,
    /// The words looked for inside others.
    pub inside: Words,
    /// Of those, the worst of six letters or more: looked for in two words run together, and where digits stand for vowels.
    pub worst: Words,
    pub worst_runs: Vec<(usize, Vec<(char, usize)>)>,
    /// The terms names are looked at for, each in one word.
    pub names: Words,
    suffixes: HashSet<String>,
    allow: HashSet<String>,
}

fn split(phrase: &str) -> Vec<String> {
    phrase.split(' ').map(String::from).collect()
}

/// A word with its middle letters hidden: "n****r".
pub fn hidden(word: &str) -> String {
    let middle = word.chars().count().saturating_sub(2);
    word.chars().enumerate().map(|(at, c)| if (1..=middle).contains(&at) { '*' } else { c }).collect()
}

impl Lexicon {
    fn of(from: Written) -> Self {
        let kind = |name: &str| Kind::ALL[KINDS.iter().position(|kind| *kind == name).expect("a kind")];
        let mut it = Self {
            letters: from.letters,
            hiders: BTreeSet::from_iter(from.hiders.chars()).into_iter().collect(),
            levels: LEVELS.map(|level| from.levels[level]),
            limits: from.limits,
            you: from.you,
            terms: vec![],
            scams: vec![],
            negations: from.negations.iter().map(|phrase| split(phrase)).collect(),
            cleared: HashMap::new(),
            words: Words::default(),
            by_length: vec![],
            openers: vec![vec![]; from.terms.len()],
            inside: Words::default(),
            worst: Words::default(),
            worst_runs: vec![],
            names: Words::default(),
            suffixes: from.suffixes,
            allow: from.allow,
        };
        for phrase in from.allow_phrases {
            let mut words = split(&phrase);
            it.cleared.entry(words.remove(0)).or_default().push(words);
        }
        let mut numbers = HashMap::new();
        for (at, term) in from.terms.into_iter().enumerate() {
            let phrase: Vec<_> = if term.t.contains(' ') {
                let set = |part: &str| part.strip_prefix('{')?.strip_suffix('}').map(|name| from.sets.get(name).cloned().unwrap_or_default());
                let words = |part: &str| set(part).unwrap_or_else(|| part.split('|').map(String::from).collect());
                term.t.split(' ').map(|part| it.numbered(&mut numbers, words(part))).collect()
            } else {
                it.add(&term.t, at);
                vec![]
            };
            for &word in phrase.first().into_iter().flatten() {
                it.openers[word].push(at);
            }
            let flat = term.t.replace(' ', "");
            let long = flat.chars().count();
            if term.x && phrase.is_empty() {
                it.inside.add(&flat, at);
                if term.s == 4 && long >= 6 {
                    it.worst.add(&flat, at);
                    it.worst_runs.push((at, runs(&flat)));
                }
            }
            let names = term.n.filter(|_| !flat.contains('{')).map(|way| way == "sub" && long >= 4);
            if names.is_some() {
                it.names.add(&flat, at);
            }
            it.terms.push(Term {
                kind: kind(&term.c),
                severity: term.s,
                phrase,
                suffixes: term.sx,
                negatable: from.negatable.contains(&term.c),
                shown: hidden(&flat),
                flat,
                names,
            });
        }
        for scam in from.combos {
            let mut groups = |all: Vec<Vec<String>>| all.into_iter().map(|words| it.numbered(&mut numbers, words)).collect();
            let (all, none) = (groups(scam.all), groups(scam.none));
            it.scams.push(Scam { all, none, kind: kind(&scam.c), severity: scam.s });
        }
        it
    }

    fn add(&mut self, word: &str, number: usize) {
        self.words.add(word, number);
        let long = word.chars().count();
        if self.by_length.len() <= long {
            self.by_length.resize(long + 1, vec![]);
        }
        self.by_length[long].push((number, word.into()));
    }

    /// The numbers of some words, in order. A new one gets the next.
    fn numbered(&mut self, numbers: &mut HashMap<String, usize>, words: Vec<String>) -> Vec<usize> {
        let mut all: Vec<_> = words
            .into_iter()
            .map(|word| {
                numbers.get(&word).copied().unwrap_or_else(|| {
                    let number = self.openers.len();
                    self.openers.push(vec![]);
                    self.add(&word, number);
                    numbers.insert(word, number);
                    number
                })
            })
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Whether a word may end in `rest`: in nothing more, or a suffix.
    pub fn is_end(&self, rest: &str) -> bool {
        rest.is_empty() || self.suffixes.contains(rest)
    }

    /// Whether word `number` may, which can have suffixes of its own.
    pub fn ends(&self, number: usize, rest: &str) -> bool {
        self.is_end(rest) || self.terms.get(number).is_some_and(|term| term.suffixes.iter().any(|end| end == rest))
    }

    /// Whether this is a word that is fine, whatever it begins with or holds.
    pub fn allows(&self, word: &str) -> bool {
        self.allow.contains(word)
    }
}
