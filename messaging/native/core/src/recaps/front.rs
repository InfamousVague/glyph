//! What the page leads with: the day's chats by how much there is to each, and for each a headline, out of the sentence that a
//! model made of it or else of what somebody said. And the plans that people name an hour of a day for.
use super::day::{Card, Line};
use crate::patterns;
use crate::strangers::codes;
use crate::text::letters::is_letter;
use crate::text::recap::tidy;
use crate::text::{small, units};
use crate::time::{DAY, HOUR, MINUTE};

const MOST: usize = 7;
/// The one that led stays the first while it is among so many, so that the page is not another under whoever reads it.
const KEPT: usize = 3;
/// The last moment that a calendar has.
const LATEST: i64 = 8_640_000_000_000_000;

patterns! {
    LINK = r"\b\w+://\S+|\bwww\.\S+";
    DAYS = r"\b(?:today|tonight|tomorrow|monday|tuesday|wednesday|thursday|friday|saturday|sunday)\b";
    /// 7 pm, 7:30 pm, 19:30; and what follows a colon but no hour, for a text that has more than one time.
    CLOCKS = r"\b\d{1,2}(?::[0-5]\d)?\s*(?:am|pm)\b|\b\d{1,2}:[0-5]\d\b|:\d\d\b";
    OFF = r"\b(?:cancelled|canceled|cancel|postponed|reschedule|not|never|instead|can(?:.|’|‘|´)t|won(?:.|’|‘|´)t|utc|gmt|est|pst|edt|pdt)\b";
}

#[derive(Clone, Debug, PartialEq)]
pub struct Story<'a> {
    pub card: &'a Card,
    pub headline: String,
    /// What is said under it.
    pub line: String,
    /// Whose words the headline is; none where it is a model's.
    pub by: Option<&'a Line>,
    /// The newest photo: its message, and which of that one's files it is.
    pub picture: Option<(&'a Line, usize)>,
}

/// The day's stories, the first of them the lead. `sentence` is what a model made of a card, and `led` the key of the card
/// that led before.
pub fn page<'a>(cards: &'a [Card], sentence: impl Fn(&Card) -> Option<String>, now: i64, led: &str) -> Vec<Story<'a>> {
    page_with_limit(cards, |_, card| sentence(card), now, Some(led), None).into_iter().map(|(_, story)| story).collect()
}

/// Retain the input positions even when two cards share a key. A previous lead must fit on this page to stay.
pub(super) fn page_with_limit<'a>(
    cards: &'a [Card],
    sentence: impl Fn(usize, &Card) -> Option<String>,
    now: i64,
    led: Option<&str>,
    most: Option<usize>,
) -> Vec<(usize, Story<'a>)> {
    let mut told: Vec<_> =
        cards.iter().enumerate().filter_map(|(i, card)| story(card, sentence(i, card)).map(|it| (weight(&it, now), i, it))).collect();
    told.sort_by(|(a, _, one), (b, _, two)| b.total_cmp(a).then(two.card.last.cmp(&one.card.last)));
    let mut page: Vec<_> = told.into_iter().take(most.unwrap_or(MOST)).map(|(_, i, it)| (i, it)).collect();
    if let Some(at) = led.and_then(|key| page.iter().take(KEPT).position(|(_, it)| it.card.key() == key)) {
        page[..=at].rotate_right(1);
    }
    page
}

/// How much there is to a chat: messages, people, somebody who calls for the person, a picture. Eight hours are worth one.
fn weight(story: &Story, now: i64) -> f64 {
    let card = story.card;
    let worth = |it: bool, much: f64| if it { much } else { 0.0 };
    let hours = (now.saturating_sub(card.last) / MINUTE) as f64 / 60.0;
    2.0 * (1.0 + card.count.min(24) as f64).ln()
        + card.writers().len().min(4) as f64
        + worth(card.missed(), 2.0)
        + worth(card.missed() && card.mentioned, 3.0)
        + worth(story.picture.is_some(), 5.0)
        + worth(story.by.is_none(), 1.5)
        - hours.max(0.0) / 8.0
}

fn story(card: &Card, sentence: Option<String>) -> Option<Story<'_>> {
    if !card.chat.known {
        return None;
    }
    let photo = |it: &'_ Line| it.files.iter().position(|file| file.kind == "photo" && file.drawn);
    let picture = card.lines.iter().rev().find_map(|it| Some((it, photo(it)?)));
    let mut said = sentence.map(|it| sentences(&it)).unwrap_or_default().into_iter();
    if let Some(headline) = said.next() {
        return Some(Story { card, headline, line: said.collect::<Vec<_>>().join(" "), by: None, picture });
    }
    // The most that anyone else said in one message, the words with the picture before others, and the late before the early.
    let said: Vec<&Line> = card.lines.iter().filter(|it| !it.mine && quotable(&it.text, 6)).collect();
    let worth = |(i, it): &(usize, &&Line)| {
        let long = units::length(&plain(&it.text)) as f64;
        let fits = if long < 18.0 { long / 18.0 } else { (110.0 / long).min(1.0) };
        let shown = picture.is_some_and(|(with, _)| std::ptr::eq(with, **it));
        2.0 * fits + (i + 1) as f64 / said.len() as f64 + if shown { 1.0 } else { 0.0 }
    };
    let (_, best) = said.iter().enumerate().max_by(|a, b| worth(a).total_cmp(&worth(b)))?;
    let after = card.lines.iter().find(|it| it.at > best.at && quotable(&it.text, 14)).filter(|it| !it.who.is_empty());
    let line = after.map_or(String::new(), |it| format!("{}: {}", it.who, plain(&it.text)));
    Some(Story { card, headline: plain(&best.text), line, by: Some(best), picture })
}

/// A text on one line, without its links.
fn plain(text: &str) -> String {
    let text = tidy(text);
    let mut left = String::with_capacity(text.len());
    let mut from = 0;
    for link in LINK.all(&text) {
        left.push_str(&text[from..link.start]);
        left.push(' ');
        from = link.end;
    }
    left.push_str(&text[from..]);
    tidy(&left)
}

/// Whether words can stand in large type, for whoever looks over a shoulder: so many letters, more than a link or a face, and
/// no code to sign in with.
pub fn quotable(text: &str, least: usize) -> bool {
    let text = plain(text);
    let code = units::length(&text) < 160 && has_number(&text) || codes::code(&text).is_some();
    !text.starts_with(['🔐', '🔒']) && !code && text.chars().filter(|c| is_letter(*c)).count() >= least
}

/// Whether there is a number of four to eight digits, with a gap or a dash after the third where it has one.
fn has_number(text: &str) -> bool {
    let run = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let mut rest = text;
    while let Some(at) = rest.find(|c: char| c.is_ascii_digit()) {
        let long = run(&rest[at..]);
        let after = &rest[at + long..];
        if (4..=8).contains(&long) || long == 3 && after.starts_with([' ', '-']) && (1..=5).contains(&run(&after[1..])) {
            return true;
        }
        rest = after;
    }
    false
}

/// A text a sentence at a time. A stop in a number, an address or after an initial ends none.
pub fn sentences(text: &str) -> Vec<String> {
    let text = tidy(text);
    let begins = |c: char| is_letter(c) && !c.is_lowercase() || c.is_numeric() || matches!(c, '“' | '"');
    let (mut out, mut from) = (Vec::new(), 0);
    for (at, c) in text.char_indices() {
        if at < from {
            continue;
        }
        let mut end = at + c.len_utf8();
        if matches!(c, '。' | '！' | '？') {
            if end == text.len() {
                continue;
            }
        } else if matches!(c, '.' | '!' | '?' | '…') {
            end += text[end..].chars().next().filter(|c| matches!(c, '”' | '"' | '’' | ')')).map_or(0, char::len_utf8);
            if !text[end..].strip_prefix(' ').is_some_and(|next| next.starts_with(begins)) {
                continue;
            }
            // "Dr. Osei", "J. Park", "vs. Leeds": too short a word to be the end of anything.
            if c == '.' && units::length(text[from..at].rsplit(' ').next().unwrap_or_default()) <= 2 {
                continue;
            }
        } else {
            continue;
        }
        out.push(units::trim(&text[from..end]).to_owned());
        from = end;
    }
    out.push(units::trim(&text[from..]).to_owned());
    out.retain(|it| !it.is_empty());
    out
}

/// When something is planned for that a message names one day and one hour of, by the clock where it is read: "tomorrow at 7
/// pm" is the day after the message, whenever it is read. `here` is how far local time is ahead of the world's at a time.
pub fn plan(text: &str, sent: i64, here: &dyn Fn(i64) -> i64) -> Option<i64> {
    if !(0..=LATEST).contains(&sent) {
        return None;
    }
    let offset = here(sent);
    let at = wall_time(text, sent, offset)?;
    // The clocks may be changed until then, and an hour may be left out.
    let guess = at - here(at - offset);
    let then = if guess + here(guess) == at { guess } else { at - here(guess) };
    (then + here(then) == at && then > sent).then_some(then)
}

/// The requested clock components, encoded as UTC for the host's local calendar.
pub(super) fn wall_time(text: &str, sent: i64, offset: i64) -> Option<i64> {
    let words: String = tidy(text).chars().map(small).collect();
    let (days, clocks) = (DAYS.all(&words), CLOCKS.all(&words));
    let ([day], [clock]) = (&days[..], &clocks[..]) else { return None };
    if OFF.is_in(&words) || !(0..=LATEST).contains(&sent) {
        return None;
    }
    let (day, clock) = (&words[day.clone()], &words[clock.clone()]);
    let half = clock.strip_suffix("am").map(|clock| (clock, 0)).or(clock.strip_suffix("pm").map(|clock| (clock, 12)));
    let (hour, minute) = half.map_or(clock, |(clock, _)| clock.trim_end()).split_once(':').map_or_else(
        || Some((half?.0.trim_end().parse().ok()?, 0)),
        |(hour, minute)| Some((hour.parse::<i64>().ok()?, minute.parse::<i64>().ok()?)),
    )?;
    let hour = match half {
        Some((_, late)) if (1..=12).contains(&hour) => hour % 12 + late,
        None if hour < 24 => hour,
        _ => return None,
    };
    let local = sent.checked_add(offset)?;
    if !(-DAY..=LATEST + DAY).contains(&local) {
        return None;
    }
    let today = local.div_euclid(DAY);
    // The world's first day was a Thursday.
    let weekday = (today + 3).rem_euclid(7);
    const WEEK: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    let ahead = match day {
        "today" | "tonight" => 0,
        "tomorrow" => 1,
        _ => (WEEK.iter().position(|it| *it == day)? as i64 - weekday).rem_euclid(7),
    };
    let wall = (today + ahead) * DAY + hour * HOUR + minute * MINUTE;
    (wall <= LATEST).then_some(wall)
}
