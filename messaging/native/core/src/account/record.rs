//! A record that an account's devices keep the same: the rail's order, who was blocked, which chats are archived, how the
//! app looks. Each part of the app gives its lines as they are here (a [`Part`]) and is given the account's; this finds
//! what the person changed since, joins it with what the other devices wrote, and says what is to be written.
//!
//! A line is a row named `own:<part>:<line>`. Whatever else is in the record, a row this version doesn't know or a field
//! it never heard of, goes back as it was found.
//!
//! `look` and `join` are asked with the parts as they are at that moment, and `note` with the parts once the lines that
//! `join` gave were put there, before anything else can change them.
use super::parts::{alike, gone_at, newer, personal, removes, standing, waits};
use super::rows::{Row, Rows, same};
use crate::json::{Json, Map};
use crate::text::units;
use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The most a record may be, as JSON: under what the relay takes once it is sealed and written as text.
pub const MOST: usize = 88_000;
/// How much of that is kept free of a part with more lines than would fill it.
pub const SPARE: usize = 8000;
/// The most a line may be. A longer one stays on the device it was made on.
pub const MOST_LINE: usize = 24_000;

/// What a part of the app has on this device. One that is not `ready` can't be read yet, and is left alone.
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub id: String,
    pub ready: bool,
    /// Whether what was kept of it could not be read: what is missing then was taken away by nobody.
    pub damaged: bool,
    /// The names it can have, where they are a set list that a later version adds to; empty where any name can come.
    pub covers: Vec<String>,
    pub lines: Map,
}

impl Part {
    fn start(&self) -> String {
        format!("own:{}:", self.id)
    }
    /// Its lines by their names in the record.
    fn named(&self) -> impl Iterator<Item = (String, &Json)> {
        self.lines.0.iter().filter(|(line, _)| !line.is_empty()).map(|(line, value)| (self.start() + line, value))
    }
}

/// Whether a value is too long to share.
fn long(value: &Json) -> bool {
    let length = match value {
        Json::Text(it) => units::length(it),
        Json::Halves(it) => it.len(),
        Json::Map(_) | Json::List(_) => units::length(&value.to_string()),
        _ => 0,
    };
    length > MOST_LINE
}

/// The part a row is of, and which of its lines it is.
fn split(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix("own:")?.split_once(':').filter(|(_, line)| !line.is_empty())
}

/// A row of the record as this version knows them. Anything else is a later version's.
fn known(name: &str, row: &Json) -> Option<Row> {
    split(name).and_then(|_| Row::read(row))
}

/// A record's rows by name.
type Found<'a> = HashMap<&'a str, &'a Json>;

fn found(record: &Json) -> (&[(String, Json)], Found<'_>) {
    let rows = record.get("items").and_then(Json::map).map_or(&[][..], |items| &items.0);
    (rows, rows.iter().map(|(name, row)| (name.as_str(), row)).collect())
}

/// How this device has a record.
#[derive(Clone, Debug, Default)]
pub struct Record {
    /// The account it is of.
    who: String,
    /// Whether another account was signed in to here before this one.
    another: bool,
    rows: Rows,
    /// Every line as it was when last looked at, and under a part's own name (`own:<part>:`) what the part covered.
    seen: BTreeMap<String, Json>,
    /// The lines changed here that the record doesn't have yet.
    unsent: BTreeSet<String>,
    /// The parts asked about being damaged since the app was opened.
    looked: BTreeSet<String>,
    /// The lines taken away that the record had when last read or written.
    told_gone: Vec<String>,
}

impl Record {
    /// As it was kept, for `account`. `after` is the account that was signed in to here after another one was. What was
    /// kept of another account's is let go of, and what can't be read is as if there were none.
    pub fn open(kept: &str, account: &str, after: &str) -> Self {
        let kept = Json::read(kept).unwrap_or(Json::Null);
        let who = kept.get("who").and_then(Json::str);
        let mut it = Self { who: account.into(), another: is_another(&kept), ..Self::default() };
        if who != Some(account) {
            it.another = who.is_some() || after == account;
        } else if let Some(doc) = kept.get("doc").and_then(Json::str).and_then(Json::read)
            && let Some(seen) = doc.get("observed").and_then(Json::map)
            && it.rows.join(&doc)
        {
            it.seen = seen.0.iter().cloned().collect();
            let unsent = kept.get("unsent").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str);
            it.unsent = unsent.filter(|name| it.rows.get(name).is_some()).map(str::to_owned).collect();
        }
        it
    }

    /// What to keep of it on this device.
    pub fn to_keep(&self) -> String {
        let mut kept = of(&self.who, self.another);
        if !self.unsent.is_empty() {
            kept.set("unsent", self.unsent.iter().cloned().collect::<Vec<_>>());
        }
        let mut doc = self.rows.record();
        doc.set("observed", Map(self.seen.clone().into_iter().collect()));
        kept.set("doc", Json::from(doc).to_string());
        Json::from(kept).to_string()
    }

    /// Forgets what each damaged part was last seen to have, the first time it can be read since the app was opened: the
    /// account's lines are taken as by a device new to it. Asked as the app opens, and what it leaves is kept at once, or a
    /// part that is mended by the next time would seem to have been emptied by the person.
    pub fn mend(&mut self, parts: &[Part]) {
        for part in parts.iter().filter(|part| part.ready) {
            if self.looked.insert(part.id.clone()) && part.damaged {
                let start = part.start();
                self.seen.retain(|name, _| !name.starts_with(&start));
            }
        }
    }

    /// Finds what the person changed since the last look, by `device` at `now`. Whether there is anything new to keep, and
    /// to send a moment later.
    pub fn look(&mut self, parts: &[Part], device: &str, now: i64) -> bool {
        self.mend(parts);
        parts.iter().filter(|part| part.ready).fold(false, |changed, part| self.look_at(part, device, now) || changed)
    }

    fn look_at(&mut self, part: &Part, device: &str, now: i64) -> bool {
        let start = part.start();
        // What is there at the first look was put there before, by nobody can say whom or when. From then on a line that
        // turns up is the person's doing, but for one this version has only learned to look at.
        let met = self.seen.get(&start).cloned();
        let before = |line: &str| match &met {
            None => true,
            Some(met) => !part.covers.is_empty() && !met.list().unwrap_or_default().iter().any(|one| one.str() == Some(line)),
        };
        let mut changed = false;
        for (name, value) in part.named().filter(|(_, value)| !long(value)) {
            if self.seen.get(&name).is_some_and(|had| alike(&part.id, had, value)) {
                continue;
            }
            self.seen.insert(name.clone(), value.clone());
            match before(&name[start.len()..]) {
                true if self.another && personal(&part.id) => continue,
                true => self.rows.seed(&name, value, device),
                false => self.change(&part.id, &name, value, device, now),
            }
            changed = true;
        }
        let covers = Json::from(part.covers.clone());
        if met.as_ref() != Some(&covers) {
            self.seen.insert(start.clone(), covers);
            changed = true;
        }
        if removes(&part.id) {
            let here: HashSet<_> = part.named().map(|(name, _)| name).collect();
            let of_it = self.seen.range(start.clone()..).map(|(name, _)| name).take_while(|name| name.starts_with(&start));
            let gone: Vec<_> = of_it.filter(|name| **name != start && !here.contains(*name)).cloned().collect();
            changed |= !gone.is_empty();
            for name in gone {
                self.seen.remove(&name);
                self.change(&part.id, &name, &Json::Null, device, now);
            }
        }
        changed
    }

    /// The person gave a line a value, or took it away.
    fn change(&mut self, part: &str, name: &str, value: &Json, device: &str, now: i64) {
        let had = self.rows.get(name).cloned();
        if had.as_ref().is_some_and(|had| same(had.value(), value)) {
            return;
        }
        let mut row = Row::after(had.as_ref(), value, device);
        if !self.unsent.insert(name.into()) {
            // Not sent yet, it is still the one change.
            row.set("n", had.as_ref().map_or(row.n(), Row::n));
        }
        if value.is_null() || !standing(part) {
            // Later than the one it follows, whatever this device's clock says.
            row.set("at", now.max(had.and_then(|had| had.at()).unwrap_or(0).saturating_add(1)));
        }
        self.rows.put(name, row);
    }

    /// Joins the record as it was `read` with what is here, and says which parts something changed for: each with all its
    /// lines, a null one taken away.
    pub fn join(&mut self, read: &Json, parts: &[Part], device: &str, now: i64) -> Vec<(String, Map)> {
        // What the person did while it was read is theirs, not something to write over.
        self.look(parts, device, now);
        let (rows, found) = found(read);
        self.let_go(&found);
        let mut came = HashSet::new();
        for (name, row) in rows {
            if known(name, row).is_some_and(|theirs| self.take(name, theirs, parts)) {
                came.insert(name.as_str());
            }
        }
        self.told(&found);
        parts.iter().filter(|part| part.ready).filter_map(|part| self.lines_of(part, &came)).collect()
    }

    /// Lets go of the lines taken away that another device let go of to make room. Put back they would be let go of again,
    /// and so on for ever.
    fn let_go(&mut self, found: &Found) {
        let gone: HashSet<_> = std::mem::take(&mut self.told_gone).into_iter().filter(|name| !found.contains_key(name.as_str())).collect();
        if !found.is_empty() && !gone.is_empty() {
            self.rows.retain(|name, row| !gone.contains(name) || gone_at(row).is_none() || self.unsent.contains(name));
        }
    }

    /// Takes another device's row in the place of this one's, where it is the newer. Whether that changed anything.
    fn take(&mut self, name: &str, theirs: Row, parts: &[Part]) -> bool {
        let Some(mine) = self.rows.get(name) else {
            self.rows.put(name, theirs);
            return true;
        };
        let line = split(name).filter(|(id, _)| parts.iter().any(|part| part.id == *id));
        let mut by = line.map_or(Ordering::Equal, |(part, line)| newer(part, line, mine, &theirs));
        if by.is_eq()
            && self.unsent.contains(name)
            && theirs.n() >= mine.n()
            && let (Some(here), Some(there)) = (mine.at(), theirs.at())
        {
            // Changed here and elsewhere, neither knowing of the other: the later.
            by = here.cmp(&there);
        }
        if by.is_lt() || by.is_eq() && theirs.takes(mine) {
            let new = *mine != theirs;
            self.rows.put(name, theirs);
            return new;
        }
        if by.is_gt() && mine.n() <= theirs.n() {
            // Counted past theirs, so that every device takes it.
            let mut row = mine.clone();
            row.set("n", theirs.n().saturating_add(1));
            self.rows.put(name, row);
        }
        false
    }

    /// The record has these rows now.
    fn told(&mut self, found: &Found) {
        let rows = &self.rows;
        self.unsent.retain(|name| rows.get(name).is_some_and(|row| found.get(name.as_str()).is_none_or(|there| !same(there, &row.json()))));
        self.told_gone = rows.iter().filter(|(name, row)| gone_at(row).is_some() && found.contains_key(name)).map(|(name, _)| name.into()).collect();
    }

    /// All lines a part is to have, where one that `came` or that is not so here is among them.
    fn lines_of(&self, part: &Part, came: &HashSet<&str>) -> Option<(String, Map)> {
        let (start, here) = (part.start(), part.named().collect::<HashMap<_, _>>());
        let (mut lines, mut new) = (Map::default(), false);
        for (name, row) in self.rows.iter().filter(|(name, _)| name.starts_with(&start)) {
            let mine = here.get(name).copied();
            // One too long to share is as it is here, and a part that waits keeps its own where the other's is nobody's choice.
            if mine.is_some_and(long) || waits(&part.id) && row.n() == 0 && self.seen.contains_key(name) {
                continue;
            }
            new |= came.contains(name) || !mine.map_or(row.value().is_null(), |mine| same(mine, row.value()));
            lines.0.push((name[start.len()..].into(), row.value().clone()));
        }
        lines.0.extend(part.lines.0.iter().filter(|(_, value)| long(value)).cloned());
        new.then(|| (part.id.clone(), lines))
    }

    /// The parts have the lines that `join` gave: what is there now is no doing of the person's.
    pub fn note(&mut self, parts: &[Part]) {
        for part in parts.iter().filter(|part| part.ready) {
            let start = part.start();
            self.seen.retain(|name, _| *name == start || !name.starts_with(&start));
            for (name, value) in part.named() {
                // One too long is only known to be there, so that it is missed once the person takes it away.
                match long(value) {
                    false => drop(self.seen.insert(name, value.clone())),
                    true if self.rows.get(&name).is_some() => drop(self.seen.insert(name, Json::Null)),
                    true => {}
                }
            }
        }
    }

    /// The record as it is to be written over the one `read`; none where that one says all there is to say.
    pub fn write(&mut self, read: &Json) -> Option<Json> {
        let (rows, found) = found(read);
        let mut items: Vec<_> = self.rows.iter().map(|(name, row)| (name.to_owned(), row.json())).collect();
        for (name, row) in rows.iter().filter(|(name, row)| known(name, row).is_none()) {
            match self.rows.place(name) {
                Some(at) => items[at].1 = row.clone(),
                None => items.push((name.clone(), row.clone())),
            }
        }
        let mut whole = read.map().cloned().unwrap_or_default();
        whole.set("v", Json::Int(1));
        whole.set("items", Map::default());
        self.fit(&mut items, &found, Json::from(whole.clone()).to_string().len());
        let as_read = items.len() == found.len() && items.iter().all(|(name, row)| found.get(name.as_str()).is_some_and(|was| same(was, row)));
        whole.set("items", Map(items));
        (!as_read).then(|| whole.into())
    }

    /// Leaves out of `items` what there is no room for, beside `size` bytes of everything else. What the record has stays in
    /// it, and what it doesn't have yet waits on this device, of the part with most first: so one long list never keeps the
    /// rest from being shared, and two devices with more than fits don't take turns at it. The oldest lines taken away are
    /// let go of, but only for something new that fits then: a line is remembered as taken away so that a device that was
    /// away doesn't put it back.
    fn fit(&mut self, items: &mut Vec<(String, Json)>, found: &Found, size: usize) {
        let bytes = |name: &str, row: &Json| Json::from(name).to_string().len() + row.to_string().len() + 2;
        let sizes: Vec<_> = items.iter().map(|(name, row)| bytes(name, row)).collect();
        // The last has no comma after it.
        let mut size = size + sizes.iter().sum::<usize>() - 1;
        if size <= MOST - SPARE {
            return;
        }
        let part = |name| split(name).map(|(part, _)| part);
        let (mut of_part, mut gone, mut fresh, mut grown) = (HashMap::<_, usize>::new(), vec![], vec![], vec![]);
        for (at, (name, row)) in self.rows.iter().enumerate() {
            *of_part.entry(part(name)).or_default() += sizes[at];
            let told = |was| known(name, was).and_then(|was| gone_at(&was)).is_some();
            match (gone_at(row), found.get(name)) {
                // The others have yet to be told of one taken away that the record has as if it were there.
                (gone, Some(&was)) if gone.is_none() || !told(was) => grown.push((at, was, sizes[at].saturating_sub(bytes(name, was)))),
                (Some(when), _) => gone.push((when, name, sizes[at])),
                (None, _) => fresh.push((name, sizes[at])),
            }
        }
        let room = |name| if of_part[&part(name)] > SPARE { MOST - SPARE } else { MOST };
        let (mut out, mut most) = (HashSet::new(), MOST);
        let let_go: usize = gone.iter().map(|one| one.2).sum();
        fresh.reverse();
        fresh.sort_by_key(|(name, _)| Reverse(of_part[&part(name)]));
        for (name, bytes) in fresh {
            if size - let_go > room(name) {
                size -= bytes;
                out.insert(name.to_owned());
            } else {
                most = most.min(room(name));
            }
        }
        // What grew too long for it stays in it as it was.
        for (at, was, more) in grown {
            if size - let_go > MOST && more > 0 {
                size -= more;
                items[at].1 = was.clone();
            }
        }
        most = gone.iter().filter(|(_, name, _)| !found.contains_key(name)).fold(most, |most, (_, name, _)| most.min(room(name)));
        gone.sort_unstable();
        for (_, name, bytes) in gone {
            if size > most {
                size -= bytes;
                out.insert(name.to_owned());
            }
        }
        self.rows.retain(|name, row| !out.contains(name) || gone_at(row).is_none());
        items.retain(|(name, _)| !out.contains(name));
    }

    /// What `write` gave was written.
    pub fn written(&mut self, record: &Json) {
        self.told(&found(record).1);
    }
}

/// What is left of a record kept on this device once its account is signed out of: whose it was. A device signed in
/// again joins as one that never met the record, since its lists were emptied meanwhile, by no doing of the person's.
pub fn signed_out(kept: &str) -> String {
    let kept = Json::read(kept).unwrap_or(Json::Null);
    kept.get("who").and_then(Json::str).map_or("{}".into(), |who| Json::from(of(who, is_another(&kept))).to_string())
}

/// What is left of it where the same person's account is `to` now, no more `from`: what is here goes into the new
/// account's record as into any met for the first time. None where it is not `from`'s.
pub fn moved(kept: &str, from: &str, to: &str) -> Option<String> {
    let kept = Json::read(kept)?;
    (kept.get("who")?.str()? == from).then(|| Json::from(of(to, is_another(&kept))).to_string())
}

fn is_another(kept: &Json) -> bool {
    kept.get("another").and_then(Json::bool) == Some(true)
}

fn of(who: &str, another: bool) -> Map {
    let mut kept = Map::default();
    kept.set("who", who);
    if another {
        kept.set("another", true);
    }
    kept
}

#[cfg(test)]
pub(in crate::account) mod plays;
#[cfg(test)]
mod tests;
