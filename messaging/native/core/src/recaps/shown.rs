//! What a page or a widget shows of the day: the messages that its filter lets through, those that wait for an answer, that
//! mention the person, that quote a link again, that answer each other, and what they are about. It only ever takes from the
//! cards that were made.
use super::asked;
use super::day::{Card, Line, Of};
use super::layout::Options;
use crate::patterns;
use crate::text::letters::{is_letter, is_word};
use crate::text::{is_gap, small, units};
use crate::time::{HOUR, MINUTE};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const TOPICS: usize = 20;

/// Words that no topic is named by.
const COMMON: &str = " have your that this there will would with from could should just what when where which they then than into about them \
    https http some been please also today here like going does were know thanks need want ";

patterns! {
    LINK = r"(?i)https?://[^\s<>\x22\x00-\x1f]+";
}

/// One message of the day and the card it is on.
#[derive(Clone, Copy, Debug)]
pub struct Item<'a> {
    pub card: &'a Card,
    pub line: &'a Line,
}

impl PartialEq for Item<'_> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.line, other.line)
    }
}

impl<'a> Item<'a> {
    /// The chat or space it was said in, and that one's name.
    pub fn source(&self) -> String {
        self.line.space.as_ref().map_or_else(|| self.card.chat.source.clone(), |(room, _)| format!("space:{room}"))
    }
    fn room(&self) -> String {
        if self.line.space.is_some() { self.source() } else { self.card.key() }
    }
    pub fn title(&self) -> String {
        self.line.space.as_ref().map_or_else(|| self.card.name(), |(_, name)| name.clone())
    }
    /// Whether someone calls for the person here.
    pub fn pings(&self) -> bool {
        !self.line.mine && (self.line.tagged || self.card.mention.as_ref().is_some_and(|it| same(it, self.line)))
    }
}

fn same(a: &Line, b: &Line) -> bool {
    a.id == b.id && a.at == b.at && a.text == b.text && a.who == b.who
}

fn lower(text: &str) -> String {
    text.chars().map(small).collect()
}

/// Narrows the day down for a widget. It never adds to it.
pub struct Filter<'a> {
    options: &'a Options,
    since: Option<i64>,
    people: Vec<String>,
    words: Vec<String>,
    not: Vec<String>,
}

pub(super) fn terms(all: &str) -> Vec<String> {
    lower(all).split([',', '،', '、', '，']).map(units::trim).filter(|it| !it.is_empty()).map(str::to_owned).collect()
}

impl<'a> Filter<'a> {
    pub fn new(options: &'a Options, now: i64) -> Self {
        Self {
            options,
            since: (options.hours > 0).then(|| now - options.hours * HOUR),
            people: terms(&options.people),
            words: terms(&options.keywords),
            not: terms(&options.exclude),
        }
    }

    pub fn takes(&self, card: &Card) -> bool {
        let among = |all: &std::collections::BTreeSet<String>, one: &str| all.is_empty() || all.contains(one);
        among(&self.options.sources, &card.chat.source)
            && among(&self.options.networks, &card.chat.network)
            && self.since.is_none_or(|at| card.last >= at)
    }

    pub(super) fn matches(&self, it: Item) -> bool {
        if self.since.is_some_and(|at| it.line.at < at) {
            return false;
        }
        if self.people.is_empty() && self.words.is_empty() && self.not.is_empty() {
            return true;
        }
        let (who, text) = (lower(&it.line.who), lower(&it.line.text));
        let space = it.line.space.as_ref().map_or(String::new(), |(_, name)| lower(name));
        let all = format!("{who} {text} {} {space}", lower(&it.card.name()));
        let any = |terms: &[String], of: &str| terms.is_empty() || terms.iter().any(|term| of.contains(term.as_str()));
        any(&self.people, &who) && any(&self.words, &text) && !self.not.iter().any(|term| all.contains(term.as_str()))
    }

    /// The messages it lets through, the newest first.
    pub fn of<'b>(&self, cards: &'b [Card]) -> Vec<Item<'b>> {
        let items = cards.iter().filter(|card| self.takes(card)).flat_map(|card| card.lines.iter().map(move |line| Item { card, line }));
        let mut items: Vec<_> = items.filter(|it| self.matches(*it)).collect();
        newest_first(&mut items);
        items
    }
}

/// A stranger's clock may say anything.
fn ago(it: &Item, now: i64) -> i64 {
    now.saturating_sub(it.line.at)
}

fn newest_first(items: &mut [Item]) {
    items.sort_by_key(|it| Reverse(it.line.at));
}

/// The questions and mentions that the person has not answered, the newest of each chat. An answer in one space is none in
/// another. As below, the messages are the newest first.
pub fn unanswered<'a>(items: &[Item<'a>]) -> Vec<Item<'a>> {
    let mut done = HashSet::new();
    let waits = |it: &&Item<'a>| {
        let room = it.room();
        if done.contains(&room) {
            return false;
        }
        // Some networks only say how many mention the person: then it is taken to be the last.
        let last = it.card.mentioned && it.card.mention.is_none() && it.card.answered().next_back().is_some_and(|last| same(last, it.line));
        let asks = it.pings() || last || it.card.chat.of == Of::Dm && it.line.text.contains(['?', '？', '؟']);
        if it.line.mine || asks {
            done.insert(room);
        }
        !it.line.mine && asks
    };
    items.iter().filter(waits).copied().collect()
}

/// The words that messages have in common, and hashtags: which, and the messages of each.
pub fn topics<'a>(items: &[Item<'a>], most: usize) -> Vec<(String, Vec<Item<'a>>)> {
    let mut found: Vec<(String, Vec<Item>)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for it in items {
        let mut seen = HashSet::new();
        for word in words(&without_links(&it.line.text)) {
            if !COMMON.contains(&format!(" {word} ")) && seen.insert(word.clone()) {
                let at = *at.entry(word.clone()).or_insert(found.len());
                if at == found.len() {
                    found.push((word, Vec::new()));
                }
                found[at].1.push(*it);
            }
        }
    }
    let tag = |name: &str| name.starts_with('#');
    found.retain(|(name, all)| all.len() > 1 || tag(name));
    found.sort_by(|(a, one), (b, two)| (two.len(), tag(b)).cmp(&(one.len(), tag(a))).then_with(|| units::order(a, b)));
    found.truncate(most);
    found
}

pub fn top<'a>(items: &[Item<'a>]) -> Vec<(String, Vec<Item<'a>>)> {
    topics(items, TOPICS)
}

/// Takes the links out of a text, whatever they end in.
fn without_links(text: &str) -> String {
    let mut left = String::new();
    let mut rest = text;
    while let Some(at) = [rest.find("http://"), rest.find("https://")].into_iter().flatten().min() {
        let end = rest[at..].find(is_gap).map_or(rest.len(), |end| at + end);
        // The two slashes alone are no link.
        let end = if rest[at..end].ends_with("://") { at } else { end };
        left.push_str(&rest[..at]);
        if end == at {
            left.push_str("http");
            rest = &rest[at + 4..];
        } else {
            rest = &rest[end..];
        }
    }
    left + rest
}

/// The words of four letters or more, and hashtags, in small letters.
fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let inner = |c: char| is_word(c) || c == '_' || c == '-';
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let mut end = c.len_utf8();
        if c == '#' || is_letter(c) {
            let whole = end + rest[end..].find(|c| !inner(c)).unwrap_or(rest.len() - end);
            if rest[..whole].chars().count() >= if c == '#' { 2 } else { 4 } {
                words.push(lower(&rest[..whole]));
                end = whole;
            }
        }
        rest = &rest[end..];
    }
    words
}

/// How many messages came in each part of the last hours: twelve of five minutes, or one for each hour.
pub fn activity(items: &[Item], now: i64, hours: i64) -> Vec<usize> {
    let (count, step) = if hours == 1 { (12, 5 * MINUTE) } else { (hours.max(1), HOUR) };
    let mut parts = vec![0; count as usize];
    for ago in items.iter().map(|it| ago(it, now)).filter(|ago| (0..count * step).contains(ago)) {
        parts[(count - 1 - ago / step) as usize] += 1;
    }
    parts
}

/// A mention, by how many messages came after it in its chat, with that chat's messages.
pub struct Mention<'a> {
    pub chat: Rc<Vec<Item<'a>>>,
    pub after: usize,
}

pub fn mentions<'a>(items: &[Item<'a>]) -> Vec<Mention<'a>> {
    let mut chats: HashMap<String, Vec<Item>> = HashMap::new();
    for it in items {
        chats.entry(it.room()).or_default().push(*it);
    }
    // A chat may have thousands of them, so it is held once for all.
    let chats: HashMap<String, Rc<Vec<Item>>> = chats.into_iter().map(|(room, all)| (room, Rc::new(all))).collect();
    let of = |it: &Item<'a>| {
        let chat = chats[&it.room()].clone();
        Mention { after: chat.iter().position(|one| one == it).unwrap_or(0), chat }
    };
    items.iter().filter(|it| it.pings()).map(of).collect()
}

/// The messages around mentions, `most` on each side in the same chat, each once.
pub fn around<'a>(mentions: &[Mention<'a>], most: usize) -> Vec<Item<'a>> {
    let mut items: Vec<Item> = Vec::new();
    let mut seen = HashSet::new();
    for it in mentions {
        let chat = &it.chat[it.after.saturating_sub(most)..(it.after + most + 1).min(it.chat.len())];
        items.extend(chat.iter().filter(|it| seen.insert(std::ptr::from_ref(it.line))));
    }
    newest_first(&mut items);
    items
}

/// What was said with a person on more than one network, `person` being who a card is with where that is known.
pub fn across<'a>(items: &[Item<'a>], person: impl Fn(&Card) -> Option<String>) -> Vec<Vec<Item<'a>>> {
    let mut runs: Vec<(String, Vec<Item>)> = Vec::new();
    for it in items.iter().filter(|it| it.card.chat.of == Of::Dm) {
        let Some(who) = person(it.card) else { continue };
        match runs.iter_mut().find(|(one, _)| *one == who) {
            Some((_, run)) => run.push(*it),
            None => runs.push((who, vec![*it])),
        }
    }
    let several = |run: &Vec<Item>| run.iter().any(|it| it.card.chat.network != run[0].card.chat.network);
    runs.into_iter().map(|(_, run)| run).filter(several).collect()
}

/// The links that were sent in more than one chat.
pub fn links<'a>(items: &[Item<'a>]) -> Vec<(String, Vec<Item<'a>>)> {
    let mut found: Vec<(String, Vec<Item>)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for it in items {
        let mut seen = HashSet::new();
        let of = |word: &'a str| LINK.all(word).into_iter().filter_map(|link| link_in(&word[link]));
        for url in it.line.text.split(is_gap).flat_map(of) {
            if seen.insert(url.to_owned()) {
                let at = *at.entry(url.into()).or_insert(found.len());
                if at == found.len() {
                    found.push((url.into(), Vec::new()));
                }
                found[at].1.push(*it);
            }
        }
    }
    found.retain(|(_, all)| all.iter().any(|it| it.source() != all[0].source()));
    found
}

/// A link without the end of the sentence it is in. None where it names no host, or somebody to sign in as.
fn link_in(text: &str) -> Option<&str> {
    let mut url = text.trim_end_matches(['.', ',', ';', '!']);
    if url.ends_with(')') && url.matches(')').count() > url.matches('(').count() {
        url = &url[..url.len() - 1];
    }
    let authority = url.split_once("://")?.1.split(['/', '?', '#', '\\']).next()?;
    // As with Uri.tryParse, an empty user name is fine. A non-empty one
    // isn't. Keep the exact original spelling as the grouping key.
    let host = authority.strip_prefix('@').unwrap_or(authority);
    if host.is_empty() || host.contains('@') {
        return None;
    }
    let port = if let Some(ip) = host.strip_prefix('[') {
        let (ip, tail) = ip.split_once(']')?;
        // A link-local address can carry its interface after a percent sign.
        ip.split('%').next()?.parse::<std::net::Ipv6Addr>().ok()?;
        if tail.is_empty() { "" } else { tail.strip_prefix(':')? }
    } else {
        if host.starts_with(':') || host.contains(['[', ']']) {
            return None;
        }
        host.split_once(':').map_or("", |(_, port)| port)
    };
    // This classifies text, without dialing the address. The URI parser
    // accepts an omitted port or an integer, even outside the TCP range.
    let number = port.strip_prefix(['+', '-']).unwrap_or(port);
    let valid = match number.strip_prefix("0x").or_else(|| number.strip_prefix("0X")) {
        Some(hex) => !hex.is_empty() && hex.bytes().all(|c| c.is_ascii_hexdigit()),
        None => !number.is_empty() && number.bytes().all(|c| c.is_ascii_digit()),
    };
    (port.is_empty() || valid).then_some(url)
}

#[test]
fn echo_links_preserve_the_typed_url_and_reject_malformed_authorities() {
    for host in ["host:abc", "user@host", "user:pass@host", "[invalid]", "host:1:2", ":80", "[::1]bad", "host:-"] {
        assert_eq!(link_in(&format!("https://{host}/path")), None, "{host}");
    }
    for host in ["EXAMPLE.net", "host:", "host:80000", "host:-1", "host:0xB", "[::1]:443", "[fe80::1%25eth0]", "@host"] {
        let url = format!("https://{host}/wiki(A)?t=A#X");
        assert_eq!(link_in(&format!("{url}).")), Some(url.as_str()), "{host}");
    }
}

/// A message that was answered, and the answers to it, each with all that came of it.
pub struct Tree<'a> {
    pub root: Item<'a>,
    pub branches: Vec<Vec<Item<'a>>>,
}

/// The messages that answer each other: one quotes another, or is in its thread. An answer is later than what it answers.
pub fn trees<'a>(items: &[Item<'a>]) -> Vec<Tree<'a>> {
    let sources: Vec<String> = items.iter().map(Item::source).collect();
    let ids: HashMap<(&str, &str), usize> =
        items.iter().enumerate().filter_map(|(i, it)| Some(((sources[i].as_str(), it.line.id.as_deref().filter(|id| !id.is_empty())?), i))).collect();
    let mut answers: Vec<Vec<usize>> = vec![Vec::new(); items.len()];
    let mut answer = vec![false; items.len()];
    let mut roots = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let to = |id: &Option<String>| ids.get(&(sources[i].as_str(), id.as_deref()?)).copied();
        let earlier = |of: &usize| *of != i && items[*of].line.at <= it.line.at;
        if let Some(of) = to(&it.line.reply_to).filter(earlier).or_else(|| to(&it.line.thread).filter(earlier)) {
            answers[of].push(i);
            answer[i] = true;
            if answers[of].len() == 1 {
                roots.push(of);
            }
        }
    }
    let first = |all: &Vec<Item>| (!all.iter().any(Item::pings), Reverse(all[0].line.at));
    let run = |of: &usize| {
        let (mut run, mut stack) = (Vec::new(), vec![*of]);
        while let Some(one) = stack.pop() {
            run.push(items[one]);
            stack.extend(&answers[one]);
        }
        newest_first(&mut run);
        run
    };
    let tree = |root: usize| {
        let mut branches: Vec<_> = answers[root].iter().map(run).collect();
        branches.sort_by_key(first);
        Tree { root: items[root], branches }
    };
    let mut trees: Vec<_> = roots.into_iter().filter(|it| !answer[*it]).map(tree).collect();
    trees.sort_by_key(|it| first(&it.branches[0]));
    trees
}

/// What was talked of in more than one chat, and when: each topic's messages in twenty-four parts of the last hours.
pub fn tides<'a>(items: &[Item<'a>], now: i64, hours: i64) -> Vec<(String, Vec<Vec<Item<'a>>>)> {
    let span = hours.max(1) * HOUR;
    let recent: Vec<Item> = items.iter().filter(|it| (0..span).contains(&ago(it, now))).copied().collect();
    let several = |all: &Vec<Item>| all.iter().any(|it| it.source() != all[0].source());
    let parts = |all: Vec<Item<'a>>| {
        let mut parts = vec![Vec::new(); 24];
        for it in all {
            parts[(23 - ago(&it, now) * 24 / span) as usize].push(it);
        }
        parts
    };
    topics(&recent, usize::MAX).into_iter().filter(|(_, all)| several(all)).take(TOPICS).map(|(name, all)| (name, parts(all))).collect()
}

/// The messages a model is asked for decisions in, the oldest first, and its question.
pub fn decisions<'a>(items: &[Item<'a>]) -> (Vec<Item<'a>>, String) {
    let mut last: Vec<Item> = items.iter().take(asked::MOST).copied().collect();
    last.reverse();
    let titles: Vec<String> = last.iter().map(Item::title).collect();
    let rows: Vec<_> = last
        .iter()
        .zip(&titles)
        .map(|(it, title)| (title.as_str(), if it.line.mine { "You" } else { it.line.who.as_str() }, it.line.text.as_str()))
        .collect();
    let text = asked::numbered(&rows);
    (last, text)
}

/// Which of them are decisions, the newest first: those the model picked, or where there is no answer of it those that sound so.
pub fn decided<'a>(items: &[Item<'a>], answer: Option<&str>) -> Vec<Item<'a>> {
    let picked = answer.and_then(|answer| asked::picks(answer, items.len()));
    let picked = picked.unwrap_or_else(|| (0..items.len()).filter(|i| asked::commits(&items[*i].line.text)).collect());
    picked.into_iter().rev().map(|i| items[i]).collect()
}
