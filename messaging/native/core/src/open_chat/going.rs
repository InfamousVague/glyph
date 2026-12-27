//! Where a message goes, what follows each step on its way, and what becomes of the words when it did not go. There are four
//! ways to ask ([`Asks`]), which do not agree in everything; the table of all cases is in the tests.
//!
//! What was written to a friend by username is never handed to texting, whatever becomes of its own way: no carrier knows the
//! name, and the words would lie unsealed among the phone's texts.
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum Asks {
        /// The box of a chat is sent.
        Written,
        /// One that failed goes again; so do the words of a reaction and of a correction.
        Again,
        /// The time came that a message was to go at.
        Later,
        /// The box of one person's chats shown together, for the one of them it goes to.
        Together,
    }
    /// What this device is: one that sends by itself, one that is paired with a phone, which sends for it, and one that has
    /// an account of its own besides.
    pub enum Sender { Own, Paired, PairedWithAccount }
    /// Why a message does not go, or did not.
    pub enum NoWay {
        Empty,
        /// There is nobody to send it to.
        Nobody,
        /// The people of a Google Messages group can't be told apart, or not where this has to go.
        Unverified,
        /// Nothing is written in this group any more, or not from here.
        Closed,
        /// A friend by username is written to from the phone itself, or from a device with an account of its own.
        FromPhone,
        /// The same of files, which go to one friend and never to a group with a friend in it.
        FilesFromPhone,
        /// Files don't go there.
        NoFiles,
        NotAFriend,
        /// The way to a friend or a group of friends did not take it: there is no connection, or their relay said why.
        NoRoute,
        /// What it was handed to refused it, and says why.
        Refused,
        /// The files went, and the words with them did not. Only the words are to be sent again.
        CaptionLeft,
        Blocked,
        SlowMode,
        TooManyFiles,
    }
    pub enum SendStep {
        /// The words, to a friend, by the app's own way.
        Friend,
        /// The files, sealed, to a friend by username.
        Files,
        /// A text to everyone, or with files a picture message.
        Text,
        /// The picture message that failed, with the files the phone still has of it.
        Resend,
        GoogleGroup,
        FriendGroup,
        Network,
        NetworkFiles,
        Space,
        SpaceFiles,
        /// The copy that had failed is taken away, once the message went. Where that fails it is told, and the message has
        /// gone all the same.
        DeleteOld,
    }
    /// What becomes of what was written, when it did not go: never is it put over anything written since.
    pub enum GiveBack {
        /// The words are put back, and the files with them.
        All,
        /// The files went, and only the words are put back.
        Words,
        /// Something else is in the box: the words are offered to be copied.
        Offer,
        Nothing,
    }
}

wire! {
    /// A message on its way, by the step that is to be done. Where there is none it has gone, or did not, and `why` says so.
    pub struct Going {
        pub step: Option<SendStep>,
        pub why: Option<NoWay>,
        /// It goes as a text where its own way does not take it.
        pub or_text: bool,
        /// Words go after the files.
        pub caption: bool,
        /// There is a copy that had failed.
        pub old: bool,
    }
}

calls! {
    now {
        /// How a message begins on its way to these numbers and usernames. `friend` is whether the one it is to is a friend. For
        /// [`Asks::Again`], `files` is whether it was a picture message.
        pub fn send_to_people(asks: Asks, to: Vec<&str>, friend: bool, words: bool, files: bool, from: Sender) -> Going {
            way(asks, Chat::People { to: &to, friend }, What { words, files }, from)
        }
        /// The same in a group of friends, or one of Google Messages. `open`: it can be written in from here, or its people are
        /// known.
        pub fn send_to_group(asks: Asks, google: bool, open: bool, words: bool, files: bool) -> Going {
            let chat = if google { Chat::GoogleGroup { known: open } } else { Chat::FriendGroup { closed: !open } };
            way(asks, chat, What { words, files }, Sender::Own)
        }
        /// What follows now that the step was done, or failed. `went` is none where it broke off, so that nobody knows: it is not
        /// tried another way then. `same` is whether the friend and the account are those it was written to.
        pub fn send_on(going: Going, went: Option<bool>, same: bool) -> Going {
            let Some(step) = going.step else { return going };
            let (sent, caption) = (went == Some(true), going.caption && step == SendStep::Friend);
            let failed = |why| Going { step: None, why: Some(why), ..going };
            let step = match step {
                SendStep::DeleteOld => None,
                SendStep::Friend if went == Some(false) && going.or_text => Some(SendStep::Text),
                SendStep::Files if sent && going.caption && same => Some(SendStep::Friend),
                SendStep::Files if sent && going.caption => return failed(NoWay::CaptionLeft),
                _ if caption && !sent => return failed(NoWay::CaptionLeft),
                SendStep::Friend | SendStep::FriendGroup if went == Some(false) => return failed(NoWay::NoRoute),
                _ if !sent => return failed(NoWay::Refused),
                _ => going.old.then_some(SendStep::DeleteOld),
            };
            Going { step, ..going }
        }
        /// For the box `written` was sent from. `left` is what is in it now, `same_place` whether it is the box of the same chat
        /// and account, and `in_use` whether a message is edited or answered in it, or there are files.
        pub fn give_back(written: &str, why: NoWay, left: &str, same_place: bool, in_use: bool) -> GiveBack {
            if same_place && !in_use && left.is_empty() {
                if why == NoWay::CaptionLeft { GiveBack::Words } else { GiveBack::All }
            } else if units::trim(written).is_empty() || units::trim(left) == units::trim(written) {
                GiveBack::Nothing
            } else {
                GiveBack::Offer
            }
        }
    }
}

/// Where it is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Chat<'a> {
    /// Texts to these numbers and usernames. `friend` is whether the one it is to is a friend.
    People {
        to: &'a [&'a str],
        friend: bool,
    },
    /// A group of Google Messages, and whether its people are known.
    GoogleGroup {
        known: bool,
    },
    /// A group of friends, and whether nothing can be written in it, here or at all.
    FriendGroup {
        closed: bool,
    },
    Network {
        blocked: bool,
        writable: bool,
        files: bool,
    },
    Space {
        blocked: bool,
        writable: bool,
        files: bool,
        waiting: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct What {
    pub words: bool,
    pub files: bool,
}

fn is_username(address: &str) -> bool {
    address.starts_with('@')
}

/// How a message goes, or why it does not.
pub fn way(asks: Asks, chat: Chat<'_>, what: What, from: Sender) -> Going {
    match first(asks, chat, what, from) {
        Ok((step, or_text)) => {
            let caption = step == SendStep::Files && what.words;
            Going { step: Some(step), why: None, or_text, caption, old: asks == Asks::Again && step != SendStep::Resend }
        }
        Err(why) => Going { step: None, why: Some(why), or_text: false, caption: false, old: false },
    }
}

/// The first step, and whether a text follows where that one fails.
fn first(asks: Asks, chat: Chat<'_>, what: What, from: Sender) -> Result<(SendStep, bool), NoWay> {
    if !what.words && !what.files {
        return Err(NoWay::Empty);
    }
    let going = |step| Ok((step, false));
    match chat {
        Chat::Network { blocked: true, .. } | Chat::Space { blocked: true, .. } => Err(NoWay::Blocked),
        Chat::Network { writable: false, .. } | Chat::Space { writable: false, .. } => Err(NoWay::Closed),
        Chat::Space { waiting: true, .. } => Err(NoWay::SlowMode),
        Chat::Network { files: false, .. } | Chat::Space { files: false, .. } if what.files => Err(NoWay::NoFiles),
        Chat::Network { .. } => going(if what.files { SendStep::NetworkFiles } else { SendStep::Network }),
        Chat::Space { .. } => going(if what.files { SendStep::SpaceFiles } else { SendStep::Space }),
        Chat::People { to, friend } => people(asks, to, friend, what, from),
        Chat::GoogleGroup { known } => {
            let here = asks == Asks::Written || asks == Asks::Again && !what.files;
            if known && here { going(SendStep::GoogleGroup) } else { Err(NoWay::Unverified) }
        }
        // One that was to go later is tried: the group may be open again.
        Chat::FriendGroup { closed: true } if asks != Asks::Later => Err(NoWay::Closed),
        Chat::FriendGroup { .. } if what.files => Err(NoWay::NoFiles),
        Chat::FriendGroup { .. } => going(SendStep::FriendGroup),
    }
}

fn people(asks: Asks, to: &[&str], friend: bool, what: What, from: Sender) -> Result<(SendStep, bool), NoWay> {
    let names = to.iter().any(|it| is_username(it));
    let one = to.len() == 1;
    let by_name = one && names;
    // Android reads both recipients and parts from the failed MMS by id.
    // The thread can still be loading its own list of people.
    if asks == Asks::Again && what.files {
        return Ok((SendStep::Resend, false));
    }
    if to.is_empty() {
        return Err(NoWay::Nobody);
    }
    if asks == Asks::Together {
        return match (names, what.files) {
            (true, _) if !friend => Err(NoWay::NotAFriend),
            (true, true) => Ok((SendStep::Files, false)),
            (_, false) if friend => Ok((SendStep::Friend, !names)),
            _ => Ok((SendStep::Text, false)),
        };
    }
    // Whether the app's own way is tried from here.
    let own = from == Sender::Own || (from == Sender::PairedWithAccount && by_name);
    match (names, what.files) {
        (true, true) if by_name && own => Ok((SendStep::Files, false)),
        (true, true) => Err(NoWay::FilesFromPhone),
        (true, false) if by_name && own => Ok((SendStep::Friend, false)),
        (true, false) if own && asks == Asks::Written => Err(NoWay::NoRoute),
        (true, false) => Err(NoWay::FromPhone),
        (false, false) if one && own && asks != Asks::Again => Ok((SendStep::Friend, true)),
        _ => Ok((SendStep::Text, false)),
    }
}
