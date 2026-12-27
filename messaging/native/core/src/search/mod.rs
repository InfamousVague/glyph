//! Finds what someone types: among rows handed over with the question, and among all messages and files that the device
//! holds. The messages of friends and of spaces are followed here as they come and go ([`sources`]), and the app hands
//! over the rest while someone searches. A search is answered a little at a time ([`ask`]), and a newer one takes the
//! place of the last. The searches that are saved, with the tags, the reminders and the digest, are here too, and run on
//! their own ([`rules`]).
mod ask;
pub mod controls;
#[cfg(not(target_family = "wasm"))]
mod database;
mod emoji;
mod index;
pub mod linked;
pub(crate) mod people;
pub mod preview;
mod query;
mod rows;
mod rules;
mod saved;
mod settings;
mod shelf;
mod sources;
#[cfg(test)]
mod tests;
mod writing;

#[cfg(not(target_family = "wasm"))]
pub(crate) use database::{FIRST_READ, TABLES};
pub use emoji::CALLS as EMOJI;
pub use people::CALLS as PEOPLE;
pub use rows::CALLS as ROWS;
pub use settings::CALLS as SETTINGS;
pub use writing::CALLS as WRITING;

use crate::blocks::Block;
use crate::running::{Core, Engine};
use crate::spaces::room::RoomFile;
use crate::time::{Ahead, Calendar};
use crate::{calls, json, names, wire};
use ask::Ask;
use index::{Blocked, Index};
pub use query::{SearchField, SearchFilter, SearchKind};
use query::{Today, id};
use rows::SearchRow;
use rules::Fill;
use saved::{Library, Spec};
pub use saved::{SearchEffect, SearchTrigger};
use shelf::Source;
use std::collections::HashMap;

wire! {
    /// Somewhere messages and files are looked for: a conversation, a chat of another network, a space, or with no name the
    /// person's own files.
    pub struct SearchPlace {
        /// What the app knows it by, and calls it.
        pub name: String,
        pub title: String,
        /// The conversation it is, where the core has that, and the room of a space.
        pub chat: Option<i64>,
        pub room: Option<String>,
        /// Who the person is in that room.
        pub me: String,
        /// What the space is made from that its files are in.
        pub seed: String,
        pub network: String,
        pub network_name: String,
        /// Which account there, where the network has any.
        pub account: String,
        /// Whether it is a conversation, of two or of a group, whose messages have no names of their own.
        pub is_conversation: bool,
        pub is_group: bool,
        pub group: Option<String>,
        /// Who else is in it: of a network's chats only in one of two.
        pub people: Vec<SearchPerson>,
        /// The part of the chat list that it is in.
        pub tag: Option<SearchFilter>,
        /// When the last message that was read was written, and whether the last of all is unread.
        pub read_to: i64,
        pub unread: bool,
        /// Whether nothing in it is for a saved search, as where someone is blocked.
        pub is_apart: bool,
        /// Whether it is looked through only where a search is narrowed to it, as one that was put away.
        pub is_aside: bool,
    }
    /// Someone in a conversation, by their address there and what they are called.
    pub struct SearchPerson {
        pub address: String,
        pub name: String,
    }
    /// Those who are blocked on a network, by their addresses there.
    pub struct SearchBlocked {
        pub network: String,
        pub who: Vec<String>,
    }
    /// What the app has of a place: its last messages, or all of them, or its files.
    pub struct SearchContent {
        pub place: String,
        pub messages: Vec<SearchMessage>,
    }
    pub struct SearchMessage {
        /// What its place knows it by; `latest` for the last one, where the app has no more of them, and `draft` for one not
        /// sent. Of a file `file:`, what its space is made from, `:` and its id.
        pub key: String,
        pub at: i64,
        /// The address of who wrote it, `self` for the person, empty where that is not known. And their name.
        pub who: String,
        pub name: String,
        /// What it says, as a list shows it. Of a file its name.
        pub text: String,
        /// The names of its files. Of a file what else it is found by.
        pub files: Vec<String>,
        pub has_image: bool,
        pub unread: bool,
        /// Whether it is none that a saved search may take: one that was not sent, or tells of someone who joined.
        pub is_apart: bool,
        pub is_file: bool,
    }

    /// A search as it was typed.
    pub struct SearchSpec {
        pub text: String,
        /// What it finds has any of the values of a field, and of every field.
        pub filters: Vec<SearchFilter>,
        pub kind: SearchKind,
        /// Whether it goes through more of the chats that the core does not have.
        pub deep: bool,
        /// The one place it looks in.
        pub scope: Option<String>,
    }
    /// What is asked for as someone types.
    pub struct SearchAsk<'a> {
        pub spec: SearchSpec,
        /// Only what was given a reminder, or is in the digest.
        pub only: Option<SearchEffect>,
        /// The field whose values are asked for instead, and what was typed to find one.
        pub picking: Option<SearchField>,
        pub needle: &'a str,
        /// The saved search that is asked for instead, to see what it would do.
        pub trying: Option<&'a str>,
        /// Whether it is asked again for what is new, and what was found stays until all of that is here.
        pub again: bool,
        /// All else that may be found, each in the group of its [`SearchKind`]. They count where a search is not narrowed.
        pub rows: Vec<SearchRow<'a>>,
    }
    /// A message or a file that was found.
    pub struct SearchHit {
        /// Its place, by the app's name, and what that knows it by.
        pub place: String,
        pub key: String,
        pub at: i64,
        pub who: String,
        pub name: String,
        pub words: String,
        pub is_file: bool,
        /// All of the file, where it was sent with a message that the core has.
        pub file: Option<RoomFile>,
        pub is_draft: bool,
        /// Whether it can be tagged and be reminded of.
        pub can_keep: bool,
        /// The person's own tags on it.
        pub tags: Vec<String>,
        /// When to remind of it, or when that was, below zero.
        pub reminder: Option<i64>,
        pub in_digest: bool,
    }
    /// A value that a search can be narrowed to, and how much it would find then.
    pub struct SearchValue {
        pub filter: SearchFilter,
        pub count: u32,
        /// A place where it is found.
        pub place: String,
        /// The newest of what it would find.
        pub newest: Vec<SearchHit>,
    }
    /// Someone who may have written the last message of a chat. That is known once all of it is read.
    pub struct SearchUnsure {
        pub place: String,
        pub filter: SearchFilter,
    }
    pub struct SearchAnswer {
        /// The number of the question.
        pub ask: u32,
        /// What was typed, without the filters in it, and those.
        pub text: String,
        pub filters: Vec<SearchFilter>,
        /// The field whose values are given: one is being picked, or typed.
        pub picking: Option<SearchField>,
        /// The best that were found: a row of the question by its place there, and after those the `hits`.
        pub places: Vec<u32>,
        pub hits: Vec<SearchHit>,
        /// How many there are, with those left out. Of a saved search that is tried, how many it would do anything to, and
        /// how many others it finds.
        pub total: u32,
        pub others: u32,
        pub values: Vec<SearchValue>,
        pub unsure: Vec<SearchUnsure>,
        /// Whether everything was here to be looked through, and whether something could not be read.
        pub whole: bool,
        pub failed: bool,
    }

    /// A search that was saved.
    pub struct SavedSearch {
        pub name: String,
        pub spec: SearchSpec,
        /// Whether the place it looks in is not there now.
        pub is_lost: bool,
        pub trigger: SearchTrigger,
        pub effect: Option<SearchEffect>,
        /// Whether it runs on its own.
        pub is_on: bool,
    }
    /// All that is kept of a person's searches.
    pub struct SearchLibrary {
        /// Whether it made sense. Where it did not nothing is saved over it.
        pub readable: bool,
        pub searches: Vec<SavedSearch>,
        /// Every tag of their own.
        pub tags: Vec<String>,
        pub reminders: u32,
        pub digest: u32,
        pub can_undo: bool,
        /// Whether any search runs on its own: the core is to be told then when anything that is searched changes.
        pub runs: bool,
    }
}

names! {
    /// What became of a search that was to be saved under a name.
    pub enum SearchNamed { Saved, Empty, Long, Taken }
}

calls! {
    turn {
        /// Begins for an account, with what is kept of its searches. An app that is locked is nobody's, whose `profile` is
        /// empty.
        pub fn search_begin(core: &mut Core, profile: &str, calendar: Vec<Ahead>) {
            let name = if profile.is_empty() { String::new() } else { format!("{KEPT}{}", id(json!([profile]))) };
            let library = Library::read(core.kept(&name));
            core.search.library = Library::default();
            search_end(core);
            core.none_later(TIMERS);
            tell(core, "", Vec::new(), Vec::new());
            let search = &mut *core.search;
            (search.name, search.library, search.calendar, search.is_saved_news) = (name, library, Calendar(calendar), true);
            rules::plan(core);
        }
        /// The app is out of sight, or back: nothing runs on its own then.
        pub fn search_rest(core: &mut Core, on: bool) {
            core.search.rests = on;
            rules::plan(core);
        }

        /// Tells every place there is to look in, in place of those told before, what the person is called in them, and who is
        /// blocked besides friends.
        pub fn search_places(core: &mut Core, you: &str, blocked: Vec<SearchBlocked>, places: Vec<SearchPlace>) {
            tell(core, you, blocked, places);
        }
        /// Hands over what the app has of these places, in place of what it handed over before.
        pub fn search_hand(core: &mut Core, all: Vec<SearchContent>) {
            for it in all {
                if sources::hand(&mut core.search, Source::Handed, &it.place, it.messages) {
                    rules::is_other(core, &it.place);
                }
            }
        }
        /// Something that is searched is another now. It is asked for soon ([`search_fill`](crate::running::search_fill)).
        pub fn search_news(core: &mut Core) {
            rules::news(core);
        }

        /// Asks something under a number, instead of what was asked before. `search_answer` has the answer, more than once
        /// where not everything is here yet.
        pub fn search_ask(core: &mut Core, number: u32, ask: SearchAsk) {
            ask::begin(core, number, ask);
        }
        /// Nobody searches any more.
        pub fn search_end(core: &mut Core) {
            let search = &mut *core.search;
            (search.ask, search.answer) = (None, None);
            rules::empty(search);
        }

        /// Saves a search under a name.
        pub fn search_save(core: &mut Core, name: &str, spec: SearchSpec) -> SearchNamed {
            let spec = core.search.spec(spec);
            let named = core.search.library.save(name, spec);
            changed(core);
            named
        }
        pub fn search_delete(core: &mut Core, name: &str) {
            core.search.library.delete(name);
            changed(core);
        }
        /// Says what a saved search runs on and does. It is stopped until it is started again.
        pub fn search_set(core: &mut Core, name: &str, trigger: SearchTrigger, effect: Option<SearchEffect>) {
            core.search.library.set(name, trigger, effect);
            changed(core);
        }
        /// Has a saved search run on its own from now on, or no more.
        pub fn search_start(core: &mut Core, name: &str, on: bool) {
            let since = on.then_some(core.now);
            core.search.library.begin(name, since);
            changed(core);
        }
        /// Does what the saved search that is tried does to all that it finds, and says to how many that is.
        pub fn search_apply(core: &mut Core) -> u32 {
            ask::apply(core)
        }
        /// Takes back all that the last of these did.
        pub fn search_undo(core: &mut Core) {
            core.search.library.undo();
            changed(core);
        }
        /// Gives something that was found a tag of the person's own, or takes that away.
        pub fn search_tag(core: &mut Core, place: &str, key: &str, tag: &str) {
            ask::with(core, place, key, |library, it, _| library.tag(&it.id, tag, it.place.as_deref()));
        }
        /// Reminds of something that was found, or puts it in the digest; or takes it out of there.
        pub fn search_mark(core: &mut Core, place: &str, key: &str, effect: SearchEffect, on: bool) {
            ask::with(core, place, key, |library, it, today| {
                if on {
                    library.apply(effect, std::slice::from_ref(it), today);
                } else {
                    library.drop(&it.id, effect);
                }
            });
        }
    }
    feed {
        /// What was found.
        pub fn search_answer(core: &Core, first: bool) -> Option<SearchAnswer> {
            core.search.answer.clone().filter(|_| first || core.search.is_answer_news)
        }
        /// The person's searches.
        pub fn search_library(core: &Core, first: bool) -> Option<SearchLibrary> {
            (first || core.search.is_saved_news).then(|| core.search.saved())
        }
    }
}

/// What the library is kept under, before what tells whose it is.
const KEPT: &str = "local_search_v1_";
const TIMERS: &str = "search: ";

#[derive(Default)]
pub struct Search {
    index: Index,
    /// Whether that is in the device's database.
    is_open: bool,
    library: Library,
    /// What that is kept under. Empty where it is nobody's.
    name: String,
    calendar: Calendar,
    rests: bool,
    you: String,
    /// Where there is anything to find, by the app's names.
    places: HashMap<String, SearchPlace>,
    blocked: Blocked,
    handed: sources::Handed,
    fill: Fill,
    ask: Option<Ask>,
    runs: rules::Runs,
    answer: Option<SearchAnswer>,
    is_answer_news: bool,
    is_saved_news: bool,
}

impl Engine for Search {
    fn commit(&mut self) -> Vec<Block> {
        self.index.commit();
        Vec::new()
    }
    fn settle(&mut self) {
        (self.is_answer_news, self.is_saved_news) = (false, false);
    }
}

impl Search {
    fn today(&self, now: i64) -> Today {
        Today::of(&self.calendar, now)
    }

    /// A search with its place as it is kept, and as the app knows it.
    fn spec(&self, it: SearchSpec) -> Spec {
        let scope = it.scope.map(|name| self.places.get(&name).map_or(name, SearchPlace::id));
        Spec::new(&it.text, it.filters, it.kind, it.deep, scope)
    }
    fn place_of(&self, id: &str) -> Option<&SearchPlace> {
        self.places.values().find(|it| it.id() == id)
    }

    fn saved(&self) -> SearchLibrary {
        let library = &self.library;
        let search = |it: &saved::Saved| {
            let place = it.spec.scope.as_deref().map(|id| self.place_of(id));
            SavedSearch {
                name: it.name.clone(),
                spec: SearchSpec {
                    text: it.spec.text.clone(),
                    filters: it.spec.filters.clone(),
                    kind: it.spec.kind,
                    deep: it.spec.is_deep,
                    scope: place.map(|it| it.map_or_else(String::new, |it| it.name.clone())),
                },
                is_lost: place.is_some_and(|it| it.is_none()),
                trigger: it.trigger,
                effect: it.effect,
                is_on: it.since.is_some(),
            }
        };
        SearchLibrary {
            readable: !library.is_unreadable,
            searches: library.searches.iter().map(search).collect(),
            tags: library.labels().into_iter().map(Into::into).collect(),
            reminders: library.reminders.len() as u32,
            digest: library.digest.len() as u32,
            can_undo: library.can_undo(),
            runs: library.runs(),
        }
    }
}

/// The device's database is open, or closed: what is found is kept in it, and else begun again.
pub fn opened(core: &mut Core) {
    #[cfg(not(target_family = "wasm"))]
    if let (Some(database), false) = (&core.database, core.search.is_open) {
        core.search.index = Index::in_database(database.clone());
        core.search.is_open = true;
        rules::empty(&mut core.search);
        rules::news(core);
    }
    sources::check(core);
}
pub fn closed(core: &mut Core) {
    let search = &mut *core.search;
    (search.index, search.is_open) = (Index::default(), false);
    search.places.clear();
    rules::empty(&mut core.search);
}

/// Has what is found follow what this turn changed.
pub fn follow(core: &mut Core) {
    if sources::follow(core) {
        rules::news(core);
    }
}

fn tell(core: &mut Core, you: &str, blocked: Vec<SearchBlocked>, places: Vec<SearchPlace>) {
    let blocked = blocked.into_iter().map(|it| (it.network, it.who.into_iter().collect())).collect();
    let is_less = sources::block(core, blocked) | sources::tell(core, you, places);
    if is_less {
        ask::look_again(core);
    }
    core.search.is_saved_news = true;
    rules::read_on(core);
}

/// Something in the library is another now: it is kept, and what goes by it done again.
fn changed(core: &mut Core) {
    let Some(kept) = core.search.library.changed() else { return };
    let name = core.search.name.clone();
    if !name.is_empty() {
        core.keep(&name, kept);
    }
    core.search.is_saved_news = true;
    ask::look_again(core);
    rules::plan(core);
}
