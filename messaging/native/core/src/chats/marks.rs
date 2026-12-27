//! What the person said of each conversation: pinned, muted, archived, or none of them, and when. A conversation has the
//! same as it is now. This is the person's own word, which the account's other devices are told, and it is kept by the
//! friend's address, so that a word said on the phone waits here for a conversation this device doesn't have yet.
use crate::names;
use std::collections::{BTreeMap, BTreeSet};

names! {
    /// What a person can say of a conversation.
    pub enum ChatMark { Pinned, Muted, Archived }
}

const MOST: usize = 1500;

#[derive(Default)]
pub struct Marks {
    /// When each was last said, by the mark and the address (`pinned:@maya`): below 0 where it was taken off.
    said: BTreeMap<String, i64>,
    /// Those said on this device since the core was opened, and on no other after.
    here: BTreeSet<String>,
}

pub fn name(mark: ChatMark, address: &str) -> String {
    format!("{}:{}", format!("{mark:?}").to_lowercase(), address.to_lowercase())
}

impl Marks {
    /// From what was kept; none where that can't be read.
    pub fn kept(text: &str) -> Self {
        let read: BTreeMap<String, serde_json::Value> = serde_json::from_str(text).unwrap_or_default();
        let said = read.into_iter().filter_map(|(name, at)| Some((name, at.as_i64().filter(|at| *at != 0)?)));
        Self { said: said.collect(), here: BTreeSet::new() }
    }

    pub fn to_keep(&self) -> String {
        serde_json::to_string(&self.said).expect("names and times")
    }

    pub fn all(&self) -> impl Iterator<Item = (&str, i64)> {
        self.said.iter().map(|(name, at)| (name.as_str(), *at))
    }

    /// When it was last said, below 0 where it was taken off.
    pub fn of(&self, mark: ChatMark, address: &str) -> Option<i64> {
        self.said.get(&name(mark, address)).copied()
    }

    /// The person says it now, or no earlier than `from`: a friend's clock may run ahead of this one's, and an archive is
    /// told from what they wrote after it by the time.
    pub fn say(&mut self, mark: ChatMark, address: &str, on: bool, now: i64, from: i64) {
        let name = name(mark, address);
        let at = now.max(from).max(self.said.get(&name).map_or(0, |at| at.abs()) + 1);
        self.said.insert(name.clone(), if on { at } else { -at });
        self.here.insert(name);
        self.trim();
    }

    pub fn said_here(&self, mark: ChatMark, address: &str) -> bool {
        self.here.contains(&name(mark, address))
    }

    /// Notes what was so before anybody counted, where there is no word yet. Whether that is new.
    pub fn found(&mut self, mark: ChatMark, address: &str, on: bool, at: i64) -> bool {
        let name = name(mark, address);
        let new = !self.said.contains_key(&name);
        if new {
            self.said.insert(name, if on { at.max(1) } else { -at.max(1) });
            self.trim();
        }
        new
    }

    /// Another device's word: whether it is newer than the one here.
    pub fn take(&mut self, name: &str, said: i64) -> bool {
        if said == 0 || self.said.get(name).is_some_and(|had| had.abs() >= said.abs()) {
            return false;
        }
        self.said.insert(name.into(), said);
        self.here.remove(name);
        self.trim();
        true
    }

    /// What says only that nothing is on goes first, and the oldest before the rest.
    fn trim(&mut self) {
        while self.said.len() > MOST {
            let first = self.said.iter().min_by_key(|(_, at)| (**at > 0, at.abs())).map(|(name, _)| name.clone());
            self.said.remove(&first.expect("there is one"));
        }
    }
}
