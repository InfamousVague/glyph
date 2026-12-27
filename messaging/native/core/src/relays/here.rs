//! The relay this app uses, and whether an address someone lives at, or the host after their username, is the same one.
use super::address::{Hosted, canonical, hub_of_host};
use super::choice::{HOME, is_home, official};
use crate::{calls, wire};

wire! {
    /// The relay in use, by the address it was dialled at and what it says of itself.
    pub struct RelayInUse<'a> {
        pub url: &'a str,
        pub id: Option<&'a str>,
        /// Its hub's own address, and the relay it waits at where it has none.
        pub own: Option<&'a str>,
        pub via: Option<&'a str>,
    }
}

calls! {
    now {
        /// The address that an account's record names for the relay in use.
        pub fn relay_here(here: RelayInUse) -> Option<String> {
            here.address()
        }
        /// Whether the host after a username's `@` is the relay in use, or one with the same usernames, as Uplink's all have.
        pub fn relay_host_is_here(here: RelayInUse, host: &str) -> bool {
            hub_of_host(host).is_some_and(|hub| here.is(&hub) || (official(here.url).is_some() && is_home(&hub)))
        }
    }
}

/// The host whose names are meant by a username alone, where that is not the relay in use.
pub fn relay_names(here: RelayInUse) -> Option<String> {
    let elsewhere = official(here.url).is_some() && !here.is(HOME);
    elsewhere.then(|| super::address::bare_host(HOME))
}

impl RelayInUse<'_> {
    /// Its own hub's address where it says one; its name and the relay it waits at where it runs in an app; or else the
    /// address it was dialled at.
    pub fn address(&self) -> Option<String> {
        let hosted = || Some(Hosted { relay: self.id?.into(), node: None, via: Some(canonical(self.via?)?) }.to_string());
        self.own.and_then(canonical).or_else(hosted).or_else(|| canonical(self.url))
    }

    /// Whether an address is this relay's, under any name it has.
    pub fn is(&self, address: &str) -> bool {
        let hub = canonical(address);
        let has = |it: Option<String>| it.is_some() && (hub == it || it.as_deref() == Some(address));
        let by_name = || Hosted::read(address).is_some_and(|it| Some(&*it.relay) == self.id);
        let first = || hub.is_some() && is_home(address) && is_home(self.url) && self.own.is_none_or(is_home);
        has(self.address()) || has(canonical(self.url)) || by_name() || first()
    }

    pub fn is_any<'a>(&self, addresses: impl IntoIterator<Item = &'a str>) -> bool {
        addresses.into_iter().any(|it| self.is(it))
    }
}
