//! What someone typed to search, read into words and filters. A filter is one value of a field, as whatever Maya wrote, or
//! wrote today.
use crate::text::{base64, fold, is_gap, units};
use crate::time::{Calendar, HOUR};
use crate::{json, names, wire};
use sha2::{Digest, Sha256};

names! {
    /// What a search can be narrowed by.
    pub enum SearchField { From, Place, Tag, Has, When, Network, Status }
    /// What a search finds. Of rows that answer alike, one of an earlier kind comes first.
    pub enum SearchKind { All, People, Spaces, Messages, Files, Plugins, Actions }
}

wire! {
    /// One value of a field, and what a person reads for it, and may type.
    pub struct SearchFilter {
        pub field: SearchField,
        pub id: String,
        pub label: String,
    }
}

pub use SearchField as Field;
use SearchField::*;

impl Field {
    /// What is typed before a value of each.
    pub(super) const TYPED: [(Self, &str); 7] =
        [(From, "from"), (Place, "in"), (Tag, "tag"), (Has, "has"), (When, "when"), (Network, "on"), (Status, "is")];
}

/// What one of a few is kept as.
pub(super) fn name_of(it: impl std::fmt::Debug) -> String {
    format!("{it:?}").to_lowercase()
}

pub use SearchFilter as Filter;

impl Filter {
    /// Whether it is one value with another, whatever each is called.
    pub fn is(&self, other: &Self) -> bool {
        (self.field, &self.id) == (other.field, &other.id)
    }
    pub fn new(field: Field, id: &str, label: &str) -> Self {
        Self { field, id: id.into(), label: label.into() }
    }
    /// A tag of the person's own.
    pub fn own_tag(label: &str) -> Self {
        let label = units::trim(label);
        Self { field: Tag, id: format!("own:{}", folded(label)), label: label.into() }
    }
}

/// The filters there always are.
pub const FIXED: [(Field, &str, &str); 12] = [
    (Has, "file", "File"),
    (Has, "image", "Image"),
    (Has, "link", "Link"),
    (Status, "unread", "Unread"),
    (Status, "read", "Read"),
    (Status, "draft", "Draft"),
    (From, "self", "You"),
    (When, "today", "Today"),
    (When, "yesterday", "Yesterday"),
    (When, "week", "This week"),
    (When, "7d", "Last 7 days"),
    (When, "30d", "Last 30 days"),
];

pub(super) fn folded(text: &str) -> String {
    fold(text).collect()
}

/// The words of a text, each once for every time it is there.
pub(super) fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(is_gap).filter(|word| !word.is_empty())
}

/// What anything found is known by in what is kept, made of what tells it from all others. It gives none of that away.
pub fn id(parts: json::Json) -> String {
    base64::encode(&Sha256::digest(parts.to_string())).replace('+', "-").replace('/', "_")
}

/// What was typed, read.
#[derive(Debug, PartialEq)]
pub struct Typed {
    /// All that is no filter.
    pub text: String,
    pub filters: Vec<Filter>,
    /// The field and the start of a value that is still being typed.
    pub unfinished: Option<(Field, String)>,
}

impl Typed {
    /// `in:harbor` is a filter where just one of the `values` of its field has that label or id. Otherwise it is text, or
    /// unfinished where nothing comes after it.
    pub fn read(typed: &str, values: &[Filter]) -> Self {
        let (mut text, mut from) = (String::new(), 0);
        let mut read = Self { text: String::new(), filters: Vec::new(), unfinished: None };
        while let Some(it) = Operator::next(typed, from) {
            text.push_str(&typed[from..it.start]);
            let bare = it.value.replace('"', "");
            let value = folded(bare.strip_prefix('#').unwrap_or(&bare));
            let mut same = values.iter().filter(|one| one.field == it.field && (one.id == value || fold(&one.label).eq(value.chars())));
            match (same.next(), same.next()) {
                (Some(one), None) if !value.is_empty() => {
                    if !read.filters.iter().any(|it| it.is(one)) {
                        read.filters.push(one.clone());
                    }
                    text.push(' ');
                }
                _ if it.end == typed.len() => {
                    read.unfinished = Some((it.field, value));
                    text.push(' ');
                }
                _ => text.push_str(&typed[it.start..it.end]),
            }
            from = it.end;
        }
        text.push_str(&typed[from..]);
        read.text = units::trim(&text).into();
        read
    }
}

/// Whether a filter is being asked for, finished or not.
pub fn has_operator(typed: &str) -> bool {
    Operator::next(typed, 0).is_some()
}

/// `in:harbor` or `in:"The harbor"` at the beginning or after a gap, which is a part of it.
struct Operator<'a> {
    start: usize,
    end: usize,
    field: Field,
    value: &'a str,
}

impl<'a> Operator<'a> {
    fn next(typed: &'a str, from: usize) -> Option<Self> {
        let first = (from == 0).then(|| Self::at(typed, 0, 0)).flatten();
        first.or_else(|| {
            let gaps = typed[from..].char_indices().filter(|(_, c)| is_gap(*c));
            gaps.map(|(at, gap)| from + at..from + at + gap.len_utf8()).find_map(|gap| Self::at(typed, gap.start, gap.end))
        })
    }

    /// The one that begins at `start` and whose name begins at `name`.
    fn at(typed: &'a str, start: usize, name: usize) -> Option<Self> {
        let rest = &typed[name..];
        let (field, value) = Field::TYPED.iter().find_map(|(field, name)| {
            let named = rest.get(..name.len())?.eq_ignore_ascii_case(name);
            Some((*field, rest[name.len()..].strip_prefix(':').filter(|_| named)?))
        })?;
        let quoted = value.strip_prefix('"').and_then(|it| Some(it.find('"')? + 2));
        let long = quoted.or_else(|| value.find(|c| is_gap(c) || c == '"')).unwrap_or(value.len());
        Some(Self { start, end: typed.len() - value.len() + long, field, value: &value[..long] })
    }
}

/// The day it is where the person is, by the device's calendar and clock, whose hours are not all as long. Every time is in
/// milliseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct Today {
    /// Monday is 1.
    pub weekday: u32,
    /// When these days began: tomorrow, today, yesterday, this week's Monday, the first of the last seven and of the last
    /// thirty.
    pub tomorrow: i64,
    pub today: i64,
    pub yesterday: i64,
    pub monday: i64,
    pub seven: i64,
    pub thirty: i64,
    /// Nine in the morning, today and on each of the next three days.
    pub nines: [i64; 4],
}

impl Today {
    pub fn of(calendar: &Calendar, now: i64) -> Self {
        let today = calendar.day(now);
        // The first of 1970 was a Thursday.
        let weekday = (today + 3).rem_euclid(7);
        let begins = |ago| calendar.at(today - ago, 0);
        Self {
            weekday: weekday as u32 + 1,
            tomorrow: begins(-1),
            today: begins(0),
            yesterday: begins(1),
            monday: begins(weekday),
            seven: begins(6),
            thirty: begins(29),
            nines: std::array::from_fn(|day| calendar.at(today + day as i64, 9 * HOUR)),
        }
    }

    /// From when to when what a filter finds was written.
    pub fn range(&self, when: &str) -> Option<(i64, i64)> {
        self.ranges().into_iter().find(|it| it.0 == when).map(|it| it.1)
    }

    /// The filters that find what was written then.
    pub fn found_by(&self, at: i64) -> impl Iterator<Item = &'static str> {
        self.ranges().into_iter().filter(move |(_, (from, to))| (*from..*to).contains(&at)).map(|it| it.0)
    }

    fn ranges(&self) -> [(&'static str, (i64, i64)); 5] {
        let since = |day| (day, self.tomorrow);
        [
            ("today", since(self.today)),
            ("yesterday", (self.yesterday, self.today)),
            ("week", since(self.monday)),
            ("7d", since(self.seven)),
            ("30d", since(self.thirty)),
        ]
    }

    /// The first nine in the morning after `now` that is on no weekend.
    pub fn next_weekday(&self, now: i64) -> i64 {
        let mut days = self.nines.into_iter().zip(self.weekday..);
        days.find(|(nine, day)| *nine > now && matches!(day % 7, 1..=5)).map_or(self.nines[3], |it| it.0)
    }
}
