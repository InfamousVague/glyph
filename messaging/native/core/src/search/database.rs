//! What messages are found by, in the device's database: a row for every chat, for everyone who wrote in it and for every
//! message.
use super::shelf::{About, Chat, FILE_OF, May, Person, Row, Shelf, Source};
use crate::database::Database;
use rusqlite::params;

/// The text of a message is here a second time, in small letters, and is looked through whole. Letters in threes, as
/// SQLite's own search has them, would take twice the room, find no word of two letters, which most are in Chinese, and
/// take a second to let go of a chat.
pub const TABLES: &str = "
    CREATE TABLE search_chats (
        id INTEGER PRIMARY KEY, source INTEGER NOT NULL, name TEXT NOT NULL, next TEXT,
        title TEXT NOT NULL, place TEXT NOT NULL, network TEXT NOT NULL, account TEXT, tag TEXT,
        read_to INTEGER NOT NULL, by_words INTEGER NOT NULL,
        UNIQUE (source, name)
    );
    CREATE TABLE search_people (id INTEGER PRIMARY KEY, chat INTEGER NOT NULL, who TEXT NOT NULL, name TEXT NOT NULL);
    CREATE INDEX search_people_of ON search_people (chat, who, name);
    CREATE TABLE search_messages (
        chat INTEGER NOT NULL, key TEXT NOT NULL, at INTEGER NOT NULL, who INTEGER NOT NULL, marks INTEGER NOT NULL,
        said TEXT NOT NULL, files TEXT NOT NULL, known TEXT,
        PRIMARY KEY (chat, key)
    ) WITHOUT ROWID;
";

// The index opens with the conversations. Check its first read while a
// damaged file can still be put aside and rebuilt from the older form.
const CHATS: &str = "SELECT id, source, name, next, title, place, network, account, tag, read_to, by_words FROM search_chats";
pub const FIRST_READ: &[&str] = &[CHATS];

pub struct Shelved(pub Database);

impl Shelf for Shelved {
    fn chats(&mut self) -> Vec<Chat> {
        self.0.find(CHATS, [], |row| {
            let (title, place, network, account, tag) = (row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?, row.get(8)?);
            let about = About { title, place, network, account, tag, read_to: row.get(9)?, by_words: row.get(10)? };
            let source = if row.get::<_, i64>(1)? == Source::Rooms as i64 { Source::Rooms } else { Source::Friends };
            Ok(Chat { id: row.get(0)?, source, name: row.get(2)?, next: row.get(3)?, about, here: None })
        })
    }
    fn add(&mut self, chat: &Chat) -> i64 {
        let new = "INSERT INTO search_chats (source, name, title, place, network, read_to, by_words) VALUES (?1, ?2, '', '', '', 0, 0)";
        self.0.change(new, params![chat.source as i64, chat.name]);
        let id = self.0.one("SELECT last_insert_rowid()", [], |row| row.get(0)).expect("it was put now");
        self.change(&Chat { id, ..chat.clone() });
        id
    }
    fn change(&mut self, chat: &Chat) {
        let how = "UPDATE search_chats SET next = ?2, title = ?3, place = ?4, network = ?5, account = ?6, tag = ?7, read_to = ?8, by_words = ?9
            WHERE id = ?1";
        let it = &chat.about;
        self.0.change(how, params![chat.id, chat.next, it.title, it.place, it.network, it.account, it.tag, it.read_to, it.by_words]);
    }
    fn forget(&mut self, chat: i64) {
        self.0.change("DELETE FROM search_messages WHERE chat = ?1", [chat]);
        self.0.change("DELETE FROM search_people WHERE chat = ?1", [chat]);
        self.0.change("DELETE FROM search_chats WHERE id = ?1", [chat]);
    }

    fn people(&mut self, chat: i64) -> Vec<Person> {
        self.0.find("SELECT id, who, name FROM search_people WHERE chat = ?1", [chat], |row| {
            Ok(Person { id: row.get(0)?, who: row.get(1)?, name: row.get(2)? })
        })
    }
    fn person(&mut self, chat: i64, who: &str, name: &str) -> i64 {
        let of = "SELECT id FROM search_people WHERE chat = ?1 AND who = ?2 AND name = ?3";
        self.0.one(of, params![chat, who, name], |row| row.get(0)).unwrap_or_else(|| {
            self.0.change("INSERT INTO search_people (chat, who, name) VALUES (?1, ?2, ?3)", params![chat, who, name]);
            self.0.one("SELECT last_insert_rowid()", [], |row| row.get(0)).expect("they were put now")
        })
    }

    fn put(&mut self, chat: i64, it: &Row, by_key: bool) {
        let how = "INSERT INTO search_messages (chat, key, at, who, marks, said, files, known) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT DO UPDATE SET at = ?3, who = ?4, marks = ?5, said = ?6, files = ?7,
            known = iif(?8 IS NULL AND (?9 OR said = ?6), known, ?8)";
        self.0.change(how, params![chat, it.key, it.at, it.who, it.marks, it.said, it.files, it.known, by_key]);
    }
    fn take_out(&mut self, chat: i64, key: &str) {
        self.0.change("DELETE FROM search_messages WHERE chat = ?1 AND key = ?2", params![chat, key]);
        // Every key that begins with this one and the mark comes before this one and the letter after the mark.
        let (from, to) = (format!("{key}{FILE_OF}"), format!("{key}\u{b}"));
        self.0.change("DELETE FROM search_messages WHERE chat = ?1 AND key > ?2 AND key < ?3", params![chat, from, to]);
    }
    fn know(&mut self, chat: i64, key: &str, known: &str) {
        self.0.change("UPDATE search_messages SET known = ?3 WHERE chat = ?1 AND key = ?2", params![chat, key, known]);
    }
    fn each(&mut self, chat: i64, after: &str, most: usize, may: May, see: &mut dyn FnMut(&Row)) -> (usize, String) {
        let of = "SELECT key, at, who, marks, said, files, known FROM search_messages WHERE chat = ?1 AND key > ?2 ORDER BY key LIMIT ?3";
        let (mut seen, mut last) = (0, String::new());
        self.0.find(of, params![chat, after, i64::try_from(most).unwrap_or(i64::MAX)], |row| {
            seen += 1;
            if seen == most {
                last = row.get(0)?;
            }
            if may(row.get_ref(4)?.as_bytes()?, row.get_ref(5)?.as_bytes()?) {
                let text = |at| row.get_ref(at).and_then(|it| Ok(it.as_str()?));
                let known = row.get_ref(6)?.as_str_or_null()?;
                see(&Row { key: text(0)?, at: row.get(1)?, who: row.get(2)?, marks: row.get(3)?, said: text(4)?, files: text(5)?, known });
            }
            Ok(())
        });
        (seen, last)
    }

    fn commit(&mut self) {
        self.0.commit();
    }
}
