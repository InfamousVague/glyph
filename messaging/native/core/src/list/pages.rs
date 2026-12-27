//! The phone gives the newest texts first. A pinned thread can come again in a later page, sometimes with an older message.
use crate::wire;
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};

wire! {
    /// Enough of a conversation to know its place in the phone's own list.
    pub struct PhoneLine {
        pub id: i64,
        pub at: i64,
        pub pinned: bool,
    }
    pub struct PhonePlace {
        pub index: u32,
        pub from: u32,
    }
    /// Insert these rows, in order, after removing both them and the rows that went away.
    pub struct PhonePage {
        pub gone: Vec<i64>,
        pub put: Vec<PhonePlace>,
        pub floor: Option<i64>,
    }
    pub struct PhoneReading {
        pub first: u32,
        pub lot: u32,
        pub most_alone: u32,
        pub soon: u32,
        pub after_read: u32,
        pub latest: u32,
        pub slow: u32,
    }
}

#[derive(Default)]
pub(super) struct Pages {
    dates: HashMap<i64, i64>,
    seen: HashSet<i64>,
    order: BTreeSet<Reverse<(i64, i64)>>,
}

impl Pages {
    fn remove(&mut self, id: i64) {
        if let Some(at) = self.dates.remove(&id) {
            self.order.remove(&Reverse((at, id)));
        }
    }

    pub(super) fn take(&mut self, lot: Vec<PhoneLine>, mut gone: Vec<i64>, start: bool, last: bool, floor: Option<i64>) -> PhonePage {
        if start {
            self.seen.clear();
        }
        let floor = (!last).then(|| floor.or_else(|| lot.iter().filter(|it| !it.pinned).map(|it| it.at).min())).flatten();
        let mut fresh = HashMap::new();
        for (from, line) in lot.into_iter().enumerate() {
            let PhoneLine { id, at, .. } = line;
            if !self.seen.insert(id) && self.dates.get(&id).is_some_and(|old| *old > at) {
                continue;
            }
            self.remove(id);
            self.dates.insert(id, at);
            self.order.insert(Reverse((at, id)));
            fresh.insert(id, from as u32);
        }
        if last {
            gone.extend(self.dates.keys().filter(|id| !self.seen.contains(id)));
        }
        gone.sort_unstable();
        gone.dedup();
        for &id in &gone {
            self.remove(id);
        }
        let put = self
            .order
            .iter()
            .enumerate()
            .filter_map(|(index, Reverse((_, id)))| Some(PhonePlace { index: index as u32, from: *fresh.get(id)? }))
            .collect();
        PhonePage { gone, put, floor }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: i64, at: i64) -> PhoneLine {
        PhoneLine { id, at, pinned: false }
    }
    #[test]
    fn the_second_page_leaves_the_newer_copy_and_drops_only_what_the_whole_reading_lacks() {
        let mut pages = Pages::default();
        pages.take(vec![line(4, 200), line(1, 10)], vec![], true, true, None);
        let first = pages.take(vec![line(1, 30), PhoneLine { pinned: true, ..line(3, 1) }, line(2, 30)], vec![], true, false, None);
        assert_eq!(first.floor, Some(30));
        assert_eq!(first.put.iter().map(|it| (it.index, it.from)).collect::<Vec<_>>(), [(1, 2), (2, 0), (3, 1)]);
        assert!(first.gone.is_empty());
        let next = pages.take(vec![line(1, 10), line(3, 2)], vec![], false, true, None);
        assert_eq!(next.gone, [4]);
        assert_eq!(next.put, [PhonePlace { index: 2, from: 1 }]);
        let fresh = pages.take(vec![line(1, 9)], vec![2], true, false, None);
        assert_eq!(fresh.put, [PhonePlace { index: 0, from: 0 }]);
        assert_eq!(fresh.gone, [2]);
    }
}
