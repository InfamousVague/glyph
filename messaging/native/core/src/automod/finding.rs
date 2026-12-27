//! What of the lexicon is in a text, and in a name.
use super::Kind;
use super::lexicon::{Lexicon, Term, hidden};
use super::reading::{Form, Reading, Word};
use super::words::{from_each_run, is_starred};
use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet};

/// A phrase run together has this many letters at least.
const RUN_TOGETHER: usize = 7;
/// Forms for no more than the worst words are not looked into.
const WORST: u8 = 4;

/// A word of the lexicon that a word of a text may be.
struct Known {
    number: usize,
    /// The severity from which it counts.
    least: u8,
    starred: bool,
    /// As the word most likely reads.
    likely: bool,
}

/// The places of a text's words in the order they are looked through, what each may be, and whether they are the text's
/// own: where a "don't" before one takes it back, and two may be one that is split.
struct Line<'a> {
    reading: &'a Reading<'a>,
    known: &'a [Vec<Known>],
    places: &'a [usize],
    own: bool,
}

impl Line<'_> {
    /// The words to look through, each by where it is in the line and in the text.
    fn words(&self) -> impl Iterator<Item = (usize, usize)> {
        self.places.iter().copied().enumerate().filter(|&(_, place)| !self.reading.words[place].cleared)
    }

    /// Whether `term`, found from `at` on in a word read in a way that counts from `least`, counts here.
    fn counts(&self, lexicon: &Lexicon, term: &Term, at: usize, least: u8) -> bool {
        let before = |phrase: &Vec<String>| at.checked_sub(phrase.len()).map(|from| &self.places[from..at]);
        let says = |phrase| before(phrase).is_some_and(|words| words.iter().zip(phrase).all(|(&word, text)| self.reading.words[word].text() == text));
        least <= term.severity && !(self.own && term.negatable && lexicon.negations.iter().any(says))
    }

    /// The words from `at` on where they are the phrase that `term` is, the first of them known to be.
    fn phrase(&self, term: &Term, at: usize) -> Option<String> {
        let places = self.places.get(at..at + term.phrase.len())?;
        let may = |word: usize, words: &[usize]| {
            !self.reading.words[word].cleared
                && self.known[word].iter().any(|known| known.least <= term.severity && words.binary_search(&known.number).is_ok())
        };
        let all = places.iter().zip(&term.phrase).skip(1).all(|(&word, words)| may(word, words));
        all.then(|| places.iter().map(|&word| self.reading.words[word].text()).collect::<Vec<_>>().join(" "))
    }
}

impl Lexicon {
    /// Which of the lexicon's words `word` may be.
    fn known(&self, word: &Word) -> Vec<Known> {
        let mut all = Vec::new();
        for (at, form) in word.forms.iter().enumerate() {
            let known = |number, starred| Known { number, least: form.least, starred, likely: at == 0 };
            let before = all.len();
            self.words.at_start(&form.text, &mut |number, rest| {
                if self.ends(number, rest) {
                    all.push(known(number, false));
                }
            });
            if all.len() > before && self.allows(&form.text) {
                all.truncate(before);
            }
            if form.text.contains('*') {
                let letters: Vec<_> = form.text.chars().collect();
                let same = self.by_length.get(letters.len()).into_iter().flatten();
                all.extend(same.filter(|(_, word)| is_starred(&letters, word)).map(|(number, _)| known(*number, true)));
            }
        }
        all
    }

    /// The terms in a text, by their numbers, each with what to show for it; and the scams.
    pub fn found(&self, reading: &Reading) -> (BTreeMap<usize, String>, Vec<usize>) {
        let known: Vec<_> = reading.words.iter().map(|word| self.known(word)).collect();
        let line = |places, own| Line { reading, known: &known, places, own };
        let lines = [line(&*reading.plain, true), line(&reading.joined, true), line(&reading.linked, false)];
        let mut found = BTreeMap::new();
        for line in &lines {
            for (at, place) in line.words() {
                let mut take = |number: usize, least| {
                    let term = &self.terms[number];
                    if !found.contains_key(&number) && line.counts(self, term, at, least) {
                        found.insert(number, term.shown.clone());
                    }
                };
                let counts = |it: &&Known| self.terms.get(it.number).is_some_and(|term| !it.starred || term.severity >= 3);
                known[place].iter().filter(counts).for_each(|it| take(it.number, it.least));
                self.held(&reading.words[place], &mut take);
                for (it, &number) in known[place].iter().flat_map(|it| self.openers[it.number].iter().map(move |number| (it, number))) {
                    let term = &self.terms[number];
                    if !found.contains_key(&number) {
                        let words = line.phrase(term, at).filter(|_| line.counts(self, term, at, it.least));
                        found.extend(words.map(|words| (number, words)));
                    }
                }
            }
        }
        for line in &lines {
            for (at, place) in line.words() {
                for form in &reading.words[place].forms {
                    self.run_together(&form.text, false, &mut |number| {
                        let term = &self.terms[number];
                        if term.severity >= 3 && !found.contains_key(&number) && line.counts(self, term, at, form.least) {
                            found.insert(number, form.text.to_string());
                        }
                    });
                }
            }
            if line.own {
                self.pairs(line, &mut |number| _ = found.entry(number).or_insert_with(|| self.terms[number].shown.clone()));
            }
        }
        (found, self.scams_in(reading, &known))
    }

    /// The scams whose words are all in a text, by their places in the lexicon.
    fn scams_in(&self, reading: &Reading, known: &[Vec<Known>]) -> Vec<usize> {
        let said: BTreeSet<_> =
            reading.plain.iter().flat_map(|&word| &known[word]).filter(|it| it.likely && !it.starred).map(|it| it.number).collect();
        let any = |words: &Vec<usize>| words.iter().any(|word| said.contains(word));
        (0..self.scams.len()).filter(|&at| self.scams[at].all.iter().all(any) && !self.scams[at].none.iter().any(any)).collect()
    }

    /// The first term of the lexicon that makes a name unfit to show, of the kinds `looked_for`, and the word to show for it.
    pub fn unfit(&self, name: &Word, looked_for: impl Fn(Kind) -> bool) -> Option<(Kind, String)> {
        let mut first: Option<(usize, String)> = None;
        let mut take = |number: usize, shown: &str| {
            if first.as_ref().is_none_or(|(had, _)| number < *had) {
                first = Some((number, hidden(shown)));
            }
        };
        let fits = |term: &Term, form: &Form| form.least <= term.severity.max(1) && looked_for(term.kind);
        for form in &name.forms {
            let fine = LazyCell::new(|| self.allows(&form.text));
            for (at, from) in from_each_run(&form.text).enumerate() {
                self.names.at_start(from, &mut |number, rest| {
                    let term = &self.terms[number];
                    let whole = at == 0 && self.ends(number, rest);
                    if (whole || term.names == Some(true) && form.least < WORST) && fits(term, form) && !*fine {
                        take(number, &term.flat);
                    }
                });
            }
            if form.text.contains('*') {
                let letters: Vec<_> = form.text.chars().collect();
                for (number, term) in self.terms.iter().enumerate().filter(|(_, term)| term.severity >= 3 && fits(term, form)) {
                    let long = term.flat.chars().count();
                    let starred = match term.names {
                        Some(true) => form.least < WORST && letters.windows(long).any(|letters| is_starred(letters, &term.flat)),
                        Some(false) => is_starred(&letters, &term.flat),
                        None => false,
                    };
                    if starred {
                        take(number, &term.flat);
                    }
                }
            }
        }
        for form in &name.forms {
            for (at, _) in form.text.char_indices() {
                self.run_together(&form.text[at..], true, &mut |number| {
                    let term = &self.terms[number];
                    if term.severity >= WORST && fits(term, form) {
                        take(number, &form.text);
                    }
                });
            }
        }
        first.map(|(number, shown)| (self.terms[number].kind, shown))
    }

    /// The words that are looked for inside others and are in one of `word`'s forms.
    fn held(&self, word: &Word, met: &mut impl FnMut(usize, u8)) {
        for form in word.forms.iter().filter(|form| form.least < WORST) {
            let fine = LazyCell::new(|| self.allows(&form.text));
            for from in from_each_run(&form.text) {
                self.inside.at_start(from, &mut |term, _| {
                    if !*fine {
                        met(term, form.least);
                    }
                });
            }
        }
    }

    /// The worst words that each two words side by side are, run together: "nig ger".
    fn pairs(&self, line: &Line, met: &mut impl FnMut(usize)) {
        let mut look = |text: &str| {
            self.worst.at_start(text, &mut |term, rest| {
                if self.ends(term, rest) && !self.allows(text) {
                    met(term);
                }
            });
            if text.contains('*') {
                let letters: Vec<_> = text.chars().collect();
                let starred = self.worst_runs.iter().filter(|(term, _)| is_starred(&letters, &self.terms[*term].flat));
                starred.for_each(|(term, _)| met(*term));
            }
        };
        let mut both = String::new();
        for two in line.places.windows(2) {
            let [a, b] = [&line.reading.words[two[0]], &line.reading.words[two[1]]];
            if a.cleared || b.cleared {
                continue;
            }
            both.clear();
            both.push_str(a.text());
            both.push_str(b.text());
            look(&both);
            let digits = (a.with_digits(), b.with_digits());
            if digits != (None, None) {
                let both = [digits.0.unwrap_or(a.text()), digits.1.unwrap_or(b.text())].concat();
                self.unmasked(&both).iter().for_each(|unmasked| look(unmasked));
            }
        }
    }

    /// The phrases `text` is the words of, run together ("killyourself"), with no more after them than a suffix; or,
    /// `inside`, those it begins with.
    fn run_together(&self, text: &str, inside: bool, met: &mut impl FnMut(usize)) {
        if text.len() < RUN_TOGETHER {
            return;
        }
        self.words.exactly(text, &mut |word, rest| {
            for &number in &self.openers[word] {
                if self.goes_on(number, 1, text, rest, inside) {
                    met(number);
                }
            }
        });
    }

    /// Whether `rest`, the end of `text`, is the words of a phrase from the one at `at` on.
    fn goes_on(&self, number: usize, at: usize, text: &str, rest: &str, inside: bool) -> bool {
        let Some(words) = self.terms[number].phrase.get(at) else {
            return text[..text.len() - rest.len()].chars().count() >= RUN_TOGETHER && (inside || self.ends(number, rest));
        };
        let mut goes_on = false;
        self.words.exactly(rest, &mut |word, rest| {
            goes_on = goes_on || words.binary_search(&word).is_ok() && self.goes_on(number, at + 1, text, rest, inside);
        });
        goes_on
    }
}
