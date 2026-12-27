//! Circles: a group of people with spaces of its own, held together by one signed record that every member keeps the
//! newest of. The rules are what a record says, who may change it and how, what goes round beside it, and the keys its
//! members share. The engine is all the circles of this device, each with its room on the relay (engine.rs).
pub(crate) mod artwork;
#[allow(dead_code)] // until the spaces ask it
pub(crate) mod blend;
mod blends;
mod change;
pub(crate) mod choices;
mod doing;
mod engine;
#[cfg(test)]
pub mod engine_tests;
pub(crate) mod forms;
mod inboxes;
mod invites;
mod kept;
pub mod keys;
#[allow(dead_code)] // until the spaces ask it
pub(crate) mod links;
pub(crate) mod offers;
mod outside;
mod owner;
pub(crate) mod pages;
mod paired;
#[cfg(test)]
mod pass_two;
pub mod pay;
mod people;
pub(crate) mod presentation;
pub(crate) mod record;
#[cfg(test)]
pub mod record_tests;
mod relays;
mod rights;
mod room;
pub(crate) mod settings;
pub(crate) mod sharing;
mod shown;
pub(crate) mod space_views;
#[cfg(test)]
mod tests;
pub mod turns;
pub(crate) mod welcome;

pub use blend::{Place, Tag, may_moderate};
pub use engine::{Circles, Moved, invited, my_id, terms_of};
pub(crate) use people::NEWS_FOR;
pub use people::circles_moved;
pub use record::{HUES, Record, Space, SpaceKind, SpaceWriters, owner_move_words};
pub use rights::CircleRight;
pub(crate) use rights::{EVERYONE, Exception, MOST_ROLES, Rights, Role};
pub use room::was_words;
pub use shown::CircleDid;
#[cfg(test)]
pub use turns::circles_sign_in;
pub use turns::{CALLS, CircleLeftAt, CircleStands, circle_ask_key, circle_word_in, circle_word_tidy, circles_begin, circles_stand};
