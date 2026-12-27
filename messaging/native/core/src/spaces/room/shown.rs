//! What a screen has of a room: records of it, and which of them are to be sent again.
use super::Room;
use crate::circles::Tag;
use crate::json::Json;
use crate::spaces::cards::{Button, Card};
use crate::spaces::file::File;
use crate::spaces::kept::{Book, Books, Shelves};
use crate::spaces::message::Message;
use crate::spaces::polls::{Poll, Vote};
use crate::spaces::said;
use crate::{names, wire};
use std::collections::{BTreeSet, HashMap};

names! {
    /// Why this device's person is not in the space any more.
    pub enum RoomOut { Banned, Removed }
}

wire! {
    /// A file of a message, and what it is found and opened by.
    pub struct RoomFile {
        /// Its name on the relay.
        pub id: String,
        pub name: String,
        pub size: i64,
        pub mime: String,
        /// The SHA-256 of what is in it, in hex; empty where nobody said.
        pub sha: String,
        pub key: Vec<u8>,
        /// What each chunk's nonce begins with, and how much a chunk holds.
        pub prefix: Vec<u8>,
        pub chunk: i64,
        pub folder: Option<String>,
        /// A small picture of it, and its sides in pixels, 0 where nobody said.
        pub thumb: Option<Vec<u8>>,
        pub width: i64,
        pub height: i64,
    }
    /// A name, which may be empty, and what goes by it.
    pub struct RoomFact {
        pub name: String,
        pub value: String,
    }
    pub struct RoomButton {
        pub label: String,
        pub link: Option<String>,
        pub id: Option<String>,
    }
    /// What an app put under a message's words.
    pub struct RoomCard {
        pub kind: String,
        pub title: String,
        pub words: String,
        pub link: Option<String>,
        pub color: Option<String>,
        pub facts: Vec<RoomFact>,
        pub buttons: Vec<RoomButton>,
        pub footer: String,
        /// The app's own data, in JSON.
        pub data: Option<String>,
    }
    /// An "@Name" in a message's words, by its place and length in UTF-16 units, and whom it means.
    pub struct RoomMention {
        pub start: i64,
        pub length: i64,
        pub id: String,
    }
    /// The message another one answers, as it was then.
    pub struct RoomReply {
        pub id: String,
        pub from: String,
        pub name: String,
        pub text: String,
    }
    /// What a plugin says in a chat, for it to draw as a card.
    pub struct RoomNote {
        pub plugin: String,
        pub kind: String,
        pub details: Vec<RoomFact>,
    }
    /// The circle someone writes from in a blend.
    pub struct RoomTag {
        pub id: String,
        pub name: String,
        pub hue: String,
    }
    pub struct RoomPoll {
        pub options: Vec<String>,
        pub multi: bool,
        pub shown: bool,
        /// How many people a gathering waits for, and until when.
        pub needed: Option<i64>,
        pub until: Option<i64>,
    }
    pub struct RoomMessage {
        pub id: String,
        pub from: String,
        /// Its writer's name, as they said it with the message.
        pub name: String,
        pub text: String,
        pub at: i64,
        pub edited: Option<i64>,
        /// The message in a line, for a list.
        pub summary: String,
        /// Whether its words may be changed at all.
        pub editable: bool,
        pub files: Vec<RoomFile>,
        pub sticker: Option<String>,
        pub voice: bool,
        /// How long a voice message is and how loud as it goes.
        pub shape: Option<String>,
        pub mentions: Vec<RoomMention>,
        pub poll: Option<RoomPoll>,
        pub note: Option<RoomNote>,
        pub reply: Option<RoomReply>,
        /// The message whose thread it is in.
        pub thread: Option<String>,
        pub circle: Option<RoomTag>,
        /// The receipt of a post that is paid for, in JSON.
        pub paid: Option<String>,
        pub cards: Vec<RoomCard>,
        /// Who wrote it for somebody else, with that person's word for it, in JSON.
        pub agent: Option<String>,
        /// In a space open to websites, whether it is the circle's alone, and whether its writer is known to be in it.
        pub inside: bool,
        pub member: bool,
        /// Whether it waits for a moderator, and whether this device's person is one who may let it through.
        pub held: bool,
        pub reviewable: bool,
        /// Whether it is this person's own and waits for a moderator on every other device.
        pub held_elsewhere: bool,
    }
    /// An emoji on a message, and who put it there.
    pub struct RoomReaction {
        pub emoji: String,
        pub mine: bool,
        pub who: Vec<String>,
    }
    /// What somebody chose in a poll, by the answers' places.
    pub struct RoomVote {
        /// The id it was given under, and what all votes of its person are counted under.
        pub voter: String,
        pub person: String,
        pub choices: Vec<i64>,
        pub at: i64,
    }
    pub struct RoomAnswer {
        /// Who chose it, the first to do so first.
        pub people: Vec<String>,
    }
    /// The votes of a poll, counted.
    pub struct RoomTally {
        /// By the answers' places.
        pub answers: Vec<RoomAnswer>,
        pub voters: u32,
        /// What this device's person chose.
        pub mine: Vec<i64>,
    }
    /// A tip somebody said they gave.
    pub struct RoomTip {
        pub id: String,
        pub by: String,
        pub amount: i64,
    }
    /// All that was said on a message.
    pub struct RoomSaid {
        pub message: String,
        pub reactions: Vec<RoomReaction>,
        pub votes: Vec<RoomVote>,
        pub tips: Vec<RoomTip>,
    }
    /// Someone the room knows of.
    pub struct RoomPerson {
        pub id: String,
        /// Whether they are there now, and whether they said who they are since they came.
        pub here: bool,
        pub heard: bool,
        /// Whether they are this device's own person, on another device or by an id from before.
        pub me: bool,
        /// What they last said of themselves; the username and what their profile wears are kept.
        pub name: String,
        pub username: Option<String>,
        pub in_call: bool,
        pub guest: bool,
        /// The song they play to the call.
        pub music: String,
        pub camera: bool,
        pub screen: bool,
        pub status: String,
        /// A mark of their picture.
        pub picture: String,
        /// What they play, and what their profile wears, in JSON.
        pub game: Option<String>,
        pub worn: Option<String>,
        pub circle: Option<RoomTag>,
        /// Whether they may speak in the call; whether they were muted for everyone; whether they are a stage's audience.
        pub speaks: bool,
        pub muted: bool,
        pub listens: bool,
        /// Whether this device's person may mute them for everyone, put them out of the space, and take away what they wrote.
        pub mutable: bool,
        pub removable: bool,
        pub deletable: bool,
    }
    /// What the space goes by: its roles, who has which, and its automod.
    pub struct RoomRoles {
        /// The roster in force, in JSON. It has no signature before somebody changed it.
        pub roster: String,
        /// What holds of everyone the room knows nothing of.
        pub stranger: RoomPerson,
        /// The automod's rules in force, in JSON.
        pub automod: String,
    }
    /// How the room is, and what this device's person may do there.
    pub struct RoomState {
        pub opened: bool,
        /// Whether this device is in the room on the relay now, and whether it is not and that is known.
        pub reached: bool,
        pub dropped: bool,
        /// Whether its messages are still coming in, with those that are here not shown yet.
        pub receiving: bool,
        /// Whether what is there can't be read or what is said can't go before a key comes.
        pub waiting: bool,
        pub out: Option<RoomOut>,
        /// What this device's person's votes are counted under.
        pub person: String,
        /// Whether they may write in the chat, write in threads and vote, and put emoji on messages.
        pub writes: bool,
        pub comments: bool,
        pub reacts: bool,
        /// Whether they are a moderator, whose words the automod leaves alone; whether they may look through what waits for
        /// one, and change the space.
        pub moderates: bool,
        pub reviews: bool,
        pub manages: bool,
        /// Whether only some speak there and the rest listen.
        pub stage: bool,
        pub about: Option<String>,
        /// The id of the message on top.
        pub pinned: Option<String>,
    }
    /// What changed in a room.
    pub struct RoomShows {
        /// This turn accepted a message sent here or heard directly, independently of the rows being drawn.
        pub activity: bool,
        /// Whether this is all there is, and not only what changed.
        pub whole: bool,
        pub state: Option<RoomState>,
        /// Where these changed, `people` are all that something is known of: whoever is not among them is a stranger now.
        pub roles: Option<RoomRoles>,
        pub people: Vec<RoomPerson>,
        /// By when they were written, the oldest first. One that is there already is in its place now.
        pub messages: Vec<RoomMessage>,
        /// Messages that are there no longer, by id, and what was said on them with them.
        pub gone: Vec<String>,
        pub said: Vec<RoomSaid>,
    }
}

/// What of a room is to be sent again at the end of a turn.
#[derive(Default)]
pub struct News {
    /// A local send or an admitted message, never the stored rows or a history page.
    pub activity: bool,
    /// All there is, for much of it is otherwise.
    pub whole: bool,
    /// What the space goes by, and with it what holds of everyone, or only what holds of these.
    pub everyone: bool,
    pub people: BTreeSet<String>,
    /// Messages that came, changed or went, and those that something was said on.
    pub messages: BTreeSet<String>,
    pub said: BTreeSet<String>,
    pub state: bool,
}

impl News {
    fn any(&self) -> bool {
        self.activity || self.whole || self.everyone || self.state || ![&self.people, &self.messages, &self.said].iter().all(|it| it.is_empty())
    }
}

impl Room {
    /// All there is, or what changed in this turn.
    pub fn news(&self, shelves: &Shelves, whole: bool) -> Option<RoomShows> {
        let news = &self.news;
        let whole = whole || news.whole;
        if !whole && !news.any() {
            return None;
        }
        let books = shelves.read(&self.space.room);
        let (mut messages, mut gone) = (Vec::new(), Vec::new());
        if whole {
            messages.extend(shelves.page(&self.space.room, None, usize::MAX).iter().rev().filter_map(super::read).map(|it| (it, false)));
            messages.extend(books.held().iter().filter_map(super::read).map(|it| (it, true)));
        }
        for id in news.messages.iter().filter(|_| !whole) {
            let here = shelves.message(&self.space.room, id).and_then(|it| super::read(&it)).map(|it| (it, false));
            match here.or_else(|| Some((super::read(&books.held_message(id)?)?, true))) {
                Some(it) => messages.push(it),
                None => gone.push(id.clone()),
            }
        }
        messages.sort_by(|(a, _), (b, _)| a.at.cmp(&b.at).then_with(|| crate::text::units::order(&a.id, &b.id)));
        // What is said on a message that is not here may be on none. It is told with the message, once that comes.
        let is_said_on = |id: &&String| [Book::Reactions, Book::Votes, Book::Tips].iter().any(|book| !books.lines(*book, id).is_empty());
        let mut said: BTreeSet<_> = messages.iter().filter(|it| !it.1).map(|it| &it.0.id).filter(is_said_on).collect();
        said.extend(news.said.iter().filter(|id| shelves.message(&self.space.room, id).is_some()));
        let everyone = whole || news.everyone;
        let people: Vec<String> = if everyone { self.known(books).into_iter().collect() } else { news.people.iter().cloned().collect() };
        Some(RoomShows {
            activity: self.news.activity,
            whole,
            state: (whole || news.state).then(|| self.shown.clone()).flatten(),
            roles: everyone.then(|| self.roles(books)),
            people: people.iter().map(|id| self.person(id, books)).collect(),
            messages: messages.iter().map(|(it, held)| self.message(it, *held, books)).collect(),
            gone,
            said: said.into_iter().map(|id| self.said_on(id, books)).collect(),
        })
    }

    /// Everyone something is known of.
    pub(super) fn known(&self, books: &Books) -> BTreeSet<String> {
        let roster = &self.roster;
        let named = roster.assigned.keys().chain(&roster.banned).chain(&roster.muted).chain(&self.mutes).chain(self.tags.keys());
        let named = named.chain(&self.told.admins).chain([&self.told.host]).filter(|id| !id.is_empty());
        let told = self.names.moved.keys().chain(self.names.moved.values()).filter(|id| self.is_one(id, &self.me)).chain([&self.me]);
        let kept = books.all(Book::Names).chain(books.all(Book::Worn)).map(str::to_owned);
        named.chain(told).chain(self.people.keys()).cloned().chain(kept).collect()
    }

    pub fn person(&self, id: &str, books: &Books) -> RoomPerson {
        let (someone, me) = (self.people.get(id), &self.me);
        let said = someone.and_then(|it| it.hi.clone());
        let (heard, hi) = (said.is_some(), said.unwrap_or_default());
        let tag = self.tags.get(id);
        RoomPerson {
            here: someone.is_some(),
            heard,
            me: self.is_one(id, me) || (self.hi.username.is_some() && books.name_of(id) == self.hi.username.as_deref()),
            name: self.shown_name(id, &hi.name),
            username: books.name_of(id).map(Into::into),
            in_call: hi.in_call,
            guest: hi.guest,
            music: hi.music,
            camera: hi.camera,
            screen: hi.screen,
            status: hi.status,
            picture: hi.picture,
            game: hi.game.map(|it| it.to_string()),
            worn: books.worn_by(id).map(Into::into),
            circle: tag.map(tag_shown),
            speaks: self.speaks(id),
            muted: self.is_muted(id),
            listens: self.listens(id),
            mutable: self.may_mute(me, id),
            removable: self.may_remove(me, id),
            deletable: self.may_delete_of(me, id, tag) || self.runs_for_pages(me, id),
            id: id.into(),
        }
    }

    fn roles(&self, books: &Books) -> RoomRoles {
        RoomRoles {
            roster: Json::Map(self.roster.write()).to_string(),
            stranger: self.person("", books),
            automod: self.automod.rules().write().to_string(),
        }
    }

    pub fn state(&self, books: &Books) -> RoomState {
        let words = |at: usize| self.notices[at].held.as_ref().map(|it| said(&it.words)).filter(|it| !it.is_empty());
        RoomState {
            opened: self.opened,
            reached: self.reached,
            dropped: self.dropped,
            receiving: self.receives(),
            waiting: !self.told.out_of_blend && (self.locked || self.missed),
            out: self.out,
            person: self.person_of(&self.me, books),
            writes: self.may_write(false),
            comments: self.may_write(true),
            reacts: self.may_react(),
            moderates: self.is_moderator(&self.me),
            reviews: self.reviews(books),
            manages: self.manages(),
            stage: self.is_stage(),
            about: words(0),
            pinned: words(1),
        }
    }

    fn said_on(&self, id: &str, books: &Books) -> RoomSaid {
        let vote =
            |it: crate::spaces::kept::Vote| RoomVote { person: self.person_of(&it.voter, books), voter: it.voter, choices: it.choices, at: it.at };
        let reactions = books.reactions(id, |it| self.is_one(it, &self.me)).into_iter();
        RoomSaid {
            message: id.into(),
            reactions: reactions.map(|it| RoomReaction { emoji: it.emoji, mine: it.mine, who: it.who }).collect(),
            votes: books.votes(id).into_iter().map(vote).collect(),
            tips: books.tips(id).into_iter().map(|it| RoomTip { id: it.id, by: it.by, amount: it.n }).collect(),
        }
    }

    /// What somebody's votes are counted under, whichever of their devices they vote on: their username, or else the id they
    /// go by now.
    fn person_of(&self, id: &str, books: &Books) -> String {
        let name = if id == self.me { self.hi.username.as_deref() } else { books.name_of(id) };
        name.filter(|it| !it.is_empty()).map_or_else(|| self.goes_by(id).into(), |it| format!("u:{}", it.to_lowercase()))
    }

    fn message(&self, it: &Message, held: bool, books: &Books) -> RoomMessage {
        let inside = self.space.is_shared() && books.is_marked(Book::Inside, &it.id);
        RoomMessage {
            member: !self.space.is_shared() || inside || it.from == self.me || books.is_marked(Book::Proved, &it.id),
            reviewable: held && self.lets_through(&self.me, it),
            held_elsewhere: self.held_elsewhere.contains(&it.id),
            held,
            inside,
            ..shown(it)
        }
    }
}

pub fn tally(poll: RoomPoll, votes: Vec<RoomVote>, me: &str, person: &str) -> RoomTally {
    let RoomPoll { options, multi, shown, .. } = poll;
    let people: HashMap<_, _> = votes.iter().map(|it| (&*it.voter, &*it.person)).chain([(me, person)]).collect();
    let person_of = |id: &str| people.get(id).copied().unwrap_or_default().into();
    let all: Vec<_> = votes.iter().map(|it| (it.voter.as_str(), Vote { choices: it.choices.clone(), at: it.at })).collect();
    let tally = Poll { options, multi, shown, gathering: None }.tally(all.iter().map(|(id, vote)| (*id, vote)), person_of, me);
    RoomTally {
        answers: tally.people.into_iter().map(|people| RoomAnswer { people }).collect(),
        voters: tally.voters as u32,
        mine: tally.mine.into_iter().map(|it| it as i64).collect(),
    }
}

fn tag_shown(it: &Tag) -> RoomTag {
    RoomTag { id: it.id.clone(), name: it.name.clone(), hue: it.hue.clone() }
}

fn facts(all: &[(String, String)]) -> Vec<RoomFact> {
    all.iter().map(|(name, value)| RoomFact { name: name.clone(), value: value.clone() }).collect()
}

/// A message as a screen has it, with nothing yet of what a room knows of it besides.
pub fn shown(it: &Message) -> RoomMessage {
    RoomMessage {
        id: it.id.clone(),
        from: it.from.clone(),
        name: it.name.clone(),
        text: it.text.clone(),
        at: it.at,
        edited: it.edited,
        summary: it.summary(),
        editable: it.editable(),
        files: it.files.iter().map(file_shown).collect(),
        sticker: it.sticker.clone(),
        voice: it.voice,
        shape: it.shape.clone(),
        mentions: it.mentions.iter().map(|it| RoomMention { start: it.start, length: it.length, id: it.id.clone() }).collect(),
        poll: it.poll.as_ref().map(|poll| {
            let (needed, until) = poll.gathering_at(it.at).unzip();
            RoomPoll { options: poll.options.clone(), multi: poll.multi, shown: poll.shown, needed, until }
        }),
        note: it.note.as_ref().map(|it| RoomNote { plugin: it.plugin.clone(), kind: it.kind.clone(), details: facts(&it.details) }),
        reply: it.reply.as_ref().map(|it| RoomReply { id: it.id.clone(), from: it.from.clone(), name: it.name.clone(), text: it.text.clone() }),
        thread: it.thread.clone(),
        circle: it.circle.as_ref().map(tag_shown),
        paid: it.paid.clone().map(|it| Json::Map(it).to_string()),
        cards: it.cards.iter().map(card_shown).collect(),
        agent: it.agent.as_ref().map(Json::to_string),
        inside: false,
        member: true,
        held: false,
        reviewable: false,
        held_elsewhere: false,
    }
}

impl RoomFile {
    pub fn read(it: &Json) -> Option<Self> {
        File::read(it).as_ref().map(file_shown)
    }
}

fn file_shown(it: &File) -> RoomFile {
    RoomFile {
        id: it.id.clone(),
        name: it.name.clone(),
        size: it.size,
        mime: it.mime.clone(),
        sha: it.sha.clone(),
        key: it.key.into(),
        prefix: it.prefix.into(),
        chunk: it.chunk,
        folder: it.folder.clone(),
        thumb: it.thumb.clone(),
        width: it.width,
        height: it.height,
    }
}

fn card_shown(it: &Card) -> RoomCard {
    let button = |it: &Button| RoomButton { label: it.label.clone(), link: it.link.clone(), id: it.id.clone() };
    RoomCard {
        kind: it.kind.clone(),
        title: it.title.clone(),
        words: it.words.clone(),
        link: it.link.clone(),
        color: it.color.clone(),
        facts: facts(&it.facts),
        buttons: it.buttons.iter().map(button).collect(),
        footer: it.footer.clone(),
        data: it.data.as_ref().map(Json::to_string),
    }
}
