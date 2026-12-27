//! What the screens are given of a linked account. Where one says something in words of its own ("Photo", "You"), it is
//! given a code here, and has the words in the person's language.
use crate::strangers::{ScamSign, scam_signs};
use crate::{names, wire};

names! {
    /// The apps whose accounts are linked through a helper.
    pub enum LinkedService { Messenger, Instagram, Twitter, Slack, Discord, Signal, WhatsApp, Matrix, Telegram }

    /// What a file in a message is shown as.
    pub enum MediaKind {
        Photo,
        /// A picture drawn on its own, with no bubble around it.
        Sticker,
        Video,
        Audio,
        File,
        /// Nothing can be: the message is sealed, and this device has no key for it.
        Locked,
    }

    /// Whether an account's helper is there, and is signed in.
    pub enum LinkedStanding { Away, SignedOut, Ready }

    /// What a chat of a workspace is.
    pub enum LinkedKind { Channel, Private, Direct, Group }

    /// What of a group can be changed from here.
    pub enum LinkedChanges { Nothing, Leaving, All }

    /// Why something a person asked for was not done.
    pub enum LinkedRefusal {
        /// The helper or the service said no, in words of its own.
        Told,
        /// The account is not connected, or its helper isn't running.
        Away,
        /// The chat can't be written in: it is gone, or the account is no longer in it.
        ChatGone,
        /// The message it is about is gone, or is not one the service knows.
        MessageGone,
        /// The helper is too old for it, or the service has no such thing.
        Unknown,
        /// Nothing was written, or too much.
        Unfit,
        /// The same is being done already, or was.
        Already,
        /// The service did not say that it is done, though it did not say no.
        Unsure,
        /// It took too long to answer. It may have been done.
        Late,
    }
}

wire! {
    /// A chat's row in the list.
    pub struct LinkedChat {
        pub id: String,
        /// Empty where nobody in it is known by name.
        pub title: String,
        pub at: i64,
        /// Its newest words, or else what its newest message has in place of words.
        pub said: String,
        pub kind: Option<MediaKind>,
        pub unread: u32,
        pub group: bool,
        /// The file of its picture.
        pub picture: Option<String>,
        /// Whether the account wrote what is newest.
        pub from_me: bool,
        pub muted: bool,
        /// Pinned, and put away in the archive, at the network itself.
        pub pinned: bool,
        pub archived: bool,
        /// Whether it is in the network's own list of chats. One that isn't may still be looked at.
        pub listed: bool,
        /// The account was asked into it and has not answered. Writing in it is an answer.
        pub invite: bool,
        /// The network's own account or a bot, and no person.
        pub service: bool,
        /// Someone who isn't one of the account's contacts wrote first, on a network that says so.
        pub stranger: bool,
        /// The network asks what is to become of them: whether they are blocked, or added.
        pub cold: bool,
        /// What the network itself says of who it is with, where it marks them as a scam or a fake.
        pub flag: Option<String>,
    }

    pub struct LinkedMedia {
        pub kind: MediaKind,
        /// What it is asked for by, and what its file is named by on this device.
        pub file: u32,
        pub mime: String,
        pub name: Option<String>,
        /// Where it is on this device, once it is.
        pub path: Option<String>,
        pub size: i64,
        pub width: i64,
        pub height: i64,
        /// How long it plays.
        pub seconds: i64,
        /// The file of a still picture of it, and where that is on this device.
        pub still: Option<u32>,
        pub still_path: Option<String>,
    }

    /// One kind of reaction on a message.
    pub struct LinkedReaction {
        pub emoji: String,
        /// What the service calls it, for asking who gave it.
        pub key: String,
        pub count: u32,
        pub mine: bool,
        /// Those who gave it, where the service says who.
        pub who: Vec<String>,
    }

    /// Someone named in a message's words, at a place counted in UTF-16 units.
    pub struct LinkedMention {
        pub start: u32,
        pub length: u32,
        /// Their id, or their username with its `@` where the network says no more.
        pub user: String,
    }

    /// The message that a message answers.
    pub struct LinkedQuote {
        pub id: String,
        /// Its words, or else what it has in place of words. Neither where nothing is known of it.
        pub said: String,
        pub kind: Option<MediaKind>,
        /// Who wrote it, by name. Empty where that is not known.
        pub name: String,
        pub mine: bool,
        pub author: String,
    }

    pub struct LinkedField {
        pub title: String,
        pub value: String,
        /// Two of these stand side by side.
        pub short: bool,
    }

    /// A page that a card shows or leads to, with the words for it.
    pub struct LinkedPage {
        pub url: String,
        pub text: String,
    }

    /// What an app lays out beside a message's words.
    pub struct LinkedCard {
        /// `0xrrggbb`.
        pub color: Option<u32>,
        pub pretext: String,
        pub author: String,
        pub title: String,
        pub link: Option<String>,
        pub source: Option<String>,
        pub images: Vec<LinkedPage>,
        pub text: String,
        pub fields: Vec<LinkedField>,
        pub footer: String,
        pub at: Option<i64>,
        pub buttons: Vec<LinkedPage>,
    }

    pub struct LinkedMessage {
        pub id: String,
        /// What its row is known by, which stays while a message on its way gets the service's id.
        pub row: String,
        pub text: String,
        pub at: i64,
        pub mine: bool,
        /// Empty for the account's own, and where the name isn't known.
        pub name: String,
        pub from: String,
        /// On its way to the service.
        pub sending: bool,
        pub failed: bool,
        pub media: Vec<LinkedMedia>,
        pub reactions: Vec<LinkedReaction>,
        pub quote: Option<LinkedQuote>,
        pub edited: bool,
        /// Its earlier words, the first of them first, where they are known.
        pub versions: Vec<String>,
        /// Something that happened in the chat, and nothing anyone said.
        pub event: bool,
        /// Sealed with a key this device doesn't have.
        pub locked: bool,
        pub pinned: bool,
        /// A reply in a thread that was said in the channel too.
        pub broadcast: bool,
        /// A reply in a thread that wasn't read.
        pub unread: bool,
        /// Whether it names the account.
        pub names_me: bool,
        pub mentions: Vec<LinkedMention>,
        /// The message its thread hangs from, where the service keeps threads apart from the chat.
        pub thread: Option<String>,
        pub replies: u32,
        pub repliers: Vec<String>,
        pub last_reply: Option<i64>,
        pub cards: Vec<LinkedCard>,
        /// Whether its words are only what the cards say.
        pub cards_only: bool,
        /// Whether it stays where it is, as far as is known: nobody set it to go by itself.
        pub stays: bool,
        /// Whether the account can take it back for everyone.
        pub unsends: bool,
    }

    /// A Slack workspace or a Discord server.
    pub struct LinkedWorkspace {
        pub id: String,
        /// Empty where it gives none.
        pub name: String,
        pub domain: String,
        pub url: String,
        /// The file of its picture.
        pub icon: Option<String>,
        /// The account's id in it, and its name there.
        pub me: String,
        pub my_name: String,
        pub connected: bool,
        /// Muted at the service, for a while where that says until when.
        pub muted: bool,
        pub muted_until: Option<i64>,
    }

    /// A channel, or a thread or a forum's post on Discord, which stands under its `parent`.
    pub struct LinkedChannel {
        pub chat: String,
        /// Without the `#`.
        pub name: String,
        pub topic: String,
        pub purpose: String,
        pub private: bool,
        pub archived: bool,
        /// Whether the account is in it.
        pub member: bool,
        /// How many are in it; nought where that isn't said.
        pub members: u32,
        pub unread: u32,
        pub mentions: u32,
        pub at: Option<i64>,
        /// Its category and where that stands: empty and -1 for none.
        pub category: String,
        pub category_id: String,
        pub category_position: i64,
        pub position: i64,
        pub can_send: bool,
        pub can_start_thread: bool,
        pub can_start_private_thread: bool,
        pub can_browse_threads: bool,
        /// How many seconds someone waits between two messages.
        pub slowmode: u32,
        pub nsfw: bool,
        pub announce: bool,
        pub muted: bool,
        pub thread: bool,
        /// The chat it is a thread of, and what that is called.
        pub parent: String,
        pub parent_name: String,
    }

    /// Words to be sent.
    pub struct LinkedWords {
        pub text: String,
        /// The message they answer. On Slack they go into its thread.
        pub target: Option<String>,
        /// The first message of the thread they go into, on Matrix, which has both.
        pub thread: Option<String>,
        pub mentions: Vec<LinkedMention>,
        /// Whether who wrote the message is told of the answer, on Discord.
        pub notify: bool,
        /// Whether an answer in a thread is said in the channel too, on Slack.
        pub broadcast: bool,
    }

    /// A file to be sent.
    pub struct LinkedFile {
        pub path: String,
        /// A copy of it for the chat to show, or the file itself where none could be made.
        pub kept: String,
        pub name: String,
        /// Spoken into the app.
        pub voice: bool,
    }

    /// Where a file that was shown may be on this device.
    pub struct LinkedPlace {
        /// Itself, or the copy of one that was sent from here.
        pub local: Option<String>,
        /// What one that was brought here is called in the folder of the account's files.
        pub name: String,
        /// How long it is; nought where that isn't known.
        pub size: i64,
    }

    /// A message a search found, with the chat it is in.
    pub struct LinkedFound {
        pub chat: String,
        pub message: LinkedMessage,
    }

    /// What became of something the person asked for.
    pub struct LinkedEnd {
        /// What was given as it was asked for.
        pub ticket: i64,
        pub refusal: Option<LinkedRefusal>,
        /// The helper's own words for why not.
        pub words: String,
        /// The chat it made, opened or found, or in which a file that was sent shows.
        pub chat: Option<String>,
        pub found: Vec<LinkedFound>,
        pub people: Vec<LinkedPerson>,
        pub group: Option<LinkedGroup>,
        /// What the page after this one is asked for by; empty after the last.
        pub next: String,
    }

    /// A group as its network has it, with what the account may do there.
    pub struct LinkedGroup {
        /// Empty where it has none.
        pub title: String,
        pub description: String,
        /// The file of its picture.
        pub picture: Option<String>,
        /// After how many seconds its messages go; nought for never.
        pub timer: i64,
        pub people: Vec<LinkedPerson>,
        /// Those asked in who have not answered, and those who ask to be let in.
        pub pending: Vec<LinkedPerson>,
        pub requesting: Vec<LinkedPerson>,
        /// The account's id among them.
        pub me: String,
        pub admin: bool,
        /// Whether only admins change what it is called, add people, and write.
        pub admins_edit: bool,
        pub admins_add: bool,
        pub admins_write: bool,
        pub invite_link: Option<String>,
        /// How much of it can be changed here.
        pub changes: LinkedChanges,
        pub can_edit: bool,
        pub can_add: bool,
        pub can_remove: bool,
        pub can_set_admins: bool,
        pub can_set_rules: bool,
        /// How many are in it, where the network lists fewer.
        pub members: Option<u32>,
    }

    /// What is to be another in a group. None and empty for what stays.
    pub struct LinkedGroupChange {
        pub title: Option<String>,
        pub description: Option<String>,
        /// The path of its new picture; empty to take it away.
        pub picture: Option<String>,
        pub timer: Option<i64>,
        pub add: Vec<String>,
        pub remove: Vec<String>,
        pub admin: Vec<String>,
        pub unadmin: Vec<String>,
        pub admins_write: Option<bool>,
        pub admins_edit: Option<bool>,
        pub admins_add: Option<bool>,
        pub leave: bool,
    }

    /// Someone in a workspace.
    pub struct LinkedPerson {
        pub id: String,
        pub name: String,
        pub handle: String,
        /// The file of their picture.
        pub picture: Option<String>,
        pub title: String,
        pub status: String,
        pub status_emoji: String,
        pub time_zone: String,
        /// "active", "away", or empty where it is not known.
        pub presence: String,
        pub bot: bool,
        pub admin: bool,
        pub owner: bool,
        pub email: String,
        pub phone: String,
    }
}

impl LinkedService {
    /// What it is called in names of files, of choices and of chats.
    pub fn id(self) -> &'static str {
        match self {
            Self::Messenger => "messenger",
            Self::Instagram => "instagram",
            Self::Twitter => "twitter",
            Self::Slack => "slack",
            Self::Discord => "discord",
            Self::Signal => "signal",
            Self::WhatsApp => "whatsapp",
            Self::Matrix => "matrix",
            Self::Telegram => "telegram",
        }
    }

    /// Whether it keeps a thread's replies apart from the chat. On Slack a message quotes nothing but what its thread hangs
    /// from; on Matrix each message says which thread it is in, if any, and may quote another besides.
    pub fn has_threads(self) -> bool {
        matches!(self, Self::Slack | Self::Matrix)
    }

    /// Whether one person can give a message several reactions.
    pub fn takes_many(self) -> bool {
        self.has_workspaces() || matches!(self, Self::Matrix | Self::Telegram)
    }

    /// Whether the service itself says how many messages weren't read, each time that changes. Then none are counted here,
    /// and what came while the account was away is only said when it is asked for.
    pub fn counts(self) -> bool {
        matches!(self, Self::Matrix | Self::Telegram)
    }

    /// The most messages kept of a chat. The service has the older ones; Signal and WhatsApp have none, so all are kept.
    pub fn keeps(self) -> usize {
        match self {
            Self::Signal | Self::WhatsApp => usize::MAX,
            Self::Matrix => 200,
            _ => 400,
        }
    }

    /// Whether its chats are of workspaces: Slack's own, and Discord's servers.
    pub fn has_workspaces(self) -> bool {
        matches!(self, Self::Slack | Self::Discord)
    }

    /// The cookies a sign-in can't do without, and those it takes too. No others are kept or handed to other devices.
    pub fn cookies(self) -> (&'static [&'static str], &'static [&'static str]) {
        match self {
            Self::Messenger => (&["xs", "c_user", "datr"], &["sb", "fr", "wd", "presence", "oo", "dpr"]),
            Self::Instagram => (&["sessionid", "csrftoken", "ds_user_id"], &["mid", "ig_did", "rur", "shbid", "shbts", "datr", "dpr"]),
            Self::Twitter => (&["auth_token", "ct0"], &["twid"]),
            Self::Slack => (&["d", "token"], &["d-s", "b"]),
            Self::Discord => (&["token"], &[]),
            Self::Signal | Self::WhatsApp | Self::Matrix | Self::Telegram => (&[], &[]),
        }
    }
}

impl MediaKind {
    pub fn of(mime: &str, is_sticker: bool) -> Self {
        match mime.split_once('/').map(|it| it.0) {
            Some("image") if is_sticker => Self::Sticker,
            Some("image") => Self::Photo,
            Some("video") => Self::Video,
            Some("audio") => Self::Audio,
            _ => Self::File,
        }
    }
}

wire! {
    pub struct LinkedAlert {
        /// Its own name, which also says what a press on it opens.
        pub key: String,
        pub network: String,
        pub title: String,
        /// What was said. Neither this nor a kind for a message with only a picture or a file.
        pub said: String,
        pub kind: Option<MediaKind>,
        pub group: bool,
        /// How many messages wait there.
        pub count: u32,
    }
}

/// Why a chat is put with the scams.
#[derive(Clone, Debug, PartialEq)]
pub enum Scam {
    /// The network itself says so of who it is with, in these words.
    Marked(String),
    /// It calls itself Telegram, there, and is not.
    Pretends,
    /// What a stranger's name and newest words show.
    Signs(Vec<ScamSign>),
}

/// Whether a chat is a scam by all that is seen of it. A group is never one, nor a chat the account wrote in last.
pub fn scam_of(network: &str, chat: &LinkedChat) -> Option<Scam> {
    if chat.group {
        return None;
    }
    if let Some(flag) = &chat.flag {
        return Some(Scam::Marked(flag.clone()));
    }
    if chat.from_me {
        return None;
    }
    let mut signs = scam_signs(&chat.title, &chat.said);
    let had = signs.len();
    signs.retain(|it| *it != ScamSign::Telegram);
    if signs.len() < had && !chat.service && network == "telegram" {
        return Some(Scam::Pretends);
    }
    (chat.stranger && !signs.is_empty()).then_some(Scam::Signs(signs))
}
