//! Where the messages that can be found come from. The core has those of friends and of spaces itself: the [`Index`] follows
//! each turn that changes them, and reads those from before a few at a time. All others the app hands over, for as long as
//! someone searches.
use super::index::{Blocked, Found, Index, Message};
use super::query::{Field, Filter, id};
use super::saved::Target;
use super::shelf::{About, FILE_OF, Here, Source};
use super::{Search, SearchHit, SearchMessage, SearchPerson, SearchPlace};
use crate::json::Json;
use crate::open_chat;
use crate::running::Core;
use crate::shared_files::Kind;
use crate::signed::{FileCard, preview};
use crate::spaces::room::{RoomFile, RoomMessage};
use std::collections::HashMap;

/// The network of friends and spaces.
const UPLINK: &str = "uplink";
/// What a message goes by that was not sent yet.
const DRAFT: &str = "draft";

/// A message as whoever has it gives it, and its files.
struct Original {
    said: SearchMessage,
    files: Vec<RoomFile>,
    /// What the space of its files is made from, where that is not the one it was said in.
    seed: String,
}

impl Original {
    /// Of a conversation, in which files are sent as a card.
    fn in_words(said: SearchMessage) -> Self {
        let Some(card) = FileCard::read(&said.text) else {
            return Self { said, files: Vec::new(), seed: String::new() };
        };
        let files: Vec<_> = card.files.iter().filter_map(RoomFile::read).collect();
        Self { said: SearchMessage { text: preview(&said.text).into(), ..with_files(said, &files) }, files, seed: card.seed }
    }

    fn in_room(it: RoomMessage) -> Self {
        let said = SearchMessage::said(it.id, it.at, &it.from, &it.name, it.summary);
        Self { said: with_files(said, &it.files), files: it.files, seed: String::new() }
    }

    /// What one of its files goes by after [`FILE_OF`].
    fn name_of(&self, file: &RoomFile) -> String {
        if self.seed.is_empty() { file.id.clone() } else { format!("file:{}:{}", self.seed, file.id) }
    }

    /// The message, and each of its files, as they are found.
    fn found_by(&self, source: Source) -> impl Iterator<Item = Message<'_>> {
        let it = &self.said;
        let message = Message {
            key: (&*it.key).into(),
            at: it.at,
            who: &it.who,
            name: &it.name,
            text: &it.text,
            files: it.files.join(" ").into(),
            has_file: !it.files.is_empty(),
            has_image: it.has_image,
            unread: (!source.is_own()).then_some(it.unread),
            is_draft: it.key == DRAFT,
            is_apart: it.is_apart,
            is_file: it.is_file,
        };
        let files = self.files.iter().map({
            let message = message.clone();
            move |file| Message {
                key: format!("{}{FILE_OF}{}", it.key, self.name_of(file)).into(),
                text: &file.name,
                files: format!("{} {}", file.folder.as_deref().unwrap_or_default(), file.mime).into(),
                has_file: true,
                has_image: is_image(file),
                is_file: true,
                ..message.clone()
            }
        });
        [message].into_iter().chain(files)
    }
}

impl SearchMessage {
    fn said(key: String, at: i64, who: &str, name: &str, text: String) -> Self {
        let (has_image, unread, is_apart, is_file) = Default::default();
        Self { key, at, who: who.into(), name: name.into(), text, files: Vec::new(), has_image, unread, is_apart, is_file }
    }
}

fn is_image(file: &RoomFile) -> bool {
    Kind::of(&file.name, &file.mime) == Kind::Image
}
fn with_files(said: SearchMessage, files: &[RoomFile]) -> SearchMessage {
    let has_image = said.has_image || files.iter().any(is_image);
    SearchMessage { files: files.iter().map(|it| it.name.clone()).chain(said.files).collect(), has_image, ..said }
}

fn thread_of(chat: &str) -> i64 {
    chat.parse().unwrap_or_default()
}

/// A row of a conversation the core has.
fn row(address: &str, it: crate::chats::Row) -> Original {
    let who = if it.out { "self" } else { address };
    let is_apart = it.notice.is_some();
    Original::in_words(SearchMessage { is_apart, ..SearchMessage::said(open_chat::key(it.id), it.at, who, who, it.body) })
}

/// A message by its key, as it is now.
fn original(core: &mut Core, source: Source, chat: &str, key: &str) -> Option<Original> {
    match source {
        Source::Friends => {
            let address = core.chats.address_of(thread_of(chat))?.to_owned();
            Some(row(&address, core.chats.row(open_chat::row_id(key)?)?))
        }
        Source::Rooms => core.rooms.message(chat, key).map(Original::in_room),
        Source::Handed | Source::Threads => {
            let said = core.search.handed.get(&source)?.get(chat)?.get(key)?.clone();
            Some(if core.search.places.get(chat)?.is_conversation {
                Original::in_words(said)
            } else {
                Original { said, files: vec![], seed: String::new() }
            })
        }
    }
}

fn put(search: &mut Search, source: Source, chat: &str, all: &[Original]) {
    let messages: Vec<_> = all.iter().flat_map(|it| it.found_by(source)).collect();
    search.index.put(source, chat, &messages, &search.library);
}

/// Has what is found follow what this turn changed in the core's own chats. Whether it changed any.
pub fn follow(core: &mut Core) -> bool {
    let mut moved = false;
    for thread in core.chats.moved_threads() {
        let chat = thread.to_string();
        if !core.search.index.has(Source::Friends, &chat) {
            continue;
        }
        moved = true;
        let Some(address) = core.chats.address_of(thread).map(str::to_owned) else {
            core.search.index.forget(Source::Friends, &chat);
            continue;
        };
        let (here, gone) = core.chats.moved_rows(thread);
        let here: Vec<_> = here.into_iter().map(|at| row(&address, at.row)).collect();
        let search = &mut *core.search;
        gone.into_iter().for_each(|it| search.index.take_out(Source::Friends, &chat, &open_chat::key(it)));
        put(search, Source::Friends, &chat, &here);
    }
    let (rooms, all_went) = core.rooms.moved();
    for (room, ids) in rooms.into_iter().filter(|(room, _)| core.search.index.has(Source::Rooms, room)).collect::<Vec<_>>() {
        moved = true;
        for id in ids {
            match core.rooms.message(&room, &id) {
                Some(it) => put(&mut core.search, Source::Rooms, &room, &[Original::in_room(it)]),
                None => core.search.index.take_out(Source::Rooms, &room, &id),
            }
        }
    }
    if all_went {
        moved |= forget(&mut core.search.index, Source::Rooms, |_| true);
    }
    moved
}

/// Lets go of what the core has no more of, as after it was opened with another file.
pub fn check(core: &mut Core) {
    let Core { search, chats, .. } = core;
    if chats.are_open() {
        forget(&mut search.index, Source::Friends, |chat| chats.address_of(thread_of(chat)).is_none());
    }
}
fn forget(index: &mut Index, source: Source, which: impl Fn(&str) -> bool) -> bool {
    let gone: Vec<_> = index.chats(source).filter(|it| which(it)).map(str::to_owned).collect();
    gone.iter().for_each(|it| index.forget(source, it));
    !gone.is_empty()
}

/// Reads `most` messages from before, those of the place that is searched first. Whether there may be more.
pub fn read(core: &mut Core, place: Option<&str>, most: usize) -> bool {
    let Some((source, chat, next)) = core.search.index.to_read(place).map(|(source, chat, next)| (source, chat.to_owned(), next.to_owned())) else {
        return false;
    };
    let (read, next) = if source == Source::Friends {
        let (thread, from) = (thread_of(&chat), next.parse().unwrap_or(i64::MAX));
        let address = core.chats.address_of(thread).unwrap_or_default().to_owned();
        let rows = if core.chats.are_open() { core.chats.before(thread, from, most) } else { Vec::new() };
        let next = rows.last().filter(|_| rows.len() == most).map(|at| at.place.to_string());
        (rows.into_iter().map(|at| row(&address, at.row)).collect(), next)
    } else {
        let from = next.split_once(' ').and_then(|(at, id)| Some((at.parse().ok()?, id)));
        let (messages, next) = core.rooms.before(&chat, from, most);
        let next = next.map(|(at, id)| format!("{at} {id}"));
        (messages.into_iter().map(Original::in_room).collect::<Vec<_>>(), next)
    };
    let search = &mut *core.search;
    let messages: Vec<_> = read.iter().flat_map(|it| it.found_by(source)).collect();
    search.index.read(source, &chat, &messages, next.as_deref(), &search.library);
    search.index.to_read(None).is_some()
}

impl SearchPlace {
    /// What it is known by in the library and in filters.
    pub fn id(&self) -> String {
        if self.name.is_empty() {
            return String::new();
        }
        let mut of = vec![Json::from(&*self.name), Json::from(&*self.account)];
        if self.is_conversation {
            of.push(self.group.clone().into());
            of.extend(self.people.iter().map(|it| Json::from(&*it.address)));
        }
        id(of.into())
    }
    /// Whether it is a chat whose messages only the app can read.
    pub fn is_elsewhere(&self) -> bool {
        self.is_conversation && self.chat.is_none()
    }
    /// The other in a chat of two.
    fn other(&self) -> Option<&SearchPerson> {
        self.people.first().filter(|_| !self.is_group && self.people.len() == 1)
    }
    /// Who wrote the last message of a chat of two, where that is not known: it was read, and may be the person's own.
    pub fn unsure(&self) -> Option<Filter> {
        let other = self.other()?;
        let is_unsure = self.is_elsewhere() && !self.unread && !self.is_aside;
        is_unsure.then(|| Filter::new(Field::From, &self.about().id_of(&other.address), &other.name))
    }

    fn about(&self) -> About {
        About {
            title: self.title.clone(),
            place: self.id(),
            network: self.network.clone(),
            account: (!self.account.is_empty()).then(|| self.account.clone()),
            tag: self.tag.as_ref().map(|it| it.id.clone()),
            read_to: self.read_to,
            by_words: self.is_conversation,
        }
    }
    fn here(&self, you: &str) -> Here {
        let names = self.people.iter().map(|it| (&*it.address, &*it.name)).chain([("self", you)]);
        Here {
            place: self.name.clone(),
            network: self.network_name.clone(),
            tag: self.tag.as_ref().map_or_else(String::new, |it| it.label.clone()),
            me: self.me.clone(),
            names: names.map(|(who, name)| (who.into(), name.into())).collect(),
            other: self.other().map(|it| it.address.clone()),
            seed: self.seed.clone(),
            is_apart: self.is_apart,
            is_aside: self.is_aside,
        }
    }
}

/// Takes note of who is blocked, and of which friends are. Whether that is anyone else than before.
pub fn block(core: &mut Core, mut all: Blocked) -> bool {
    all.insert(UPLINK.into(), core.people.blocked());
    let was = std::mem::replace(&mut core.search.blocked, all);
    was != core.search.blocked
}

/// Takes in every place there is to look in. What the app handed over of any other goes, or of another account there.
/// Whether less may be found now.
pub fn tell(core: &mut Core, you: &str, places: Vec<SearchPlace>) -> bool {
    let Core { search, chats, .. } = core;
    let search = &mut **search;
    let (index, was) = (&mut search.index, std::mem::take(&mut search.places));
    for it in places {
        let (about, here) = (it.about(), it.here(you));
        if let Some(thread) = it.chat {
            index.chat(Source::Friends, &thread.to_string(), About { read_to: chats.read_at(thread), ..about.clone() }, here.clone());
        }
        if let Some(room) = &it.room {
            index.chat(Source::Rooms, room, about.clone(), here.clone());
        }
        for source in [Source::Handed, Source::Threads].into_iter().filter(|source| index.has(*source, &it.name)).collect::<Vec<_>>() {
            index.chat(source, &it.name, about.clone(), here.clone());
        }
        search.places.insert(it.name.clone(), it);
    }
    search.you = you.into();
    let mut is_less = false;
    for it in was.into_values() {
        let now = search.places.get(&it.name);
        is_less |= now.is_none_or(|now| now.is_apart && !it.is_apart || now.account != it.account);
        if now.is_none_or(|now| now.account != it.account) {
            drop_handed(index, &mut search.handed, &it.name);
        }
        if now.is_none() {
            it.chat.iter().for_each(|chat| index.leave(Source::Friends, &chat.to_string()));
            it.room.iter().for_each(|room| index.leave(Source::Rooms, room));
        }
    }
    is_less
}
fn drop_handed(index: &mut Index, handed: &mut Handed, place: &str) {
    for source in [Source::Handed, Source::Threads] {
        index.forget(source, place);
        handed.get_mut(&source).and_then(|it| it.remove(place));
    }
}

/// The messages that were handed over, by their place and key.
pub type Handed = HashMap<Source, HashMap<String, HashMap<String, SearchMessage>>>;

/// Takes what the app has of a place, in place of what it had. Whether that is anything else.
pub fn hand(search: &mut Search, source: Source, place: &str, messages: Vec<SearchMessage>) -> bool {
    let Some(it) = search.places.get(place) else { return false };
    let (about, here, is_conversation) = (it.about(), it.here(&search.you), it.is_conversation);
    let messages: HashMap<_, _> = messages.into_iter().map(|it| (it.key.clone(), it)).collect();
    let had = search.handed.entry(source).or_default();
    if had.get(place) == Some(&messages) {
        return false;
    }
    search.index.forget(source, place);
    search.index.chat(source, place, about, here);
    let plain = |said| Original { said, files: Vec::new(), seed: String::new() };
    let all: Vec<_> = messages.values().cloned().map(if is_conversation { Original::in_words } else { plain }).collect();
    had.insert(place.into(), messages);
    put(search, source, place, &all);
    true
}

/// Lets go of all that was handed over from a source.
pub fn let_go(search: &mut Search, source: Source) {
    forget(&mut search.index, source, |_| true);
    search.handed.remove(&source);
}

/// What was found, as it is shown. None where it is gone since.
pub fn show(core: &mut Core, found: &Found) -> Option<SearchHit> {
    let (key, file) = found.key.split_once(FILE_OF).map_or((&*found.key, None), |(key, file)| (key, Some(file)));
    let it = original(core, found.source, &found.chat, key)?;
    let file = match file {
        Some(name) => Some(it.files.iter().find(|file| it.name_of(file) == name)?.clone()),
        None => None,
    };
    let search = &*core.search;
    let words = file.as_ref().map_or(it.said.text, |it| it.name.clone());
    let id = search.index.id_of(found, &words)?;
    let library = &search.library;
    Some(SearchHit {
        place: found.place.clone(),
        key: search.index.key_of(found),
        at: found.at,
        who: if found.is_mine { "self".into() } else { found.who.clone() },
        name: found.name.clone(),
        words,
        is_file: found.is_file,
        file,
        is_draft: found.is_draft,
        can_keep: found.can_keep,
        tags: library.tags.get(&id).cloned().unwrap_or_default(),
        reminder: library.reminders.get(&id).copied(),
        in_digest: library.digest.has(&id),
    })
}

/// The same, as the library takes it.
pub fn target(core: &mut Core, found: &Found) -> Option<Target> {
    let in_words = core.search.places.get(&found.place)?.is_conversation && !found.is_file;
    let words = if in_words { original(core, found.source, &found.chat, &found.key)?.said.text } else { String::new() };
    let (search, at) = (&*core.search, found.at);
    let place = search.places.get(&found.place).filter(|it| it.is_conversation).map(SearchPlace::id);
    Some(Target { id: search.index.id_of(found, &words)?, at, place })
}

/// Has the library know of messages by what these are, once it has any of them.
pub fn know(search: &mut Search, found: &[Found], targets: &[Target]) {
    let Search { index, library, .. } = search;
    found.iter().zip(targets).filter(|(_, it)| library.has(&it.id)).for_each(|(found, it)| index.know(found, &it.id));
}
