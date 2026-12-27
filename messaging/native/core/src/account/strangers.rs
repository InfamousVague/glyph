//! A device that uses the account and isn't on its list. Whoever copied a device once has the account's keys, and can come to
//! the relay as one more device under a name they made up; the list doesn't show it. But the account's devices send one
//! another copies of what is said, and keys to seal them with, and by those every one of them is heard from.
//!
//! A person is warned of one that has been heard from for some hours and still makes new keys. A device that is just
//! signing in lists itself well before, and one that was signed out makes no more. What never sends to its own account is
//! not seen here.
use super::devices::Device;
use crate::files::is_hex;
use crate::json;
use crate::json::{Json, Map};
use crate::time::{DAY, HOUR, MINUTE};

/// The choices this is kept under: who was heard from, and the computers linked to this phone.
pub const SEEN: &str = "acct_strangers";
pub const LINKED: &str = "linked_hubs";

/// How long one is heard from before it is warned of.
pub(super) const SETTLE: i64 = 6 * HOUR;
/// How long a name is remembered that is heard from no more.
pub(super) const FORGET: i64 = 30 * DAY;
/// The most names kept, and computers.
pub(super) const MOST: usize = 32;
const MOST_LINKED: usize = 4;
/// How often it is looked for, for the first time after the start, and how often the account's list is asked for at most.
pub(super) const LOOK: i64 = 30 * MINUTE;
pub(super) const FIRST: i64 = 2 * MINUTE;
pub(super) const ASK: i64 = HOUR;

/// The account's other devices, by the names they send under, with when each made its newest key.
pub type Heard = [(String, i64)];

struct Seen {
    hub: String,
    first: i64,
    last: i64,
    /// When the key was made that it had then, and its newest one.
    first_made: i64,
    made: i64,
    warned: i64,
    is_mine: bool,
}

pub struct Strangers {
    /// This device's own name.
    here: String,
    seen: Vec<Seen>,
    linked: Vec<(String, i64)>,
    list: Option<Vec<Device>>,
    asked: Option<i64>,
    next: i64,
}

fn is_name(it: &str) -> bool {
    is_hex(it, 32)
}

impl Strangers {
    /// `seen` and `linked` are what was kept under [`SEEN`] and [`LINKED`].
    pub fn new(here: &str, seen: &str, linked: &str, now: i64) -> Self {
        let read = |(hub, it): &(String, Json)| {
            let int = |key: &str| it.get(key).and_then(Json::int).unwrap_or(0);
            let (first, last) = (int("f"), int("l"));
            let is_mine = int("y") == 1;
            let seen = Seen { hub: hub.clone(), first, last, first_made: int("m0"), made: int("m"), warned: int("w"), is_mine };
            (is_name(hub) && first > 0).then_some(Seen { last: if last > 0 { last } else { first }, ..seen })
        };
        let all = |text: &str| Json::read(text).unwrap_or(Json::Null).into_map().0;
        let linked = all(linked).into_iter().map(|(hub, at)| (hub, at.int().unwrap_or(0).max(0))).collect();
        Self { here: here.into(), seen: all(seen).iter().filter_map(read).collect(), linked, list: None, asked: None, next: now + FIRST }
    }

    /// Who was heard from, as it is kept; nothing where nobody was.
    pub fn seen(&self) -> String {
        let one = |it: &Seen| {
            let mut one = json!({"f": it.first, "l": it.last, "m0": it.first_made, "m": it.made}).into_map();
            if it.warned > 0 {
                one.set("w", it.warned);
            }
            if it.is_mine {
                one.set("y", 1);
            }
            (it.hub.clone(), one.into())
        };
        if self.seen.is_empty() { String::new() } else { Json::Map(Map(self.seen.iter().map(one).collect())).to_string() }
    }

    /// When to look again.
    pub fn wake(&self) -> i64 {
        self.next
    }

    /// The names of those a person was warned of, the first of them first.
    pub fn warned(&self) -> Vec<&str> {
        let mut all: Vec<_> = self.seen.iter().filter(|it| it.warned > 0 && !it.is_mine).collect();
        all.sort_by_key(|it| it.first);
        all.iter().map(|it| &*it.hub).collect()
    }

    /// A computer linked to this phone said its name: it is the person's own. What is to be kept under [`LINKED`] then, if
    /// that is to be written, as it says so each time the two meet.
    pub fn linked(&mut self, hub: &str, now: i64) -> Option<String> {
        is_name(hub).then_some(())?;
        self.linked.retain(|(_, at)| now.saturating_sub(*at) < FORGET);
        let was = self.linked.iter_mut().find(|(it, _)| it == hub).map(|(_, at)| std::mem::replace(at, now));
        if was.is_none() {
            self.linked.push((hub.into(), now));
        }
        while self.linked.len() > MOST_LINKED {
            let oldest = (0..self.linked.len()).min_by_key(|at| self.linked[*at].1)?;
            self.linked.remove(oldest);
        }
        self.seen.retain(|it| it.hub != hub);
        was.is_none_or(|was| now.saturating_sub(was) > HOUR)
            .then(|| Json::Map(Map(self.linked.iter().map(|(it, at)| (it.clone(), (*at).into())).collect())).to_string())
    }

    /// The person said that this one is theirs.
    pub fn is_mine(&mut self, hub: &str) {
        self.seen.iter_mut().filter(|it| it.hub == hub).for_each(|it| it.is_mine = true);
    }

    fn is_linked(&self, hub: &str) -> bool {
        self.linked.iter().any(|(it, _)| it == hub)
    }
    fn is_listed(&self, hub: &str) -> bool {
        !hub.is_empty() && self.list.iter().flatten().any(|it| it.hub == hub)
    }

    /// Whether the account's list is to be asked for before [`Self::look`]: someone unknown is heard from, and it was not
    /// asked for in the last hour.
    pub fn wants_list(&self, heard: &Heard, now: i64) -> bool {
        let known = |hub: &str| {
            let seen = self.seen.iter().find(|it| it.hub == hub);
            hub == self.here || self.is_listed(hub) || self.is_linked(hub) || seen.is_some_and(|it| it.is_mine || it.warned > 0)
        };
        self.asked.is_none_or(|at| now.saturating_sub(at) >= ASK) && heard.iter().any(|(hub, _)| !known(hub))
    }

    pub fn listed(&mut self, list: Vec<Device>, now: i64) {
        (self.list, self.asked) = (Some(list), Some(now));
    }

    /// Looks who was heard from, and gives the names to warn of now. Where the list was wanted and did not come this is not
    /// to be asked, and is again at the next look ([`Self::skip`]).
    pub fn look(&mut self, heard: &Heard, now: i64) -> Vec<String> {
        self.skip(now);
        let Some(list) = &self.list else { return vec![] };
        // Any device that was listed without a name may be one of those heard from.
        let unnamed = list.iter().filter(|it| it.hub.is_empty()).count();
        for (hub, made) in heard.iter().filter(|(hub, _)| is_name(hub) && *hub != self.here) {
            if self.is_listed(hub) || self.is_linked(hub) {
                self.seen.retain(|it| it.hub != *hub);
            } else if let Some(it) = self.seen.iter_mut().find(|it| it.hub == *hub) {
                if *made > it.made || now.saturating_sub(it.last) > HOUR {
                    (it.made, it.last) = (it.made.max(*made), now);
                }
            } else {
                let (hub, made) = (hub.clone(), *made);
                self.seen.push(Seen { hub, first: now, last: now, first_made: made, made, warned: 0, is_mine: false });
            }
        }
        self.seen.retain(|it| now.saturating_sub(it.last) < FORGET);
        while self.seen.len() > MOST {
            let oldest = (0..self.seen.len()).min_by_key(|at| self.seen[*at].last).unwrap_or(0);
            self.seen.remove(oldest);
        }
        let is_heard = |hub: &str| heard.iter().any(|(it, _)| it == hub);
        let is_due =
            |it: &&mut Seen| !it.is_mine && it.warned == 0 && it.made > it.first_made && now.saturating_sub(it.first) >= SETTLE && is_heard(&it.hub);
        let mut due: Vec<_> = self.seen.iter_mut().filter(is_due).collect();
        if due.len() <= unnamed {
            return vec![];
        }
        due.sort_by_key(|it| it.first);
        due.iter_mut().for_each(|it| it.warned = now);
        due.iter().map(|it| it.hub.clone()).collect()
    }

    /// Nothing can be looked at now.
    pub fn skip(&mut self, now: i64) {
        self.next = now + LOOK;
    }
}

impl Strangers {
    pub(super) fn known_links(&self) -> Vec<String> {
        self.linked.iter().map(|(name, _)| name.clone()).collect()
    }
    pub(super) fn details(&self, names: &[String]) -> Vec<super::roster::SiblingWarning> {
        names
            .iter()
            .filter_map(|name| self.seen.iter().find(|it| it.hub == *name))
            .map(|it| super::roster::SiblingWarning {
                hub: it.hub.clone(),
                first: it.first,
                last: it.last,
                first_made: it.first_made,
                made: it.made,
                warned_at: it.warned,
                mine: it.is_mine,
            })
            .collect()
    }
}
