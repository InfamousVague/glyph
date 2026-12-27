//! Formatting written into a message's words: bold as `**x**` or `__x__`, italic as `*x*` or `_x_`, `~~struck out~~`, code between
//! backticks and blocks of it between three of them, `> ` for a quote and `- `, `* ` or `1. ` for a list at the start of a line,
//! `||a spoiler||`, and `[words](address)` for a link under other words. The web links in the words are found here too.
//!
//! The signs stay in the words and go out with them. What is said here is how each stretch of the words is drawn, by the units
//! Dart counts. Everyday words stay as they are: a sign opens only before something and closes only after something, on one line,
//! and a single one never inside a word. Links and names are whole: no sign is read inside one.
use super::{is_gap, letters, units};
use crate::spaces::Mention;
use crate::{calls, names, wire};

names! {
    /// What a stretch of a message's words is.
    pub enum WordsKind {
        Words,
        /// Not drawn: the signs the formatting is written with, and the address under a link's words.
        Hidden,
        /// What a quote's line begins with. A bar is drawn in its place.
        Bar,
        /// What a list's line begins with. Its mark is drawn beside the line, and all of the line hangs from it.
        Item,
    }
}

wire! {
    /// The mark of a list's line, and how far in it stands: 0 at the edge, 3 at most.
    pub struct TextListMark {
        pub mark: String,
        pub depth: u8,
    }
    /// A stretch of a message's words that is drawn in one way, from `start` to `end`.
    pub struct WordSpan {
        pub start: u32,
        pub end: u32,
        pub kind: WordsKind,
        pub bold: bool,
        pub italic: bool,
        pub strike: bool,
        pub code: bool,
        /// Code that stands in a block of its own.
        pub block: bool,
        pub quote: bool,
        /// Which spoiler it is in. Until that is opened its words are covered, and nothing in it can be pressed.
        pub spoiler: Option<u32>,
        /// Which of the links it opens, and which of the names it is.
        pub link: Option<u32>,
        pub named: Option<u32>,
        pub mark: Option<TextListMark>,
    }
    /// How a message's words are drawn: every stretch of them, in order.
    pub struct Formatted {
        pub spans: Vec<WordSpan>,
        /// The addresses its links open.
        pub links: Vec<WebLink>,
        /// Who its names mean, by their ids.
        pub named: Vec<Named>,
    }
    /// A name in a message's words that means somebody, or a channel.
    pub struct Named {
        pub start: u32,
        pub length: u32,
        pub id: String,
    }
    /// The words and names of one changed message from a chat held on the device.
    pub struct RowWords {
        pub text: String,
        pub named: Vec<Named>,
    }
    /// A web link in a text, and what it opens.
    pub struct WebLink {
        pub start: u32,
        pub end: u32,
        pub address: String,
    }
}

calls! {
    now {
        /// How words are drawn that are in no row of an open chat: those in the composer, or on a card. None: as they are written.
        pub fn words_format(text: &str, named: Vec<Named>) -> Option<Formatted> {
            format(text, &named)
        }
        /// Just the rows a linked network or space has changed, in order.
        pub fn rows_format(rows: Vec<RowWords>) -> Vec<Option<Formatted>> {
            rows.iter().map(|it| format(&it.text, &it.named)).collect()
        }
        /// Words without the signs of their formatting, as a preview says them. A spoiler is ▒s, no more than eight.
        pub fn words_plain(text: &str) -> String {
            plain(text)
        }
        pub fn web_links(text: &str) -> Vec<WebLink> {
            links(&text.encode_utf16().collect::<Vec<_>>())
        }
        /// The web address that `written` opens, where it is one: with http or https, and a name of two parts or more.
        pub fn web_address(written: &str) -> Option<String> {
            address(written)
        }
    }
}

/// Longer words are drawn as they are written.
const LONGEST: usize = 20_000;
/// How deep formatting is read inside formatting.
const DEEPEST: usize = 32;
/// How many units are looked at for the closing signs of a text. After that the rest of its signs stay as written.
const STEPS: usize = 2_000_000;

const BOLD: u8 = 1;
const ITALIC: u8 = 2;
const STRIKE: u8 = 4;
const CODE: u8 = 8;
const BLOCK: u8 = 16;
const QUOTE: u8 = 32;
const SPOILER: u8 = 64;

/// The pairs, in the order they are tried.
const PAIRS: [(&str, u8); 6] = [("||", SPOILER), ("~~", STRIKE), ("**", BOLD), ("__", BOLD), ("*", ITALIC), ("_", ITALIC)];

const BACKSLASH: u16 = b'\\' as u16;
const TICK: u16 = b'`' as u16;
const LINE: u16 = b'\n' as u16;
const NONE: u32 = u32::MAX;

/// How words are drawn; none where they are drawn as they are written.
pub fn format(text: &str, named: &[Named]) -> Option<Formatted> {
    if named.is_empty() && !text.contains('.') && !may_have(text) {
        return None;
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let named = believed(named, text);
    let mut links = links(&units);
    links.retain(|it| named.iter().all(|name| it.start >= name.1 || it.end <= name.0));
    let runs = runs(text, &units, &named, &links);
    let mut marks: Vec<Mark> = links.iter().zip(0..).map(|(it, i)| Mark { start: it.start, end: it.end, link: Some(i), named: None }).collect();
    marks.extend(named.iter().zip(0..).map(|(it, i)| Mark { start: it.0, end: it.1, link: None, named: Some(i) }));
    marks.sort_by_key(|it| it.start);
    let spans = spans(&units, &runs, &marks);
    let plain = spans.iter().all(|it| it.kind == WordsKind::Words && it.is_bare());
    (!plain).then(|| Formatted { spans, links, named: named.into_iter().map(|(start, end, id)| Named { start, length: end - start, id }).collect() })
}

/// Words without the signs of their formatting.
pub fn plain(text: &str) -> String {
    if !may_have(text) {
        return text.into();
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out: Vec<u16> = Vec::with_capacity(units.len());
    let (mut last, mut shown) = (NONE, 0);
    for run in runs(text, &units, &[], &links(&units)) {
        let words = &units[run.start..run.end];
        match run.how.kind {
            WordsKind::Hidden | WordsKind::Bar => {}
            // As long as it is, up to a few, and not what it says.
            _ if run.how.spoiler != NONE => {
                shown = if run.how.spoiler == last { shown } else { 0 };
                last = run.how.spoiler;
                let more = words.len().min(8 - shown);
                out.extend(std::iter::repeat_n('▒' as u16, more));
                shown += more;
            }
            _ => out.extend(words),
        }
    }
    String::from_utf16_lossy(&out)
}

/// The names that can be believed of a text: where each begins and ends, and who it means.
fn believed(named: &[Named], text: &str) -> Vec<(u32, u32, String)> {
    let all = named.iter().map(|it| Mention { start: it.start.into(), length: it.length.into(), id: it.id.clone() }).collect();
    Mention::believed(all, text, true).into_iter().map(|it| (it.start as u32, (it.start + it.length) as u32, it.id)).collect()
}

/// Whether a text has a sign that could begin formatting, or a line that could begin a list.
fn may_have(text: &str) -> bool {
    let mut first = true;
    text.bytes().any(|b| {
        let found = b"*_~`|[>\\".contains(&b) || first && (b == b'-' || b.is_ascii_digit());
        first = b == b'\n' || first && b == b' ';
        found
    })
}

/// A link or a name in the words.
struct Mark {
    start: u32,
    end: u32,
    link: Option<u32>,
    named: Option<u32>,
}

/// How one unit of the words is drawn.
#[derive(Clone, Copy, PartialEq)]
struct How {
    kind: WordsKind,
    flags: u8,
    spoiler: u32,
    link: u32,
}

const AS_WRITTEN: How = How { kind: WordsKind::Words, flags: 0, spoiler: NONE, link: NONE };

struct Run {
    start: usize,
    end: usize,
    how: How,
}

fn runs(text: &str, units: &[u16], named: &[(u32, u32, String)], links: &[WebLink]) -> Vec<Run> {
    if units.is_empty() {
        return Vec::new();
    }
    if units.len() > LONGEST || !may_have(text) {
        return vec![Run { start: 0, end: units.len(), how: AS_WRITTEN }];
    }
    let mut reader = Reader::new(units, named, links);
    reader.blocks();
    let mut start = 0;
    for line in units.split(|&it| it == LINE) {
        reader.line(start, start + line.len());
        start += line.len() + 1;
    }
    let mut runs: Vec<Run> = Vec::new();
    for (at, &how) in reader.how.iter().enumerate() {
        match runs.last_mut().filter(|it| it.how == how) {
            Some(run) => run.end = at + 1,
            None => runs.push(Run { start: at, end: at + 1, how }),
        }
    }
    runs
}

/// The runs, cut where a link or a name begins or ends.
fn spans(units: &[u16], runs: &[Run], marks: &[Mark]) -> Vec<WordSpan> {
    let mut spans = Vec::with_capacity(runs.len() + 2 * marks.len());
    let mut next = 0;
    for run in runs {
        let mut at = run.start;
        while at < run.end {
            while marks.get(next).is_some_and(|it| it.end as usize <= at) {
                next += 1;
            }
            let mark = marks.get(next).filter(|_| run.how.kind == WordsKind::Words);
            let (end, on) = match mark {
                Some(mark) if mark.start as usize <= at => (run.end.min(mark.end as usize), Some(mark)),
                Some(mark) => (run.end.min(mark.start as usize), None),
                None => (run.end, None),
            };
            spans.push(span(units, at, end, run.how, on));
            at = end;
        }
    }
    spans
}

fn span(units: &[u16], start: usize, end: usize, how: How, mark: Option<&Mark>) -> WordSpan {
    let has = |flag| how.flags & flag != 0;
    let some = |it: u32| (it != NONE).then_some(it);
    let named = mark.and_then(|it| it.named);
    // Nothing in code is a link.
    let bare = mark.and_then(|it| it.link).filter(|_| !has(CODE));
    WordSpan {
        start: start as u32,
        end: end as u32,
        kind: how.kind,
        bold: has(BOLD),
        italic: has(ITALIC),
        strike: has(STRIKE),
        code: has(CODE),
        block: has(BLOCK),
        quote: has(QUOTE),
        spoiler: some(how.spoiler),
        link: some(how.link).or(bare).filter(|_| named.is_none() && !has(CODE)),
        named,
        mark: (how.kind == WordsKind::Item).then(|| list_mark(&units[start..end])),
    }
}

impl WordSpan {
    fn is_bare(&self) -> bool {
        let drawn = self.bold || self.italic || self.strike || self.code || self.quote;
        !drawn && self.spoiler.is_none() && self.link.is_none() && self.named.is_none()
    }
}

/// How a list's mark is drawn: a dot for a "-" or a "*", a number as it was written.
fn list_mark(written: &[u16]) -> TextListMark {
    let written = String::from_utf16_lossy(written);
    let spaces = written.len() - written.trim_start_matches(' ').len();
    let mark = match written.trim_matches(' ') {
        "-" | "*" => "•",
        number => number,
    };
    TextListMark { mark: mark.into(), depth: (spaces / 2).min(3) as u8 }
}

/// Reads a text once: its blocks of code, then each line.
struct Reader<'a> {
    text: &'a [u16],
    links: &'a [WebLink],
    how: Vec<How>,
    /// Nothing more is read here.
    locked: Vec<bool>,
    /// Where the link or the name ends that a unit is in, and 0 outside of them.
    whole: Vec<usize>,
    /// Where the next backtick is from each unit on.
    ticks: Vec<usize>,
    spoilers: u32,
    steps: usize,
}

impl<'a> Reader<'a> {
    fn new(text: &'a [u16], named: &[(u32, u32, String)], links: &'a [WebLink]) -> Self {
        let n = text.len();
        let mut whole = vec![0; n + 1];
        for (start, end) in named.iter().map(|it| (it.0, it.1)).chain(links.iter().map(|it| (it.start, it.end))) {
            let end = (end as usize).min(n);
            whole[(start as usize).min(end)..end].iter_mut().for_each(|it| *it = end.max(*it));
        }
        let mut ticks = vec![usize::MAX; n + 1];
        for at in (0..n).rev() {
            ticks[at] = if text[at] == TICK { at } else { ticks[at + 1] };
        }
        Self { text, links, how: vec![AS_WRITTEN; n], locked: vec![false; n], whole, ticks, spoilers: 0, steps: STEPS }
    }

    /// Whether a unit is in a link or a name.
    fn kept(&self, at: usize) -> bool {
        self.whole.get(at).is_some_and(|&end| end > 0)
    }
    fn is(&self, at: usize, sign: &str) -> bool {
        self.text.get(at..at + sign.len()).is_some_and(|it| it.iter().zip(sign.bytes()).all(|(&unit, sign)| unit == u16::from(sign)))
    }
    fn is_word(&self, at: usize) -> bool {
        self.text.get(at).and_then(|&it| char::from_u32(it.into())).is_some_and(letters::is_word)
    }
    fn hide(&mut self, from: usize, to: usize) {
        self.how[from..to].iter_mut().for_each(|it| it.kind = WordsKind::Hidden);
        self.locked[from..to].fill(true);
    }

    /// The blocks of code, before anything else: nothing in one is anything but code.
    fn blocks(&mut self) {
        let mut from = 0;
        while let Some(open) = self.fence(from) {
            let Some(close) = self.fence(open + 3) else { return };
            // A language after the opening fence and the end of its line are not drawn, nor is the end of the last line.
            let named = |it: &&u16| matches!(char::from_u32(u32::from(**it)), Some('a'..='z' | 'A'..='Z' | '0'..='9' | '+' | '#' | '.' | '-'));
            let language = open + 3 + self.text[open + 3..].iter().take_while(named).count();
            let start = if self.text.get(language) == Some(&LINE) { language + 1 } else { open + 3 };
            let end = if close > start && self.text[close - 1] == LINE { close - 1 } else { close };
            if end <= start || is_blank(&self.text[start..end]) {
                from = close;
                continue;
            }
            self.hide(open, start);
            self.hide(end, close + 3);
            self.how[start..end].iter_mut().for_each(|it| it.flags |= CODE | BLOCK);
            self.locked[start..end].fill(true);
            from = close + 3;
        }
    }

    /// Where the next fence is that is in no link and no name, nor after a backslash.
    fn fence(&self, mut from: usize) -> Option<usize> {
        loop {
            let at = *self.ticks.get(from).filter(|&&it| it != usize::MAX)?;
            if self.is(at, "```") && !self.kept(at) && !(at > 0 && self.text[at - 1] == BACKSLASH) {
                return Some(at);
            }
            from = at + 1;
        }
    }

    fn line(&mut self, start: usize, end: usize) {
        let mut from = start;
        let mut base = AS_WRITTEN;
        let free = start < end && !self.locked[start];
        if free && end - start >= 3 && !self.kept(start) && self.is(start, "> ") && !is_blank(&self.text[start + 2..end]) {
            from = start + 2;
            self.how[start..from].iter_mut().for_each(|it| it.kind = WordsKind::Bar);
            self.locked[start..from].fill(true);
            self.how[from..end].iter_mut().for_each(|it| it.flags |= QUOTE);
            base.flags = QUOTE;
        } else if let Some(mark) = item(&self.text[start..end]).map(|it| start + it)
            && !self.locked[start..end].contains(&true)
            && !(start..mark).any(|at| self.kept(at))
        {
            from = mark;
            self.how[start..from].iter_mut().for_each(|it| it.kind = WordsKind::Item);
            self.locked[start..from].fill(true);
        }
        while from < end {
            if self.locked[from] {
                from += 1;
                continue;
            }
            let to = self.locked[from..end].iter().position(|&it| it).map_or(end, |it| from + it);
            self.inline(from, to, base, 0);
            from = to;
        }
    }

    fn draw(&mut self, from: usize, to: usize, how: How) {
        for it in &mut self.how[from..to] {
            *it = How { flags: it.flags | how.flags, ..how };
        }
    }

    /// The signs from `from` to `to`, which is drawn as `how` already.
    fn inline(&mut self, from: usize, to: usize, how: How, depth: usize) {
        let mut at = from;
        while at < to {
            at = self.one(at, to, how, depth);
        }
    }

    /// Reads what stands at `at`, and says where to read on.
    fn one(&mut self, at: usize, to: usize, how: How, depth: usize) -> usize {
        if self.kept(at) {
            let end = self.whole[at].min(to);
            self.draw(at, end, how);
            return end;
        }
        let sign = self.text[at];
        if sign == BACKSLASH && at + 1 < to && !self.kept(at + 1) && is_sign(self.text[at + 1]) {
            self.how[at].kind = WordsKind::Hidden;
            self.draw(at + 1, at + 2, how);
            return at + 2;
        }
        if let Some(end) = self.code_end(at, to) {
            self.how[at].kind = WordsKind::Hidden;
            self.how[end].kind = WordsKind::Hidden;
            self.draw(at + 1, end, How { flags: how.flags | CODE, ..how });
            return end + 1;
        }
        let read = if sign == u16::from(b'[') && how.link == NONE { self.masked(at, to, how, depth) } else { None };
        if let Some(end) = read.or_else(|| self.pair(at, to, how, depth)) {
            return end;
        }
        self.draw(at, at + 1, how);
        at + 1
    }

    /// Where the code ends that begins at `at`.
    fn code_end(&self, at: usize, to: usize) -> Option<usize> {
        let end = self.ticks[at + 1];
        (self.text[at] == TICK && end < to && end > at + 1).then_some(end)
    }

    /// Reads a pair of signs that opens at `at`, and what is between them the same way.
    fn pair(&mut self, at: usize, to: usize, how: How, depth: usize) -> Option<usize> {
        if depth >= DEEPEST {
            return None;
        }
        for (sign, flag) in PAIRS {
            let start = at + sign.len();
            if !self.is(at, sign) || start >= to || is_space(self.text[start]) {
                continue;
            }
            let single = sign.len() == 1;
            // Two of a single sign are a sign of their own.
            if single && self.is(start, sign) {
                continue;
            }
            let edged = single || sign == "__";
            if edged && at > 0 && self.is_word(at - 1) {
                continue;
            }
            let Some(close) = self.closer(sign, start + 1, to, edged) else { continue };
            self.how[at..start].iter_mut().for_each(|it| it.kind = WordsKind::Hidden);
            self.how[close..close + sign.len()].iter_mut().for_each(|it| it.kind = WordsKind::Hidden);
            let mut inner = How { flags: how.flags | flag & !SPOILER, ..how };
            if flag == SPOILER {
                inner.spoiler = self.spoilers;
                self.spoilers += 1;
            }
            self.inline(start, close, inner, depth + 1);
            return Some(close + sign.len());
        }
        None
    }

    /// Where a sign closes, from `at` on: after something that is no space, and where it is `edged`, before no letter or digit.
    fn closer(&mut self, sign: &str, mut at: usize, to: usize, edged: bool) -> Option<usize> {
        let long = sign.len();
        while at + long <= to {
            self.steps = self.steps.checked_sub(1)?;
            if self.kept(at) {
                at = self.whole[at];
            } else if self.text[at] == BACKSLASH && at + 1 < to {
                at += 2;
            } else if let Some(end) = self.code_end(at, to) {
                at = end + 1;
            } else if self.is(at, sign) && !is_space(self.text[at - 1]) && !self.kept(at + long - 1) {
                // The last of a row of them closes.
                let more = (at..to - long).take_while(|&it| self.text[it + long] == self.text[at] && !self.kept(it + long)).count();
                let last = at + more;
                if (long == 1 && more > 0) || (edged && self.is_word(last + long)) {
                    at = last + long;
                } else {
                    return Some(last);
                }
            } else {
                at += 1;
            }
        }
        None
    }

    /// Reads a `[words](address)` that opens at `at`. Words that are an address themselves stay as written, so what a link says is
    /// never another place than where it goes.
    fn masked(&mut self, at: usize, to: usize, how: How, depth: usize) -> Option<usize> {
        let bracket = |it: &u16| *it == u16::from(b'[') || *it == u16::from(b']');
        let close = at + 1 + self.text[at + 1..to].iter().position(bracket)?;
        if !self.is(close, "](") || (at + 1..close).any(|it| self.kept(it)) {
            return None;
        }
        let link = self.links.binary_search_by_key(&(close + 2), |it| it.start as usize).ok()?;
        let end = self.links[link].end as usize;
        if end >= to || self.text[end] != u16::from(b')') || !is_label(&self.text[at + 1..close]) {
            return None;
        }
        self.how[at].kind = WordsKind::Hidden;
        self.inline(at + 1, close, How { link: link as u32, ..how }, depth);
        self.hide(close, end + 1);
        Some(end + 1)
    }
}

/// How long the mark is that a list's line begins with, and the space after it: up to six spaces, then "-", "*" or a number of up
/// to three digits, and something after it.
fn item(line: &[u16]) -> Option<usize> {
    let sign = |at: usize, signs: &[u8]| line.get(at).is_some_and(|it| signs.iter().any(|&sign| *it == u16::from(sign)));
    let spaces = (0..6).take_while(|&at| sign(at, b" ")).count();
    let digits = (spaces..spaces + 3).take_while(|&at| sign(at, b"0123456789")).count();
    let end = spaces + digits + 1;
    let marked = if digits > 0 { sign(end - 1, b".)") } else { sign(end - 1, b"-*") };
    let more = line.get(end + 1).is_some_and(|&it| !gap(it));
    (marked && sign(end, b" ") && more).then_some(end + 1)
}

/// Whether words may stand over an address: they are not blank, and no address themselves.
fn is_label(label: &[u16]) -> bool {
    let words = String::from_utf16_lossy(label);
    let ascii = |it: u16| u8::try_from(it).is_ok_and(|it| it.is_ascii_alphabetic());
    let like_a_name = label.windows(4).any(|it| !gap(it[0]) && it[1] == u16::from(b'.') && ascii(it[2]) && ascii(it[3]));
    !is_blank(label) && !like_a_name && links(label).is_empty() && address(units::trim(&words)).is_none()
}

fn is_sign(unit: u16) -> bool {
    b"*_~`|[]>\\".iter().any(|&it| unit == u16::from(it))
}
/// What no sign opens before, and none closes after.
fn is_space(unit: u16) -> bool {
    matches!(unit, 0x20 | 0x09 | 0x0a | 0x0d | 0xa0)
}
fn gap(unit: u16) -> bool {
    char::from_u32(unit.into()).is_some_and(is_gap)
}
fn is_blank(words: &[u16]) -> bool {
    words.iter().all(|&it| gap(it) || it == 0x85)
}

/// The web links in a text, in order, each without what follows it in a sentence and is no part of it. A path on GitHub is one
/// without a scheme too, where it begins a word.
fn links(text: &[u16]) -> Vec<WebLink> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let word = || rest.iter().take_while(|&&it| !gap(it)).count();
        let schemed = ["https://", "http://", "www."].iter().any(|it| begins(rest, it) && rest.get(it.len()).is_some_and(|&it| !gap(it)));
        let github = !schemed && is_github(rest);
        if !schemed && !github {
            at += 1;
            continue;
        }
        let end = at + word();
        let before = at.checked_sub(1).and_then(|it| u8::try_from(text[it]).ok());
        if !(github && before.is_some_and(|it| it.is_ascii_alphanumeric() || b"_.@/-".contains(&it))) {
            let end = at + link_end(&text[at..end]);
            if let Some(address) = address(&String::from_utf16_lossy(&text[at..end])) {
                found.push(WebLink { start: at as u32, end: end as u32, address });
            }
        }
        at = end;
    }
    found
}

fn begins(text: &[u16], with: &str) -> bool {
    let same = |(&unit, sign): (&u16, u8)| u8::try_from(unit).is_ok_and(|it| it.eq_ignore_ascii_case(&sign));
    text.len() >= with.len() && text.iter().zip(with.bytes()).all(same)
}

const GITHUB: &str = "github.com/";

/// Whether a text begins with a path on GitHub: an owner, and something of theirs.
fn is_github(text: &[u16]) -> bool {
    if !begins(text, GITHUB) {
        return false;
    }
    let path = &text[GITHUB.len()..];
    let owner = path.iter().take_while(|&&it| !gap(it) && it != u16::from(b'/')).count();
    owner > 0 && path.get(owner) == Some(&u16::from(b'/')) && path.get(owner + 1).is_some_and(|&it| !gap(it))
}

/// How much of what was found is the link: without the signs that end a sentence, nor a closing bracket whose opening one is not
/// in it.
fn link_end(link: &[u16]) -> usize {
    let first = |sign: u8| link.iter().position(|&it| it == u16::from(sign)).unwrap_or(usize::MAX);
    let (round, square, curly) = (first(b'('), first(b'['), first(b'{'));
    let mut end = link.len();
    while end > 0 {
        let stray = |open: usize| open >= end - 1;
        let ends = match u8::try_from(link[end - 1]) {
            Ok(b')') => stray(round),
            Ok(b']') => stray(square),
            Ok(b'}') => stray(curly),
            Ok(sign) => b".,;:!?'\"*_~|`".contains(&sign),
            Err(_) => false,
        };
        if !ends {
            break;
        }
        end -= 1;
    }
    end
}

/// The web address that `written` opens.
fn address(written: &str) -> Option<String> {
    let small = |start: &str| written.get(..start.len()).is_some_and(|it| it.eq_ignore_ascii_case(start));
    let whole = if small("www.") || small(GITHUB) { format!("https://{written}") } else { written.into() };
    let after =
        [8, 7].into_iter().find(|&at| whole.get(..at).is_some_and(|it| ["https://", "http://"].iter().any(|with| it.eq_ignore_ascii_case(with))))?;
    let place = whole[after..].split(['/', '\\', '?', '#']).next()?;
    let place = place.rsplit('@').next()?;
    let (host, port) = place.split_once(':').unwrap_or((place, ""));
    let good_port = port.is_empty() || port.bytes().all(|it| it.is_ascii_digit()) && port.parse::<u16>().is_ok();
    let good = good_port && !host.contains(['[', ']']) && host.contains('.') && host.split('.').all(|it| !it.is_empty());
    good.then_some(whole)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json, json::Json};

    #[test]
    fn the_words_the_app_draws() {
        let data = Json::read(include_str!("../../vectors/format_v1.json")).unwrap();
        for one in data.get("format").unwrap().list().unwrap() {
            let [text, bare, found, drawn] = one.list().unwrap() else { unreachable!() };
            let text = text.str().unwrap();
            assert_eq!(words_plain(text), bare.str().unwrap(), "{text:?}");
            let units = text.encode_utf16().collect::<Vec<_>>();
            let seen = web_links(text);
            let addresses: Vec<_> = seen.iter().map(|l| json!([l.start as i64, l.end as i64, l.address.as_str()])).collect();
            assert_eq!(&Json::from(addresses), found, "{text:?}");
            let shown: Vec<_> = runs(text, &units, &[], &seen)
                .iter()
                .map(|r| {
                    let how = r.how;
                    let index = |n| if n == NONE { -1 } else { n as i64 };
                    let flags = match how.kind {
                        WordsKind::Hidden => -1,
                        WordsKind::Item => -2,
                        WordsKind::Bar => -3,
                        WordsKind::Words => i64::from(how.flags) | if how.spoiler != NONE { 64 } else { 0 } | if how.link != NONE { 128 } else { 0 },
                    };
                    json!([r.start as i64, r.end as i64, flags, index(how.spoiler), index(how.link)])
                })
                .collect();
            assert_eq!(&Json::from(shown), drawn, "{text:?}");
        }
    }

    #[test]
    fn a_name_inside_code_is_still_a_name() {
        let name = |start, length, id: &str| Named { start, length, id: id.into() };
        let named = vec![name(4, 4, "a"), name(25, 4, "n:channel:42")];
        let got = words_format("😀 `@Ada https://a.org`  #dev", named).unwrap();
        assert_eq!(got.named.iter().map(|it| it.id.as_str()).collect::<Vec<_>>(), ["a", "n:channel:42"]);
        assert!(got.spans.iter().all(|it| it.link.is_none()));
        assert!(got.spans.iter().any(|it| it.code && it.named == Some(0)));
        assert!(got.spans.iter().any(|it| it.named == Some(1)));
        assert!(words_format("#dev", vec![name(0, 4, "a")]).is_none());
        assert!(Mention::checked(vec![Mention { start: 0, length: 4, id: "n:channel:42".into() }], "#dev").is_empty());
    }

    #[test]
    fn long_text_keeps_links_only() {
        let text = format!("**{}** www.x.org", "x".repeat(LONGEST));
        let got = words_format(&text, vec![]).unwrap();
        assert_eq!(got.links[0].address, "https://www.x.org");
        assert!(got.spans.iter().all(|it| !it.bold));
        for no in ["javascript:alert(1)", "file:///a.b", "tel:123", "http://localhost", "https://", "www."] {
            assert_eq!(web_address(no), None);
        }
    }
}
