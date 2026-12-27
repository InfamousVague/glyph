//! Rows that every device of an account may write. Each is counted on its own, so a change to one replaces no other, and
//! devices that took in the same rows have the same, in whatever order they came.
use crate::json::{Json, Map};
use crate::text::units;
use std::borrow::Cow;
use std::collections::HashMap;

/// One row, with whatever a later version put in it: how often it was changed, by which device last, and its value, which
/// is null where it was taken away.
#[derive(Clone, Debug, PartialEq)]
pub struct Row(Map);

impl Row {
    /// None for what this version doesn't know as a row.
    pub fn read(it: &Json) -> Option<Self> {
        let row = it.map()?;
        let known = row.get("n")?.int()? >= 0 && row.get("d")?.text().is_some() && row.get("value").is_some();
        known.then(|| Self(row.clone()))
    }
    /// The row after `device` gave it `value`.
    pub fn after(had: Option<&Self>, value: &Json, device: &str) -> Self {
        let mut row = had.cloned().unwrap_or(Self(Map::default()));
        row.0.set("n", row.n().saturating_add(1));
        row.0.set("d", device);
        row.0.set("value", value.clone());
        row
    }
    pub fn n(&self) -> i64 {
        self.0.get("n").and_then(Json::int).unwrap_or_default()
    }
    /// The device that changed it last.
    pub fn device(&self) -> Cow<'_, str> {
        self.0.get("d").and_then(Json::text).unwrap_or_default()
    }
    /// What a later version, or a part of its own, has beside those.
    pub fn get(&self, name: &str) -> Option<&Json> {
        self.0.get(name)
    }
    /// When the person changed it, where that was written down.
    pub fn at(&self) -> Option<i64> {
        self.0.get("at")?.int()
    }
    pub fn value(&self) -> &Json {
        self.0.get("value").unwrap_or(&Json::Null)
    }
    pub fn set(&mut self, name: &str, it: i64) {
        self.0.set(name, it);
    }
    /// Whether it comes after `other`: changed more often, or of two changed as often one of them on every device.
    fn follows(&self, other: &Self) -> bool {
        // One with an expiry is a draft let go of, which must not undo what was written elsewhere meanwhile.
        let stays = |row: &Self| row.0.get("expires").is_none();
        let by = self.n().cmp(&other.n()).then(stays(self).cmp(&stays(other)));
        let by = by.then_with(|| units::order(&self.device(), &other.device()));
        by.then_with(|| units::order(&self.json().to_string(), &other.json().to_string())).is_gt()
    }
    /// Whether it takes the place of `had`. Anything takes a seed's: a seed was nobody's choice.
    pub fn takes(&self, had: &Self) -> bool {
        had.n() == 0 || self.follows(had)
    }
    pub fn json(&self) -> Json {
        self.0.clone().into()
    }
}

/// Whether two values say the same: a map says it in any order.
pub fn same(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Map(a), Json::Map(b)) => a.0.len() == b.0.len() && a.0.iter().all(|(key, one)| b.get(key).is_some_and(|other| same(one, other))),
        _ => a == b,
    }
}

/// Rows by name, in the order they came.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows {
    all: Vec<(String, Row)>,
    place: HashMap<String, usize>,
}

impl Rows {
    pub fn get(&self, name: &str) -> Option<&Row> {
        self.place(name).map(|at| &self.all[at].1)
    }
    pub fn place(&self, name: &str) -> Option<usize> {
        self.place.get(name).copied()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Row)> {
        self.all.iter().map(|(name, row)| (name.as_str(), row))
    }
    /// Puts a row where the one of its name was, or at the end.
    pub fn put(&mut self, name: &str, row: Row) {
        match self.place(name) {
            Some(at) => self.all[at].1 = row,
            None => {
                self.place.insert(name.into(), self.all.len());
                self.all.push((name.into(), row));
            }
        }
    }
    pub fn retain(&mut self, keep: impl Fn(&str, &Row) -> bool) {
        self.all.retain(|(name, row)| keep(name, row));
        self.place = self.all.iter().enumerate().map(|(at, (name, _))| (name.clone(), at)).collect();
    }
    /// Puts a value where there is no row yet, as a seed: what was here before anyone was asked, which counts nothing.
    pub fn seed(&mut self, name: &str, value: &Json, device: &str) {
        if self.get(name).is_none() {
            let mut row = Row::after(None, value, device);
            row.set("n", 0);
            self.put(name, row);
        }
    }
    /// Takes in another device's rows; false, and none of them, where one is no row this version knows.
    pub fn join(&mut self, record: &Json) -> bool {
        if record.map().is_some_and(|record| record.0.is_empty()) {
            return true;
        }
        let rows = record.get("items").and_then(Json::map).filter(|_| record.get("v").and_then(Json::int) == Some(1));
        let Some(rows) = rows.and_then(|rows| rows.0.iter().map(|(name, row)| Some((name, Row::read(row)?))).collect::<Option<Vec<_>>>()) else {
            return false;
        };
        for (name, row) in rows {
            if self.get(name).is_none_or(|had| row.takes(had)) {
                self.put(name, row);
            }
        }
        true
    }
    /// The rows as a record has them.
    pub fn record(&self) -> Map {
        let items = Map(self.all.iter().map(|(name, row)| (name.clone(), row.json())).collect());
        Map(vec![("v".into(), Json::Int(1)), ("items".into(), items.into())])
    }
}
