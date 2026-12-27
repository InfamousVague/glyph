//! Where what messages are found by stands: over a database ([`super::database`]), or over memory, where it is made again
//! each time the app starts.
use std::collections::{BTreeMap, HashMap};
use std::ops::Bound::{Excluded, Unbounded};

/// What has the messages of a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    /// Conversations with friends, and the rooms of spaces. What they are found by is kept as they are.
    Friends = 1,
    Rooms = 2,
    /// What the app hands over for as long as someone searches: the last messages of all other chats, and files.
    Handed = 3,
    /// All messages of the chats of those that had to be read whole.
    Threads = 4,
}

impl Source {
    /// Whether the core has the messages itself.
    pub fn is_own(self) -> bool {
        matches!(self, Self::Friends | Self::Rooms)
    }
}

/// A chat whose messages can be found.
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    pub id: i64,
    /// What has its messages, and what it is called there.
    pub source: Source,
    pub name: String,
    pub about: About,
    /// Where its source goes on to read those from before, from the beginning where that is empty. None once all were read.
    pub next: Option<String>,
    /// What it is told to be for now. Until that is said nothing in it is found.
    pub here: Option<Here>,
}

/// What a chat is found by, and what a search is narrowed to it by.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub title: String,
    /// What a filter has for it.
    pub place: String,
    pub network: String,
    /// Which account there, where the network has any.
    pub account: Option<String>,
    /// The part of the chat list that it is in, where a search can be narrowed to that.
    pub tag: Option<String>,
    /// When the last message that was read was written.
    pub read_to: i64,
    /// Whether its messages are told apart by what they say, for want of keys that every source of them has.
    pub by_words: bool,
}

/// What a chat is besides, while the app shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Here {
    /// What the app calls the place where it is shown.
    pub place: String,
    /// What the network is called, and the part of the chat list.
    pub network: String,
    pub tag: String,
    /// The address the person has there, where their messages are under that and not `self`.
    pub me: String,
    /// What people are called there now, by their addresses.
    pub names: HashMap<String, String>,
    /// The other in a chat of two, who is found by this address whichever a message has.
    pub other: Option<String>,
    /// What the space is made from whose files are in it.
    pub seed: String,
    /// Whether nothing in it is for a saved search.
    pub is_apart: bool,
    /// Whether it is looked through only where a search is narrowed to it.
    pub is_aside: bool,
}

/// Someone who wrote in a chat, under a name.
pub struct Person {
    pub id: i64,
    /// Their address there. `self` for the person whose device it is, empty where it is not known.
    pub who: String,
    pub name: String,
}

/// What a message is found by.
#[derive(Clone, Copy)]
pub struct Row<'a> {
    pub key: &'a str,
    pub at: i64,
    /// The [`Person`] who wrote it, or 0.
    pub who: i64,
    pub marks: u8,
    /// What it says, and the names of its files, each in small letters.
    pub said: &'a str,
    pub files: &'a str,
    /// What it is known by in the library, where that has it.
    pub known: Option<&'a str>,
}

/// A quick look at the text of a message and the names of its files, before all else is read.
pub type May<'a> = &'a dyn Fn(&[u8], &[u8]) -> bool;

pub trait Shelf: Send {
    fn chats(&mut self) -> Vec<Chat>;
    /// Keeps a chat that is new, and gives the id it has from then on.
    fn add(&mut self, chat: &Chat) -> i64;
    fn change(&mut self, chat: &Chat);
    /// Lets go of a chat with all that is in it.
    fn forget(&mut self, chat: i64);

    fn people(&mut self, chat: i64) -> Vec<Person>;
    /// The id of someone under a name, given now where they have none.
    fn person(&mut self, chat: i64, who: &str, name: &str) -> i64;

    /// Keeps a message, in place of the one with its key. What that was known by it is known by still, where it is `by_key`
    /// or it says the same.
    fn put(&mut self, chat: i64, row: &Row, by_key: bool);
    /// Takes a message out, with its files.
    fn take_out(&mut self, chat: i64, key: &str);
    fn know(&mut self, chat: i64, key: &str, known: &str);
    /// Goes through the messages of a chat whose keys come after one, `most` of them, and shows those whose text and files
    /// `may` be what is looked for. How many it went through, and the key of the last where these are `most`.
    fn each(&mut self, chat: i64, after: &str, most: usize, may: May, see: &mut dyn FnMut(&Row)) -> (usize, String);

    /// What was done since the last time is kept, all of it or none.
    fn commit(&mut self);
}

/// What comes between the key of a message and the name of a file of it, in the key of that file.
pub const FILE_OF: char = '\n';

#[derive(Default)]
pub struct Memory {
    chats: HashMap<i64, Held>,
    /// How many chats had an id before those here.
    before: i64,
}

impl Memory {
    pub fn after(before: i64) -> Self {
        Self { before, ..Self::default() }
    }
}

struct Held {
    chat: Chat,
    people: Vec<Person>,
    messages: BTreeMap<String, Message>,
}

struct Message {
    at: i64,
    who: i64,
    marks: u8,
    said: String,
    files: String,
    known: Option<String>,
}

impl Shelf for Memory {
    fn chats(&mut self) -> Vec<Chat> {
        self.chats.values().map(|it| it.chat.clone()).collect()
    }
    fn add(&mut self, chat: &Chat) -> i64 {
        let id = self.chats.keys().max().unwrap_or(&self.before) + 1;
        let chat = Chat { id, ..chat.clone() };
        self.chats.insert(id, Held { chat, people: Vec::new(), messages: BTreeMap::new() });
        id
    }
    fn change(&mut self, chat: &Chat) {
        if let Some(held) = self.chats.get_mut(&chat.id) {
            held.chat = chat.clone();
        }
    }
    fn forget(&mut self, chat: i64) {
        self.chats.remove(&chat);
    }

    fn people(&mut self, chat: i64) -> Vec<Person> {
        let people = self.chats.get(&chat).map_or(&[][..], |held| &held.people);
        people.iter().map(|it| Person { id: it.id, who: it.who.clone(), name: it.name.clone() }).collect()
    }
    fn person(&mut self, chat: i64, who: &str, name: &str) -> i64 {
        let Some(held) = self.chats.get_mut(&chat) else { return 0 };
        if let Some(had) = held.people.iter().find(|it| it.who == who && it.name == name) {
            return had.id;
        }
        let id = held.people.len() as i64 + 1;
        held.people.push(Person { id, who: who.into(), name: name.into() });
        id
    }

    fn put(&mut self, chat: i64, row: &Row, by_key: bool) {
        let Some(held) = self.chats.get_mut(&chat) else { return };
        let was = held.messages.remove(row.key).filter(|it| by_key || it.said == row.said).and_then(|it| it.known);
        let (said, files, known) = (row.said.into(), row.files.into(), row.known.map(Into::into).or(was));
        held.messages.insert(row.key.into(), Message { at: row.at, who: row.who, marks: row.marks, said, files, known });
    }
    fn take_out(&mut self, chat: i64, key: &str) {
        let Some(held) = self.chats.get_mut(&chat) else { return };
        let files = format!("{key}{FILE_OF}");
        let files: Vec<_> = held.messages.range(files.clone()..).map(|it| it.0).take_while(|it| it.starts_with(&files)).cloned().collect();
        files.iter().map(|it| &**it).chain([key]).for_each(|it| drop(held.messages.remove(it)));
    }
    fn know(&mut self, chat: i64, key: &str, known: &str) {
        if let Some(message) = self.chats.get_mut(&chat).and_then(|held| held.messages.get_mut(key)) {
            message.known = Some(known.into());
        }
    }
    fn each(&mut self, chat: i64, after: &str, most: usize, may: May, see: &mut dyn FnMut(&Row)) -> (usize, String) {
        let messages = self.chats.get(&chat).map(|held| held.messages.range::<str, _>((Excluded(after), Unbounded)));
        let (mut seen, mut last) = (0, String::new());
        for (key, it) in messages.into_iter().flatten().take(most) {
            seen += 1;
            if seen == most {
                last.clone_from(key);
            }
            if may(it.said.as_bytes(), it.files.as_bytes()) {
                let (said, files, known) = (&*it.said, &*it.files, it.known.as_deref());
                see(&Row { key, at: it.at, who: it.who, marks: it.marks, said, files, known });
            }
        }
        (seen, last)
    }

    fn commit(&mut self) {}
}
