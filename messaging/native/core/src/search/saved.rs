//! What a person has saved of their searches: the searches themselves, which may run on their own, and the tags, reminders
//! and digest their messages are in. Messages are named here by an id that tells nothing of them ([`super::query::id`]).
use super::SearchNamed;
use super::query::{Field, Filter, SearchKind, Today, folded, name_of};
use crate::json::{Json, Map};
use crate::text::units;
use crate::{json, names};
use std::collections::{HashMap, HashSet};

/// A search as it was typed.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub text: String,
    pub filters: Vec<Filter>,
    pub kind: SearchKind,
    /// Whether it goes through all that is held of each chat.
    pub is_deep: bool,
    /// The one place it looks in.
    pub scope: Option<String>,
    rest: Map,
}

impl Spec {
    /// Narrows it to one value more.
    pub fn narrow(&mut self, filter: Filter) {
        if !self.filters.iter().any(|it| it.is(&filter)) {
            self.filters.push(filter);
        }
    }

    pub fn new(text: &str, filters: Vec<Filter>, kind: SearchKind, is_deep: bool, scope: Option<String>) -> Self {
        Self { text: text.into(), filters, kind, is_deep, scope, rest: Map::default() }
    }

    fn read(it: &Json) -> Option<Self> {
        let filter = |it: &Json| {
            let [field, id, label, ..] = it.list()? else { return None };
            Some(Filter::new(Field::named(field.str()?)?, id.str()?, &label.text()?))
        };
        let kind = SearchKind::named(it.get_str("k")?)?;
        let is_deep = it.get("d").is_some_and(|it| it.bool() == Some(true));
        let scope = maybe(it, "s", |it| it.str().map(Into::into))?;
        let rest = it.rest(&["q", "f", "k", "d", "s"]);
        let mut read = Self { text: it.get_text("q")?, filters: Vec::new(), kind, is_deep, scope, rest };
        it.get("f")?.list()?.iter().map(filter).collect::<Option<Vec<_>>>()?.into_iter().for_each(|it| read.narrow(it));
        Some(read)
    }

    fn write(&self) -> Json {
        let filters: Vec<_> = self.filters.iter().map(|it| json!([name_of(it.field), &*it.id, &*it.label])).collect();
        with_rest(json!({"q": &*self.text, "f": filters, "k": name_of(self.kind), "d": self.is_deep, "s": self.scope.clone()}), &self.rest)
    }
}

names! {
    /// What a saved search runs on.
    pub enum SearchTrigger {
        /// The person's word.
        Manual,
        /// Anything new that it finds.
        Arrival,
        /// Nine in the morning, Monday to Friday.
        Weekday,
    }
    /// What is done with each message it finds.
    pub enum SearchEffect {
        /// It is tagged Review.
        Review,
        /// The person is reminded of it at nine the next morning.
        Remind,
        Digest,
    }
}
pub use {SearchEffect as Effect, SearchTrigger as Trigger};

/// The tag that a search gives what it finds.
const REVIEW: &str = "Review";

pub struct Saved {
    pub name: String,
    pub spec: Spec,
    pub trigger: Trigger,
    pub effect: Option<Effect>,
    /// Since when it runs on its own. None where it does not.
    pub since: Option<i64>,
    /// When it last ran on a weekday.
    last: Option<i64>,
    /// What it has found since, by when that was written, so that none of it is new again.
    seen: Ordered<i64>,
    rest: Map,
}

impl Saved {
    fn read(it: &Json) -> Option<Self> {
        let whole = |key| maybe(it, key, Json::int);
        Some(Self {
            name: it.get_text("name")?,
            spec: Spec::read(it.get("spec")?)?,
            trigger: Trigger::named(it.get_str("trigger")?)?,
            effect: maybe(it, "effect", |it| Effect::named(it.str()?))?,
            since: whole("since")?,
            last: whole("last")?,
            seen: Ordered::read(it.get("seen")?, Json::int)?,
            rest: it.rest(&["name", "spec", "trigger", "effect", "since", "last", "seen"]),
        })
    }

    fn write(&self) -> Json {
        let effect = self.effect.map(name_of);
        let it = json!({
            "name": &*self.name, "spec": self.spec.write(), "trigger": name_of(self.trigger), "effect": effect,
            "since": self.since, "last": self.last, "seen": self.seen.write(|at| (*at).into()),
        });
        with_rest(it, &self.rest)
    }

    /// Whether it is to run on its own now.
    pub fn is_due(&self, now: i64, today: &Today) -> bool {
        let morning = today.nines[0];
        let (Some(since), Some(_)) = (self.since, self.effect) else { return false };
        match self.trigger {
            Trigger::Manual => false,
            Trigger::Arrival => true,
            Trigger::Weekday => today.weekday <= 5 && now >= morning && since <= morning && self.last.unwrap_or(0) < morning,
        }
    }
}

/// A message that a search found.
pub struct Target {
    pub id: String,
    pub at: i64,
    /// The chat to look for it in later, where its messages are known by their words.
    pub place: Option<String>,
}

/// All of it, for one account on this device.
#[derive(Default)]
pub struct Library {
    pub searches: Vec<Saved>,
    pub tags: Ordered<Vec<String>>,
    /// The chats that messages known by their words are in.
    places: Ordered<String>,
    /// When to remind of each, or when that was, below zero.
    pub reminders: Ordered<i64>,
    pub digest: Ordered<()>,
    /// What the last run did, for that to be taken back.
    done: Vec<(Effect, String)>,
    rest: Map,
    /// Whether what was kept made no sense. It is then left as it is, and nothing is saved.
    pub is_unreadable: bool,
    is_changed: bool,
}

const KEPT: [&str; 5] = ["searches", "tags", "threads", "reminders", "digest"];

impl Library {
    /// From what was kept, which is empty the first time.
    pub fn read(kept: &str) -> Self {
        if kept.is_empty() {
            return Self::default();
        }
        let read = Json::read(kept).and_then(|it| {
            let labels = |it: &Json| {
                let mut labels: Vec<String> = Vec::new();
                for label in it.list()? {
                    let label = label.text()?;
                    if !labels.iter().any(|it| *it == label) {
                        labels.push(label.into());
                    }
                }
                Some(labels)
            };
            let mut digest = Ordered::default();
            for id in it.get("digest")?.list()? {
                digest.set(id.str()?, ());
            }
            Some(Self {
                searches: it.get("searches")?.list()?.iter().map(Saved::read).collect::<Option<_>>()?,
                tags: Ordered::read(it.get("tags")?, labels)?,
                places: maybe(&it, "threads", |it| Ordered::read(it, |it| it.str().map(Into::into)))?.unwrap_or_default(),
                reminders: Ordered::read(it.get("reminders")?, Json::int)?,
                digest,
                rest: it.rest(&KEPT),
                ..Self::default()
            })
        });
        read.unwrap_or_else(|| Self { is_unreadable: true, ..Self::default() })
    }

    /// What is to be kept in place of what was, where anything changed.
    pub fn changed(&mut self) -> Option<String> {
        if !std::mem::take(&mut self.is_changed) || self.is_unreadable {
            return None;
        }
        let Self { searches, places, tags, reminders, digest, .. } = self;
        places.all.retain(|id, _| tags.has(id) || reminders.has(id) || digest.has(id));
        let it = json!({
            "searches": searches.iter().map(Saved::write).collect::<Vec<_>>(),
            "tags": tags.write(|labels| labels.clone().into()),
            "threads": places.write(|place| place.clone().into()),
            "reminders": reminders.write(|at| (*at).into()),
            "digest": digest.in_order().map(|(id, _)| id).collect::<Vec<_>>(),
        });
        Some(with_rest(it, &self.rest).to_string())
    }

    /// Whether a message is in any of it.
    pub fn has(&self, id: &str) -> bool {
        self.tags.has(id) || self.reminders.has(id) || self.digest.has(id)
    }
    pub fn is_empty(&self) -> bool {
        self.tags.all.is_empty() && self.reminders.all.is_empty() && self.digest.all.is_empty()
    }

    pub fn find(&self, name: &str) -> Option<&Saved> {
        self.searches.iter().find(|it| it.name == name)
    }
    fn change(&mut self, name: &str) -> Option<&mut Saved> {
        let it = self.searches.iter_mut().find(|it| it.name == name);
        self.is_changed |= it.is_some();
        it
    }
    /// Whether any search runs on its own.
    pub fn runs(&self) -> bool {
        self.searches.iter().any(|it| it.since.is_some())
    }

    /// Saves a search, before the others. Its name must be new and no longer than 80 letters.
    pub fn save(&mut self, name: &str, spec: Spec) -> SearchNamed {
        let name = units::trim(name);
        if name.is_empty() {
            return SearchNamed::Empty;
        }
        if units::length(name) > 80 {
            return SearchNamed::Long;
        }
        if self.searches.iter().any(|it| folded(&it.name) == folded(name)) {
            return SearchNamed::Taken;
        }
        let (name, rest) = (name.into(), Map::default());
        self.searches
            .insert(0, Saved { name, spec, trigger: Trigger::Manual, effect: None, since: None, last: None, seen: Ordered::default(), rest });
        self.is_changed = true;
        SearchNamed::Saved
    }

    pub fn delete(&mut self, name: &str) {
        self.is_changed |= self.find(name).is_some();
        self.searches.retain(|it| it.name != name);
    }

    /// Says what a search runs on and what it does, and stops it until it is begun again. One that looks in one place, or
    /// through everything, runs by hand alone.
    pub fn set(&mut self, name: &str, trigger: Trigger, effect: Option<Effect>) {
        let Some(it) = self.change(name) else { return };
        let is_wide = !super::controls::manual_only(it.spec.scope.is_some(), it.spec.is_deep);
        (it.trigger, it.effect) = (if is_wide { trigger } else { Trigger::Manual }, effect);
        (it.since, it.last, it.seen) = (None, None, Ordered::default());
    }

    /// Has a search run on its own from now on, or no more.
    pub fn begin(&mut self, name: &str, since: Option<i64>) {
        if let Some(it) = self.change(name) {
            it.since = since;
        }
    }

    /// Gives a message a tag, or takes it away where it has one that reads the same.
    pub fn tag(&mut self, id: &str, label: &str, place: Option<&str>) {
        let label = units::trim(label);
        self.done.clear();
        self.place(id, place);
        let mut labels = self.tags.get(id).cloned().unwrap_or_default();
        match labels.iter().position(|it| folded(it) == folded(label)) {
            Some(at) => drop(labels.remove(at)),
            None => labels.push(label.into()),
        }
        self.set_tags(id, labels);
        self.is_changed = true;
    }

    fn set_tags(&mut self, id: &str, labels: Vec<String>) {
        if labels.is_empty() { self.tags.remove(id) } else { self.tags.set(id, labels) }
    }

    fn place(&mut self, id: &str, place: Option<&str>) {
        if let Some(place) = place {
            self.places.set(id, place.into());
        }
    }

    /// Every tag of the person's own.
    pub fn labels(&self) -> Vec<&str> {
        let mut seen = HashSet::new();
        self.tags.in_order().flat_map(|(_, labels)| labels).map(|it| &**it).filter(|it| seen.insert(*it)).collect()
    }

    /// The chats that what it knows by their words is in.
    pub fn places(&self) -> HashSet<&str> {
        self.places.all.values().map(|it| &*it.1).collect()
    }
    /// All that something was done to, by what it is known by.
    pub fn all(&self, effect: Effect) -> HashSet<String> {
        match effect {
            Effect::Review => self.tags.all.keys().cloned().collect(),
            Effect::Remind => self.reminders.all.keys().cloned().collect(),
            Effect::Digest => self.digest.all.keys().cloned().collect(),
        }
    }

    /// Whether anything would be done to a message.
    pub fn is_open_to(&self, id: &str, effect: Effect) -> bool {
        match effect {
            Effect::Review => !self.tags.get(id).is_some_and(|labels| labels.iter().any(|it| folded(it) == folded(REVIEW))),
            Effect::Remind => !self.reminders.has(id),
            Effect::Digest => !self.digest.has(id),
        }
    }

    /// Does it to all of these it was not done to before, and says to how many that is.
    pub fn apply<'a>(&mut self, effect: Effect, to: impl IntoIterator<Item = &'a Target>, today: &Today) -> usize {
        if self.is_unreadable {
            return 0;
        }
        let mut done = Vec::new();
        for it in to {
            if !self.is_open_to(&it.id, effect) {
                continue;
            }
            self.place(&it.id, it.place.as_deref());
            match effect {
                Effect::Review => {
                    let labels = self.tags.get(&it.id).into_iter().flatten().cloned().chain([REVIEW.into()]).collect();
                    self.tags.set(&it.id, labels);
                }
                Effect::Remind => self.reminders.set(&it.id, today.nines[1]),
                Effect::Digest => self.digest.set(&it.id, ()),
            }
            done.push((effect, it.id.clone()));
        }
        let count = done.len();
        if count > 0 {
            (self.done, self.is_changed) = (done, true);
        }
        count
    }

    /// Runs a search on its own over all that it finds, where it is due: what is new since it began, or since it last ran.
    pub fn run(&mut self, name: &str, found: &[Target], now: i64, today: &Today) -> usize {
        let it = self.searches.iter_mut().find(|it| it.name == name);
        let Some(it) = it.filter(|it| it.is_due(now, today)) else { return 0 };
        let (Some(since), Some(effect)) = (it.since, it.effect) else { return 0 };
        let mut new = Vec::new();
        for one in found {
            if !it.seen.has(&one.id) && (it.trigger == Trigger::Weekday || one.at > since) {
                it.seen.set(&one.id, one.at);
                new.push(one);
            }
        }
        if it.trigger == Trigger::Weekday {
            it.last = Some(now);
        }
        self.is_changed |= it.trigger == Trigger::Weekday || !new.is_empty();
        self.apply(effect, new, today)
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }
    /// Takes back all that the last run did.
    pub fn undo(&mut self) {
        for (effect, id) in std::mem::take(&mut self.done) {
            match effect {
                Effect::Review => {
                    let labels = self.tags.get(&id).into_iter().flatten().filter(|it| *it != REVIEW).cloned().collect();
                    self.set_tags(&id, labels);
                }
                Effect::Remind => self.reminders.remove(&id),
                Effect::Digest => self.digest.remove(&id),
            }
        }
        self.is_changed = true;
    }

    /// Takes a message out of the reminders or the digest.
    pub fn drop(&mut self, id: &str, effect: Effect) {
        self.done.clear();
        match effect {
            Effect::Review => {}
            Effect::Remind => self.reminders.remove(id),
            Effect::Digest => self.digest.remove(id),
        }
        self.is_changed = true;
    }

    /// How many reminders have come due. Each is told of once.
    pub fn ring(&mut self, now: i64) -> usize {
        let due = self.reminders.all.values_mut().filter(|it| (1..=now).contains(&it.1));
        let count = due.map(|it| it.1 = -it.1).count();
        self.is_changed |= count > 0;
        count
    }

    /// When a reminder or a weekday's search is next due.
    pub fn wake(&self, now: i64, today: &Today) -> Option<i64> {
        let reminders = self.reminders.all.values().map(|it| it.1).filter(|at| *at > 0);
        let is_weekday = self.searches.iter().any(|it| it.since.is_some() && it.trigger == Trigger::Weekday);
        reminders.chain(is_weekday.then(|| today.next_weekday(now))).min()
    }
}

/// What is known of messages by their ids, kept in the order these came.
pub struct Ordered<T> {
    all: HashMap<String, (u64, T)>,
    next: u64,
}

impl<T> Default for Ordered<T> {
    fn default() -> Self {
        Self { all: HashMap::new(), next: 0 }
    }
}

impl<T> Ordered<T> {
    pub fn get(&self, id: &str) -> Option<&T> {
        self.all.get(id).map(|it| &it.1)
    }
    pub fn has(&self, id: &str) -> bool {
        self.all.contains_key(id)
    }
    pub fn len(&self) -> usize {
        self.all.len()
    }
    pub fn in_order(&self) -> impl Iterator<Item = (&str, &T)> {
        let mut all: Vec<_> = self.all.iter().collect();
        all.sort_unstable_by_key(|(_, it)| it.0);
        all.into_iter().map(|(id, it)| (&**id, &it.1))
    }

    /// Puts it where the one before was, or at the end.
    fn set(&mut self, id: &str, it: T) {
        match self.all.get_mut(id) {
            Some(had) => had.1 = it,
            None => {
                self.all.insert(id.into(), (self.next, it));
                self.next += 1;
            }
        }
    }
    fn remove(&mut self, id: &str) {
        self.all.remove(id);
    }

    fn read(it: &Json, one: impl Fn(&Json) -> Option<T>) -> Option<Self> {
        let mut read = Self::default();
        for (id, it) in &it.map()?.0 {
            read.set(id, one(it)?);
        }
        Some(read)
    }
    fn write(&self, one: impl Fn(&T) -> Json) -> Json {
        Map(self.in_order().map(|(id, it)| (id.into(), one(it))).collect()).into()
    }
}

/// What is under a key, where that is there and not null. None where it is something else.
fn maybe<T>(it: &Json, key: &str, read: impl Fn(&Json) -> Option<T>) -> Option<Option<T>> {
    match it.get(key).filter(|it| !it.is_null()) {
        Some(it) => read(it).map(Some),
        None => Some(None),
    }
}

/// What a newer version has written besides these. It is kept, after them.
fn with_rest(it: Json, rest: &Map) -> Json {
    let mut it = it.into_map();
    it.0.extend(rest.0.iter().cloned());
    it.into()
}
