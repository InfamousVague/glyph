//! Where what is kept of the linked accounts stands: over a database ([`super::database`]), or over memory, which is what a
//! browser has. Both are a few plain ways to put rows and to find them; what is right to keep is not decided here.
use super::chat::{Chat, Person};
use super::message::Message;
use crate::blocks::Block;
use crate::json::{Json, Map};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What is kept of one account.
pub trait Shelf: Send {
    /// Every chat, without its messages.
    fn chats(&self) -> BTreeMap<String, Chat>;
    /// A chat's messages, oldest first.
    fn messages(&self, chat: &str) -> Vec<Message>;
    fn people(&self) -> HashMap<String, Person>;
    fn note(&self, what: &str) -> Option<String>;
    /// The last place a message was given.
    fn last_place(&self) -> i64;
    /// Whether what is put here lasts by itself, as it does in the device's database.
    fn lasts(&self) -> bool {
        false
    }

    /// A stable mark for this database, shared by its accounts. A memory-only account has none.
    fn database_id(&self) -> Option<String> {
        None
    }

    /// Keeps a chat, in place of the one with its id.
    fn put(&mut self, id: &str, chat: &Chat);
    /// Lets go of a chat with its messages.
    fn remove(&mut self, id: &str);
    /// Keeps a message, in place of the one with its place.
    fn put_message(&mut self, chat: &str, message: &Message);
    fn drop_message(&mut self, chat: &str, place: i64);
    fn put_person(&mut self, id: &str, person: &Person);
    /// Keeps a text under a name of its own; none to let go of it.
    fn set_note(&mut self, what: &str, said: Option<&str>);
    /// Lets go of all there is of the account.
    fn forget(&mut self);
    /// What was done since the last time is kept, all of it or none.
    fn commit(&mut self) -> Vec<Block>;
    /// Only a persistent shelf can retire an import source.
    fn flushed(&self) -> bool {
        false
    }
}

/// That of an account whose network's own library keeps all there is.
pub struct Nowhere;

impl Shelf for Nowhere {
    fn chats(&self) -> BTreeMap<String, Chat> {
        BTreeMap::new()
    }
    fn messages(&self, _: &str) -> Vec<Message> {
        Vec::new()
    }
    fn people(&self) -> HashMap<String, Person> {
        HashMap::new()
    }
    fn note(&self, _: &str) -> Option<String> {
        None
    }
    fn last_place(&self) -> i64 {
        0
    }
    fn put(&mut self, _: &str, _: &Chat) {}
    fn remove(&mut self, _: &str) {}
    fn put_message(&mut self, _: &str, _: &Message) {}
    fn drop_message(&mut self, _: &str, _: i64) {}
    fn put_person(&mut self, _: &str, _: &Person) {}
    fn set_note(&mut self, _: &str, _: Option<&str>) {}
    fn forget(&mut self) {}
    fn commit(&mut self) -> Vec<Block> {
        Vec::new()
    }
}

/// An account in memory. Each turn's changes are handed over as blocks: one of its chats, one of the people, one of the
/// notes and one for each chat's messages.
#[derive(Default)]
pub struct Memory {
    /// What the names of its blocks begin with.
    name: String,
    chats: BTreeMap<String, (String, String)>,
    messages: BTreeMap<String, BTreeMap<i64, Row>>,
    people: BTreeMap<String, Person>,
    notes: BTreeMap<String, String>,
    changed: BTreeSet<String>,
}

/// A message as it is written: its id, when it was sent and what is said of it.
#[derive(Clone, Serialize, Deserialize)]
struct Row(String, i64, String);

const NAME: &str = "linked/";
const MESSAGES: &str = "messages/";

/// Whether a block is one of a network's.
pub fn is_of(block: &str, network: &str) -> bool {
    block.strip_prefix(NAME).and_then(|it| it.strip_prefix(network)).is_some_and(|it| it.starts_with('/'))
}

/// What is kept as JSON; nothing where it makes no sense.
pub fn read(body: &str) -> Map {
    match Json::read(body) {
        Some(Json::Map(it)) => it,
        _ => Map::default(),
    }
}

impl Memory {
    /// The account of a network, out of the blocks a browser kept. None where one of them makes no sense.
    pub fn from(network: &str, blocks: &[Block]) -> Option<Self> {
        let name = format!("{NAME}{network}/");
        let mut it = Self { name, ..Self::default() };
        for block in blocks {
            match block.name.strip_prefix(&it.name) {
                Some("chats") => it.chats = block.read()?,
                Some("people") => it.people = block.read()?,
                Some("notes") => it.notes = block.read()?,
                Some(part) => _ = it.messages.insert(part.strip_prefix(MESSAGES)?.into(), block.read()?),
                None => {}
            }
        }
        Some(it)
    }

    fn change(&mut self, part: impl Into<String>) -> &mut Self {
        self.changed.insert(part.into());
        self
    }
}

impl Shelf for Memory {
    fn chats(&self) -> BTreeMap<String, Chat> {
        self.chats.iter().map(|(id, (body, tail))| (id.clone(), Chat::kept(read(body), &read(tail)))).collect()
    }
    fn messages(&self, chat: &str) -> Vec<Message> {
        let rows = self.messages.get(chat).into_iter().flatten();
        let mut all: Vec<_> = rows.map(|(place, Row(id, at, body))| Message::kept(id.clone(), *at, *place, read(body))).collect();
        all.sort_by_key(|it| (it.at, it.place));
        all
    }
    fn people(&self) -> HashMap<String, Person> {
        self.people.iter().map(|(id, it)| (id.clone(), it.clone())).collect()
    }
    fn note(&self, what: &str) -> Option<String> {
        self.notes.get(what).cloned()
    }
    fn last_place(&self) -> i64 {
        self.messages.values().filter_map(|it| Some(*it.last_key_value()?.0)).max().unwrap_or(0)
    }

    fn put(&mut self, id: &str, chat: &Chat) {
        self.change("chats").chats.insert(id.into(), chat.written());
    }
    fn remove(&mut self, id: &str) {
        self.change("chats").chats.remove(id);
        self.change(format!("{MESSAGES}{id}")).messages.remove(id);
    }
    fn put_message(&mut self, chat: &str, it: &Message) {
        let rows = self.change(format!("{MESSAGES}{chat}")).messages.entry(chat.into()).or_default();
        rows.insert(it.place, Row(it.id.clone(), it.at, it.written()));
    }
    fn drop_message(&mut self, chat: &str, place: i64) {
        if let Some(rows) = self.change(format!("{MESSAGES}{chat}")).messages.get_mut(chat) {
            rows.remove(&place);
        }
    }
    fn put_person(&mut self, id: &str, person: &Person) {
        self.change("people").people.insert(id.into(), person.clone());
    }
    fn set_note(&mut self, what: &str, said: Option<&str>) {
        let notes = &mut self.change("notes").notes;
        match said {
            Some(said) => _ = notes.insert(what.into(), said.into()),
            None => _ = notes.remove(what),
        }
    }
    fn forget(&mut self) {
        let messages: Vec<_> = std::mem::take(&mut self.messages).into_keys().map(|id| format!("{MESSAGES}{id}")).collect();
        self.changed.extend(messages.into_iter().chain(["chats", "people", "notes"].map(Into::into)));
        self.chats.clear();
        self.people.clear();
        self.notes.clear();
    }

    fn commit(&mut self) -> Vec<Block> {
        let block = |part: String| {
            let name = format!("{}{part}", self.name);
            let written = |is_empty: bool, what: Block| if is_empty { Block { bytes: None, ..what } } else { what };
            match part.as_str() {
                "chats" => written(self.chats.is_empty(), Block::of(name, &self.chats)),
                "people" => written(self.people.is_empty(), Block::of(name, &self.people)),
                "notes" => written(self.notes.is_empty(), Block::of(name, &self.notes)),
                part => match self.messages.get(&part[MESSAGES.len()..]) {
                    Some(rows) if !rows.is_empty() => Block::of(name, rows),
                    _ => Block { name, bytes: None },
                },
            }
        };
        std::mem::take(&mut self.changed).into_iter().map(block).collect()
    }
}
