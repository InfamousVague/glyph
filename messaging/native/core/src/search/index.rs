//! Finds messages among all that this device holds: by what they say, who wrote them, where and when.
//!
//! Whoever has messages makes each of its chats known here ([`Index::chat`]) and says what comes, changes and goes in them.
//! What was there before is read some at a time ([`Index::to_read`]), from the beginning again where nothing is kept. A chat
//! that may not be found any more, as one that was hidden, locked or deleted, is let go of whole ([`Index::forget`]), and
//! whatever still comes from it is not taken.
//!
//! A file is found as a message is, and by its own name. Where it was sent with a message it has that one's key before it
//! ([`FILE_OF`]), and goes with it.
use super::query::{Field, Filter, SearchKind, Today, folded, id, words};
use super::rows::Asked;
use super::saved::Library;
use super::shelf::{About, Chat, FILE_OF, Here, Memory, Person, Row, Shelf, Source};
use crate::json;
use crate::json::Json;
use crate::packs::may_hold_code;
use crate::strangers::sign_in_code;
use crate::text::{is_gap, units};
use memchr::memmem::Finder;
use std::borrow::Cow;
use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The key of the last message of a chat that is handed over whole where a search is narrowed to it.
pub const LATEST: &str = "latest";

/// A message as its source has it.
#[derive(Clone, Default)]
pub struct Message<'a> {
    /// What its source knows it by. It is put again under this where it changes.
    pub key: Cow<'a, str>,
    pub at: i64,
    /// The address of who wrote it: `self` for the person, empty where it is not known. And the name they have there.
    pub who: &'a str,
    pub name: &'a str,
    pub text: &'a str,
    /// The names of its files, with a gap between them.
    pub files: Cow<'a, str>,
    pub has_file: bool,
    pub has_image: bool,
    /// Whether it is unread, where that does not go by when its chat was read.
    pub unread: Option<bool>,
    pub is_draft: bool,
    /// Whether it is none that a saved search may take: one that was not sent, or tells of someone who joined.
    pub is_apart: bool,
    /// Whether it is a file itself, and `text` its name.
    pub is_file: bool,
}

/// What is so of a message, each in a bit of its own. Of one that says neither, how far its chat was read tells whether it is
/// read or unread.
const FILE: u8 = 1;
const IMAGE: u8 = 2;
const LINK: u8 = 4;
const DRAFT: u8 = 8;
const APART: u8 = 16;
const READ: u8 = 32;
const UNREAD: u8 = 64;
const A_FILE: u8 = 128;

/// The filters that go by one of them.
const MARKED: [(Field, &str, u8); 6] = [
    (Field::Has, "file", FILE),
    (Field::Has, "image", IMAGE),
    (Field::Has, "link", LINK),
    (Field::Status, "draft", DRAFT),
    (Field::Status, "read", READ),
    (Field::Status, "unread", UNREAD),
];

pub struct Index {
    shelves: Shelves,
    chats: BTreeMap<i64, Chat>,
    ids: BTreeMap<Source, HashMap<String, i64>>,
}

/// What is found of the core's own chats stands on one, and what is handed over for now on the other.
struct Shelves {
    own: Box<dyn Shelf>,
    handed: Memory,
}

/// The ids of chats that are handed over come after this one.
const HANDED: i64 = 1 << 48;

impl Shelves {
    fn of(&mut self, chat: i64) -> &mut dyn Shelf {
        if chat > HANDED { &mut self.handed } else { &mut *self.own }
    }
}

impl Default for Index {
    fn default() -> Self {
        Self::over(Memory::default())
    }
}

impl Index {
    #[cfg(not(target_family = "wasm"))]
    pub fn in_database(database: crate::database::Database) -> Self {
        Self::over(super::database::Shelved(database))
    }
    fn over(mut own: impl Shelf + 'static) -> Self {
        let chats = own.chats();
        let mut index = Self { shelves: Shelves { own: Box::new(own), handed: Memory::after(HANDED) }, chats: BTreeMap::new(), ids: BTreeMap::new() };
        chats.into_iter().for_each(|it| index.add(it));
        index
    }
    fn add(&mut self, it: Chat) {
        self.ids.entry(it.source).or_default().insert(it.name.clone(), it.id);
        self.chats.insert(it.id, it);
    }

    fn id(&self, source: Source, name: &str) -> Option<i64> {
        self.ids.get(&source)?.get(name).copied()
    }

    /// Makes a chat known, or says what is so of it now. Its messages from before are then to be read, where it has any.
    pub fn chat(&mut self, source: Source, name: &str, about: About, here: Here) {
        if let Some(it) = self.id(source, name).and_then(|id| self.chats.get_mut(&id)) {
            it.here = Some(here);
            if it.about != about {
                it.about = about;
                self.shelves.of(it.id).change(it);
            }
            return;
        }
        let next = source.is_own().then(String::new);
        let mut it = Chat { id: 0, source, name: name.into(), about, next, here: Some(here) };
        it.id = if source.is_own() { self.shelves.own.add(&it) } else { self.shelves.handed.add(&it) };
        self.add(it);
    }
    /// The names of every chat that is known of a source.
    pub fn chats(&self, source: Source) -> impl Iterator<Item = &str> {
        self.ids.get(&source).into_iter().flatten().map(|it| &**it.0)
    }
    pub fn has(&self, source: Source, name: &str) -> bool {
        self.id(source, name).is_some()
    }
    pub fn forget(&mut self, source: Source, name: &str) {
        if let Some(id) = self.ids.get_mut(&source).and_then(|ids| ids.remove(name)) {
            self.chats.remove(&id);
            self.shelves.of(id).forget(id);
        }
    }
    /// Finds nothing in a chat until it is told of again.
    pub fn leave(&mut self, source: Source, name: &str) {
        if let Some(it) = self.id(source, name).and_then(|id| self.chats.get_mut(&id)) {
            it.here = None;
        }
    }

    /// Every value a search can be narrowed to that comes from the chats that are here.
    pub fn values(&mut self) -> Vec<Filter> {
        let (mut all, mut seen) = (Vec::new(), HashSet::new());
        for Chat { id, about, here, .. } in self.chats.values() {
            let Some(here) = here else { continue };
            let people = self.shelves.of(*id).people(*id).into_iter().filter(|it| !it.who.is_empty() && !here.is_me(&it.who));
            let people = people.map(|it| Filter::new(Field::From, &here.id_of(about, &it.who), here.name_of(&it))).filter(|it| !it.label.is_empty());
            let tag = about.tag.iter().map(|it| Filter::new(Field::Tag, it, &here.tag));
            let place = Some(Filter::new(Field::Place, &about.place, &about.title)).filter(|it| !it.id.is_empty());
            let values = people.chain(tag).chain(place).chain([Filter::new(Field::Network, &about.network, &here.network)]);
            all.extend(values.filter(|it| seen.insert((it.field as u8, it.id.clone()))));
        }
        all
    }

    /// Takes messages that came or were changed. One that says nothing and has no file is taken out.
    pub fn put(&mut self, source: Source, chat: &str, messages: &[Message], library: &Library) {
        let Some(chat) = self.id(source, chat).and_then(|id| self.chats.get(&id)) else { return };
        let shelf = self.shelves.of(chat.id);
        let mut people = HashMap::new();
        for it in messages {
            if units::trim(it.text).is_empty() && !it.has_file {
                shelf.take_out(chat.id, &it.key);
                continue;
            }
            let mut person = || shelf.person(chat.id, it.who, it.name);
            let who = if it.who.is_empty() && it.name.is_empty() { 0 } else { *people.entry((it.who, it.name)).or_insert_with(&mut person) };
            let known = (!library.is_empty()).then(|| chat.id_of(&it.key, it.text, it.at, it.is_file)).filter(|id| library.has(id));
            let (said, files) = (&*folded(it.text), &*folded(&it.files));
            let row = Row { key: &it.key, at: it.at, who, marks: it.marks(said), said, files, known: known.as_deref() };
            shelf.put(chat.id, &row, !chat.about.by_words);
        }
    }
    pub fn take_out(&mut self, source: Source, chat: &str, key: &str) {
        if let Some(chat) = self.id(source, chat) {
            self.shelves.of(chat).take_out(chat, key);
        }
    }
    /// Says what a message is known by in the library, where that has just taken it.
    pub fn know(&mut self, found: &Found, id: &str) {
        self.shelves.of(found.of).know(found.of, &found.key, id);
    }

    /// A chat that is here with messages from before that are not, by its source and name, and where its source is to go on:
    /// from the beginning where that is empty. The one at `place` before all others. Some of them are then given to
    /// [`Index::read`].
    pub fn to_read(&self, place: Option<&str>) -> Option<(Source, &str, &str)> {
        let left = self.chats.values().filter(|it| it.here.is_some() && it.next.is_some());
        let it = left.min_by_key(|it| place != Some(&*it.about.place))?;
        Some((it.source, &it.name, it.next.as_deref()?))
    }
    /// Whether all messages from before are here, or those of one place.
    pub fn is_read(&self, place: Option<&str>) -> bool {
        self.to_read(place)
            .is_none_or(|(source, chat, _)| place.is_some_and(|at| self.id(source, chat).is_none_or(|id| self.chats[&id].about.place != at)))
    }
    /// Takes some of them, and where the source goes on. None after the last.
    pub fn read(&mut self, source: Source, chat: &str, messages: &[Message], next: Option<&str>, library: &Library) {
        self.put(source, chat, messages, library);
        if let Some(it) = self.id(source, chat).and_then(|id| self.chats.get_mut(&id)) {
            // A source that comes no further is at its end.
            it.next = next.filter(|next| it.next.as_deref() != Some(next)).map(Into::into);
            self.shelves.of(it.id).change(it);
        }
    }

    /// What a message that was found is known by in the library, given what it says as its source has it.
    pub fn id_of(&self, found: &Found, text: &str) -> Option<String> {
        self.chats.get(&found.of).map(|chat| chat.id_of(&found.key, text, found.at, found.is_file))
    }

    /// What the app knows something that was found by, at its place.
    pub fn key_of(&self, found: &Found) -> String {
        let seed = self.chats.get(&found.of).and_then(|it| it.here.as_ref()).map_or("", |here| &here.seed);
        if found.is_file { name_of_file(&found.key, seed) } else { found.key.clone() }
    }

    /// Begins to look for messages, of which the `most` best are given.
    pub fn find(&self, wanted: Wanted, library: &Library, today: &Today, most: usize) -> Look {
        self.look(wanted, None, library, today, most)
    }
    /// Begins to count what a search would find with each value of a field, instead of those asked for of that field.
    pub fn count(&self, wanted: Wanted, field: Field, library: &Library, today: &Today) -> Look {
        self.look(wanted, Some(field), library, today, 0)
    }
    fn look(&self, wanted: Wanted, counting: Option<Field>, library: &Library, today: &Today, most: usize) -> Look {
        let in_whole = |scope: &str| self.chats.values().any(|it| it.source == Source::Threads && it.about.place == scope);
        Look {
            text: folded(units::trim(wanted.text)),
            skips_latest: wanted.scope.is_some_and(in_whole),
            only: Only::new(wanted, counting, library, today),
            counting,
            today: *today,
            most,
            chats: self.chats.values().filter(|it| it.here.is_some()).map(|it| it.id).collect(),
            after: String::new(),
            from: i64::MIN,
            writers: None,
            must: Vec::new(),
            found: Vec::new(),
            floor: (0, false, i64::MIN),
            total: 0,
            seen: HashSet::new(),
            counts: HashMap::new(),
        }
    }

    /// Goes on with it through no more than `most` messages, and says whether that was all.
    pub fn go_on(&mut self, look: &mut Look, most: usize) -> bool {
        let text = look.text.clone();
        let asked = Asked::new(&text, words(&text));
        let mut left = most;
        while let Some(id) = look.chats.last() {
            let here = self.chats.get(id).and_then(|chat| Some((chat, chat.here.as_ref()?)));
            let here = here.filter(|(chat, here)| look.writers.is_some() || look.enter(chat, here, &asked, self.shelves.of(chat.id).people(chat.id)));
            if let Some((chat, here)) = here {
                let must: Vec<_> = look.must.iter().map(|at| &asked.words()[*at]).collect();
                let may = |said: &[u8], files: &[u8]| must.iter().all(|word| word.find(said).is_some() || word.find(files).is_some());
                let after = std::mem::take(&mut look.after);
                let (seen, last) = self.shelves.of(chat.id).each(chat.id, &after, left, &may, &mut |row| look.see(chat, here, &asked, row));
                if seen == left {
                    look.after = last;
                    return false;
                }
                left -= seen;
            }
            look.chats.pop();
            look.writers = None;
        }
        true
    }

    pub fn commit(&mut self) {
        self.shelves.own.commit();
    }
}

impl About {
    /// What a filter has for someone who writes there.
    pub fn id_of(&self, who: &str) -> String {
        id(json!([&*self.network, self.account.clone(), who]))
    }
}

impl Here {
    fn id_of(&self, about: &About, who: &str) -> String {
        about.id_of(self.other.as_deref().unwrap_or(who))
    }
    fn is_me(&self, who: &str) -> bool {
        who == "self" || !who.is_empty() && who == self.me
    }
    fn name_of<'a>(&'a self, it: &'a Person) -> &'a str {
        self.names.get(if self.is_me(&it.who) { "self" } else { &it.who }).unwrap_or(&it.name)
    }
}

impl Chat {
    /// What a message of it, or a file, is known by in the library.
    fn id_of(&self, key: &str, text: &str, at: i64, is_file: bool) -> String {
        let place = Some(&*self.about.place).filter(|it| !it.is_empty()).map_or(Json::Null, Into::into);
        if is_file {
            let seed = self.here.as_ref().map_or("", |here| &here.seed);
            return id(json!([place, "file", name_of_file(key, seed), at]));
        }
        id(json!([place, "message", if self.about.by_words { text } else { key }, at]))
    }
}

/// What the app has for a file: the space it is kept in, by what that is made from, and its name there. The key of one that
/// stands in the space of its message has the name alone.
pub fn name_of_file(key: &str, seed: &str) -> String {
    let name = key.rsplit(FILE_OF).next().unwrap_or(key);
    if name.starts_with("file:") { name.into() } else { format!("file:{seed}:{name}") }
}

impl Message<'_> {
    fn marks(&self, said: &str) -> u8 {
        let marks = [
            (self.has_file, FILE),
            (self.has_image, IMAGE),
            (has_link(said), LINK),
            (self.is_draft, DRAFT),
            // A code to sign in with is not for keeping.
            (self.is_apart || !self.is_file && (sign_in_code(self.text).is_some() || may_hold_code(self.text)), APART),
            (self.unread == Some(false), READ),
            (self.unread == Some(true), UNREAD),
            (self.is_file, A_FILE),
        ];
        marks.iter().filter(|it| it.0).map(|it| it.1).sum()
    }
}

fn has_link(said: &str) -> bool {
    let goes_on = |start: &str| said.match_indices(start).any(|(at, _)| said[at + start.len()..].starts_with(|c| !is_gap(c)));
    ["http://", "https://", "www."].into_iter().any(goes_on)
}

/// The addresses of those who are blocked, by their network.
pub type Blocked = HashMap<String, HashSet<String>>;

/// What is looked for.
pub struct Wanted<'a> {
    pub text: &'a str,
    /// A message has any of the values of a field, and of every field.
    pub filters: &'a [Filter],
    /// The one place to look in.
    pub scope: Option<&'a str>,
    pub kind: SearchKind,
    /// What came before, or then, is not looked for.
    pub after: Option<i64>,
    /// The same of the core's own chats, all of which is here.
    pub own_after: Option<i64>,
    /// Only what a saved search may take.
    pub is_for_keeping: bool,
    /// Only messages the library knows by these.
    pub among: Option<&'a HashSet<String>>,
    /// Those whose messages are not for keeping.
    pub blocked: &'a Blocked,
}

/// A message or a file that was found.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub source: Source,
    pub chat: String,
    /// What the app calls the place where that is shown.
    pub place: String,
    pub key: String,
    pub at: i64,
    /// Who wrote it, by the address and name they have there.
    pub who: String,
    pub name: String,
    pub is_mine: bool,
    pub is_draft: bool,
    pub is_file: bool,
    /// Whether it is for keeping: a saved search may take it.
    pub can_keep: bool,
    /// What the library knows it by, where it has it or had it once.
    pub known: Option<String>,
    /// How well it answers, as [`super::rows::Matching::Ranked`] has it.
    pub score: u8,
    /// What it says in small letters, which decides between two, as its chat then does.
    pub said: String,
    of: i64,
}

impl Found {
    fn before(&self, other: &Self) -> Ordering {
        let by_words = || units::order(&self.said, &other.said);
        let newest = |it: &Self| (Reverse(it.score), it.is_file, Reverse(it.at));
        newest(self).cmp(&newest(other)).then_with(by_words).then_with(|| (self.of, &self.key).cmp(&(other.of, &other.key)))
    }
}

/// How many messages have a value.
#[derive(Clone, Debug, Default)]
pub struct Count {
    /// What a filter has for the value, and what it is called where it is none of [`super::query::FIXED`].
    pub id: String,
    pub label: String,
    /// The place of the first chat it was come upon in, by the app's name for it.
    pub place: String,
    pub count: usize,
    /// The newest of them, four at most.
    pub newest: Vec<Found>,
}

/// A search on its way through the messages.
pub struct Look {
    text: String,
    only: Only,
    counting: Option<Field>,
    today: Today,
    most: usize,
    /// The chats that are left, the next one last. How far that was gone through, since when what is in it counts, and who
    /// wrote in it.
    chats: Vec<i64>,
    after: String,
    from: i64,
    writers: Option<HashMap<i64, Writer>>,
    /// Whether the one place it looks in is here whole, which the last message of it is a part of.
    skips_latest: bool,
    /// The words typed that none of these names has, by their places. A message there must have them itself.
    must: Vec<usize>,
    found: Vec<Found>,
    /// What a message must answer as well as, to be among the best: its score, whether it is no file, and when it is from.
    floor: (u8, bool, i64),
    total: usize,
    /// The files that were found, and the messages known by their words, which are in more than one place.
    seen: HashSet<String>,
    counts: HashMap<String, Count>,
}

/// What a search is narrowed to.
struct Only {
    ids: HashMap<Field, Vec<String>>,
    kind: SearchKind,
    is_for_keeping: bool,
    has: Option<u8>,
    status: Option<u8>,
    /// When it was written, from and to. In the core's own chats, from when.
    from: i64,
    to: i64,
    own_from: i64,
    scope: Option<String>,
    among: Option<HashSet<String>>,
    blocked: Blocked,
    /// The person's own tags on a message, by what the library knows it by.
    tags: HashMap<String, Vec<Filter>>,
}

/// Someone who wrote in the chat that is looked through.
struct Writer {
    who: String,
    /// What a filter has for them, where it is not known who wrote, and what they are called.
    id: String,
    name: String,
    is_me: bool,
    is_wanted: bool,
    is_blocked: bool,
    /// The words typed that neither their name nor the chat's has, by their places.
    missing: Vec<usize>,
}

impl Only {
    fn new(wanted: Wanted, counting: Option<Field>, library: &Library, today: &Today) -> Self {
        let mut ids: HashMap<_, Vec<String>> = HashMap::new();
        for it in wanted.filters.iter().filter(|it| Some(it.field) != counting) {
            ids.entry(it.field).or_default().push(it.id.clone());
        }
        let marks = |field| {
            let of = MARKED.iter().filter(|it| it.0 == field);
            ids.get(&field).map(|ids| of.filter(|it| ids.iter().any(|id| id == it.1)).map(|it| it.2).sum())
        };
        // Between them these have no gap: yesterday ends where today begins, and all others go on to its end.
        let days = ids.get(&Field::When).map(|ids| ids.iter().filter_map(|id| today.range(id)).collect::<Vec<_>>());
        let from = days.as_ref().map_or(i64::MIN, |days| days.iter().map(|it| it.0).min().unwrap_or(i64::MAX));
        let to = days.map_or(i64::MAX, |days| days.iter().map(|it| it.1).max().unwrap_or(i64::MIN));
        let by_tag = counting == Some(Field::Tag) || ids.contains_key(&Field::Tag);
        let after = |at: Option<i64>| at.map_or(i64::MIN, |at| at.saturating_add(1));
        let tagged = by_tag.then(|| library.tags.in_order()).into_iter().flatten();
        Self {
            has: marks(Field::Has),
            status: marks(Field::Status),
            kind: wanted.kind,
            is_for_keeping: wanted.is_for_keeping,
            from: from.max(after(wanted.after)),
            to,
            own_from: after(wanted.own_after),
            scope: wanted.scope.map(Into::into),
            among: wanted.among.cloned(),
            blocked: wanted.blocked.clone(),
            tags: tagged.map(|(id, labels)| (id.into(), labels.iter().map(|it| Filter::own_tag(it)).collect())).collect(),
            ids,
        }
    }

    fn has(&self, field: Field, id: &str) -> bool {
        self.ids.get(&field).is_none_or(|ids| ids.iter().any(|it| it == id))
    }
}

impl Look {
    /// Comes to a chat, unless nothing in it can be looked for.
    fn enter(&mut self, chat: &Chat, here: &Here, asked: &Asked, people: Vec<Person>) -> bool {
        let it = &chat.about;
        let (only, counting) = (&self.only, self.counting);
        // A chat that was read whole for one search is there for that alone, and for what the library knows in it.
        let is_whole = chat.source == Source::Threads && only.among.is_none() && !only.ids.contains_key(&Field::Tag) && counting != Some(Field::Tag);
        if (here.is_aside || is_whole) && only.scope.as_ref() != Some(&it.place) {
            return false;
        }
        // What someone who is blocked wrote is found by its words alone.
        if here.is_apart && it.by_words && (counting.is_some() || !only.ids.is_empty()) {
            return false;
        }
        self.from = if chat.source.is_own() { only.from.max(only.own_from) } else { only.from };
        let is_open =
            only.has(Field::Network, &it.network) && only.has(Field::Place, &it.place) && only.scope.as_ref().is_none_or(|at| *at == it.place);
        if !is_open && counting.is_none() {
            return false;
        }
        let by_writer = counting == Some(Field::From) || only.ids.contains_key(&Field::From);
        let nobody = Person { id: 0, who: String::new(), name: String::new() };
        let writer = |person: Person| {
            let (name, is_me) = (here.name_of(&person).to_owned(), here.is_me(&person.who));
            let Person { id: number, who, .. } = person;
            let id = match &*who {
                _ if is_me => "self".into(),
                "" => String::new(),
                _ if by_writer && !name.is_empty() => here.id_of(it, &who),
                _ => String::new(),
            };
            let about = if name.is_empty() || name == it.title { folded(&it.title) } else { folded(&format!("{name} · {}", it.title)) };
            let missing = asked.words().iter().enumerate().filter(|(_, word)| word.find(about.as_bytes()).is_none()).map(|it| it.0);
            (
                number,
                Writer {
                    is_wanted: only.has(Field::From, &id),
                    missing: missing.collect(),
                    is_blocked: only.blocked.get(&it.network).is_some_and(|all| all.contains(&who)),
                    is_me,
                    who,
                    id,
                    name,
                },
            )
        };
        let writers: HashMap<_, _> = [nobody].into_iter().chain(people).map(writer).collect();
        // A value that nothing is found with can be asked for too.
        let values: Vec<(&str, &str)> = match counting {
            Some(Field::Network) => vec![(&it.network, &here.network)],
            Some(Field::Place) => vec![(&it.place, &it.title)],
            Some(Field::Tag) => it.tag.iter().map(|tag| (&**tag, &*here.tag)).collect(),
            Some(Field::From) => writers.values().map(|it| (&*it.id, &*it.name)).collect(),
            _ => Vec::new(),
        };
        for (id, label) in values.into_iter().filter(|it| !it.0.is_empty()) {
            count_of(&mut self.counts, id, label, &here.place);
        }
        self.must = (0..asked.words().len()).filter(|at| writers.values().all(|it| it.missing.contains(at))).collect();
        self.writers = Some(writers);
        is_open
    }

    /// Looks at a message, and keeps it or counts it where it answers.
    fn see(&mut self, chat: &Chat, here: &Here, asked: &Asked, row: &Row) {
        let (only, about) = (&self.only, &chat.about);
        let Some(writer) = self.writers.as_ref().and_then(|all| all.get(&row.who).or(all.get(&0))) else { return };
        let is_file = row.marks & A_FILE != 0;
        let marks = row.marks
            | match row.marks {
                it if it & (DRAFT | READ | UNREAD | A_FILE) != 0 => 0,
                _ if writer.is_me || row.at <= about.read_to => READ,
                _ => UNREAD,
            };
        let tags = row.known.and_then(|id| only.tags.get(id)).map_or(&[][..], |tags| tags);
        let can_keep = marks & (DRAFT | APART) == 0 && !here.is_apart && !writer.is_blocked;
        let is_wanted = writer.is_wanted
            && (can_keep || !only.is_for_keeping)
            && (only.kind == SearchKind::All || only.kind == if is_file { SearchKind::Files } else { SearchKind::Messages })
            && !(self.skips_latest && chat.source == Source::Handed && row.key == LATEST)
            && (chat.source != Source::Threads || only.scope.is_some() || row.known.is_some())
            && (self.from..only.to).contains(&row.at)
            && only.has.is_none_or(|it| it & marks != 0)
            && only.status.is_none_or(|it| it & marks != 0)
            && only.among.as_ref().is_none_or(|among| row.known.is_some_and(|id| among.contains(id)))
            && (tags.iter().any(|it| only.has(Field::Tag, &it.id)) || only.has(Field::Tag, about.tag.as_deref().unwrap_or_default()));
        if !is_wanted {
            return;
        }
        let words = asked.words();
        let in_text = |word: &Finder| word.find(row.files.as_bytes()).is_some() || words.len() > 1 && word.find(row.said.as_bytes()).is_some();
        let score = asked.score_in(row.said.as_bytes()).or_else(|| writer.missing.iter().all(|at| in_text(&words[*at])).then_some(1));
        let Some(score) = score else { return };
        let twice = if is_file { Some(name_of_file(row.key, &here.seed)) } else { row.known.filter(|_| about.by_words).map(Into::into) };
        if twice.is_some_and(|it| !self.seen.insert(it)) {
            return;
        }
        self.total += 1;
        let found = || Found {
            source: chat.source,
            chat: chat.name.clone(),
            place: here.place.clone(),
            key: row.key.into(),
            at: row.at,
            who: writer.who.clone(),
            name: writer.name.clone(),
            is_mine: writer.is_me,
            is_draft: marks & DRAFT != 0,
            is_file,
            can_keep,
            known: row.known.map(Into::into),
            score,
            said: row.said.into(),
            of: chat.id,
        };
        let Some(field) = self.counting else {
            if (score, !is_file, row.at) >= self.floor {
                self.found.push(found());
                if self.found.len() >= self.most.saturating_mul(2) {
                    self.keep_best();
                }
            }
            return;
        };
        let values: Vec<(&str, &str)> = match field {
            Field::From => vec![(&writer.id, &writer.name)],
            Field::Place => vec![(&about.place, &about.title)],
            Field::Network => vec![(&about.network, &here.network)],
            Field::Tag => about.tag.iter().map(|it| (&**it, &*here.tag)).chain(tags.iter().map(|it| (&*it.id, &*it.label))).collect(),
            Field::When => self.today.found_by(row.at).map(|id| (id, "")).collect(),
            Field::Has | Field::Status => MARKED.iter().filter(|it| it.0 == field && it.2 & marks != 0).map(|it| (it.1, "")).collect(),
        };
        for (id, label) in values.into_iter().filter(|it| !it.0.is_empty()) {
            let count = count_of(&mut self.counts, id, label, &here.place);
            count.count += 1;
            let place = count.newest.partition_point(|it| it.at >= row.at);
            if place < 4 {
                count.newest.insert(place, found());
                count.newest.truncate(4);
            }
        }
    }

    fn keep_best(&mut self) {
        if self.found.len() > self.most {
            self.found.select_nth_unstable_by(self.most, Found::before);
            self.found.truncate(self.most);
            self.floor = self.found.iter().map(|it| (it.score, !it.is_file, it.at)).min().unwrap_or(self.floor);
        }
    }

    /// How many there are, and the best of them in order.
    pub fn found(mut self) -> (usize, Vec<Found>) {
        self.keep_best();
        self.found.sort_unstable_by(Found::before);
        (self.total, self.found)
    }

    /// Every value of the field that was counted, those that most messages have first.
    pub fn counts(self) -> Vec<Count> {
        let mut counts: Vec<_> = self.counts.into_values().collect();
        counts.sort_unstable_by(|a, b| b.count.cmp(&a.count).then_with(|| units::order(&a.label, &b.label)).then_with(|| a.id.cmp(&b.id)));
        counts
    }
}

/// The count of a value, begun where there is none yet.
fn count_of<'a>(counts: &'a mut HashMap<String, Count>, id: &str, label: &str, place: &str) -> &'a mut Count {
    counts.entry(id.into()).or_insert_with(|| Count { id: id.into(), label: label.into(), place: place.into(), ..Count::default() })
}
