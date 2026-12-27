//! The chats of other apps' accounts, each through a helper program that talks to the service ([`crate::helpers`]). Here is
//! what an account's chats hold and how that changes ([`account`]), and where it is kept ([`shelf`]), with the rules for
//! what the screens show of it.
mod account;
mod accounts;
pub(crate) mod alerts;
mod carry;
mod chat;
pub(crate) mod check;
mod cookies;
#[cfg(not(target_family = "wasm"))]
mod database;
pub(crate) mod directory;
mod doing;
mod heard;
#[cfg(test)]
mod joined;
mod layout;
mod links;
pub mod lists;
pub(crate) mod merged;
mod message;
#[cfg(test)]
mod rules;
#[cfg(test)]
pub(crate) mod runs;
pub mod shared;
pub mod shelf;
mod shown;
mod snapshot;
pub mod start;
#[cfg(test)]
mod tests;
pub(crate) mod threads;
pub(crate) mod workspace;
pub(crate) mod workspace_rules;
mod workspaces;

use crate::json::Json;
#[cfg(test)]
use crate::json::Map;
pub(crate) use crate::json::{put, said};
pub use account::{Account, Ask};
pub use accounts::{CALLS, Linked, asks, linked_closed, linked_keep_old_form, linked_messages, with_helper};
pub use check::CALLS as CHECK;
pub(crate) use cookies::cookies_in;
pub use cookies::{CALLS as COOKIES, Cookie};
#[cfg(not(target_family = "wasm"))]
pub use database::TABLES;

/// The same device database identity used in the linked-account history.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn database_id(database: &crate::database::Database) -> Option<String> {
    database::Shelved(database.clone(), "").database_id()
}
pub use layout::CALLS as LAYOUT;
pub use links::CALLS as LINKS;
pub use message::Message;
pub(crate) use message::{bare, file_number};
pub use shelf::Shelf;
pub use shown::*;

/// Missing and null fields give the empty string.
pub(crate) fn word(one: Option<&Json>) -> String {
    one.filter(|it| !it.is_null()).map(said).unwrap_or_default()
}

pub(crate) fn flag(one: Option<&Json>) -> bool {
    one == Some(&Json::Bool(true))
}

/// Any number, without what comes after its point.
pub(crate) fn whole(one: Option<&Json>) -> Option<i64> {
    one?.whole()
}
