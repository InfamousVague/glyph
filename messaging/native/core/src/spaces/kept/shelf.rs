//! Where what is kept of spaces stands: over a database ([`super::database`]), or over memory, which is what a browser
//! has. Both are a few plain ways to put rows and to find them; what is right to keep is not decided here.
use super::books::{Book, Books, Line};
use crate::blocks::Block;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A message of a room.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// Its own name, the same on every device.
    pub id: String,
    /// When it was written, by whoever wrote it, in milliseconds.
    pub at: i64,
    pub author: String,
    /// All that is said of it, its own JSON, given back as it was put.
    pub body: String,
}

/// An id by its UTF-16 units, the higher byte first. Two messages of one moment stand by these, as on every device.
pub fn units(id: &str) -> Vec<u8> {
    id.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

pub trait Shelf: Send {
    /// Lets go of all that is kept of every room.
    fn forget(&mut self);

    fn message(&self, room: &str, id: &str) -> Option<Message>;
    /// Keeps a message, in place of the one with its id.
    fn put(&mut self, room: &str, message: &Message);
    fn take_out(&mut self, room: &str, id: &str);
    fn count(&self, room: &str) -> usize;
    /// The `most` that stand last before a message, given by its time and its id, or last of all. The newest first.
    fn before(&self, room: &str, place: Option<(i64, &str)>, most: usize) -> Vec<Message>;
    /// When the first was written, and its id.
    fn first(&self, room: &str) -> Option<(i64, String)>;

    /// All that is in a room's books.
    fn lines(&self, room: &str) -> Vec<(Book, String, Line)>;
    /// Keeps a line, in place of the one of the same.
    fn write(&mut self, room: &str, book: Book, about: &str, line: &Line);
    fn strike(&mut self, room: &str, book: Book, about: &str, who: &str);

    /// What was done since the last time is kept, all of it or none.
    fn commit(&mut self) -> Vec<Block>;
}

/// What a device keeps of its spaces.
pub struct Shelves {
    pub(super) shelf: Box<dyn Shelf>,
    /// The messages this turn put or took out, by room, and whether it let go of all.
    moved: BTreeMap<String, BTreeSet<String>>,
    all_went: bool,
    /// The most messages kept of one room.
    pub(super) most: usize,
    /// Only a successful read in this session permits replacing that room's
    /// old files. Missing entries have yet to be checked, including on restart.
    pub(super) file_reads: HashMap<String, bool>,
    /// The books that were asked for, by room.
    books: HashMap<String, Books>,
    /// How many messages the rooms have that some were added to: counting them each time would take longer than all else.
    pub(super) counts: HashMap<String, usize>,
}

impl Shelves {
    #[cfg(not(target_family = "wasm"))]
    pub fn in_database(database: crate::database::Database) -> Self {
        Self::over(Box::new(super::database::Shelved(database)), super::history::MOST)
    }
    /// From the blocks a browser kept, with at most so many messages of a room; none where one of them makes no sense.
    pub fn in_blocks(blocks: &[Block], most: usize) -> Option<Self> {
        Some(Self::over(Box::new(Memory::from(blocks)?), most))
    }
    fn over(shelf: Box<dyn Shelf>, most: usize) -> Self {
        Self { shelf, moved: BTreeMap::new(), all_went: false, most, file_reads: HashMap::new(), books: HashMap::new(), counts: HashMap::new() }
    }

    pub fn forget(&mut self) {
        self.file_reads.clear();
        self.books.clear();
        self.counts.clear();
        self.moved.clear();
        self.all_went = true;
        self.shelf.forget();
    }
    /// The messages this turn put or took out, by room, and whether it let go of all that were there before.
    pub fn moved(&self) -> (&BTreeMap<String, BTreeSet<String>>, bool) {
        (&self.moved, self.all_went)
    }

    /// Keeps a message, in place of the one with its id.
    pub(super) fn put(&mut self, room: &str, message: &Message) {
        self.shelf.put(room, message);
        self.moves(room, &message.id);
    }
    pub(super) fn drop_message(&mut self, room: &str, id: &str) {
        self.shelf.take_out(room, id);
        self.moves(room, id);
    }
    fn moves(&mut self, room: &str, id: &str) {
        self.moved.entry(room.into()).or_default().insert(id.into());
    }

    /// The books of a room that were asked for before ([`Self::books`]).
    pub fn read(&self, room: &str) -> &Books {
        self.books.get(room).expect("the books of a room are open")
    }

    /// Does something with a room's books, and keeps what that changed in them.
    pub fn books<T>(&mut self, room: &str, what: impl FnOnce(&mut Books) -> T) -> T {
        let shelf = &mut self.shelf;
        let books = self.books.entry(room.into()).or_insert_with(|| Books::of(shelf.lines(room), self.most));
        let said = what(books);
        books.drop_polls(|id| shelf.message(room, id).is_some());
        for (book, about, who) in books.changed() {
            match books.line(book, &about, &who) {
                Some(line) => shelf.write(room, book, &about, line),
                None => shelf.strike(room, book, &about, &who),
            }
        }
        said
    }

    /// Takes out a message that is there.
    pub(super) fn let_go(&mut self, room: &str, id: &str) {
        self.drop_message(room, id);
        self.counts.entry(room.into()).and_modify(|it| *it -= 1);
    }

    /// Everything this turn changed is kept. What a browser is to write of it.
    pub fn commit(&mut self) -> Vec<Block> {
        self.moved.clear();
        self.all_went = false;
        self.shelf.commit()
    }
}

/// Rooms in memory. Each turn's changes are handed over as blocks: one for a room's messages, of which a browser keeps
/// few, and one for each of its books.
#[derive(Default)]
struct Memory {
    rooms: BTreeMap<String, Room>,
    changed: BTreeSet<(String, Part)>,
}

#[derive(Default)]
struct Room {
    placed: BTreeMap<(i64, Vec<u8>), Message>,
    times: HashMap<String, i64>,
    books: BTreeMap<u8, BTreeMap<(String, String), Line>>,
}

/// A book of a room by its number, or its messages.
type Part = Option<u8>;

const NAME: &str = "space/";

/// Whether a block is one of these.
pub fn is_own(block: &str) -> bool {
    block.starts_with(NAME)
}

impl Memory {
    fn from(blocks: &[Block]) -> Option<Self> {
        let mut it = Self::default();
        for block in blocks {
            let (room, part) = block.name.strip_prefix(NAME)?.rsplit_once('/')?;
            if part == "messages" {
                block.read::<Vec<Message>>()?.iter().for_each(|message| it.put(room, message));
            } else {
                let book = *Book::ALL.get(part.parse::<usize>().ok()?)?;
                for (about, line) in block.read::<Vec<(String, Line)>>()? {
                    it.write(room, book, &about, &line);
                }
            }
        }
        it.changed.clear();
        Some(it)
    }

    /// A room, a part of which is about to change.
    fn room(&mut self, room: &str, part: Part) -> &mut Room {
        self.changed.insert((room.into(), part));
        self.rooms.entry(room.into()).or_default()
    }
}

impl Shelf for Memory {
    fn forget(&mut self) {
        for (room, it) in std::mem::take(&mut self.rooms) {
            self.changed.extend(it.books.keys().map(|book| Some(*book)).chain([None]).map(|part| (room.clone(), part)));
        }
    }

    fn message(&self, room: &str, id: &str) -> Option<Message> {
        let room = self.rooms.get(room)?;
        room.placed.get(&(*room.times.get(id)?, units(id))).cloned()
    }
    fn put(&mut self, room: &str, message: &Message) {
        self.take_out(room, &message.id);
        let room = self.room(room, None);
        room.times.insert(message.id.clone(), message.at);
        room.placed.insert((message.at, units(&message.id)), message.clone());
    }
    fn take_out(&mut self, room: &str, id: &str) {
        let room = self.room(room, None);
        if let Some(at) = room.times.remove(id) {
            room.placed.remove(&(at, units(id)));
        }
    }
    fn count(&self, room: &str) -> usize {
        self.rooms.get(room).map_or(0, |room| room.placed.len())
    }
    fn before(&self, room: &str, place: Option<(i64, &str)>, most: usize) -> Vec<Message> {
        let Some(room) = self.rooms.get(room) else { return Vec::new() };
        match place {
            Some((at, id)) => room.placed.range(..(at, units(id))).rev().take(most).map(|it| it.1.clone()).collect(),
            None => room.placed.values().rev().take(most).cloned().collect(),
        }
    }
    fn first(&self, room: &str) -> Option<(i64, String)> {
        self.rooms.get(room)?.placed.values().next().map(|it| (it.at, it.id.clone()))
    }

    fn lines(&self, room: &str) -> Vec<(Book, String, Line)> {
        let books = self.rooms.get(room).into_iter().flat_map(|room| &room.books);
        let lines = books.flat_map(|(book, lines)| lines.iter().map(|((about, _), line)| (Book::ALL[*book as usize], about.clone(), line.clone())));
        lines.collect()
    }
    fn write(&mut self, room: &str, book: Book, about: &str, line: &Line) {
        let lines = self.room(room, Some(book as u8)).books.entry(book as u8).or_default();
        lines.insert((about.into(), line.who.clone()), line.clone());
    }
    fn strike(&mut self, room: &str, book: Book, about: &str, who: &str) {
        let lines = self.room(room, Some(book as u8)).books.entry(book as u8).or_default();
        lines.remove(&(about.into(), who.into()));
    }

    fn commit(&mut self) -> Vec<Block> {
        let none = Room::default();
        let block = |(name, part): (String, Part)| {
            let room = self.rooms.get(&name).unwrap_or(&none);
            match part {
                None => Block::of_rows(format!("{NAME}{name}/messages"), &room.placed.values().collect::<Vec<_>>()),
                Some(book) => {
                    let lines = room.books.get(&book).into_iter().flatten().map(|((about, _), line)| (about, line));
                    Block::of_rows(format!("{NAME}{name}/{book}"), &lines.collect::<Vec<_>>())
                }
            }
        };
        std::mem::take(&mut self.changed).into_iter().map(block).collect()
    }
}
