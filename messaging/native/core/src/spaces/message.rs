//! A message in a space's chat, as it is said there, kept, and handed on to whoever missed it. A field that doesn't hold is
//! left out and the message stands without it. An app that knows none of the later fields reads `x`, a line for what came
//! and the words under it.
use super::cards::{self, Card};
use super::file::File;
use super::polls::{self, Poll};
use super::seals::{self, Check};
use super::{bare_name, filled, is_word, put, start};
use crate::agents::Proof;
use crate::circles::Tag;
use crate::json::{Json, Map};
use crate::text::{is_gap, units};

/// The most bytes of JSON that go in one of the relay's packets, with room for what seals it.
pub const WIRE_MOST: usize = 52 * 1024;
pub(super) const FILES_MOST: usize = 10;
/// The most units of words: of a message of words, and of one with files or a sticker.
const WORDS_MOST: usize = 4000;
pub(super) const BESIDE_MOST: usize = 2000;
/// The most units of a quote.
pub(super) const QUOTE_MOST: usize = 140;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    pub id: String,
    /// Who wrote it, by the relay's word or by their seal.
    pub from: String,
    /// The name they wrote it under.
    pub name: String,
    pub text: String,
    /// In milliseconds, by the writer's clock.
    pub at: i64,
    pub files: Vec<File>,
    /// Its name; every app has the picture.
    pub sticker: Option<String>,
    /// Whether its one file is a voice message, and how long and how loud that is, as it travels: `12:0137…`.
    pub voice: bool,
    pub shape: Option<String>,
    pub mentions: Vec<Mention>,
    /// A poll, whose question is `text`.
    pub poll: Option<Poll>,
    pub note: Option<Note>,
    pub edited: Option<i64>,
    pub reply: Option<Reply>,
    /// The message whose thread it is in.
    pub thread: Option<String>,
    /// In a blend, the circle it was written from.
    pub circle: Option<Tag>,
    /// The receipt of one that had to be paid for, as it came.
    pub paid: Option<Map>,
    pub cards: Vec<Card>,
    /// Who an agent wrote it for, with their signature that it may, as it came. Not checked yet.
    pub agent: Option<Json>,
    /// Its writer's seal, as it came. Not checked yet, and neither are the next two.
    pub seal: Option<String>,
    /// Once edited: the hash of the words `seal` is over, and the seal on the newest words.
    pub sealed_words: Option<String>,
    pub edit_seal: Option<String>,
}

impl Message {
    /// From what `from` said, or is said to have; none for what is no message.
    pub fn read(j: &Json, from: &str) -> Option<Self> {
        let (id, plain, at) = (j.get_text("id")?, j.get_text("x")?, j.get("at")?.int()?);
        let files: Vec<_> = j.get("a").and_then(Json::list).unwrap_or_default().iter().take(FILES_MOST).filter_map(File::read).collect();
        let sticker = j.get_text("st").filter(|it| is_sticker(it));
        // A poll goes alone, and cards with words alone.
        let bare = files.is_empty() && sticker.is_none();
        let poll = j.get("pl").filter(|_| bare).and_then(|it| Poll::read(it, j.get("pw").is_some_and(Json::is_one)));
        let cards = j.get("em").filter(|_| bare && poll.is_none()).map_or_else(Vec::new, cards::read);
        let extras = !bare || poll.is_some() || !cards.is_empty();
        let raw = if extras { j.get_text("w").unwrap_or_default() } else { plain };
        let words = units::trim(&raw);
        if words.is_empty() && (!extras || poll.is_some()) {
            return None;
        }
        let most = match (&poll, extras && cards.is_empty()) {
            (Some(_), _) => polls::QUESTION_MOST,
            (None, true) => BESIDE_MOST,
            (None, false) => WORDS_MOST,
        };
        let kept = start(words, most);
        // Counted in the words as they came, and then in the words as they are kept.
        let lead = raw.find(words).map_or(0, |at| units::length(&raw[..at])) as i64;
        let mentions = Mention::read(j.get("mn"), &raw).into_iter().map(|it| Mention { start: it.start - lead, ..it }).collect();
        let voice = j.get("vo").is_some_and(Json::is_one) && files.len() == 1 && sticker.is_none();
        let seal = |key, most| j.get_text(key).filter(|it| (1..=most).contains(&units::length(it)));
        Some(Self {
            name: j.get_text("n").map_or_else(String::new, |it| bare_name(&it)),
            mentions: Mention::checked(mentions, &kept),
            shape: j.get_text("wf").filter(|_| voice).and_then(|it| super::wave::canonical(&it)),
            voice,
            note: j.get("pn").filter(|_| !extras).and_then(Note::read),
            edited: j.get("ed").and_then(Json::int),
            reply: j.get("rp").and_then(Reply::read),
            thread: j.get_text("th").filter(|it| (1..=64).contains(&units::length(it)) && *it != id),
            circle: j.get("cb").and_then(Tag::read),
            paid: j
                .get("pr")
                .and_then(Json::map)
                .filter(|it| it.0.len() <= 4)
                .map(|it| Map(it.0.iter().filter(|one| !one.1.is_null()).cloned().collect())),
            agent: j.get("ag").and_then(Proof::read).map(|it| it.to_json()),
            seal: seal("sl", 200),
            sealed_words: seal("sh", 64),
            edit_seal: seal("se", 200),
            files: if sticker.is_none() { files } else { Vec::new() },
            from: from.into(),
            text: kept,
            id,
            at,
            sticker,
            poll,
            cards,
        })
    }

    /// As it is said in the room. Who wrote it is not in it: the relay says who sent it.
    pub fn write(&self) -> Map {
        let mut out = Map::default();
        let json = |all: Vec<Json>| (!all.is_empty()).then_some(Json::List(all));
        out.set("id", &*self.id);
        out.set("x", self.fallback());
        out.set("at", self.at);
        out.set("n", &*self.name);
        put(&mut out, "w", self.has_extras().then_some(&*self.text));
        put(&mut out, "a", json(self.files.iter().map(File::write).collect()));
        put(&mut out, "st", self.sticker.as_deref());
        put(&mut out, "vo", self.voice.then_some(1));
        put(&mut out, "wf", self.shape.as_deref());
        put(&mut out, "mn", json(self.mentions.iter().map(Mention::write).collect()));
        put(&mut out, "pl", self.poll.as_ref().map(Poll::write));
        put(&mut out, "pw", self.poll.as_ref().and_then(|it| it.shown.then_some(1)));
        put(&mut out, "pn", self.note.as_ref().map(Note::write));
        put(&mut out, "ed", self.edited);
        put(&mut out, "rp", self.reply.as_ref().map(Reply::write));
        put(&mut out, "th", self.thread.as_deref());
        put(&mut out, "cb", self.circle.as_ref().map(Tag::write));
        put(&mut out, "pr", self.paid.clone());
        put(&mut out, "em", json(self.cards.iter().map(Card::write).collect()));
        put(&mut out, "ag", self.agent.clone());
        put(&mut out, "sl", self.seal.as_deref());
        put(&mut out, "sh", self.sealed_words.as_deref());
        put(&mut out, "se", self.edit_seal.as_deref());
        out
    }

    /// As it is kept, and handed over in a history: with who wrote it.
    pub fn stored(&self) -> Map {
        let mut out = self.write();
        out.set("f", &*self.from);
        out
    }
    pub fn read_stored(j: &Json) -> Option<Self> {
        Self::read(j, &j.get_text("f")?)
    }

    /// Whether there is something besides words.
    fn has_extras(&self) -> bool {
        !self.files.is_empty() || self.sticker.is_some() || self.poll.is_some() || !self.cards.is_empty()
    }

    /// What came besides words, in a line.
    fn what(&self) -> String {
        let names: Vec<_> = self.files.iter().map(|it| &*it.name).collect();
        match &names[..] {
            _ if self.sticker.is_some() => "Sticker".into(),
            _ if self.poll.is_some() => "📊 Poll".into(),
            _ if self.voice => "🎤 Voice message".into(),
            [] => self.cards.first().map_or_else(String::new, |it| it.head().into()),
            [first, second, _, _, ..] => format!("📎 {first}, {second} and {} more", names.len() - 2),
            _ => format!("📎 {}", names.join(", ")),
        }
    }

    fn fallback(&self) -> String {
        match (self.has_extras(), &self.cards[..], &*self.text) {
            (false, ..) => self.text.clone(),
            (_, [_, ..], _) => cards::fallback(&self.text, &self.cards),
            (_, _, "") => self.what(),
            _ => format!("{}\n{}", self.what(), self.text),
        }
    }

    /// The message in a line, for a list: its words, or what came. Not the emoji of a line that says a call is recorded,
    /// which a list draws as an icon.
    pub fn summary(&self) -> String {
        match (self.has_extras(), &*self.text) {
            (false, words) => recording_line(words).unwrap_or(words).into(),
            (true, "") => self.what(),
            (true, words) => format!("{} · {words}", self.what()),
        }
    }

    /// Whether its words may be changed at all.
    pub fn editable(&self) -> bool {
        self.poll.is_none() && self.sticker.is_none() && self.note.is_none() && !self.voice
    }

    /// Whether it can be handed on to someone who checks: sealed, and where it was edited its edit sealed too.
    pub fn can_be_handed_on(&self) -> bool {
        self.seal.is_some() && (self.edited.is_none() || (self.edit_seal.is_some() && self.sealed_words.is_some()))
    }

    /// Whether it is `had` with the seals that one lacks.
    pub fn is_seal_of(&self, had: &Self) -> bool {
        self.can_be_handed_on() && !had.can_be_handed_on() && self.unsealed() == had.unsealed()
    }

    /// The message with its words changed, and the edit's own seal where it came with one. `first` is the hash of the words
    /// the message was sealed with, where that is known from elsewhere.
    pub fn edit(&self, text: &str, mentions: Vec<Mention>, at: i64, seal: Option<String>, first: Option<String>) -> Self {
        let now = || seals::pack_hash(&seals::words_hash(&self.text, &self.mentions));
        let first = self.sealed_words.clone().or(first).or_else(|| self.edited.is_none().then(now));
        Self { text: text.into(), mentions, edited: Some(at), sealed_words: first.filter(|_| self.seal.is_some()), edit_seal: seal, ..self.clone() }
    }

    /// The message without its seals. One that is changed goes without them: they cover what it was, and whoever it was
    /// handed on to would take it for a forgery.
    pub fn unsealed(&self) -> Self {
        Self { seal: None, sealed_words: None, edit_seal: None, ..self.clone() }
    }

    /// The message as it is fit to show, under another name, with another quote or none, and with a plugin's card or none.
    pub fn fit(&self, name: &str, reply: Option<Reply>, note: Option<Note>) -> Self {
        Self { name: name.into(), reply, note, ..self.unsealed() }
    }

    /// What is to be checked before the seals on it hold: its writer's, and where it was edited its editor's, who is one
    /// person with its writer. `said` is the message as it came. Nothing for one that came unsigned, and none where a seal
    /// is there that can't be theirs.
    pub fn checks(&self, said: &Json, room: &str, same_person: impl Fn(&str, &str) -> bool) -> Option<Vec<Check>> {
        if said.get("sl").is_none_or(Json::is_null) {
            return Some(Vec::new());
        }
        let now = seals::words_hash(&self.text, &self.mentions);
        let first = if self.edited.is_some() { seals::unpack_hash(self.sealed_words.as_deref()?)? } else { now };
        let mut out = vec![seals::check(self.seal.as_deref()?, &self.from, seals::message_words(room, &self.from, said.map()?, &first))?];
        if let Some(at) = self.edited {
            let seal = self.edit_seal.as_deref()?;
            let editor = seals::signer(seal).filter(|it| same_person(it, &self.from))?;
            out.push(seals::check(seal, &editor, seals::edit_words(room, &editor, &self.id, at, &now))?);
        }
        Some(out)
    }

    /// Everything in it that a person reads, each on a line of its own: what the automod judges and what a moderator's
    /// approval of it covers. The SDK reads the same in this order.
    pub fn automod_text(&self) -> String {
        review(self.text.clone(), self.poll.iter().flat_map(|it| it.options.clone()), self.files.iter().map(|it| it.name.clone()), &self.cards)
    }

    /// The message with its files' small pictures let go of, the biggest first, until it goes in one packet. That is done
    /// before it is signed.
    pub fn fitted(mut self) -> Self {
        while Json::Map(self.write()).to_string().len() + r#""t":"msg","#.len() > WIRE_MOST {
            // Of two as big the first goes.
            let Some(file) = self.files.iter_mut().rev().filter(|it| it.thumb.is_some()).max_by_key(|it| it.thumb.as_ref().map(Vec::len)) else {
                break;
            };
            file.thumb = None;
        }
        self
    }
}

/// Messages as they go in a history, in lots that each go in one packet.
pub fn lots<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<Vec<Json>> {
    let mut lots: Vec<Vec<Json>> = Vec::new();
    let mut bytes = 0;
    for message in messages {
        let one = Json::Map(message.stored());
        let more = one.to_string().len() + 1;
        match lots.last_mut() {
            Some(lot) if bytes + more <= WIRE_MOST - 128 => {
                lot.push(one);
                bytes += more;
            }
            _ => {
                lots.push(vec![one]);
                bytes = more;
            }
        }
    }
    lots
}

/// A "@Name" in a message's words, and who it means.
#[derive(Clone, Debug, PartialEq)]
pub struct Mention {
    /// Where it begins in the words, and how long it is, in units.
    pub start: i64,
    pub length: i64,
    pub id: String,
}

impl Mention {
    /// The most a message has, and the most units of one.
    const MOST: usize = 30;
    const LONGEST: i64 = 81;

    /// From a message's `mn`, as far as they can be believed of `text`.
    pub fn read(all: Option<&Json>, text: &str) -> Vec<Self> {
        let one = |j: &Json| match j.list()? {
            [start, length, id] => Some(Self { start: start.int()?, length: length.int()?, id: id.str()?.into() }),
            _ => None,
        };
        let all = all.and_then(Json::list).unwrap_or_default().iter().take(4 * Self::MOST);
        Self::checked(all.filter_map(one).collect(), text)
    }

    /// Those that can be believed of `text`, in order and none over another: each begins at an "@" and lies inside the
    /// words, on one line. One that names somebody the words don't show would call them without anyone seeing it.
    pub fn checked(all: Vec<Self>, text: &str) -> Vec<Self> {
        Self::believed(all, text, false)
    }

    /// A workspace may also link a channel by name. It never counts as a person in a space.
    pub(crate) fn believed(mut all: Vec<Self>, text: &str, channels: bool) -> Vec<Self> {
        if all.is_empty() {
            return all;
        }
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut from = 0;
        all.sort_by_key(|it| (it.start, it.length));
        all.retain(|it| {
            let good = it.start >= from && it.is_in(&text, channels);
            from = if good { it.start + it.length } else { from };
            good
        });
        all.truncate(Self::MOST);
        all
    }

    fn is_in(&self, text: &[u16], channels: bool) -> bool {
        let id = is_word(&self.id, 64, |c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c));
        let place = usize::try_from(self.start).ok().zip((2..=Self::LONGEST).contains(&self.length).then_some(self.length as usize));
        let Some(words) = place.and_then(|(start, length)| text.get(start..)?.get(..length)).filter(|_| id) else { return false };
        // One that ends in the middle of a letter ends nowhere.
        let after = text.get(self.start as usize + words.len());
        let halved = after.is_some_and(|it| (0xdc00..0xe000).contains(it)) && (0xd800..0xdc00).contains(&words[words.len() - 1]);
        let words = String::from_utf16_lossy(words);
        let channel = channels && words.starts_with('#') && self.id.strip_prefix("n:channel:").is_some_and(|id| !id.is_empty());
        (words.starts_with('@') || channel) && !halved && !words.contains('\n') && units::trim(&words) == words
    }

    pub fn write(&self) -> Json {
        crate::json!([self.start, self.length, &*self.id])
    }
}

/// The message another one answers, as it was then, so that the quote shows where the message itself is gone.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub id: String,
    pub from: String,
    pub name: String,
    pub text: String,
}

pub(super) fn review<'a>(
    text: String,
    options: impl IntoIterator<Item = String>,
    files: impl IntoIterator<Item = String>,
    cards: impl IntoIterator<Item = &'a Card>,
) -> String {
    let mut all = vec![text];
    all.extend(options);
    all.extend(files);
    for card in cards {
        all.extend([card.head().into(), card.words.clone(), card.footer.clone()]);
        all.extend(card.facts.iter().map(|(name, value)| if name.is_empty() { value.clone() } else { format!("{name} {value}") }));
        all.extend(card.buttons.iter().map(|it| it.label.clone()));
    }
    all.retain(|it| !it.is_empty());
    all.join("\n")
}

impl Reply {
    pub fn to(message: &Message) -> Self {
        Self { id: message.id.clone(), from: message.from.clone(), name: message.name.clone(), text: quote_summary(&message.summary()) }
    }

    fn read(j: &Json) -> Option<Self> {
        Some(Self {
            text: quote(&j.get_text("x")?),
            id: j.get_text("id").filter(|it| (1..=64).contains(&units::length(it)))?,
            from: j.get_text("f").unwrap_or_default(),
            name: j.get_text("n").map_or_else(String::new, |it| bare_name(&it)),
        })
    }

    fn write(&self) -> Json {
        crate::json!({"id": &*self.id, "f": &*self.from, "n": &*self.name, "x": &*self.text})
    }
}

pub(super) fn quote_summary(summary: &str) -> String {
    quote(&summary.split(is_gap).filter(|it| !it.is_empty()).collect::<Vec<_>>().join(" "))
}

fn quote(text: &str) -> String {
    let text = units::trim(text);
    if units::length(text) > QUOTE_MOST { start(text, QUOTE_MOST - 1) + "…" } else { text.into() }
}

/// What a plugin says in a chat, for it to draw as a card over the same in words.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub plugin: String,
    pub kind: String,
    pub details: Vec<(String, String)>,
}

impl Note {
    fn read(j: &Json) -> Option<Self> {
        let word = |key| j.get_text(key).filter(|it| is_word(it, 32, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_'));
        let detail = |(key, value): &(String, Json)| Some((key.clone(), start(&value.text()?, 200)));
        let details = j.get("d").into_iter().flat_map(Json::members).filter(|(key, _)| is_word(key, 32, |c| c.is_ascii_alphanumeric() || c == b'_'));
        Some(Self { plugin: word("p")?, kind: word("k")?, details: details.filter_map(detail).take(8).collect() })
    }

    fn write(&self) -> Json {
        let mut out = Map(vec![("p".into(), (&*self.plugin).into()), ("k".into(), (&*self.kind).into())]);
        let details = self.details.iter().map(|(key, value)| (key.clone(), (&**value).into())).collect();
        put(&mut out, "d", filled(&self.details).map(|_| Map(details)));
        out.into()
    }
}

/// The words of the line a call's recorder says, "🔴 Maya started recording this call.", without its emoji.
pub fn recording_line(text: &str) -> Option<&str> {
    let words = text.strip_prefix('🔴').or_else(|| text.strip_prefix('⏹'))?;
    let words = words.strip_prefix('\u{fe0f}').unwrap_or(words);
    let ends = |rest: &str| !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
    let says = |words: &&str| [" started recording", " stopped recording"].iter().any(|it| words.split(it).skip(1).any(ends));
    words.strip_prefix(' ').filter(says).or(Some(words).filter(says))
}

pub(super) fn is_sticker(name: &str) -> bool {
    let is_pack = |it: &str| is_word(it, 24, |c| c.is_ascii_lowercase());
    let is_place = |it: &str| is_word(it, 24, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_');
    name.split_once('-').is_some_and(|(pack, place)| is_pack(pack) && is_place(place))
}
