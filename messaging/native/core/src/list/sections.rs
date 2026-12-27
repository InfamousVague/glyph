//! Which section a chat is in: where the person filed it, or else the first section whose own rule takes it.
use super::Row;
use std::collections::HashMap;

/// The section that what looks like spam goes to.
const SPAM: &str = "spam";

/// A section that a plugin gives the list, as the person has set it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    pub id: String,
    /// A kind that the list's filter shows or hides, and no tab.
    pub filter: bool,
    /// Whether Messages shows what is in it.
    pub shown: bool,
    /// A kind the app hides until the person shows it.
    pub quiet: bool,
    /// From another developer.
    pub foreign: bool,
    /// Such a plugin that was stopped for a while.
    pub paused: bool,
}

/// The sections of the plugins that are on, in the order they are asked.
#[derive(Default)]
pub struct Sections {
    all: Vec<Section>,
    /// Messages leaves out the chats that no section has.
    others_hidden: bool,
    filed: Filed,
}

impl Sections {
    pub fn new(all: Vec<Section>, others: bool, filed: &str) -> Self {
        Self { all, others_hidden: !others, filed: Filed::read(filed) }
    }

    /// The section a chat is in, and the tabs of other developers it is shown in besides.
    pub fn of(&self, row: &Row) -> (Option<String>, Vec<String>) {
        if row.workspace {
            return Default::default();
        }
        let is_spam = self.named(SPAM).filter(|_| row.scam && !row.trusted);
        let of = is_spam.or_else(|| self.filed_in(row)).filter(|it| !(it.id == SPAM && row.trusted));
        let views = of.map_or(vec![], |of| self.besides(row, of));
        (of.map(|it| it.id.clone()), views)
    }

    fn filed_in(&self, row: &Row) -> Option<&Section> {
        match self.filed.of(number(&row.key)?) {
            Some("") => None,
            // What the person filed with another developer's plugin is its for as long as it may act on it.
            Some(id) => self.named(id).filter(|it| !it.foreign || row.packs && !it.paused).or_else(|| self.by_rules(row)),
            None => self.by_rules(row),
        }
    }

    fn by_rules(&self, row: &Row) -> Option<&Section> {
        self.all.iter().find(|it| row.tags.contains(&it.id))
    }

    /// The other tabs. None for what the person filed, or what is hidden or would be.
    fn besides(&self, row: &Row, of: &Section) -> Vec<String> {
        if !row.packs || !of.shown || of.quiet || number(&row.key).is_none_or(|it| self.filed.of(it).is_some()) {
            return vec![];
        }
        let also = self.all.iter().filter(|it| it.foreign && !it.filter && it.shown && it.id != of.id && row.tags.contains(&it.id));
        also.map(|it| it.id.clone()).collect()
    }

    fn named(&self, id: &str) -> Option<&Section> {
        self.all.iter().find(|it| it.id == id)
    }

    /// Whether Messages shows the chats of a section; none for those that no section has.
    pub fn shows(&self, section: Option<&str>) -> bool {
        section.map_or(!self.others_hidden, |id| self.named(id).is_none_or(|it| it.shown))
    }

    /// Whether the filter hides them.
    pub fn hides(&self, section: Option<&str>) -> bool {
        !self.shows(section) && section.is_none_or(|id| self.named(id).is_some_and(|it| it.filter))
    }

    /// Files a chat in a section, or in Messages. Where it would be there without, its filing is forgotten. The text all of
    /// it is kept as; None for what can't be filed.
    #[cfg(test)]
    pub fn file(&mut self, row: &Row, section: Option<&str>) -> Option<String> {
        let number = number(&row.key)?;
        let is_there = self.by_rules(row).map(|it| it.id.as_str()) == section;
        self.filed.set(number, (!is_there).then(|| section.unwrap_or_default().into()));
        Some(self.filed.text())
    }

    /// The chats filed by hand, by their numbers, and whether the filter hides them there: Android's notifications go by it.
    /// One filed in a section that isn't there is left to the rules.
    #[cfg(test)]
    pub fn hushed(&self) -> Vec<(i64, bool)> {
        let all = self.filed.by.iter().filter(|(_, (_, id))| id.is_empty() || self.named(id).is_some());
        all.map(|(&number, (_, id))| (number, !id.is_empty() && self.hides(Some(id)))).collect()
    }
}

/// Where the person filed chats by hand, by their numbers: a section, or nothing for Messages. Kept as
/// `12:codes,40:,77:spam`.
#[derive(Default)]
pub(crate) struct Filed {
    /// With their places in that text.
    by: HashMap<i64, (usize, String)>,
    /// The next place.
    next: usize,
}

impl Filed {
    pub(crate) fn read(text: &str) -> Self {
        let mut it = Self::default();
        for (number, section) in text.split(',').filter_map(|one| one.split_once(':')) {
            if let Ok(number) = number.parse() {
                it.set(number, Some(section.into()));
            }
        }
        it
    }

    fn of(&self, number: i64) -> Option<&str> {
        self.by.get(&number).map(|(_, section)| section.as_str())
    }

    pub(crate) fn set(&mut self, number: i64, section: Option<String>) {
        if let Some(section) = section {
            self.next += 1;
            self.by.entry(number).or_insert((self.next, String::new())).1 = section;
        } else {
            self.by.remove(&number);
        }
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = (i64, &str)> {
        let mut all: Vec<_> = self.by.iter().collect();
        all.sort_unstable_by_key(|(_, (place, _))| place);
        all.into_iter().map(|(&number, (_, section))| (number, section.as_str()))
    }

    pub(crate) fn text(&self) -> String {
        let all: Vec<_> = self.entries().map(|(number, section)| format!("{number}:{section}")).collect();
        all.join(",")
    }
}

/// The number a chat is filed under: a conversation's own, and one made of the name of another app's chat, far below any
/// of those. None for a space.
fn number(key: &str) -> Option<i64> {
    let (kind, id) = key.split_once(':')?;
    match kind {
        "t" => id.parse().ok(),
        "n" => Some(chat_number(id)),
        _ => None,
    }
}

pub fn chat_number(chat: &str) -> i64 {
    -(1 << 40) - i64::from(dart_hash(chat))
}

/// `String.hashCode` in Dart. The numbers made of it are kept, so it must come out the same.
pub(crate) fn dart_hash(text: &str) -> u32 {
    let mut hash = text.encode_utf16().fold(0u32, |hash, unit| {
        let hash = hash.wrapping_add(unit.into());
        let hash = hash.wrapping_add(hash << 10);
        hash ^ (hash >> 6)
    });
    hash = hash.wrapping_add(hash << 3);
    hash ^= hash >> 11;
    hash = hash.wrapping_add(hash << 15);
    (hash & 0x3fff_ffff).max(1)
}
