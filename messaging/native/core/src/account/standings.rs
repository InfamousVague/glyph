//! When each thing on a list was left: a circle, a space. A copy of the list made before (the account's, another device's)
//! still has it, and is told by the time that it is out of date.
use crate::json::{Json, Map};
use std::collections::BTreeMap;

/// How many are remembered: past that the oldest are let go of.
const MOST: usize = 400;

/// By the thing's id, when it was left; below 0 where nobody chose it on this device, which is never told to the others.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standings(BTreeMap<String, i64>);

impl Standings {
    /// As they were kept. `undated` were left before times were kept: they count as left `now`, by nobody that can be
    /// named.
    pub fn read(kept: &str, undated: &[&str], now: i64) -> Self {
        let (mut result, _) = Self::load(kept, undated, now);
        result.trim();
        result
    }

    /// A host reads an existing list without writing back or retiring an entry unless a new time was assigned.
    pub(super) fn load(kept: &str, undated: &[&str], now: i64) -> (Self, bool) {
        let kept = Json::read(kept);
        let left = kept.as_ref().and_then(Json::map).into_iter().flat_map(|all| &all.0);
        let mut it = Self(left.filter_map(|(id, at)| Some((id.clone(), at.int()?))).collect());
        let count = it.0.len();
        for id in undated {
            it.0.entry((*id).into()).or_insert(now.saturating_neg());
        }
        let write = it.0.len() != count;
        if write {
            it.trim();
        }
        (it, write)
    }

    /// The app kept the order in which entries first arrived. A canonical map for internal comparisons can still
    /// be written in that order for upgrades from an earlier version.
    pub(super) fn in_order(&self, kept: &str, added: &[&str]) -> (String, String) {
        let raw = Json::read(kept).unwrap_or_default();
        let mut names = raw.members().iter().filter(|(_, v)| v.int().is_some()).map(|(k, _)| k.as_str()).collect::<Vec<_>>();
        names.extend(added);
        let mut unique = std::collections::HashSet::new();
        let all =
            names.into_iter().filter(|k| unique.insert(*k)).filter_map(|k| Some((k.to_owned(), Json::from(*self.0.get(k)?)))).collect::<Vec<_>>();
        let said = Map(all.iter().filter(|(_, v)| v.int().is_some_and(|n| n > 0)).cloned().collect());
        (Json::from(Map(all)).to_string(), Json::from(said).to_string())
    }
    pub fn to_keep(&self) -> String {
        self.json(|_| true).to_string()
    }
    /// One was left, `at` a time another device says or `now`; it was come to at `came`. `mine` is false where the app did
    /// it of itself, or another device had the say.
    pub fn left(&mut self, id: &str, at: Option<i64>, came: i64, mine: bool, now: i64) -> bool {
        let when = at.unwrap_or(now.max(came.saturating_add(1)));
        if self.when(id).is_none_or(|had| had <= when) {
            self.0.insert(id.into(), if mine { when } else { when.saturating_neg() });
            self.trim();
            return true;
        }
        false
    }
    /// Whether it was left since `at`, when a copy of the list says it was come to.
    pub fn left_since(&self, id: &str, at: i64) -> bool {
        self.when(id).unwrap_or(-1) >= at
    }
    /// The time for coming to it `now`: later than it was last left, whichever device's clock said when.
    pub fn after(&self, id: &str, now: i64) -> i64 {
        now.max(self.when(id).unwrap_or(0).saturating_add(1))
    }
    /// Those the person left, for the account's other devices.
    pub fn said(&self) -> Json {
        self.json(|at| at > 0)
    }
    fn when(&self, id: &str) -> Option<i64> {
        self.0.get(id).map(|at| at.saturating_abs())
    }
    fn json(&self, which: impl Fn(i64) -> bool) -> Json {
        Map(self.0.iter().filter(|&(_, &at)| which(at)).map(|(id, &at)| (id.clone(), at.into())).collect()).into()
    }
    fn trim(&mut self) {
        if self.0.len() > MOST {
            let mut old: Vec<_> = self.0.iter().map(|(id, at)| (at.saturating_abs(), id.clone())).collect();
            old.sort_unstable();
            for (_, id) in &old[..old.len() - MOST] {
                self.0.remove(id);
            }
        }
    }
}
