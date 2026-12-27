//! What the account's engine asks of whoever runs the core: how the account stands on this device, the relay, and those
//! parts of a record that the core doesn't have itself. All of it is in this one place.
use crate::json::{Json, Map};
pub(super) use crate::running::{account_here, account_said, kept_lost, lists_key, lists_recover, own_words_at, record_here, record_put, relay_ask};
use crate::wire;

wire! {
    /// How the account stands on this device, for something to be asked of the relay.
    pub struct AccountHere {
        /// The key of the account's blob; none where no account is signed in to here.
        pub key: Option<Vec<u8>>,
        /// The lists' key as this device has it, and the one it had before that; empty where there is none.
        pub lists: String,
        pub before: String,
        /// Whether that key is known to open the lists.
        pub good: bool,
        /// The name the relay knows this device by, and the one it spoke under as it left an account.
        pub me: String,
        pub left: String,
        /// Whether the lists at that name are this computer's phone's.
        pub lent: bool,
        /// The relay's address, and whether it says which question an answer is to.
        pub relay: String,
        pub numbers: bool,
    }
    /// What the relay said: a JSON object, or none and why not.
    pub struct RelayWords {
        pub said: Option<String>,
        /// The relay's own word for why.
        pub code: String,
    }
    /// The parts of a record that the app keeps itself, as they are now.
    pub struct RecordHere {
        /// Which look at them this is.
        pub look: u32,
        /// The account signed in to; empty for none.
        pub account: String,
        /// The one that was signed in to after another one was here.
        pub after: String,
        /// Whether what was to be put there was.
        pub put: bool,
        pub parts: Vec<RecordPart>,
    }
    pub struct RecordPart {
        pub id: String,
        pub ready: bool,
        pub damaged: bool,
        pub covers: Vec<String>,
        /// A JSON object.
        pub lines: String,
        /// Those of its lines that another device has, and not the person here.
        pub others: Vec<String>,
    }
    /// When the person last changed the words of their profile that are kept with the account: 0 for never.
    pub struct OwnWordsAt {
        pub words: i64,
        pub call_sign: i64,
    }
    /// All the lines a part is to have; one that is null was taken away.
    pub struct RecordLines {
        pub id: String,
        pub lines: String,
    }
}

/// A JSON object from outside; an empty one where it is none.
pub(super) fn object(text: &str) -> Map {
    Json::read(text).map(Json::into_map).unwrap_or_default()
}
