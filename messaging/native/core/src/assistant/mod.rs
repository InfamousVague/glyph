//! The chats with an assistant: Claude, Codex, or a model on this computer. A message written in the chat is a task, and
//! all that is said of it stands in its thread. Here is what such a chat holds and how the person's own devices keep it the
//! same ([`dm`]), what is asked of a model's service and what comes back ([`talk`]), and how a computer works on a task
//! ([`run`]) and which ones it takes ([`desk`]). No key to a service is ever handed to any of it but to be looked at.
#![allow(dead_code)] // until the app asks it
mod browser;
mod carry;
pub mod circle;
#[cfg(not(target_family = "wasm"))]
mod database;
mod desk;
pub mod device;
mod dm;
mod engine;
pub mod host;
pub mod jobs;
mod outside;
pub use dm::TaskWay;
pub use engine::{Assistants, CALLS, assistants_store};
#[cfg(not(target_family = "wasm"))]
mod editor;
mod local;
pub mod models;
mod openai;
pub mod painting;
mod pictures;
mod run;
#[cfg(test)]
mod runs;
mod setup;
mod shelf;
mod talk;
#[cfg(test)]
mod tests;
mod told;
mod tools;
mod turns;
mod views;

#[cfg(not(target_family = "wasm"))]
pub use database::TABLES;

crate::names! {
/// Whose model it is. Each has a chat, a set of keys and a folder of its own.
pub enum Assistant {
    Claude,
    Codex,
    Local,
}

}
impl Assistant {
    /// Its name in what is sent and kept.
    pub fn name(self) -> &'static str {
        ["claude", "codex", "local"][self as usize]
    }

    /// Its name to people, and to itself.
    pub fn label(self) -> &'static str {
        ["Claude", "Codex", "Local AI"][self as usize]
    }

    /// The models a person may choose, by the words that are kept and sent. A local one's are the tags of those on the
    /// computer.
    pub fn models(self) -> &'static [&'static str] {
        match self {
            Self::Codex => &["gpt-6.3-astra", "gpt-6.2-sol", "gpt-6.1-terra", "gpt-6-luna", "gpt-5.5", "gpt-5.4", "gpt-5.4-mini"],
            _ => &["fable", "opus", "sonnet", "haiku"],
        }
    }

    /// How hard it may be told to think.
    pub fn efforts(self) -> &'static [&'static str] {
        let all = &["low", "medium", "high", "xhigh", "max"];
        if self == Self::Codex { &all[..4] } else { all }
    }

    /// The model where none was chosen.
    pub fn default_model(self) -> &'static str {
        ["opus", "gpt-5.5", ""][self as usize]
    }

    /// Whether a key looks like one of its service's.
    pub fn accepts(self, key: &str) -> bool {
        let start = if self == Self::Codex { "sk-" } else { "sk-ant-" };
        let fits = |rest: &str| rest.len() >= 16 && rest.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c));
        !self.is_for_another(key) && key.strip_prefix(start).is_some_and(fits)
    }

    /// Whether a key is plainly for the other service, which must never be sent it.
    pub fn is_for_another(self, key: &str) -> bool {
        key.starts_with("sk-") && (self == Self::Codex) == key.starts_with("sk-ant-")
    }

    /// The header the host puts the key in, and what goes before it there.
    pub fn key_header(self) -> (&'static str, &'static str) {
        if self == Self::Codex { ("Authorization", "Bearer ") } else { ("x-api-key", "") }
    }
}
