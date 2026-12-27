//! How the person laid out their TL;DR page: which parts are on it, how large, where, and what each shows. It is kept as
//! `tldr_layout_v1`, on a grid of twelve columns, and has no chat's words in it.
use crate::json::{Json, Map};
use crate::text::units;
use std::collections::BTreeSet;

pub const KEY: &str = "tldr_layout_v1";
pub(super) const COLUMNS: i64 = 12;
pub(super) const TALLEST: i64 = 12;
pub(super) const NARROWEST: i64 = 3;
/// A page has one part of each kind, and so many feeds.
pub(super) const FEEDS: usize = 12;

/// Every kind of part: its name, its usual width and height, and the least height it is drawn in.
pub(super) const PARTS: [(&str, i64, i64, i64); 29] = [
    ("brief", 7, 6, 5),
    ("mentions", 5, 6, 4),
    ("unread", 4, 5, 4),
    ("dms", 4, 5, 3),
    ("upcoming", 4, 5, 3),
    ("circles", 4, 5, 3),
    ("chats", 4, 5, 3),
    ("missed", 5, 6, 3),
    ("recent", 5, 6, 3),
    ("needsReply", 5, 6, 3),
    ("live", 4, 5, 3),
    ("favorites", 4, 5, 3),
    ("trending", 4, 5, 3),
    ("media", 5, 5, 3),
    ("followUps", 5, 6, 3),
    ("activity", 6, 5, 3),
    ("drafts", 4, 5, 3),
    ("decisions", 5, 6, 3),
    (FEED, 5, 6, 3),
    ("handoffs", 6, 5, 4),
    ("buriedMentions", 6, 5, 4),
    ("linkEchoes", 6, 5, 4),
    ("planChanges", 6, 5, 4),
    ("seatingChart", 6, 5, 4),
    ("replyBranches", 6, 5, 4),
    ("callRewind", 6, 5, 4),
    ("topicTides", 6, 5, 4),
    ("contextZoom", 6, 5, 4),
    ("frontPage", 12, 8, 4),
];
const FEED: &str = "feed";

const TONES: [&str; 4] = ["auto", "blue", "mint", "amber"];
const DENSITIES: [&str; 3] = ["regular", "compact", "spacious"];
const MEDIA: [&str; 4] = ["photo", "video", "file", "link"];

/// What the person chose for a part. Empty, or none, where they chose nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub title: String,
    /// How far back it looks: 1, 6 or 24 hours, or 0 for the whole day.
    pub hours: i64,
    pub density: String,
    pub tone: String,
    pub sources: BTreeSet<String>,
    pub networks: BTreeSet<String>,
    pub people: String,
    pub keywords: String,
    pub exclude: String,
    pub media: String,
    /// What a later version keeps beside these.
    pub other: Map,
}

const FIELDS: [&str; 10] = ["title", "hours", "tone", "density", "sources", "networks", "people", "keywords", "exclude", "media"];

impl Options {
    pub(super) fn read(it: &Json) -> Self {
        let text = |key: &str| units::trim(it.get_str(key).unwrap_or_default()).to_owned();
        // The first of each is what there is without a choice.
        let one = |key: &str, of: &[&str]| it.get_str(key).filter(|one| of.contains(one)).unwrap_or_default().to_owned();
        let all = |key: &str| it.get(key).and_then(Json::list).unwrap_or(&[]).iter().filter_map(Json::str).map(str::to_owned).collect();
        Self {
            title: text("title"),
            hours: it.get("hours").and_then(Json::int).filter(|hours| [1, 6, 24].contains(hours)).unwrap_or(0),
            density: one("density", &DENSITIES[1..]),
            tone: one("tone", &TONES[1..]),
            sources: all("sources"),
            networks: all("networks"),
            people: text("people"),
            keywords: text("keywords"),
            exclude: text("exclude"),
            media: one("media", &MEDIA),
            other: Map(it.map().map_or(Vec::new(), |it| it.0.iter().filter(|(key, _)| !FIELDS.contains(&key.as_str())).cloned().collect())),
        }
    }

    pub(super) fn written(&self) -> Map {
        let text = |text: &str| (!text.is_empty()).then(|| Json::from(text));
        let all = |all: &BTreeSet<String>| {
            let mut all: Vec<&str> = all.iter().map(String::as_str).collect();
            all.sort_by(|a, b| units::order(a, b));
            (!all.is_empty()).then(|| Json::List(all.into_iter().map(Json::from).collect()))
        };
        let fields = [
            text(&self.title),
            (self.hours > 0).then(|| self.hours.into()),
            text(&self.tone),
            text(&self.density),
            all(&self.sources),
            all(&self.networks),
            text(&self.people),
            text(&self.keywords),
            text(&self.exclude),
            text(&self.media),
        ];
        let known = FIELDS.iter().zip(fields).filter_map(|(key, value)| Some(((*key).to_owned(), value?)));
        Map(known.chain(self.other.0.iter().cloned()).collect())
    }
}

/// A part on the page: its kind, or `feed-2` for a feed that is not the first, and its place and size.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub key: String,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    pub options: Options,
}

impl Slot {
    fn at(&self, x: i64, y: i64) -> Self {
        Self { x, y, ..self.clone() }
    }
    fn end(&self) -> i64 {
        self.x + self.w
    }
    fn bottom(&self) -> i64 {
        self.y + self.h
    }
    fn overlaps(&self, other: &Self) -> bool {
        self.x < other.end() && self.end() > other.x && self.y < other.bottom() && self.bottom() > other.y
    }
}

/// The kind that a part's key names.
fn part(key: &str) -> Option<&'static (&'static str, i64, i64, i64)> {
    let kind = match key.strip_prefix("feed-") {
        // As it is written, and no other way.
        Some(number) if number.parse().is_ok_and(|n: usize| (1..FEEDS).contains(&n) && n.to_string() == number) => FEED,
        _ => key,
    };
    PARTS.iter().find(|(name, ..)| *name == kind)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout(pub Vec<Slot>);

impl Layout {
    /// The page there is before the person changes it. A circle's or a workspace's has no conversations with one person.
    pub fn usual(community: bool) -> Self {
        let third = if community { "recent" } else { "dms" };
        let all = [("brief", 0, 0, 7, 6), ("mentions", 7, 0, 5, 6), ("unread", 0, 6, 4, 5), (third, 4, 6, 4, 5), ("upcoming", 8, 6, 4, 5)];
        Self(all.into_iter().map(|(key, x, y, w, h)| Slot { key: key.into(), x, y, w, h, options: Options::default() }).collect())
    }

    /// None where it was not kept, or is none that this version can draw whole: then there is the usual one.
    pub fn read(text: &str) -> Option<Self> {
        let all = Json::read(text)?;
        let all = all.list()?;
        let mut slots: Vec<Slot> = Vec::new();
        for one in all {
            let (place, options) = match one.list()? {
                [place @ .., options @ Json::Map(_)] => (place, Options::read(options)),
                place => (place, Options::default()),
            };
            let [key, x, y, w, h] = place else { return None };
            let (key, x, y, w, h) = (key.str()?, x.int()?, y.int()?, w.int()?, h.int()?);
            let (.., least) = part(key)?;
            let across = (0..COLUMNS).contains(&x) && (NARROWEST..=COLUMNS - x).contains(&w);
            let down = (0..=TALLEST * all.len() as i64).contains(&y) && (*least..=TALLEST).contains(&h);
            let slot = Slot { key: key.into(), x, y, w, h, options };
            if !across || !down || slots.iter().any(|had| had.key == slot.key || had.overlaps(&slot)) {
                return None;
            }
            slots.push(slot);
        }
        Some(Self::settled(slots))
    }

    pub fn written(&self) -> String {
        let slot = |it: &Slot| {
            let options = it.options.written();
            let place = [it.x, it.y, it.w, it.h].map(Json::from);
            let options = (!options.0.is_empty()).then_some(Json::Map(options));
            Json::List([it.key.as_str().into()].into_iter().chain(place).chain(options).collect())
        };
        Json::List(self.0.iter().map(slot).collect()).to_string()
    }

    /// In reading order, without rows that nothing is in.
    fn settled(mut slots: Vec<Slot>) -> Self {
        slots.sort_by_key(|it| (it.y, it.x));
        let (mut end, mut gap) = (0, 0);
        for slot in &mut slots {
            gap += (slot.y - end).max(0);
            end = end.max(slot.bottom());
            slot.y -= gap;
        }
        Self(slots)
    }

    pub fn options(&self, key: &str) -> Options {
        self.0.iter().find(|it| it.key == key).map(|it| it.options.clone()).unwrap_or_default()
    }

    pub fn configure(&mut self, key: &str, options: Options) {
        if let Some(slot) = self.0.iter_mut().find(|it| it.key == key) {
            slot.options = options;
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.0.retain(|it| it.key != key);
        *self = Self::settled(std::mem::take(&mut self.0));
    }

    /// Whether there may be one more of a kind.
    pub fn takes(&self, kind: &str) -> bool {
        self.free_key(kind).is_some()
    }

    fn free_key(&self, kind: &str) -> Option<String> {
        let keys = (0..if kind == FEED { FEEDS } else { 1 }).map(|n| if n == 0 { kind.to_owned() } else { format!("{kind}-{n}") });
        keys.into_iter().find(|key| self.0.iter().all(|it| it.key != *key))
    }

    /// Puts another part of a kind at the first place that has room for it.
    pub fn add(&mut self, kind: &str) {
        let Some((key, (_, w, h, _))) = self.free_key(kind).zip(part(kind)) else { return };
        let slot = Slot { key, x: 0, y: 0, w: *w, h: *h, options: Options::default() };
        let slot = fit(&self.0, &slot, None);
        self.0.push(slot);
        *self = Self::settled(std::mem::take(&mut self.0));
    }

    /// Moves a part as far as it was dragged from where it was when that began.
    pub fn shift(&self, key: &str, dx: i64, dy: i64) -> Self {
        let Some(old) = self.0.iter().find(|it| it.key == key) else { return self.clone() };
        let to = old.at(old.x.saturating_add(dx).clamp(0, COLUMNS - old.w), old.y.saturating_add(dy).clamp(0, bottom(&self.0)));
        self.placed(old, to, NARROWEST, true)
    }

    /// Moves a part up or down among the others, where they are drawn one under another.
    pub fn reorder(&self, key: &str, by: i64) -> Self {
        let Some(from) = self.0.iter().position(|it| it.key == key) else { return self.clone() };
        let to = (from as i64).saturating_add(by).clamp(0, self.0.len() as i64 - 1) as usize;
        if from == to {
            return self.clone();
        }
        let mut next = self.0.clone();
        let slot = next.remove(from);
        next.insert(to, slot);
        let (mut x, mut y, mut end) = (0, 0, 0);
        for slot in &mut next {
            if x + slot.w > COLUMNS {
                (x, y) = (0, end);
            }
            (slot.x, slot.y) = (x, y);
            x += slot.w;
            end = end.max(slot.bottom());
        }
        Self::settled(next)
    }

    /// Makes a part larger or smaller. `narrowest` is the least width there is room to draw one in.
    pub fn resize(&self, key: &str, dw: i64, dh: i64, narrowest: i64) -> Self {
        let Some(old) = self.0.iter().find(|it| it.key == key) else { return self.clone() };
        let least = part(key).map_or(TALLEST, |it| it.3);
        let narrowest = narrowest.clamp(NARROWEST, COLUMNS);
        let w = old.w.saturating_add(dw).clamp(narrowest, COLUMNS);
        let h = old.h.saturating_add(dh).clamp(least, TALLEST);
        self.placed(old, Slot { w, h, ..old.at(old.x.min(COLUMNS - w), old.y) }, narrowest, false)
    }

    /// Puts `next` where `old` was, and those it is over now somewhere else.
    fn placed(&self, old: &Slot, next: Slot, narrowest: i64, moving: bool) -> Self {
        if *old == next {
            return self.clone();
        }
        let rest = self.0.iter().filter(|it| it.key != old.key);
        let (under, free): (Vec<&Slot>, Vec<&Slot>) = rest.partition(|it| next.overlaps(it));
        let mut placed: Vec<Slot> = [next.clone()].into_iter().chain(free.into_iter().cloned()).collect();
        for it in &under {
            // The one it was put on takes its place, where it fits there.
            let swap = it.at(old.x, old.y);
            if moving && under.len() == 1 && swap.end() <= COLUMNS && !placed.iter().any(|had| swap.overlaps(had)) {
                placed.push(swap);
                continue;
            }
            // One that grew takes the room from those beside it.
            if !moving && old.y == it.y && old.h == it.h && next.w > old.w {
                let after = it.x > old.x;
                let x = if after { next.end() } else { it.x };
                let w = if after { it.end() - x } else { next.x - x };
                if w >= narrowest {
                    placed.push(Slot { w, ..it.at(x, it.y) });
                    continue;
                }
            }
            placed.push(fit(&placed, it, Some(if moving { old } else { it })));
        }
        Self::settled(placed)
    }
}

fn bottom(slots: &[Slot]) -> i64 {
    slots.iter().map(Slot::bottom).max().unwrap_or(0)
}

/// Where there is room for a part: the first such place, or the one nearest to `near`, and rather among the others than
/// below them.
fn fit(placed: &[Slot], slot: &Slot, near: Option<&Slot>) -> Slot {
    let last = bottom(placed);
    let places = (0..=last).flat_map(|y| (0..=COLUMNS - slot.w).map(move |x| slot.at(x, y)));
    let mut free = places.filter(|it| !placed.iter().any(|had| it.overlaps(had)));
    let found = match near {
        None => free.next(),
        Some(near) => free.min_by_key(|it| (it.x - near.x).abs() + 2 * (it.y - near.y).abs() + 3 * (it.bottom() - last).max(0)),
    };
    found.unwrap_or_else(|| slot.at(0, last))
}
