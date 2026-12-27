//! What is said in a space's room, a packet at a time: JSON, whose `t` says its kind. Whoever has the space's link can say
//! anything there, so a packet is read here for its form alone: whether its sender may say it is the roster's, and whether it
//! is theirs their seal's. One that doesn't hold is passed over, and so is a kind this version doesn't know.
use super::message::{Mention, Message};
use super::polls::{self, Vote};
use super::roster::{Kind, Notice};
use super::seals::{self, Check};
use super::{bare_name, filled, is_hex, put, said, start};
use crate::circles::Tag;
use crate::json::{Json, Map};
use crate::text::units;
use std::collections::HashSet;

/// The most of each that a packet is read for: a history's messages, deletions, agents' revocations, a moderator's approvals.
const PAST_MOST: usize = 1000;
const DELETED_MOST: usize = 500;
const REVOKED_MOST: usize = 100;
const APPROVED_MOST: usize = 2000;
/// The most letters of a song's name, and of a person's status.
const MUSIC_MOST: usize = 120;
const STATUS_MOST: usize = 80;
const TIP_MOST: i64 = 1_000_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Packet {
    /// The one it is for; none for the whole room.
    pub to: Option<String>,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Typing(bool),
    Hi(Box<Hi>),
    AskPicture,
    /// A person's picture, small, and sharp where they have it so.
    Picture(String, Option<String>),
    /// With what shows pages that its writer is in the circle, in a space open to websites.
    Message(Box<Message>, Option<Json>),
    Vote {
        poll: String,
        vote: Vote,
        seal: Option<String>,
    },
    /// Everyone's votes, by poll and person, and their seals the same way. The one who hands them on may have made them up.
    Votes(Json, Json),
    React {
        message: String,
        emoji: String,
        on: bool,
        at: i64,
        seal: Option<String>,
    },
    /// Everyone's reactions, by message and person, and their seals.
    Reacts(Json, Json),
    /// That a message was tipped: it counts once the relay says it was paid.
    Tip {
        message: String,
        tip: String,
        amount: i64,
        at: Option<i64>,
    },
    Edit {
        id: String,
        text: String,
        mentions: Vec<Mention>,
        at: i64,
        seal: Option<String>,
    },
    Delete {
        id: String,
        seal: Option<String>,
    },
    Deletes(Vec<Deleted>),
    Ask(Ask),
    /// Messages as [`Message::stored`] writes them. `pu: 1` is on one that was said where pages hear it too, and `mb: 1` on
    /// one of the circle's among those.
    History(Vec<Json>),
    /// A [`super::roster::Roster`], or what pages go by: the space says which.
    Roster(Json),
    Notice(Notice),
    Mute {
        who: String,
        on: bool,
    },
    Kick,
    /// The automod's rules, a moderator's approval of a message, and many.
    Automod(Json),
    Approved(Json),
    AllApproved(Vec<Json>),
    /// That an agent may no longer write for someone, and many.
    Revoked(Json),
    AllRevoked(Vec<Json>),
    /// What two devices say to each other through the room, or a blend's circles among themselves: its kind, and the rest.
    Other(String, Map),
}

/// Who someone is, as they come in and whenever it changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hi {
    pub name: String,
    pub username: Option<String>,
    pub in_call: bool,
    pub guest: bool,
    /// The song they play to the call.
    pub music: String,
    pub camera: bool,
    pub screen: bool,
    pub status: String,
    /// A mark of their picture, to know a new one by.
    pub picture: String,
    /// Whether they ask who is here.
    pub asks: bool,
    /// What they play and what their profile wears, as said.
    pub game: Option<Json>,
    pub worn: Option<Json>,
    pub circle: Option<Tag>,
}

/// A message taken away, by whom, and their seal on that.
#[derive(Clone, Debug, PartialEq)]
pub struct Deleted {
    pub id: String,
    pub by: String,
    pub seal: String,
}

/// What someone who came in lacks: they say what they have.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ask {
    /// When their newest message is from, and the oldest they name.
    pub since: i64,
    pub from: Option<i64>,
    /// What they have, by [`Ask::mark`]; none from a version that names nothing.
    pub have: Option<Vec<String>>,
    /// The versions they have of the roster, the description, the pin and the automod's rules.
    pub roster: Option<i64>,
    pub about: Option<i64>,
    pub pin: Option<i64>,
    pub automod: i64,
    pub automod_epoch: i64,
    /// The epoch of a page's roster.
    pub epoch: i64,
}

impl Packet {
    /// What `from` said; none for what is passed over.
    pub fn read(j: &Json, from: &str) -> Option<Self> {
        let to = j.get("to").filter(|it| !it.is_null()).map(said);
        Some(Self { to, what: What::read(j, from)? })
    }

    pub fn write(&self) -> Map {
        let mut out = Map(vec![("t".into(), self.what.kind().into())]);
        put(&mut out, "to", self.to.as_deref());
        self.what.write(&mut out);
        out
    }
}

impl What {
    fn read(j: &Json, from: &str) -> Option<Self> {
        let on = |key| j.get(key).and_then(Json::bool) == Some(true);
        let int = |key| j.get(key).and_then(Json::int);
        let part = |key| Json::from(j.get(key).cloned());
        let first = |key, most| Some(j.get(key)?.list()?.iter().take(most));
        // None at all for a seal that is there and can be none: what it is on was not said by who it says.
        let seal = || j.maybe_str("sl");
        Some(match j.get("t")?.str()? {
            "typing" => Self::Typing(on("on")),
            "hi" => Self::Hi(Hi::read(j).into()),
            "pic?" => Self::AskPicture,
            "pic" => Self::Picture(j.get_text("p")?, j.get_text("pp").filter(|it| !it.is_empty())),
            "msg" => Self::Message(Message::read(j, from)?.into(), j.get("im").filter(|it| !it.is_null()).cloned()),
            "vote" => {
                let choices = first("c", polls::MOST)?.filter_map(Json::int).collect();
                Self::Vote { poll: j.get_text("p")?, vote: Vote { choices, at: int("at")? }, seal: seal()? }
            }
            "votes" => Self::Votes(part("v"), part("vs")),
            "react" => Self::React { message: j.get_text("id")?, emoji: j.get_text("e")?, on: on("on"), at: int("at")?, seal: seal()? },
            "reacts" => Self::Reacts(part("r"), part("rs")),
            "tip" => Self::Tip {
                message: j.get_text("id")?,
                tip: j.get_text("tip").filter(|it| is_hex(it, 32))?,
                amount: int("n").filter(|it| (1..=TIP_MOST).contains(it))?,
                at: int("at"),
            },
            "edit" => {
                let raw = j.get_text("x")?;
                let words = units::trim(&raw).to_string();
                let mentions = Mention::checked(Mention::read(j.get("mn"), &raw), &words);
                Self::Edit { id: j.get_text("id")?, text: words, mentions, at: int("ed")?, seal: seal()? }
            }
            "del" => Self::Delete { id: j.get_text("id")?, seal: seal()? },
            "dels" => Self::Deletes(first("d", DELETED_MOST)?.filter_map(Deleted::read).collect()),
            "sync?" => Self::Ask(Ask::read(j)),
            "hist" => Self::History(first("m", PAST_MOST)?.filter(|it| it.map().is_some()).cloned().collect()),
            "roster" => Self::Roster(part("r")),
            "about" => Self::Notice(Notice::read(Kind::About, j.get("a")?)?),
            "pin" => Self::Notice(Notice::read(Kind::Pin, j.get("p")?)?),
            "mute" => Self::Mute { who: j.get_text("who")?, on: on("on") },
            "kick" => Self::Kick,
            "automod" => Self::Automod(part("a")),
            "amok" => Self::Approved(part("a")),
            "amoks" => Self::AllApproved(first("a", APPROVED_MOST)?.cloned().collect()),
            "agrev" => Self::Revoked(part("r")),
            "agrevs" => Self::AllRevoked(first("r", REVOKED_MOST)?.cloned().collect()),
            kind @ ("sms?" | "sms#" | "blend" | "blend?" | "blend-hi" | "blend-bye") => {
                Self::Other(kind.into(), Map(j.map()?.0.iter().filter(|it| it.0 != "t" && it.0 != "to").cloned().collect()))
            }
            _ => return None,
        })
    }

    pub fn kind(&self) -> &str {
        match self {
            Self::Typing(_) => "typing",
            Self::Hi(_) => "hi",
            Self::AskPicture => "pic?",
            Self::Picture(..) => "pic",
            Self::Message(..) => "msg",
            Self::Vote { .. } => "vote",
            Self::Votes(..) => "votes",
            Self::React { .. } => "react",
            Self::Reacts(..) => "reacts",
            Self::Tip { .. } => "tip",
            Self::Edit { .. } => "edit",
            Self::Delete { .. } => "del",
            Self::Deletes(_) => "dels",
            Self::Ask(_) => "sync?",
            Self::History(_) => "hist",
            Self::Roster(_) => "roster",
            Self::Notice(Notice { kind: Kind::About, .. }) => "about",
            Self::Notice(Notice { kind: Kind::Pin, .. }) => "pin",
            Self::Mute { .. } => "mute",
            Self::Kick => "kick",
            Self::Automod(_) => "automod",
            Self::Approved(_) => "amok",
            Self::AllApproved(_) => "amoks",
            Self::Revoked(_) => "agrev",
            Self::AllRevoked(_) => "agrevs",
            Self::Other(kind, _) => kind,
        }
    }

    fn write(&self, out: &mut Map) {
        match self {
            Self::AskPicture | Self::Kick => {}
            Self::Typing(on) => out.set("on", *on),
            Self::Hi(it) => it.write(out),
            Self::Picture(small, sharp) => {
                out.set("p", &**small);
                put(out, "pp", sharp.as_deref());
            }
            Self::Message(it, inside) => {
                out.0.extend(it.write().0);
                put(out, "im", inside.clone());
            }
            Self::Vote { poll, vote, .. } => {
                out.set("p", &**poll);
                out.set("c", vote.choices.clone());
                out.set("at", vote.at);
            }
            Self::Votes(votes, seals) => {
                out.set("v", votes.clone());
                out.set("vs", seals.clone());
            }
            Self::React { message, emoji, on, at, .. } => {
                out.set("id", &**message);
                out.set("e", &**emoji);
                out.set("on", *on);
                out.set("at", *at);
            }
            Self::Reacts(reactions, seals) => {
                out.set("r", reactions.clone());
                out.set("rs", seals.clone());
            }
            Self::Tip { message, tip, amount, at } => {
                out.set("id", &**message);
                out.set("tip", &**tip);
                out.set("n", *amount);
                put(out, "at", *at);
            }
            Self::Edit { id, text, mentions, at, .. } => {
                out.set("id", &**id);
                out.set("x", &**text);
                put(out, "mn", filled(mentions).map(|all| all.iter().map(Mention::write).collect::<Vec<_>>()));
                out.set("ed", *at);
            }
            Self::Delete { id, .. } => out.set("id", &**id),
            Self::Deletes(all) => out.set("d", all.iter().map(Deleted::write).collect::<Vec<_>>()),
            Self::Ask(it) => it.write(out),
            Self::History(all) => out.set("m", all.clone()),
            Self::Roster(it) | Self::Revoked(it) => out.set("r", it.clone()),
            Self::Notice(it) => out.set(if it.kind == Kind::About { "a" } else { "p" }, it.write()),
            Self::Mute { who, on } => {
                out.set("who", &**who);
                out.set("on", *on);
            }
            Self::Automod(it) | Self::Approved(it) => out.set("a", it.clone()),
            Self::AllApproved(all) => out.set("a", all.clone()),
            Self::AllRevoked(all) => out.set("r", all.clone()),
            Self::Other(_, rest) => out.0.extend(rest.0.iter().cloned()),
        }
        if !matches!(self, Self::Message(..)) {
            put(out, "sl", self.seal());
        }
    }

    fn seal(&self) -> Option<&str> {
        match self {
            Self::Message(it, _) => it.seal.as_deref(),
            Self::Vote { seal, .. } | Self::React { seal, .. } | Self::Edit { seal, .. } | Self::Delete { seal, .. } => seal.as_deref(),
            _ => None,
        }
    }

    /// What `by` signs to say this in `room`: the words of their seal. None for what is not signed so.
    pub fn words_to_sign(&self, room: &str, by: &str) -> Option<Vec<u8>> {
        match self {
            // One that was edited has its writer's seal over what it said before, and the editor's beside it.
            Self::Message(it, _) if it.edited.is_none() => seals::message_words(room, by, &it.write(), &seals::words_hash(&it.text, &it.mentions)),
            Self::Vote { poll, vote, .. } => seals::vote_words(room, by, poll, vote.at, &vote.choices),
            Self::React { message, emoji, on, at, .. } => seals::reaction_words(room, by, message, emoji, *on, *at),
            Self::Edit { id, text, mentions, at, .. } => seals::edit_words(room, by, id, *at, &seals::words_hash(text, mentions)),
            Self::Delete { id, .. } => seals::delete_words(room, by, id),
            _ => None,
        }
    }

    /// What is to be checked before `from`'s seal on this holds, `json` being it as it came. Nothing where it came
    /// unsigned, on the relay's word who sent it; none where its seal can't be theirs, and it is passed over.
    pub fn checks(&self, json: &Json, room: &str, from: &str, same_person: impl Fn(&str, &str) -> bool) -> Option<Vec<Check>> {
        match (self, self.seal()) {
            (Self::Message(it, _), _) => it.checks(json, room, same_person),
            (_, Some(seal)) => Some(vec![seals::check(seal, from, self.words_to_sign(room, from))?]),
            (_, None) => Some(Vec::new()),
        }
    }
}

impl Hi {
    fn read(j: &Json) -> Self {
        let is = |key| j.get(key).and_then(Json::bool) == Some(true);
        let letters = |key, most| j.get_text(key).map_or_else(String::new, |it| it.chars().take(most).collect());
        let (in_call, guest) = (is("a"), is("g"));
        let shows = |what| in_call && j.get("pv").and_then(Json::str) == Some(what);
        let there = |key| j.get(key).filter(|it| !it.is_null()).cloned();
        Self {
            name: there("n").map_or_else(String::new, |it| bare_name(&said(&it))),
            username: j.get_text("u"),
            // A guest plays nothing to the call.
            music: if in_call && !guest { letters("mp", MUSIC_MOST) } else { String::new() },
            camera: shows("c"),
            screen: shows("s"),
            status: letters("st", STATUS_MOST),
            picture: j.get_text("ph").unwrap_or_default(),
            asks: is("q"),
            game: there("ga"),
            worn: there("cx"),
            circle: j.get("cb").and_then(Tag::read),
            in_call,
            guest,
        }
    }

    fn write(&self, out: &mut Map) {
        out.set("n", &*self.name);
        put(out, "u", self.username.as_deref());
        out.set("a", self.in_call);
        put(out, "g", self.guest.then_some(true));
        put(out, "mp", filled(&self.music).map(String::as_str));
        put(out, "pv", if self.camera { Some("c") } else { self.screen.then_some("s") });
        put(out, "q", self.asks.then_some(true));
        put(out, "st", filled(&self.status).map(String::as_str));
        put(out, "ph", filled(&self.picture).map(String::as_str));
        put(out, "ga", self.game.clone());
        put(out, "cx", self.worn.clone());
        put(out, "cb", self.circle.as_ref().map(Tag::write));
    }
}

impl Deleted {
    fn read(j: &Json) -> Option<Self> {
        Some(Self { id: j.get_text("id")?, by: j.get_text("by")?, seal: j.get_text("sl")? })
    }

    fn write(&self) -> Json {
        crate::json!({"id": &*self.id, "by": &*self.by, "sl": &*self.seal})
    }

    /// What is to be checked before it is believed; none where it can't be theirs.
    pub fn check(&self, room: &str) -> Option<Check> {
        seals::check(&self.seal, &self.by, seals::delete_words(room, &self.by, &self.id))
    }
}

impl Ask {
    fn read(j: &Json) -> Self {
        let int = |key| j.get(key).and_then(Json::int);
        Self {
            since: int("since").unwrap_or(0),
            from: int("from"),
            have: j.get("have").and_then(Json::list).map(|all| all.iter().map(said).collect()),
            roster: int("v"),
            about: int("av"),
            pin: int("pv"),
            automod: int("amv").unwrap_or(0),
            automod_epoch: int("ame").unwrap_or(0),
            epoch: int("e").unwrap_or(0),
        }
    }

    fn write(&self, out: &mut Map) {
        out.set("since", self.since);
        put(out, "from", self.from);
        put(out, "have", self.have.clone());
        put(out, "v", self.roster);
        put(out, "av", self.about);
        put(out, "pv", self.pin);
        out.set("amv", self.automod);
        out.set("ame", self.automod_epoch);
        put(out, "e", (self.epoch != 0).then_some(self.epoch));
    }

    /// How a message is named in what someone has: enough of its id to tell it from the others.
    pub fn mark(id: &str) -> String {
        start(id, 12)
    }

    /// Which messages they lack, by id and time: those from the oldest they name on that they don't, or where they named
    /// none, those newer than their newest.
    pub fn lacks(&self) -> impl Fn(&str, i64) -> bool {
        let have: Option<HashSet<_>> = self.have.as_ref().map(|it| it.iter().map(|it| &**it).collect());
        move |id, at| match &have {
            Some(have) => (at >= self.from.unwrap_or(0) || at > self.since) && !have.contains(&*Self::mark(id)),
            None => at > self.since,
        }
    }
}
