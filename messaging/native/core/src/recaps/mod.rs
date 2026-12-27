//! What a model on the person's own device is asked about their chats, what it said and is kept, the topics they follow, and
//! their day and week (TL;DR). The model itself, the clock and the words of the person's language are the app's: this
//! says what to ask next, takes the answer, and hands out cards that carry the names of chats and messages, never the chats.
//! Nothing here fetches a message: only what a device holds already is read.
#![allow(dead_code)] // until the app asks it
pub mod ahead;
pub mod asked;
pub mod cover;
pub mod cycle;
pub mod dashboard;
#[cfg(not(target_family = "wasm"))]
pub mod database;
pub mod day;
pub mod device;
pub mod engine;
pub mod front;
pub mod history;
pub mod insights;
pub mod kept;
pub mod launcher;
pub mod layout;
pub mod local;
pub mod maps;
mod outside;
pub mod pages;
pub mod provider;
pub mod quotes;
pub mod requests;
pub mod rows;
pub mod sections;
pub mod shown;
pub mod sources;
pub mod suggest;
pub mod topics;
pub mod visuals;
pub mod warm;
pub mod week;
pub mod widgets;

#[cfg(not(target_family = "wasm"))]
pub use database::TABLES;

use crate::json::Json;
use std::collections::BTreeSet;

/// The chats or messages in a list that was kept: those the person left out of a page (`tldr_hidden_v1:…`), or marked in a
/// chat's map (`map_bookmarks_…`). A list that can't be read has none.
pub fn names_in(kept: &str) -> BTreeSet<String> {
    Json::read(kept).as_ref().and_then(Json::list).unwrap_or(&[]).iter().filter_map(Json::str).map(str::to_owned).collect()
}

#[cfg(test)]
mod day_tests;
#[cfg(test)]
mod kept_tests;
#[cfg(test)]
mod page_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod topics_tests;
