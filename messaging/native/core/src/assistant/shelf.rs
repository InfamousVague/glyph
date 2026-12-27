//! Where a chat with an assistant is kept: over a database ([`super::database`]), or over memory, which is what a browser
//! has. Both hold rows, each a small text under the name of its kind and of its own.
use crate::blocks::Block;
use std::collections::{BTreeMap, BTreeSet};

/// What a row is, by the letter it has in what is sent as well: a message, where a task stands, whether it is put away, or
/// a note of the chat's own.
pub type Kind = &'static str;
pub const MESSAGE: Kind = "m";
pub const STATE: Kind = "s";
pub const AWAY: Kind = "a";
pub const NOTE: Kind = "n";

pub trait Shelf: Send {
    /// Every row of a kind, by its name.
    fn all(&self, kind: Kind) -> Vec<(String, String)>;
    /// Keeps a row, in place of the one with its name.
    fn put(&mut self, kind: Kind, id: &str, body: &str);
    fn remove(&mut self, kind: Kind, id: &str);
    /// What was done since the last time is kept, all of it or none.
    fn commit(&mut self) -> Vec<Block>;
    /// A device database must have its rows on disk before a compatibility copy is marked.
    fn flush(&self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A chat in memory. Each turn's changes are handed over as blocks, one for each row.
#[derive(Default)]
pub struct Memory {
    /// What the names of its blocks begin with.
    name: String,
    rows: BTreeMap<(String, String), String>,
    changed: BTreeSet<(String, String)>,
}

const NAME: &str = "assistant/";

/// Whether a block is one of these.
pub fn is_own(block: &str) -> bool {
    block.starts_with(NAME)
}

impl Memory {
    /// The chat of this name, out of the blocks a browser kept. None where one of them makes no sense.
    pub fn from(chat: &str, blocks: &[Block]) -> Option<Self> {
        let mut it = Self { name: format!("{NAME}{chat}/"), ..Self::default() };
        for block in blocks {
            if let Some(row) = block.name.strip_prefix(&it.name) {
                let (kind, id) = row.split_once('/')?;
                it.rows.insert((kind.into(), id.into()), block.read()?);
            }
        }
        Some(it)
    }
}

impl Shelf for Memory {
    fn all(&self, kind: Kind) -> Vec<(String, String)> {
        self.rows.iter().filter(|(row, _)| row.0 == kind).map(|(row, body)| (row.1.clone(), body.clone())).collect()
    }
    fn put(&mut self, kind: Kind, id: &str, body: &str) {
        let row = (kind.to_owned(), id.to_owned());
        self.changed.insert(row.clone());
        self.rows.insert(row, body.into());
    }
    fn remove(&mut self, kind: Kind, id: &str) {
        let row = (kind.to_owned(), id.to_owned());
        self.rows.remove(&row);
        self.changed.insert(row);
    }

    fn commit(&mut self) -> Vec<Block> {
        let block = |row: (String, String)| {
            let name = format!("{}{}/{}", self.name, row.0, row.1);
            self.rows.get(&row).map_or(Block { name: name.clone(), bytes: None }, |body| Block::of(name, body))
        };
        std::mem::take(&mut self.changed).into_iter().map(block).collect()
    }
}
