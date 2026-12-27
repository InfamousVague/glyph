//! Whose address is whose: a friend's is the one in the newest address card they sent, and this account's own are the ones
//! it shared.
use super::cards::Address;
use super::chain::same_address;
use crate::json;
use crate::json::{Json, Map};

const FRIENDS: usize = 500;
const MINE: usize = 40;

#[derive(Default)]
pub struct Book {
    /// By the friend's id, the one learned last at the end; with when they wrote it.
    friends: Vec<(String, Address, i64)>,
    mine: Vec<String>,
}

impl Book {
    /// From what is kept of friends (`wallet_book`) and of this account (`wallet_mine`).
    pub fn kept(friends: &str, mine: &str) -> Self {
        // An entry is read as the card it was. An older version kept chains that are not sent on any more.
        let entry = |(id, one): &(String, Json)| {
            let chains = one.get("c")?.list()?.iter().filter_map(Json::int).collect();
            let card = Address::read(&Address { address: one.get_str("a")?.into(), chains }.write())?;
            Some((id.clone(), card, one.get("at")?.int()?))
        };
        let friends = Json::read(friends).map(|all| all.members().iter().filter_map(entry).collect());
        let mine = Json::read(mine).map(|all| all.list().unwrap_or_default().iter().filter_map(|it| Some(it.str()?.into())).collect());
        Self { friends: friends.unwrap_or_default(), mine: mine.unwrap_or_default() }
    }
    pub fn friends_to_keep(&self) -> String {
        let entry = |(id, card, at): &(String, Address, i64)| (id.clone(), json!({"a": card.address.as_str(), "c": card.chains.clone(), "at": *at}));
        Json::Map(Map(self.friends.iter().map(entry).collect())).to_string()
    }
    pub fn mine_to_keep(&self) -> String {
        Json::from(self.mine.clone()).to_string()
    }

    /// What each friend last shared, and when.
    pub fn all(&self) -> impl Iterator<Item = (&str, &Address, i64)> {
        self.friends.iter().map(|(id, card, at)| (id.as_str(), card, *at))
    }
    pub fn of(&self, friend: &str) -> Option<(&Address, i64)> {
        self.all().find(|it| it.0 == friend).map(|(_, card, at)| (card, at))
    }
    /// A friend shared `card` in a message written `at`. Whether that is news, which is then to be kept.
    pub fn learn(&mut self, friend: &str, card: Address, at: i64) -> bool {
        let old = self.of(friend).is_some_and(|(had, when)| when > at || (when == at && *had == card));
        if friend.is_empty() || old {
            return false;
        }
        self.friends.retain(|(id, ..)| id != friend);
        self.friends.push((friend.into(), card, at));
        self.friends.drain(..self.friends.len().saturating_sub(FRIENDS));
        true
    }

    /// This account shared `address` as its own. Whether that is news.
    pub fn share(&mut self, address: &str) -> bool {
        let new = !self.is_mine(address);
        if new {
            self.mine.push(address.into());
            self.mine.drain(..self.mine.len().saturating_sub(MINE));
        }
        new
    }
    pub fn is_mine(&self, address: &str) -> bool {
        self.mine.iter().any(|one| same_address(one, address))
    }
}
