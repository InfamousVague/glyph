//! What the widgets on a phone's home screen are given: a few words of each chat, and for each row a name of what it opens
//! that says nothing of it. The launcher keeps this, and draws it with the app closed: there is no key, no link and no
//! file in it, and no more than a widget has room for.
use super::day::{Card, Line, Of};
use super::front;
use super::layout::{Layout, Options};
use super::shown::{self, Filter, Item};
use crate::crypto::sha256;
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::text::recap::tidy;
use crate::text::units;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The most rows of each kind. All of them as long as they come are half of what Android takes.
const CHATS: usize = 12;
const PEOPLE: usize = 5;
const BRIEF: usize = 3;
const REPLIES: usize = 12;
const MENTIONS: usize = 8;
const DRAFTS: usize = 10;
const SPACES: usize = 64;
const MAPS: usize = 48;
const FOLLOW_UPS: usize = 8;
const PLANS: usize = 6;
const CHANGES: usize = 12;
const NETWORKS: usize = 24;
const TEXTS: usize = 1_000;
/// How long a row's words are, a chat's name, a person's beside words, and a space's last words.
const WORDS: usize = 160;
const NAME: usize = 64;
const WHO: usize = 32;
const LAST: usize = 88;
/// How much of a chat is drawn as bars, and of a call.
const BARS: usize = 32;
const PARTS: i64 = 40;

/// A message that is written and not sent.
pub struct Draft {
    /// The card of its chat, and the space where it is one of a circle's.
    pub source: String,
    pub space: Option<String>,
    pub text: String,
    /// The chat's key and its own, for one that came from another device. None for the chat's own on this one.
    pub copy: Option<(String, String)>,
}

/// A room to talk in, and who is there.
pub struct Room {
    pub id: String,
    pub name: String,
    pub people: Vec<String>,
}

/// A space, by its room.
pub struct Space {
    pub room: String,
    pub name: String,
    pub unread: usize,
    /// Its card, or the one of its circle, and where it is.
    pub source: String,
    pub place: String,
}

/// A message to be sent later.
pub struct Later {
    pub id: String,
    pub who: String,
    pub text: String,
    pub at: i64,
}

/// What became of a topic that the person follows: the message that said it before and the one that says it now, each by its
/// chat and its id.
pub struct Changed {
    pub topic: String,
    pub version: String,
    pub before: (String, String),
    pub after: (String, String),
}

/// A recorded call that was written down: its lines, each with when it begins and ends in it.
pub struct Call {
    pub id: String,
    pub name: String,
    pub at: i64,
    pub seconds: i64,
    /// The first place the person marked, in milliseconds.
    pub mark: Option<i64>,
    pub lines: Vec<(i64, i64, String, String)>,
}

/// All that a widget may show. What is put away, muted, blocked or left is in none of it.
pub struct Around<'a> {
    /// The account and device, so that no name of a row is the same on another.
    pub owner: Option<&'a str>,
    pub now: i64,
    /// How far local time is ahead of the world's at a time.
    pub here: &'a dyn Fn(i64) -> i64,
    pub layout: Option<&'a Layout>,
    /// The day, in its order.
    pub day: &'a [Card],
    /// The chats without anything in the day.
    pub quiet: &'a [Card],
    /// The sentences there are, by the card's key.
    pub said: HashMap<String, String>,
    pub drafts: Vec<Draft>,
    pub rooms: Vec<Room>,
    pub spaces: Vec<Space>,
    pub later: Vec<Later>,
    /// What to be reminded of: the chat, the message, and when.
    pub follow_ups: Vec<(String, String, i64)>,
    pub changed: Vec<Changed>,
    pub calls: Vec<Call>,
    /// The id and name of each network that is on.
    pub networks: Vec<(String, String)>,
    /// What a message that is to be sent is called where it is to nobody by name, and one that is no longer in the day.
    pub words: (&'a str, &'a str),
}

/// The words of the widgets, and what each row opens, by its name.
#[derive(Default)]
pub struct Sheet {
    pub is: Map,
    pub opens: BTreeMap<String, Json>,
}

impl Sheet {
    /// As the launcher takes it.
    pub fn written(&self, now: i64) -> String {
        let mut it = self.is.clone();
        it.set("generatedAt", now);
        Json::Map(it).to_string()
    }
}

pub fn sheet(around: &Around, kinds: &BTreeSet<String>) -> Sheet {
    let mut all: Vec<&Card> = around.day.iter().chain(around.quiet).collect();
    all.sort_by_key(|it| Reverse(it.last));
    let mut it = Making { around, sheet: Sheet::default(), all };
    for kind in kinds {
        let rows = match kind.as_str() {
            "unread" => it.unread(),
            "chats" => it.chats(),
            "people" => it.people(),
            "brief" => it.brief(),
            "replies" => it.replies(),
            "mentions" => it.mentions(),
            "drafts" => it.drafts(),
            "lounge" => it.lounge(),
            "space" => it.spaces(),
            "map" => it.maps(),
            "followups" => it.follow_ups(),
            "next" => it.next(),
            "networks" => it.networks(),
            "changes" => it.changes(),
            "rewind" => it.rewind(),
            _ => continue,
        };
        it.sheet.is.set(kind, rows);
    }
    if kinds.contains("unread") {
        let rows = it.texts();
        it.sheet.is.set("localUnread", rows);
    }
    it.sheet
}

/// The first signs of a text, on one line. Those that are drawn as nothing take the most room to write.
fn short(text: &str, most: usize) -> String {
    let signs = units::trim(text).chars().map(|c| if c.is_control() { ' ' } else { c });
    tidy(&signs.take(most).collect::<String>())
}

fn row(name: &str, text: &str, tap: String, network: &str, at: Option<i64>, count: usize) -> Map {
    let mut it = Map::default();
    it.set("name", short(name, NAME));
    it.set("text", short(text, WORDS));
    it.set("tap", tap);
    if !network.is_empty() {
        it.set("network", short(network, 48));
    }
    if let Some(at) = at {
        it.set("at", at);
    }
    if count > 0 {
        it.set("count", count as i64);
    }
    it
}

struct Making<'a> {
    around: &'a Around<'a>,
    sheet: Sheet,
    /// All chats, the newest first.
    all: Vec<&'a Card>,
}

impl<'a> Making<'a> {
    /// The name of what a row opens.
    fn tap(&mut self, what: Json) -> String {
        let owner = self.around.owner.map_or(Json::Null, Json::from);
        let name = hex(&sha256(json!([owner, what.clone()]).to_string().as_bytes()));
        self.sheet.opens.insert(name.clone(), what);
        name
    }

    fn options(&self, part: &str) -> Options {
        self.around.layout.map(|it| it.options(part)).unwrap_or_default()
    }

    /// The chats that a part of the page shows.
    fn among(&self, part: &str) -> Vec<&'a Card> {
        let options = self.options(part);
        let filter = Filter::new(&options, self.around.now);
        self.all.iter().copied().filter(|it| filter.takes(it)).collect()
    }

    fn messages(&self, part: &str) -> Vec<Item<'a>> {
        Filter::new(&self.options(part), self.around.now).of(self.around.day)
    }

    fn chat_with(&mut self, card: &Card, text: &str, tap: String, at: i64) -> Map {
        let chat = &card.chat;
        let mut it = row(&card.name(), text, tap, &chat.network, Some(at), card.unread);
        // Only a contact's own picture: the launcher reads what is named here with the app's rights.
        if let Some(photo) = chat.photo.as_deref().filter(|it| it.starts_with("content://com.android.contacts/")) {
            it.set("photo", short(photo, 256));
        }
        if let Some(thread) = thread(card) {
            it.set("thread", thread);
        }
        it.set("kind", kind(chat.of));
        it
    }

    fn chat(&mut self, card: &Card, text: Option<&str>) -> Map {
        let tap = self.tap(json!(["chat", card.chat.source.as_str()]));
        let last = card.lines.last().or(card.chat.row.as_ref()).map_or("", |it| &it.text);
        self.chat_with(card, text.unwrap_or(last), tap, card.last)
    }

    fn message(&mut self, it: Item, at: i64) -> Map {
        let tap = self.tap(json!(["event", it.source(), it.line.id.as_deref().map_or(Json::Null, Json::from), it.line.at]));
        let mut row = self.chat_with(it.card, &it.line.text, tap, at);
        row.set("name", short(&it.title(), NAME));
        row.set("who", short(&it.line.who, 40));
        row
    }

    fn unread(&mut self) -> Vec<Json> {
        let missed: Vec<_> = self.among("unread").into_iter().filter(|it| it.missed()).collect();
        let of = [Of::Dm, Of::Chat, Of::Circle].map(|of| {
            let tap = self.tap(json!(["unread", kind(of)]));
            row(kind(of), "", tap, "", None, missed.iter().filter(|it| it.chat.of == of).count()).into()
        });
        of.into()
    }

    /// The conversations of texts, which Android tells for itself when they are read.
    fn texts(&mut self) -> Vec<Json> {
        let one = |it: &Card| Some(json!({ "thread": thread(it)?, "name": kind(it.chat.of), "count": i64::from(it.missed()) }));
        self.among("unread").into_iter().filter_map(one).take(TEXTS).collect()
    }

    fn chats(&mut self) -> Vec<Json> {
        let cards = self.among("recent");
        cards.into_iter().filter(|it| it.last > 0).take(CHATS).map(|it| self.chat(it, None).into()).collect()
    }

    /// Those that were picked for the page, or else those that are pinned.
    fn people(&mut self) -> Vec<Json> {
        let picked = !self.options("favorites").sources.is_empty();
        let cards = self.among("favorites");
        cards.into_iter().filter(|it| picked || it.chat.pinned).take(PEOPLE).map(|it| self.chat(it, None).into()).collect()
    }

    fn brief(&mut self) -> Vec<Json> {
        let options = self.options("brief");
        let filter = Filter::new(&options, self.around.now);
        let missed = self.around.day.iter().filter(|it| filter.takes(it) && it.missed()).take(BRIEF);
        let one = |card: &Card| {
            let mut it = self.chat(card, self.around.said.get(&card.key()).map(String::as_str));
            it.set("count", card.count as i64);
            it.into()
        };
        missed.map(one).collect()
    }

    fn replies(&mut self) -> Vec<Json> {
        let waits = shown::unanswered(&self.messages("needsReply"));
        waits.into_iter().take(REPLIES).map(|it| self.message(it, it.line.at).into()).collect()
    }

    /// The mentions, and how many messages came after each.
    fn mentions(&mut self) -> Vec<Json> {
        let messages = self.messages("buriedMentions");
        let one = |it: shown::Mention| {
            let mention = it.chat[it.after];
            let mut row = self.message(mention, mention.line.at);
            row.set("depth", it.after as i64);
            row.into()
        };
        shown::mentions(&messages).into_iter().take(MENTIONS).map(one).collect()
    }

    fn drafts(&mut self) -> Vec<Json> {
        let mut rows = Vec::new();
        for card in self.among("drafts") {
            let mut own = None;
            for draft in self.around.drafts.iter().filter(|it| it.source == card.chat.source && !units::trim(&it.text).is_empty()) {
                let mut it = match &draft.copy {
                    None => {
                        own = Some(&draft.text);
                        self.chat(card, Some(&draft.text))
                    }
                    Some(_) if own == Some(&draft.text) => continue,
                    Some((chat, id)) => {
                        let tap = self.tap(json!(["draft", chat.as_str(), id.as_str()]));
                        self.chat_with(card, &draft.text, tap, card.last)
                    }
                };
                if let Some(space) = &draft.space {
                    it.set("name", short(space, NAME));
                }
                rows.push(it.into());
            }
        }
        rows.truncate(DRAFTS);
        rows
    }

    fn lounge(&mut self) -> Vec<Json> {
        let mut rooms: Vec<&Room> = self.around.rooms.iter().collect();
        rooms.sort_by_key(|it| Reverse(it.people.len()));
        let one = |it: &Room| {
            let tap = self.tap(json!(["voice", it.id.as_str()]));
            let mut row = row(&it.name, "", tap, "", None, it.people.len());
            row.set("members", it.people.iter().take(3).map(|who| short(who, WHO).into()).collect::<Vec<Json>>());
            row.into()
        };
        rooms.into_iter().take(SPACES).map(one).collect()
    }

    /// A space with the last that was said in it.
    fn space(&mut self, space: &Space) -> Option<(Map, Vec<&'a Line>, &'a Card)> {
        let card = self.all.iter().copied().find(|it| it.chat.source == space.source)?;
        let lines: Vec<&Line> = card.lines.iter().filter(|it| it.space.as_ref().is_none_or(|(room, _)| *room == space.room)).collect();
        let tap = self.tap(json!(["space", space.room.as_str()]));
        let mut it = row(&space.name, &space.place, tap, "", lines.last().map(|it| it.at), space.unread);
        let last = |it: &&Line| json!({ "name": short(&it.who, WHO), "text": short(&it.text, LAST) });
        it.set("lines", lines.iter().rev().take(2).map(last).collect::<Vec<Json>>());
        Some((it, lines, card))
    }

    fn spaces(&mut self) -> Vec<Json> {
        let mut rows: Vec<Map> = self.around.spaces.iter().filter_map(|it| Some(self.space(it)?.0)).collect();
        rows.sort_by_key(|it| Reverse(it.get("at").and_then(Json::int)));
        rows.into_iter().take(SPACES).map(Json::from).collect()
    }

    /// A chat drawn small: how long each of its last messages is, and which of its people wrote it.
    fn maps(&mut self) -> Vec<Json> {
        let mut rows: Vec<Json> = Vec::new();
        for card in self.all.clone() {
            let said = self.around.said.get(&card.key()).map(String::as_str);
            if !["space:", "circle:"].iter().any(|own| card.chat.source.starts_with(own)) {
                if !card.lines.is_empty() {
                    rows.push(plot(self.chat(card, None), &card.lines.iter().collect::<Vec<_>>(), said).into());
                }
                continue;
            }
            for space in self.around.spaces.iter().filter(|it| it.source == card.chat.source) {
                if let Some((it, lines, _)) = self.space(space).filter(|(_, lines, _)| !lines.is_empty()) {
                    // A circle's sentence is of all its spaces.
                    rows.push(plot(it, &lines, said.filter(|_| card.chat.of != Of::Circle)).into());
                }
            }
            if rows.len() >= MAPS {
                break;
            }
        }
        rows.truncate(MAPS);
        rows
    }

    /// The messages to be reminded of. One that has left the day is only named: what it said may be deleted by now.
    fn follow_ups(&mut self) -> Vec<Json> {
        let around = self.around;
        let messages = self.messages("followUps");
        let mut wanted: Vec<_> = around.follow_ups.iter().collect();
        wanted.sort_by_key(|(.., at)| *at);
        let options = self.options("followUps");
        let filter = Filter::new(&options, around.now);
        let open = |source: &str| around.day.iter().chain(around.quiet).find(|it| it.chat.source == source && filter.takes(it));
        let one = |(chat, id, at): &(String, String, i64)| {
            if let Some(it) = messages.iter().find(|it| it.line.id.as_deref() == Some(id) && it.source() == *chat) {
                return Some(self.message(*it, *at).into());
            }
            let space = around.spaces.iter().find(|it| chat.strip_prefix("space:") == Some(&it.room));
            let card = open(space.map_or(chat, |it| &it.source)).filter(|_| options.hours == 0)?;
            let line = Line { id: Some(id.clone()), at: *at, text: around.words.1.into(), ..Line::default() };
            let line = Line { space: space.map(|it| (it.room.clone(), it.name.clone())), ..line };
            Some(self.message(Item { card, line: &line }, *at).into())
        };
        wanted.into_iter().filter_map(one).take(FOLLOW_UPS).collect()
    }

    /// What is planned: the hours that messages name, and the messages to be sent.
    fn next(&mut self) -> Vec<Json> {
        let around = self.around;
        let mut seen = HashSet::new();
        let mut plans = Vec::new();
        for it in self.messages("upcoming") {
            let Some(at) = front::plan(&it.line.text, it.line.at, around.here) else { continue };
            if at > around.now && seen.insert((it.source(), at)) {
                plans.push((at, self.message(it, at)));
            }
        }
        for it in around.later.iter().filter(|it| it.at > around.now) {
            let tap = self.tap(json!(["schedule", it.id.as_str()]));
            let who = if it.who.is_empty() { around.words.0 } else { &it.who };
            plans.push((it.at, row(who, &it.text, tap, "", Some(it.at), 0)));
        }
        plans.sort_by_key(|(at, _)| *at);
        plans.into_iter().take(PLANS).map(|(_, it)| it.into()).collect()
    }

    fn networks(&mut self) -> Vec<Json> {
        let around = self.around;
        let missed: Vec<_> = self.all.iter().copied().filter(|it| it.missed()).collect();
        let one = |(id, name): &(String, String)| {
            let tap = self.tap(json!(["network", id.as_str()]));
            row(name, "", tap, id, None, missed.iter().filter(|it| it.chat.network == *id).count()).into()
        };
        around.networks.iter().take(NETWORKS).map(one).collect()
    }

    /// Only where both messages can still be read.
    fn changes(&mut self) -> Vec<Json> {
        let around = self.around;
        let messages = self.messages("planChanges");
        let find = |(chat, id): &(String, String)| messages.iter().find(|it| it.line.id.as_ref() == Some(id) && it.source() == *chat);
        let one = |it: &Changed| {
            let (before, after) = (find(&it.before)?.line, find(&it.after)?.line);
            let tap = self.tap(json!(["change", it.version.as_str()]));
            let mut row = row(&it.topic, &after.text, tap, "", Some(after.at), 0);
            row.set("before", short(&before.text, WORDS));
            row.set("who", short(&after.who, WHO));
            Some(row.into())
        };
        around.changed.iter().filter_map(one).take(CHANGES).collect()
    }

    /// The last call that was written down, at the place the person marked in it, or else its end.
    fn rewind(&mut self) -> Vec<Json> {
        let calls = self.around.calls.iter().filter(|it| !it.lines.is_empty());
        let Some(call) = calls.max_by_key(|it| it.at) else { return Vec::new() };
        // Where nobody speaks at that place, it is not said to be whoever spoke before.
        let marked = call.mark.and_then(|at| call.lines.iter().find(|(begins, ends, ..)| (*begins..*ends).contains(&at)));
        let Some((begins, _, who, text)) = marked.or(call.lines.last()) else { return Vec::new() };
        let tap = self.tap(json!(["call", call.id.as_str(), *begins]));
        let mut row = row(&call.name, text, tap, "", Some(call.at), 0);
        // A part is a fortieth of the call, and its milliseconds are 25 for each of the call's seconds.
        let part = call.seconds.max(0).saturating_mul(1000 / PARTS);
        let level = |i: i64| {
            let (from, to) = (part.saturating_mul(i), part.saturating_mul(i + 1));
            Json::from(call.lines.iter().filter(|(begins, ends, ..)| *ends > from && *begins < to).count() as i64)
        };
        row.set("who", short(who, WHO));
        row.set("offset", begins / 1000);
        row.set("seconds", call.seconds);
        row.set("levels", (0..PARTS).map(level).collect::<Vec<_>>());
        vec![row.into()]
    }
}

fn kind(of: Of) -> &'static str {
    match of {
        Of::Dm => "dm",
        Of::Chat => "chat",
        Of::Circle => "circle",
    }
}

/// The number of a conversation of texts.
fn thread(card: &Card) -> Option<i64> {
    card.chat.source.strip_prefix("text:")?.parse().ok()
}

fn plot(mut row: Map, lines: &[&Line], said: Option<&str>) -> Map {
    let last = &lines[lines.len().saturating_sub(BARS)..];
    let mut people: Vec<&str> = Vec::new();
    let mut bars: Vec<Json> = Vec::new();
    for it in last {
        // The person's own are nought. The others take turns in three colours.
        let who = people.iter().position(|who| *who == it.who).unwrap_or(people.len());
        if !it.mine && who == people.len() {
            people.push(&it.who);
        }
        let colour = if it.mine { 0 } else { 1 + who as i64 % 3 };
        bars.push(vec![units::length(&it.text).clamp(1, WORDS) as i64, colour].into());
    }
    row.set("bars", bars);
    row.set("from", last.first().map_or(0, |it| it.at));
    row.set("summary", short(said.unwrap_or(last.last().map_or("", |it| &it.text)), WORDS));
    row
}
