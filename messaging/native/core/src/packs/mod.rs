//! Plugin packs: what somebody else made and a person put in their app. A pack is one file that says what it does
//! ([`format`]) and is never code. This reads it, runs what it says on texts ([`run`]), keeps the ones that are in
//! ([`installed`]), knows the marketplace they come from ([`market`]), and has what belongs to a person ([`portable`]) the
//! same on every device of an account. Which plugins are on is in [`crate::sign_ins::switches`].
//!
//! What is wrong is said by codes. The words for people are the app's.
#![allow(dead_code)] // until the app asks it
pub mod asks;
pub mod author;
pub mod author_panel;
pub mod browse;
pub mod call_media;
pub mod carry;
pub mod command;
mod compare;
pub mod device;
pub mod drafts;
pub mod embeds;
pub mod format;
pub mod host_list;
pub mod host_plan;
pub mod installed;
#[cfg(test)]
mod installed_tests;
pub mod market;
pub mod market_device;
#[cfg(test)]
mod market_tests;
pub mod messages;
pub mod models;
mod moderation;
pub mod resources;
pub mod screens;
pub mod sync;
pub mod threads;
pub use moderation::CALLS as REVIEW;
mod names;
pub(crate) use names::listed;
pub mod contributions;
mod parts;
mod phrases;
mod png;
pub mod portable;
mod program;
pub mod reach;
pub mod registration;
pub mod review;
#[cfg(test)]
mod rule_tests;
mod rules;
pub mod run;
#[cfg(test)]
mod run_tests;
pub mod shelf;
#[cfg(test)]
mod shelf_tests;
pub mod shop;
#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod tests;
pub mod tool;
#[cfg(test)]
mod turn_tests;
pub mod turns;
mod words;

pub use words::may_hold_code;
