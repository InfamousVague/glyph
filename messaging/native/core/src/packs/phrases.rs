//! The phrases a pack finds texts with: words as they are, gaps, and a few tokens such as `{digits:4-8}`. A token is as
//! long as what it stands on, or as one of a few ends that it may have, so that no pack can make a text take long.
use super::words::{is_letter, is_plain, is_word, runs, small};
use crate::text::{is_gap, units};

/// The most units of a phrase, the most tokens in one, and how much of a text is looked through.
const LONGEST: usize = 120;
const TOKENS: usize = 4;
const SCAN: usize = 2000;

/// A text as phrases are looked for in it.
pub struct Text {
    letters: Vec<char>,
    small: Vec<char>,
    lower: String,
}

impl Text {
    pub fn of(text: &str) -> Self {
        let letters: Vec<_> = units::cut(text, SCAN).chars().map(usual).collect();
        let lower = letters.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
        Self { small: letters.iter().map(|c| small(*c)).collect(), lower, letters }
    }
    /// All of it that is looked through.
    pub fn whole(&self) -> String {
        self.letters.iter().collect()
    }
    fn said(&self, from: usize, to: usize) -> String {
        units::trim(&self.letters[from..to].iter().collect::<String>()).into()
    }
}

/// The usual gap, quote or dash for one of those that programs put in its place.
fn usual(c: char) -> char {
    match c {
        '\u{a0}' | '\u{2007}' | '\u{202f}' => ' ',
        '\u{2018}' | '\u{2019}' | '\u{201b}' | '\u{2bc}' => '\'',
        '\u{201c}' | '\u{201d}' | '\u{201f}' => '"',
        '\u{2010}'..='\u{2014}' => '-',
        _ => c,
    }
}

/// Where a phrase was found: all of it, and its first token where it has any.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub whole: String,
    pub token: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Phrase {
    pub source: String,
    pieces: Vec<Piece>,
    /// Its longest plain word. A text without it is not looked at any further.
    anchor: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Piece {
    /// Letters as they are, small.
    Words(Vec<char>),
    /// Any number of gaps, one at least.
    Gap,
    Token(Token),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    Digits(usize, usize),
    Number,
    Amount,
    Code(usize, usize),
    Word,
    /// Words of any kind, each with the gap after it.
    Words(usize, usize),
    Url,
    Email,
    Phone,
    Date,
    Time,
}

impl Phrase {
    /// The phrase, or the code of what is wrong with it.
    pub fn read(source: &str) -> Result<Self, &'static str> {
        if source.is_empty() || units::length(source) > LONGEST || !is_plain(source, false) {
            return Err("phrase_bad_text");
        }
        let (mut pieces, plain) = pieces(source).ok_or("phrase_bad_token")?;
        check(&pieces)?;
        // The gap after {words} is theirs.
        let words = pieces.iter().position(|piece| matches!(piece, Piece::Token(Token::Words(..))));
        words.map(|at| pieces.remove(at + 1));
        let long = plain.iter().flat_map(|words| runs(words)).filter(|run| run.len() > 2 && run.is_ascii());
        let anchor = long.reduce(|best, run| if run.len() > best.len() { run } else { best }).map(str::to_ascii_lowercase);
        Ok(Self { source: source.into(), pieces, anchor })
    }
    /// Words a person typed, in which a brace is only one.
    pub fn typed(words: &str) -> Result<Self, &'static str> {
        Self::read(&words.replace('{', "{{").replace('}', "}}"))
    }
    pub fn has_token(&self) -> bool {
        self.pieces.iter().any(|piece| matches!(piece, Piece::Token(_)))
    }
    /// Whether it has no word that a text can be passed over by.
    pub fn is_costly(&self) -> bool {
        self.anchor.is_none()
    }

    /// The first place in a text where it is.
    pub fn find(&self, text: &Text) -> Option<Found> {
        if self.anchor.as_ref().is_some_and(|anchor| !text.lower.contains(anchor.as_str())) {
            return None;
        }
        (0..=text.small.len()).find_map(|at| {
            let (end, token) = self.ends(&text.small, at)?;
            Some(Found { whole: text.said(at, end), token: token.map(|(from, to)| text.said(from, to)) })
        })
    }

    /// Where it ends that begins `at`, and where its first token is. A word at either end of it is a whole one.
    fn ends(&self, text: &[char], at: usize) -> Option<(usize, Option<(usize, usize)>)> {
        if let Some(Piece::Words(first)) = self.pieces.first()
            && is_word(first[0])
            && before(text, at).is_some_and(is_word)
        {
            return None;
        }
        self.rest(text, 0, at)
    }

    fn rest(&self, text: &[char], piece: usize, at: usize) -> Option<(usize, Option<(usize, usize)>)> {
        match self.pieces.get(piece) {
            None => {
                let whole = matches!(self.pieces.last(), Some(Piece::Words(last)) if is_word(last[last.len() - 1]));
                (!whole || !text.get(at).is_some_and(|c| is_word(*c))).then_some((at, None))
            }
            Some(Piece::Words(words)) => text[at..].starts_with(words).then(|| self.rest(text, piece + 1, at + words.len()))?,
            Some(Piece::Gap) => match run(text, at, is_gap) {
                0 => None,
                gaps => self.rest(text, piece + 1, at + gaps),
            },
            Some(Piece::Token(token)) => token.ends(text, at).into_iter().find_map(|end| {
                let (last, _) = self.rest(text, piece + 1, end)?;
                Some((last, Some((at, end))))
            }),
        }
    }
}

/// A phrase as pieces, with its words as they were written; none where what is in braces is no token.
fn pieces(source: &str) -> Option<(Vec<Piece>, Vec<String>)> {
    let (mut pieces, mut plain, mut words) = (Vec::new(), Vec::new(), String::new());
    let mut end = |words: &mut String, pieces: &mut Vec<Piece>| {
        if !words.is_empty() {
            pieces.push(Piece::Words(words.chars().map(small).collect()));
            plain.push(std::mem::take(words));
        }
    };
    let text: String = source.chars().map(usual).collect();
    let mut rest = text.as_str();
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        rest = match c {
            '{' | '}' if after.starts_with(c) => {
                words.push(c);
                &after[1..]
            }
            '{' => {
                let (inside, after) = after.split_once('}')?;
                end(&mut words, &mut pieces);
                pieces.push(Piece::Token(Token::read(inside)?));
                after
            }
            '}' => return None,
            _ if is_gap(c) => {
                end(&mut words, &mut pieces);
                if pieces.last() != Some(&Piece::Gap) {
                    pieces.push(Piece::Gap);
                }
                after
            }
            _ => {
                words.push(c);
                after
            }
        };
    }
    end(&mut words, &mut pieces);
    Some((pieces, plain))
}

/// What the pieces of a phrase must keep to, so that it can be told where each ends.
fn check(pieces: &[Piece]) -> Result<(), &'static str> {
    let at = |at: Option<usize>| at.and_then(|at| pieces.get(at));
    let tokens = || pieces.iter().enumerate().filter_map(|(at, piece)| if let Piece::Token(it) = piece { Some((at, *it)) } else { None });
    let gap = Some(&Piece::Gap);
    if pieces.windows(2).any(|two| matches!(two, [Piece::Token(_), Piece::Token(_)])) {
        return Err("phrase_tokens_touch");
    }
    let words = |piece: Option<&Piece>| if let Some(Piece::Words(it)) = piece { it.clone() } else { Vec::new() };
    let touches = |i: usize| {
        let (before, after) = (words(at(i.checked_sub(1))), words(at(Some(i + 1))));
        [before.last(), after.first()].into_iter().flatten().any(|c| is_word(*c))
    };
    if tokens().any(|(i, _)| touches(i)) {
        return Err("phrase_token_touches_word");
    }
    let many = |which: fn(&Token) -> bool| tokens().filter(|(_, it)| which(it)).count();
    let is_words = |it: &Token| matches!(it, Token::Words(..));
    if tokens().any(|(i, it)| is_words(&it) && (i < 2 || i + 3 > pieces.len() || at(Some(i - 1)) != gap || at(Some(i + 1)) != gap)) {
        return Err("phrase_words_edge");
    }
    if tokens().any(|(i, it)| it == Token::Url && i + 1 < pieces.len() && at(Some(i + 1)) != gap) {
        return Err("phrase_url_followed");
    }
    if many(|_| true) > TOKENS || many(|it| matches!(it, Token::Words(..))) > 1 || many(|it| *it == Token::Url) > 1 {
        return Err("phrase_too_many_tokens");
    }
    let letters = pieces.iter().filter_map(|piece| if let Piece::Words(it) = piece { Some(it) } else { None }).flatten();
    if many(|_| true) == 0 && letters.filter(|c| is_word(**c)).count() < 2 {
        return Err("phrase_too_short");
    }
    Ok(())
}

impl Token {
    /// What stands in braces: a name, and for some how few and how many of it.
    fn read(inside: &str) -> Option<Self> {
        let (name, many) = inside.split_once(':').map_or((inside, None), |(name, many)| (name, Some(many)));
        let number = |text: &str| (matches!(text.len(), 1 | 2) && text.bytes().all(|c| c.is_ascii_digit())).then(|| text.parse().ok())?;
        let many = match many {
            None => None,
            Some(many) => {
                let (few, most) = many.split_once('-').unwrap_or((many, many));
                Some((number(few)?, number(most)?))
            }
        };
        let within = |least, most, usual| Some(many.unwrap_or(usual)).filter(|(few, many)| least <= *few && few <= many && *many <= most);
        match name {
            "digits" => within(1, 24, (1, 24)).map(|(few, many)| Self::Digits(few, many)),
            "code" => within(4, 24, (4, 10)).map(|(few, many)| Self::Code(few, many)),
            "words" => within(0, 4, (1, 3)).map(|(few, many)| Self::Words(few, many)),
            _ if many.is_some() => None,
            "number" => Some(Self::Number),
            "amount" => Some(Self::Amount),
            "word" => Some(Self::Word),
            "url" => Some(Self::Url),
            "email" => Some(Self::Email),
            "phone" => Some(Self::Phone),
            "date" => Some(Self::Date),
            "time" => Some(Self::Time),
            _ => None,
        }
    }

    /// Where it can end that begins `at`, the likeliest first.
    fn ends(self, text: &[char], at: usize) -> Vec<usize> {
        match self {
            Self::Digits(few, many) => digits(text, at).filter(|run| (few..=many).contains(run)).map(|run| at + run).into_iter().collect(),
            Self::Number => number(text, at).into_iter().collect(),
            Self::Amount => amount(text, at).into_iter().collect(),
            Self::Code(few, many) => code(text, at).filter(|run| (few..=many).contains(run)).map(|run| at + run).into_iter().collect(),
            Self::Word => word(text, at).into_iter().collect(),
            Self::Words(few, many) => any_words(text, at, few, many),
            Self::Url => url(text, at).into_iter().collect(),
            Self::Email => email(text, at),
            Self::Phone => phone(text, at).into_iter().collect(),
            Self::Date => date(text, at),
            Self::Time => time(text, at),
        }
    }
}

fn before(text: &[char], at: usize) -> Option<char> {
    at.checked_sub(1).map(|at| text[at])
}
fn run(text: &[char], at: usize, is: impl Fn(char) -> bool) -> usize {
    text.get(at..).unwrap_or_default().iter().take_while(|c| is(**c)).count()
}
fn is_digit(c: char) -> bool {
    c.is_ascii_digit()
}
fn is_plain_word(c: char) -> bool {
    c.is_ascii_alphanumeric()
}
/// Past `what`, plain letters, where that is there.
fn has(text: &[char], at: usize, what: &str) -> Option<usize> {
    let end = at + what.len();
    (at..end).zip(what.chars()).all(|(at, c)| text.get(at) == Some(&c)).then_some(end)
}
/// Past one gap, where there is one.
fn past_gap(text: &[char], at: usize) -> usize {
    at + run(text, at, is_gap).min(1)
}

/// How many digits stand at the start of a number.
fn digits(text: &[char], at: usize) -> Option<usize> {
    let is_first = !before(text, at).is_some_and(is_digit);
    is_first.then(|| run(text, at, is_digit)).filter(|run| *run > 0)
}

/// A number as people write one: 1,250.00 and 1.250,00 and 1250.
fn number(text: &[char], at: usize) -> Option<usize> {
    let is_mark = |c: char| matches!(c, '.' | ',');
    let first = digits(text, at)?;
    if at > 1 && is_mark(text[at - 1]) && is_digit(text[at - 2]) {
        return None;
    }
    let (mut end, mut groups) = (at + first, Vec::new());
    while text.get(end).is_some_and(|c| is_mark(*c)) && run(text, end + 1, is_digit) > 0 {
        groups.push(run(text, end + 1, is_digit));
        end += 1 + groups[groups.len() - 1];
    }
    let (threes, rest) = match groups.split_last() {
        Some((1 | 2, threes)) => (threes, true),
        _ => (&groups[..], false),
    };
    let grouped = first <= 3 && matches!(threes.len(), 1..=4) && threes.iter().all(|group| *group == 3);
    (grouped || first <= 15 && groups.len() == usize::from(rest)).then_some(end)
}

fn currency(text: &[char], at: usize) -> Option<usize> {
    if matches!(text.get(at)?, '$' | '€' | '£' | '¥' | '₹') {
        return Some(at + 1);
    }
    let end = ["usd", "eur", "gbp", "cad", "aud"].iter().find_map(|name| has(text, at, name))?;
    (!before(text, at).is_some_and(is_word) && !text.get(end).is_some_and(|c| is_letter(*c))).then_some(end)
}

fn amount(text: &[char], at: usize) -> Option<usize> {
    match currency(text, at) {
        Some(end) => number(text, past_gap(text, end)),
        None => currency(text, past_gap(text, number(text, at)?)),
    }
}

/// How long a run of letters and digits is that stands alone and has a digit in it.
fn code(text: &[char], at: usize) -> Option<usize> {
    if before(text, at).is_some_and(is_word) {
        return None;
    }
    let long = run(text, at, is_plain_word);
    let letters = run(text, at, |c| c.is_ascii_lowercase());
    let is_whole = !text.get(at + long).is_some_and(|c| is_word(*c));
    (is_whole && letters <= 23 && letters < long).then_some(long)
}

fn word(text: &[char], at: usize) -> Option<usize> {
    let goes_on = |c| is_word(c) || matches!(c, '\'' | '-');
    if before(text, at).is_some_and(goes_on) {
        return None;
    }
    let long = run(text, at, goes_on);
    ((1..=32).contains(&long) && is_word(text[at])).then_some(at + long)
}

fn any_words(text: &[char], at: usize, few: usize, many: usize) -> Vec<usize> {
    let next = |at: &usize| {
        let word = run(text, *at, |c| !is_gap(c));
        let gaps = run(text, at + word, is_gap);
        ((1..=32).contains(&word) && gaps > 0).then_some(at + word + gaps)
    };
    let mut ends: Vec<_> = std::iter::successors(Some(at), next).take(many + 1).skip(few).collect();
    ends.reverse();
    ends
}

fn url(text: &[char], at: usize) -> Option<usize> {
    let start = ["https://", "http://", "www."].iter().find_map(|start| has(text, at, start))?;
    let long = run(text, start, |c| !is_gap(c) && !matches!(c, '<' | '>' | '"')).min(200);
    (long > 0).then_some(start + long)
}

fn email(text: &[char], at: usize) -> Vec<usize> {
    let of_name = |c| is_plain_word(c) || matches!(c, '.' | '_' | '%' | '+' | '-');
    let label = |at| Some(run(text, at, |c| is_plain_word(c) || c == '-')).filter(|long| (1..=63).contains(long)).map(|long| at + long);
    if before(text, at).is_some_and(of_name) {
        return Vec::new();
    }
    let name = run(text, at, of_name);
    if !(1..=64).contains(&name) || text.get(at + name) != Some(&'@') {
        return Vec::new();
    }
    let next = |end: &usize| (text.get(*end) == Some(&'.')).then(|| label(end + 1))?;
    let mut ends: Vec<_> = std::iter::successors(label(at + name + 1), next).take(5).skip(1).collect();
    ends.reverse();
    ends
}

/// A phone's number: seven to fifteen digits, with up to two marks or gaps between any two.
fn phone(text: &[char], at: usize) -> Option<usize> {
    let is_mark = |c| matches!(c, ' ' | '(' | ')' | '.' | '-');
    let marks = text[..at].iter().rev().take(2).take_while(|c| is_mark(**c)).count();
    let from = |back: usize| at.checked_sub(back).and_then(|at| before(text, at)).is_some_and(is_digit);
    if before(text, at) == Some('+') || (0..=marks).any(from) {
        return None;
    }
    let first = at + usize::from(text.get(at) == Some(&'+'));
    let next = |last: &usize| Some(last + 1 + run(text, last + 1, is_mark).min(2)).filter(|at| text.get(*at).is_some_and(|c| is_digit(*c)));
    let mut all = std::iter::successors(Some(first).filter(|at| text.get(*at).is_some_and(|c| is_digit(*c))), next);
    let last = all.by_ref().take(15).enumerate().last().filter(|(at, _)| *at >= 6)?.1;
    all.next().is_none().then_some(last + 1)
}

#[rustfmt::skip]
const MONTHS: [&str; 24] = [
    "january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december", "sept", "jan",
    "feb", "mar", "apr", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// A day by numbers, "may 3rd", or "3rd may".
fn date(text: &[char], at: usize) -> Vec<usize> {
    let numbers = |at: usize| Some(run(text, at, is_digit)).filter(|long| *long > 0);
    let after_mark = |at: usize| if matches!(text.get(at), Some('/' | '.' | '-')) { numbers(at + 1) } else { None };
    let suffixed = |at: usize| ["st", "nd", "rd", "th"].iter().find_map(|suffix| has(text, at, suffix)).unwrap_or(at);
    let is_end = |at: usize, is: fn(char) -> bool| !text.get(at).is_some_and(|c| is(*c));
    let mut ends = Vec::new();
    if let Some(first) = digits(text, at) {
        let end = at + first;
        if let Some(second) = after_mark(end).filter(|second| first <= 4 && *second <= 2) {
            let end = end + 1 + second;
            ends.extend(after_mark(end).filter(|third| (2..=4).contains(third)).map(|third| end + 1 + third));
            ends.push(end);
        }
        let gap = suffixed(end);
        if first <= 2 && text.get(gap).is_some_and(|c| is_gap(*c)) {
            ends.extend(MONTHS.iter().filter_map(|month| has(text, gap + 1, month)).find(|end| is_end(*end, is_letter)));
        }
    } else if !before(text, at).is_some_and(is_letter) {
        let day = |month: &&str| {
            let end = has(text, at, month)?;
            let gap = has(text, end, ".").unwrap_or(end);
            let day = Some(gap + 1).filter(|_| text.get(gap).is_some_and(|c| is_gap(*c)))?;
            let long = numbers(day).filter(|long| *long <= 2)?;
            Some(suffixed(day + long)).filter(|end| is_end(*end, is_word))
        };
        ends.extend(MONTHS.iter().find_map(day));
    }
    ends
}

/// "7 pm", "7:30pm", "19:30".
fn time(text: &[char], at: usize) -> Vec<usize> {
    let mut ends = Vec::new();
    let Some(hour) = digits(text, at).filter(|long| *long <= 2 && before(text, at) != Some(':')) else { return ends };
    let end = at + hour;
    let minutes = match text.get(end..end + 3) {
        Some([':', '0'..='5', last]) if is_digit(*last) => Some(end + 3),
        _ => None,
    };
    let half = past_gap(text, minutes.unwrap_or(end));
    let half = ["a.m.", "p.m.", "am", "pm"].iter().find_map(|half_day| has(text, half, half_day));
    ends.extend(half.filter(|end| !text.get(*end).is_some_and(|c| is_letter(*c))));
    ends.extend(minutes.filter(|end| !text.get(*end).is_some_and(|c| is_digit(*c))));
    ends
}
