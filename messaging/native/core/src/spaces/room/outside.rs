//! What a room is told by the rest of the app, and what it asks of it: the circles, the keys, the relay, whoever signs.
use super::shown::{RoomTag, shown};
use super::{At, at};
use crate::circles::{Place, Tag};
use crate::json::Json;
use crate::running::{room_admits, room_done, room_join, room_leave, room_pass, room_send, room_sign};
use crate::spaces::kept::Arriving;
use crate::spaces::message::Message;
use crate::spaces::packets::Hi;
use crate::{names, wire};

names! {
    /// Whether a circle's space is open to websites.
    pub enum RoomWeb {
        /// It never was.
        Never,
        /// It was once: its own key is about, and seals nothing any more.
        Shut,
        Open,
    }
    /// The key a packet is sealed with.
    pub enum RoomKey {
        /// The one everybody in the space has.
        Space,
        /// The space's own in one that is open to websites: pages have it too.
        Page,
        /// The circle's, in such a space.
        Inside,
        /// The space's own in a blend, for what its circles say to one another before they all have the blend's.
        Seed,
    }
    /// How the relay is to take a packet.
    pub enum RoomWay {
        /// Kept for those who come later.
        Kept,
        /// For those who are there.
        Passing,
        /// As a reaction, which it takes from those too who may not write there.
        Reaction,
    }
    /// What became of a packet.
    pub enum RoomSent {
        /// The relay has it, or it went and the relay says no more.
        Gone,
        /// The key for it is not here.
        Locked,
        /// It couldn't go now.
        Away,
    }
}

wire! {
    /// Whose room it is.
    pub struct RoomSeat {
        /// The id of the person who is there from this device, and the public key they sign by; an empty one signs nothing.
        pub me: String,
        pub key: Vec<u8>,
        /// Whether it keeps what it hears: one room of a space does, the person's own. Those of agents do not.
        pub keeps: bool,
    }
    /// The space a room is of.
    pub struct RoomSpace {
        /// The name its messages are kept and signed under.
        pub room: String,
        /// The public key of its owner in hex; empty where it has none.
        pub owner: String,
        /// Whether it is one for files.
        pub files: bool,
        /// Whether it is shared by several circles.
        pub blend: bool,
        pub web: RoomWeb,
    }
    /// A circle of a blend, and who runs it.
    pub struct RoomCircle {
        pub id: String,
        pub moderators: Vec<String>,
    }
    /// What the circles know of a space.
    pub struct RoomFacts {
        /// Whether people may write there, and those of whom the opposite holds.
        pub open: bool,
        pub but: Vec<String>,
        /// Those the circle put out.
        pub removed: Vec<String>,
        /// Those who may change the circle, its owner among them, and the others the owner signed for.
        pub admins: Vec<String>,
        pub moderators: Vec<String>,
        /// Who last changed the circle's list.
        pub changed_by: String,
        /// The circle's rules for the automod, in JSON; none where the space has its own.
        pub automod: Option<String>,
        /// Whether posts there are paid for, and whether this person can pay for another.
        pub paid: bool,
        pub can_pay: bool,
        /// The circles of a blend, the host's first, the id of its owner, and the one this person is there from.
        pub circles: Vec<RoomCircle>,
        pub host: String,
        pub tag: Option<RoomTag>,
        /// Whether that one was taken out of the blend.
        pub out_of_blend: bool,
    }
    /// What this device's person says of themself.
    pub struct RoomWho {
        pub name: String,
        pub username: Option<String>,
        pub in_call: bool,
        /// The song they play to the call, and what they show it.
        pub music: String,
        pub camera: bool,
        pub screen: bool,
        pub status: String,
        /// A mark of their picture.
        pub picture: String,
        /// What they play, and what their profile wears, in JSON.
        pub game: Option<String>,
        pub worn: Option<String>,
    }
    /// A packet as it was opened.
    pub struct RoomPacket<'a> {
        pub from: &'a str,
        /// In JSON.
        pub said: &'a str,
        pub key: RoomKey,
        /// Whether it came as a reaction does.
        pub reaction: bool,
        /// Whether what a message for pages has with it shows that its writer is in the circle.
        pub member: bool,
    }
}

impl RoomSpace {
    /// Whether it is or was open to websites: some of what is said there is the circle's alone.
    pub fn is_shared(&self) -> bool {
        self.web != RoomWeb::Never
    }
    pub fn is_open(&self) -> bool {
        self.web == RoomWeb::Open
    }
}

impl RoomFacts {
    /// With its names in order, to be found in.
    pub fn sorted(mut self) -> Self {
        [&mut self.but, &mut self.removed, &mut self.admins, &mut self.moderators].into_iter().for_each(|it| it.sort());
        self
    }
    pub fn places(&self) -> Vec<Place> {
        let tag = |id: &str| Tag { id: id.into(), name: String::new(), hue: String::new() };
        self.circles.iter().map(|it| Place { tag: tag(&it.id), moderators: it.moderators.clone(), joined: 0 }).collect()
    }
    /// What this person's circle goes by in a blend.
    pub fn own_tag(&self) -> Option<Tag> {
        self.tag.as_ref().map(|it| Tag { id: it.id.clone(), name: it.name.clone(), hue: it.hue.clone() })
    }
}

impl From<RoomWho> for Hi {
    fn from(it: RoomWho) -> Self {
        let json = |it: Option<String>| it.as_deref().and_then(Json::read);
        Self {
            name: it.name,
            username: it.username.filter(|it| !it.is_empty()),
            in_call: it.in_call,
            music: if it.in_call { it.music } else { String::new() },
            camera: it.in_call && it.camera && !it.screen,
            screen: it.in_call && it.screen,
            status: it.status,
            picture: it.picture,
            game: json(it.game),
            worn: json(it.worn),
            ..Self::default()
        }
    }
}

/// What is asked, each with what goes on when the answer comes: in a later turn, and not at all where the room is gone.
impl At<'_> {
    /// Asks this device's person, by their own key or another they have, to sign these words. None where they don't, or it took too long.
    pub fn sign(&mut self, by: &str, words: Vec<u8>, then: impl FnOnce(&mut At, Option<Vec<u8>>) + Send + 'static) {
        let by = by.to_owned();
        self.after(move |core, room| {
            room_sign(core, room, &by, &words, move |core, said| {
                at(core, room, |at| then(at, said.filter(|it| it.len() == 64)));
            });
        });
    }
    pub fn send(&mut self, packet: String, key: RoomKey, to: Option<String>, way: RoomWay, then: impl FnOnce(&mut At, RoomSent) + Send + 'static) {
        self.after(move |core, room| {
            room_send(core, room, &packet, key, to.as_deref(), way, move |core, said| {
                at(core, room, |at| then(at, said.unwrap_or(RoomSent::Away)));
            });
        });
    }
    /// Goes into the room on the relay. `all`: to be handed everything it keeps, and not only what came since the last time.
    pub fn join(&mut self, all: bool, then: impl FnOnce(&mut At, Option<Vec<String>>) + Send + 'static) {
        self.after(move |core, room| {
            room_join(core, room, all, move |core, there| {
                at(core, room, |at| then(at, there));
            });
        });
    }
    pub fn leave(&mut self) {
        self.after(room_leave);
    }
    /// Asks which of these messages may stand, and goes on with those: with none, where the app doesn't say. `past`: they were
    /// written a while ago.
    pub fn judge(&mut self, messages: Vec<Message>, past: bool, then: impl FnOnce(&mut At, Vec<Message>) + Send + 'static) {
        self.room.judging += 1;
        self.room.arriving.iter_mut().for_each(Arriving::check);
        self.after(move |core, room| {
            room_admits(core, room, messages.iter().map(shown).collect(), past, move |core, may| {
                at(core, room, |at| {
                    at.room.judging -= 1;
                    at.room.arriving.iter_mut().for_each(|it| it.checked(at.now));
                    let may = may.filter(|it| it.len() == messages.len());
                    at.room.unjudged |= may.is_none();
                    then(at, messages.into_iter().zip(may.unwrap_or_default()).filter(|it| it.1).map(|it| it.0).collect());
                });
            });
        });
    }
    /// Hands on what another part of the app takes.
    pub fn pass(&mut self, from: &str, packet: String) {
        let from = from.to_owned();
        self.after(move |core, room| {
            if !crate::circles::sharing::heard(core, room, &from, &packet) {
                room_pass(core, room, &from, &packet);
            }
        });
    }
    pub fn done(&mut self, task: u32, went: bool) {
        self.after(move |core, room| room_done(core, room, task, went));
    }
}
