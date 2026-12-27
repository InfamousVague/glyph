//! What a device keeps of each space: its messages ([`history`]) and what was said of them and of the room itself
//! ([`books`]).
mod books;
mod carry;
#[cfg(not(target_family = "wasm"))]
mod database;
mod history;
mod shelf;
#[cfg(test)]
mod tests;

pub use books::{Book, Books, Deletion, Packet, Paper, Rank, Reaction, Tip, Vote, reactions_in, votes_in};
#[cfg(not(target_family = "wasm"))]
pub use database::TABLES;
pub use history::{Arriving, FEW, MOST};
pub use shelf::{Message, Shelves, is_own};
