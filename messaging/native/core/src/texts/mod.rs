//! The phone's texts. Android owns its provider and preferences, and may call these rules with no Flutter engine.
pub mod adapter;
pub mod channel;
pub mod keys;
pub mod local;
pub mod mms;
pub mod page;
pub mod pdu;
pub mod people;
pub mod phone;
pub mod replies;
#[cfg(test)]
mod tests;
