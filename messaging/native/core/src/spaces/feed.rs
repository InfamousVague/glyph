//! Updating a screen of messages. Only the rows touched by a change cross back from the screen.
//! If a late message came in, the host asks for the order once, without the message bodies.
use crate::text::units;
use crate::{calls, wire};
use std::collections::{BTreeMap, BTreeSet};

wire! {
    pub struct SpaceFeedChange<'a> {
        pub whole: bool, pub incoming: Vec<SpaceFeedItem>, pub gone: Vec<String>,
        pub previous: Vec<SpaceFeedRow>, pub last: Option<SpaceFeedRow>, pub held: Vec<String>,
        pub elsewhere: Vec<String>, pub me: &'a str, pub now: i64,
    }
    pub struct SpaceFeedRow { pub id: String, pub author: String, pub at: i64, pub written: u32 }
    pub struct SpaceFeedItem {
        pub row: SpaceFeedRow, pub held: bool, pub elsewhere: bool,
    }
    pub struct SpaceWritten { pub author: String, pub count: u32 }
    pub struct SpaceFeedUpdate {
        pub all: bool, pub own: bool, pub sort: bool, pub recent: bool,
        pub write: Vec<SpaceWritten>, pub remove: Vec<String>, pub fresh: Vec<u32>,
        pub held: Vec<String>, pub elsewhere: Vec<String>,
    }
}

fn order(a: &SpaceFeedRow, b: &SpaceFeedRow) -> std::cmp::Ordering {
    a.at.cmp(&b.at).then_with(|| units::order(&a.id, &b.id))
}

calls! {
    now {
        pub fn space_feed_order(rows: Vec<SpaceFeedRow>) -> Vec<u32> {
            let mut indexes = (0..rows.len() as u32).collect::<Vec<_>>();
            indexes.sort_by(|a, b| order(&rows[*a as usize], &rows[*b as usize]));
            indexes
        }
        pub fn space_feed(change: SpaceFeedChange) -> SpaceFeedUpdate {
            let SpaceFeedChange { whole, incoming, gone, previous, last, held, elsewhere, me, now } = change;
            let had = held.len();
            let mut held: BTreeSet<_> = if whole { BTreeSet::new() } else { held.into_iter().collect() };
            let mut elsewhere: BTreeSet<_> = elsewhere.into_iter().collect();
            let mut waits = false;
            let mut shown = BTreeSet::new();
            for item in &incoming {
                let id = &item.row.id;
                if item.held {
                    held.insert(id.clone());
                    waits = true;
                } else {
                    waits |= held.remove(id);
                    shown.insert(id);
                }
                waits |= if item.elsewhere { elsewhere.insert(id.clone()) } else { elsewhere.remove(id) };
            }
            let gone: BTreeSet<_> = gone.into_iter().collect();
            for id in &gone {
                held.remove(id);
                elsewhere.remove(id);
            }

            let mut authors = false;
            let mut own = false;
            let mut recent = false;
            let mut sort = false;
            let mut counts: BTreeMap<&str, u32> = BTreeMap::new();
            let mut fresh = vec![];
            let mut remove = vec![];
            let old: BTreeSet<_> = previous.iter().map(|row| &row.id).collect();
            for (i, item) in incoming.iter().enumerate() {
                let row = &item.row;
                if item.held || old.contains(&row.id) { continue; }
                if fresh.is_empty() { sort = last.as_ref().is_some_and(|tail| !order(tail, row).is_lt()); }
                fresh.push(i as u32);
                let count = counts.entry(&row.author).or_insert(row.written);
                authors |= *count == 0;
                *count += 1;
                own |= row.author == me;
                recent |= now.saturating_sub(row.at) < crate::time::HOUR;
            }
            for row in &previous {
                let removed = if whole { !shown.contains(&row.id) } else { gone.contains(&row.id) };
                if held.contains(&row.id) || removed {
                    remove.push(row.id.clone());
                    let count = counts.entry(&row.author).or_insert(row.written);
                    *count = count.saturating_sub(1);
                    authors |= *count == 0;
                    own |= row.author == me;
                }
            }
            let write = counts.into_iter().map(|(author, count)| SpaceWritten { author: author.into(), count }).collect();
            SpaceFeedUpdate {
                all: whole || authors || waits || had != held.len(), own, sort, recent, write, remove, fresh,
                held: held.into_iter().collect(), elsewhere: elsewhere.into_iter().collect(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_and_departure_change_counts_once() {
        let row = |id: &str, at, written| SpaceFeedRow { id: id.into(), author: "anna".into(), at, written };
        let seen = |row| SpaceFeedItem { row, held: false, elsewhere: false };
        let old = row("a", 20, 1);
        let update = space_feed(SpaceFeedChange {
            whole: false,
            incoming: vec![seen(row("b", 10, 1)), seen(old.clone())],
            gone: vec![],
            previous: vec![old.clone()],
            last: Some(old),
            held: vec![],
            elsewhere: vec![],
            me: "anna",
            now: 100,
        });
        assert!(update.sort && update.own && update.recent && !update.all);
        assert_eq!(update.fresh, vec![0]);
        assert_eq!(update.write[0].count, 2);
        let rows = vec![row("a", 20, 2), row("b", 10, 2)];
        assert_eq!(space_feed_order(rows.clone()), vec![1, 0]);
        let update = space_feed(SpaceFeedChange {
            whole: true,
            incoming: vec![],
            gone: vec![],
            previous: rows,
            last: None,
            held: vec![],
            elsewhere: vec![],
            me: "anna",
            now: 100,
        });
        assert!(update.all && update.own);
        assert_eq!(update.write[0].count, 0);
        assert_eq!(update.remove.len(), 2);
    }
}
