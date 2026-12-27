//! The app's side of a relay: the server that holds what is sent to someone until they are there, and lets those in a room
//! hear each other. It sees names and sizes, and never what is said.
pub mod address;
pub mod choice;
pub mod here;
pub mod link;
pub mod peek;
#[allow(dead_code)] // until the app asks it
pub mod request;
pub mod visit;
pub mod wire;

#[cfg(test)]
mod tests;
