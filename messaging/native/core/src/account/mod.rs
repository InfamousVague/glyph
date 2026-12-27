//! A person's account: the [`words`] all its keys are made of and the [`backup`] those open, how a device comes into it
//! ([`entry`], or by a code, [`handover`]) and which [`devices`] are in it, how its person is shown ([`profile`]), and starting
//! over with new keys ([`afresh`], with [`moves`] for who did). Then what its devices keep the same: rows each of them may write
//! ([`rows`]), the records those rows are in ([`record`], with what sets one part of them apart from the rest in [`parts`]), and
//! how the relay keeps them without being able to read them ([`kept`], and [`edge`] for a copy it lost). What a line of a part
//! means is its owner's to say.
#![allow(dead_code)] // until the app asks it
pub mod access;
mod afresh;
#[cfg(test)]
mod afresh_tests;
mod backup;
pub mod carried;
#[cfg(test)]
mod carried_tests;
pub mod copies;
#[cfg(test)]
pub mod copies_tests;
mod devices;
#[cfg(test)]
mod devices_tests;
mod edge;
mod entry;
#[cfg(test)]
mod entry_tests;
mod handover;
#[cfg(test)]
mod handover_tests;
pub mod install;
pub mod invites;
#[cfg(test)]
mod invites_tests;
mod kept;
#[cfg(test)]
mod kept_tests;
mod moves;
pub mod my_files;
pub mod outside;
mod own_parts;
mod parts;
pub mod profile;
mod record;
pub mod roster;
pub mod rows;
pub mod screens;
mod shared;
pub mod shared_parts;
#[cfg(test)]
mod shared_tests;
mod standings;
mod strangers;
pub(crate) mod surface;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;
mod things;
pub mod transfer;
mod turns;
pub mod upkeep;
mod words;
#[cfg(test)]
mod words_tests;

pub use kept::{KeptNot, Thing};
pub use shared::touched;
pub use turns::CALLS;

/// What the devices of the account keep the same, as the app runs.
#[derive(Default)]
pub struct Account {
    entries: std::collections::BTreeMap<u32, access::Entry>,
    copies: copies::Copies,
    shared: shared::Shared,
    carried: carried::Carried,
}

impl crate::running::Engine for Account {}
