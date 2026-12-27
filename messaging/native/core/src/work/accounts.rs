//! The device's work accounts. Publish a change only after the vault has accepted the new list.
use super::{Link, answers::Trouble};
use crate::json::{Json, Map};
use std::collections::{HashMap, HashSet};
use zeroize::Zeroizing;

pub(super) fn vault_key(user: &str) -> String {
    format!("work_accounts_{}", if user.is_empty() { "local".into() } else { user.to_lowercase() })
}

struct Account {
    service: String,
    key: String,
    fields: Zeroizing<Json>,
}

impl Account {
    fn read(row: &Json) -> Option<Self> {
        let service = row.get_str("service")?;
        if !super::adapter::work_known_service(service) {
            return None;
        }
        let id = row.get_str("id")?;
        let name = row.get_str("name")?;
        let token = row.get_str("token").filter(|s| !s.is_empty())?;
        let mut keep = Map::default();
        keep.set("service", service);
        keep.set("id", id);
        keep.set("name", name);
        keep.set("token", token);
        for field in ["who", "whoId"] {
            if let Some(value) = row.get_str(field).filter(|v| !v.is_empty()) {
                keep.set(field, value);
            }
        }
        if let Some(places) = row.get("places").and_then(Json::map) {
            let valid: Vec<_> = places.0.iter().filter(|(_, value)| value.str().is_some()).cloned().collect();
            if !valid.is_empty() {
                keep.set("places", Map(valid));
            }
        }
        Some(Self { service: service.into(), key: super::adapter::work_account_key(service, id), fields: Zeroizing::new(Json::Map(keep)) })
    }

    fn knows(&self, place: &str) -> bool {
        !place.is_empty() && self.fields.get("places").and_then(|m| m.get_str(place)).is_some()
    }
}

#[derive(Default)]
struct Accounts {
    list: Vec<Account>,
    expired: HashSet<String>,
    opened: HashMap<String, String>,
    version: u64,
}

impl Accounts {
    fn load(kept: &str) -> Result<Self, Trouble> {
        if kept.is_empty() {
            return Ok(Self::default());
        }
        let rows = Zeroizing::new(Json::read(kept).ok_or(Trouble::Storage)?);
        let list = rows.list().ok_or(Trouble::Storage)?.iter().filter_map(Account::read).collect();
        Ok(Self { list, ..Self::default() })
    }

    fn saved(&self) -> Zeroizing<String> {
        if self.list.is_empty() {
            return Zeroizing::new(String::new());
        }
        let mut out = Zeroizing::new(String::from("["));
        for (i, account) in self.list.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            account.fields.write(&mut out);
        }
        out.push(']');
        out
    }

    fn connected(&mut self, account: Account) {
        self.expired.remove(&account.key);
        if let Some(had) = self.list.iter_mut().find(|a| a.key == account.key) {
            *had = account;
        } else {
            self.list.push(account);
        }
        self.version = self.version.wrapping_add(1);
    }

    fn disconnected(&mut self, key: &str) {
        self.list.retain(|a| a.key != key);
        self.opened.retain(|_, v| v != key);
        self.expired.remove(key);
        self.version = self.version.wrapping_add(1);
    }

    fn order(&self, link: &Link<'_>) -> Result<Vec<usize>, Trouble> {
        let opened = self.opened.get(&format!("{}/{}", link.service, link.place));
        let mut order = vec![];
        let mut empty = Trouble::Hidden;
        for (index, account) in self.list.iter().enumerate() {
            if account.service == link.service && link.service != "github" {
                empty = Trouble::SignedOut;
                if !self.expired.contains(&account.key) {
                    order.push(index);
                }
            }
        }
        if order.is_empty() {
            return Err(empty);
        }
        order.sort_by_key(|&i| {
            let a = &self.list[i];
            if a.knows(&link.place) {
                0
            } else if opened == Some(&a.key) {
                1
            } else {
                2
            }
        });
        Ok(order)
    }

    fn answered(&mut self, link: &Link<'_>, version: u64, index: usize, failure: Option<Trouble>) -> Result<(), Trouble> {
        if self.version != version {
            return Err(Trouble::Cancelled);
        }
        let a = self.list.get(index).filter(|a| a.service == link.service).ok_or(Trouble::Cancelled)?;
        match failure {
            Some(Trouble::SignedOut) => {
                self.expired.insert(a.key.clone());
            }
            None if !link.place.is_empty() => {
                self.opened.insert(format!("{}/{}", link.service, link.place), a.key.clone());
            }
            _ => {}
        }
        Ok(())
    }
}

use super::reads::{Read, Reads};
use crate::running::{Core, Engine};
use crate::{calls, wire};

#[derive(Default)]
pub struct WorkSeats(HashMap<u32, Seat>);
impl Engine for WorkSeats {}

struct Seat {
    accounts: Accounts,
    reads: Reads<u32>,
}

impl Seat {
    fn link<'a>(&self, url: &'a str, version: i64) -> Option<Link<'a>> {
        (version as u64 == self.accounts.version).then(|| Link::parse(url))?
    }
}

wire! {
    pub struct WorkRead {
        pub ticket: u32, pub version: i64, pub reuse: bool, pub evicted: Option<String>,
        pub attempt: WorkAttempt, pub shown: Option<u32>,
    }
    pub struct WorkAttempt {
        pub index: Option<u32>, pub remaining: Vec<u32>, pub error: Option<String>, pub expired: Option<String>,
    }
    pub struct WorkVault { pub version: i64, pub kept: String, pub expired: Vec<String> }
}

/// Keep the initial account order for this one request even if another
/// read updates the preferred account for this place in the meantime.
fn attempt(order: Vec<u32>, error: Option<&str>, expired: Option<String>) -> WorkAttempt {
    let mut remaining = order.into_iter();
    let index = remaining.next();
    WorkAttempt { index, remaining: remaining.collect(), expired, error: error.filter(|_| index.is_none()).map(str::to_owned) }
}

impl Accounts {
    fn show(&self) -> WorkVault {
        WorkVault { version: self.version as i64, kept: self.saved().as_str().to_owned(), expired: self.expired.iter().cloned().collect() }
    }

    fn change(&mut self, key: &str, add: Option<&str>) -> Option<()> {
        match add {
            None => self.disconnected(key),
            Some(data) => {
                let account = Account::read(&Json::read(data)?)?;
                if account.key != key {
                    return None;
                }
                self.connected(account);
            }
        }
        Some(())
    }
}

calls! {
    now {
        pub fn work_account(body: &str) -> Option<String> { Some(Account::read(&Json::read(body)?)?.fields.to_string()) }
        pub fn work_turns(service: &str) -> u32 { if service == "notion" { 2 } else { 3 } }
    }
    turn {
        /// Restoring the vault invalidates every service response that was still in flight.
        pub fn work_open(core: &mut Core, seat: u32, kept: &str, version: i64) -> Option<WorkVault> {
            let mut accounts = Accounts::load(kept).ok()?;
            accounts.version = version as u64 + 1;
            let shown = accounts.show();
            core.work.0.insert(seat, Seat { accounts, reads: Reads::new() });
            Some(shown)
        }
        pub fn work_close(core: &mut Core, seat: u32) { core.work.0.remove(&seat); }
        /// Prepare what the device will write. The live accounts change only after a successful write.
        pub fn work_prepare(core: &mut Core, seat: u32, key: &str, add: Option<&str>) -> Option<String> {
            let current = &core.work.0.get(&seat)?.accounts;
            let mut next = Accounts::load(&current.saved()).ok()?;
            next.change(key, add)?;
            Some(next.saved().as_str().to_owned())
        }
        pub fn work_saved(core: &mut Core, seat: u32, key: &str, add: Option<&str>) -> Option<WorkVault> {
            let s = core.work.0.get_mut(&seat)?;
            s.accounts.change(key, add)?;
            s.reads = Reads::new();
            Some(s.accounts.show())
        }
        pub fn work_forget(core: &mut Core, seat: u32, key: &str) {
            if let Some(s) = core.work.0.get_mut(&seat) { s.reads.forget(key); }
        }
        pub fn work_read(core: &mut Core, seat: u32, url: &str, fresh: bool, at: i64) -> Option<WorkRead> {
            let s = core.work.0.get_mut(&seat)?;
            let link = Link::parse(url)?;
            let key = link.key();
            let evicted = s.reads.evicted(&key);
            let shown = s.reads.shown(&key).copied();
            let (ticket, reuse, fail) = match s.reads.begin(&key, at, fresh) {
                Read::Start(id) => (id, false, None),
                Read::Reuse(id, fail) => (id, true, fail),
            };
            let (order, failure) = if reuse {
                (vec![], fail)
            } else {
                match s.accounts.order(&link) {
                    Ok(order) => (order.into_iter().map(|i| i as u32).collect(), None),
                    Err(error) => (vec![], Some(error)),
                }
            };
            Some(WorkRead {
                ticket: ticket as u32, reuse, version: s.accounts.version as i64, evicted, shown,
                attempt:attempt(order,Some(failure.map_or("hidden",|e|e.name())),None),
            })
        }
        /// The account tried, including attempts followed by another account for the same link.
        pub fn work_answered(core: &mut Core, seat: u32, url: &str, version: i64, index: u32, error: Option<&str>, remaining:Vec<u32>) -> Option<WorkAttempt> {
            let s = core.work.0.get_mut(&seat)?;
            let link = s.link(url, version)?;
            let count = s.accounts.expired.len();
            s.accounts.answered(&link, version as u64, index as usize, error.map(Trouble::of)).ok()?;
            let expired=(s.accounts.expired.len()!=count).then(||s.accounts.list[index as usize].key.clone());
            Some(attempt(if error.is_some(){remaining}else{vec![]},error,expired))
        }
        pub fn work_finish(core: &mut Core, seat: u32, ticket: u32, version: i64, at: i64, moving: bool, error: Option<&str>) -> bool {
            let Some(s) = core.work.0.get_mut(&seat) else { return false; };
            if s.accounts.version as i64 != version { return false; }
            let answer = error.map_or(Ok((ticket, moving)), |e| Err(Trouble::of(e)));
            s.reads.finish(ticket.into(), at, answer);
            true
        }
        pub fn work_editor(core: &mut Core, seat: u32, url: &str, id: &str) -> Option<u32> {
            let s = core.work.0.get(&seat)?;
            let link = Link::parse(url)?;
            let key = format!("{}:{id}", link.service);
            s.accounts.list.iter().position(|a| a.key == key).map(|i| i as u32)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    #[test]
    fn vault_bytes() {
        assert_eq!(vault_key(""), "work_accounts_local");
        assert_eq!(vault_key("ABC"), "work_accounts_abc");
        let cases = Json::read(include_str!("../../vectors/work_reads_v1.json")).unwrap();
        for row in cases.get("vault").unwrap().list().unwrap() {
            let row = row.list().unwrap();
            let accounts = Accounts::load(row[0].str().unwrap());
            match row[1].str() {
                Some(kept) => assert!(accounts.unwrap().saved().as_str() == kept),
                None => assert!(matches!(accounts, Err(Trouble::Storage))),
            }
        }
    }

    #[test]
    fn known_place_then_last_success_then_the_rest() {
        let link = Link::parse("https://team.sentry.io/issues/9").unwrap();
        let mut accounts = Accounts::default();
        assert_eq!(accounts.order(&link), Err(Trouble::Hidden));
        let account = |id: &str, places: Json| {
            Account::read(&json!({"service": "sentry", "id": id, "name": id, "token": "example", "places": places})).unwrap()
        };
        accounts.connected(account("one", Json::Null));
        accounts.connected(account("two", Json::Null));
        accounts.connected(account("three", json!({"team": "eu"})));
        let version = accounts.version;
        accounts.answered(&link, version, 1, None).unwrap();
        assert_eq!(accounts.order(&link), Ok(vec![2, 1, 0]));
        accounts.answered(&link, version, 2, Some(Trouble::SignedOut)).unwrap();
        assert_eq!(accounts.order(&link), Ok(vec![1, 0]));
        accounts.connected(account("three", Json::Null));
        assert_eq!(accounts.order(&link), Ok(vec![1, 0, 2]));
        accounts.disconnected("sentry:two");
        assert_eq!(accounts.answered(&link, version, 1, None), Err(Trouble::Cancelled));
        assert_eq!(accounts.order(&link), Ok(vec![0, 1]));
        for i in 0..2 {
            accounts.answered(&link, accounts.version, i, Some(Trouble::SignedOut)).unwrap();
        }
        assert_eq!(accounts.order(&link), Err(Trouble::SignedOut));
    }
}

#[cfg(test)]
mod account_attempts {
    use super::*;
    #[test]
    fn keep_order_and_return_only_the_last_failure() {
        let a = attempt(vec![2, 1, 0], Some("hidden"), None);
        assert_eq!((a.index, a.error), (Some(2), None));
        let b = attempt(a.remaining, Some("signedOut"), Some("notion:x".into()));
        assert_eq!((b.index, b.expired.as_deref()), (Some(1), Some("notion:x")));
        let c = attempt(b.remaining, Some("offline"), None);
        assert_eq!(c.index, Some(0));
        let d = attempt(c.remaining, Some("busy"), None);
        assert_eq!((d.index, d.error.as_deref()), (None, Some("busy")));
    }
}
