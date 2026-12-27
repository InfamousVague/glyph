//! What a browser keeps for the core, having no database for it: blocks of bytes, each under a name. A turn hands over
//! those it changed, to be kept together.
use serde::{Serialize, de::DeserializeOwned};

crate::wire! {
    /// Some of what a browser keeps for the core, sealed by whoever writes it. No bytes: it is to be deleted.
    pub struct Block {
        pub name: String,
        pub bytes: Option<Vec<u8>>,
    }
}

impl Block {
    pub fn of(name: String, what: &impl Serialize) -> Self {
        Self { name, bytes: Some(serde_json::to_vec(what).expect("what is held can be written")) }
    }
    /// One of rows, which goes with the last of them.
    pub fn of_rows(name: String, rows: &[impl Serialize]) -> Self {
        if rows.is_empty() { Self { name, bytes: None } } else { Self::of(name, &rows) }
    }
    /// None where it makes no sense.
    pub fn read<T: DeserializeOwned>(&self) -> Option<T> {
        serde_json::from_slice(self.bytes.as_deref()?).ok()
    }
}

/// Takes one engine's own out of all that were kept. It knows them by their names.
pub fn take_own(all: &mut Vec<Block>, is_own: impl Fn(&str) -> bool) -> Vec<Block> {
    all.extract_if(.., |block| is_own(&block.name)).collect()
}
