//! Topics a person follows across chats. A topic keeps which messages it is made of and never their words: those are looked up
//! again each time, and are not shown where they are gone, or are others now. A code to sign in with is in no topic.
use crate::crypto::sha256;
use crate::files::hex;
use crate::json::{Json, Map};
use crate::strangers::codes;
use crate::text::units;
use crate::{json, wire};
use std::collections::HashSet;

/// How long a topic's name may be.
const NAME: usize = 80;
/// How many messages a topic remembers that were not wanted in it.
const DISMISSED: usize = 200;
/// Between a topic's name and a message's, among the lines the person's devices share.
const BETWEEN: char = '\u{1f}';

fn digest(of: Vec<Json>) -> String {
    hex(&sha256(Json::List(of).to_string().as_bytes()))
}

fn owned(it: &Json) -> Option<String> {
    it.str().map(str::to_owned)
}

wire! {
/// Which message it is, and what it said, as hashes.
pub struct TopicReference {
    pub provider: String,
    pub scope: String,
    pub chat: String,
    pub message: String,
    pub at: i64,
    pub revision: String,
    /// The same as long as it is the same message, and as long as it says the same.
    pub id: String,
    pub version: String,
}
}
pub type Ref = TopicReference;

/// Where a message was found. Each kind is named by what makes it the same one on another day, or on another device.
pub enum Place<'a> {
    /// `friend` is the hub id of the one person it is with, where they are a friend.
    Text {
        group: Option<&'a str>,
        people: Vec<&'a str>,
        friend: Option<&'a str>,
    },
    /// `versions` is how many earlier forms of it are known.
    Linked {
        network: &'a str,
        account: &'a str,
        versions: usize,
    },
    Space {
        room: &'a str,
    },
    /// Words of a recorded call: the chat is the recording, and the message its beginning and end in it.
    Call {
        room: &'a str,
    },
}

pub struct Said<'a> {
    pub chat: &'a str,
    pub id: &'a str,
    pub at: i64,
    pub from: &'a str,
    pub mine: bool,
    pub words: &'a str,
    /// Whether it was edited; in a space, when.
    pub edited: Json,
}

impl Ref {
    pub fn of(place: Place, it: &Said) -> Self {
        let (provider, scope, revision) = match place {
            Place::Text { group, people, friend } => {
                let people = if group.is_some() { Vec::new() } else { people };
                let mut scope = vec![group.into()];
                scope.extend(people.into_iter().map(Json::from));
                scope.extend([friend.into(), it.from.into(), it.mine.into()]);
                let scope = digest(scope);
                let revision = vec![scope.as_str().into(), it.words.into(), it.edited.clone()];
                ("text", scope, revision)
            }
            Place::Linked { network, account, versions } => {
                let scope = digest(vec![network.into(), account.into(), it.from.into(), it.mine.into()]);
                let revision = vec![scope.as_str().into(), it.words.into(), it.edited.clone(), (versions as i64).into()];
                (network, scope, revision)
            }
            Place::Space { room } => {
                let revision = vec![room.into(), it.from.into(), it.words.into(), it.edited.clone()];
                ("space", digest(vec![room.into(), it.from.into()]), revision)
            }
            Place::Call { room } => {
                let scope = digest(vec![room.into(), it.chat.into(), it.from.into()]);
                ("call", scope, vec![it.chat.into(), it.id.into(), it.words.into()])
            }
        };
        Self::new(provider.into(), scope, it.chat.into(), it.id.into(), it.at, digest(revision))
    }

    fn new(provider: String, scope: String, chat: String, message: String, at: i64, revision: String) -> Self {
        let id = digest([&provider, &scope, &chat, &message].map(|it| it.as_str().into()).into_iter().chain([at.into()]).collect());
        let version = digest(vec![id.as_str().into(), revision.as_str().into()]);
        Self { provider, scope, chat, message, at, revision, id, version }
    }

    pub(super) fn read(it: &Json) -> Option<Self> {
        let [provider, scope, chat, message, at, revision] = it.list()? else { return None };
        Some(Self::new(owned(provider)?, owned(scope)?, owned(chat)?, owned(message)?, at.int()?, owned(revision)?))
    }

    pub(super) fn written(&self) -> Json {
        let [provider, scope, chat, message, revision] =
            [&self.provider, &self.scope, &self.chat, &self.message, &self.revision].map(|it| it.as_str());
        json!([provider, scope, chat, message, self.at, revision])
    }

    /// Whether the person's other devices can find it: their texts have other names there, and their recordings are not there.
    fn shared(&self) -> bool {
        self.provider != "text" && self.provider != "call"
    }

    fn line(&self, topic: &str) -> String {
        format!("r:{topic}{BETWEEN}{}", &self.id[..24])
    }
}

/// Whether somebody's words may be in a topic, or quoted beside one.
pub fn may_be_in(words: &str) -> bool {
    !units::trim(words).is_empty() && !codes::may_hold(words)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Topic {
    pub name: String,
    pub refs: Vec<Ref>,
    /// What the person confirmed: that the second of these replaced the first, each by its version.
    pub change: Option<(String, String)>,
    /// Whether more is looked for.
    pub suggests: bool,
    /// Versions of what was not wanted in it, the last first. One that is edited since may be.
    pub dismissed: Vec<String>,
}

impl Topic {
    fn read(it: &Json) -> Option<Self> {
        let change = it.get("change").and_then(Json::list).and_then(|it| if let [a, b] = it { Some((owned(a)?, owned(b)?)) } else { None });
        let dismissed = match it.get("dismissed") {
            None | Some(Json::Null) => &[],
            Some(all) => all.list()?,
        };
        let refs = it.get("refs")?.list()?.iter().map(Ref::read).collect::<Option<_>>()?;
        let suggests = it.get("suggest").and_then(Json::bool) != Some(false);
        Some(Self { name: owned(it.get("name")?)?, refs, change, suggests, dismissed: dismissed.iter().filter_map(owned).collect() })
    }

    pub(super) fn written(&self) -> Json {
        let refs: Vec<Json> = self.refs.iter().map(Ref::written).collect();
        let mut it = Map::default();
        it.set("name", self.name.as_str());
        it.set("refs", refs);
        if let Some((earlier, later)) = &self.change {
            it.set("change", json!([earlier.as_str(), later.as_str()]));
        }
        if !self.suggests {
            it.set("suggest", false);
        }
        if !self.dismissed.is_empty() {
            it.set("dismissed", self.dismissed.iter().map(|it| it.as_str().into()).collect::<Vec<Json>>());
        }
        it.into()
    }

    fn named(name: &str, refs: Vec<Ref>, suggests: bool) -> Self {
        Self { name: name.into(), refs, change: None, suggests, dismissed: Vec::new() }
    }

    fn has(&self, version: &str) -> bool {
        self.refs.iter().any(|it| it.version == version)
    }

    /// A change is confirmed only while both its messages are here and say what they said.
    fn settle(&mut self) {
        self.change = self.change.take_if(|(a, b)| self.refs.iter().any(|it| it.version == *a) && self.refs.iter().any(|it| it.version == *b));
    }
}

/// Where a message is looked up again: what it is now, or nothing where it is gone or may not be shown.
pub type Now<'a> = &'a dyn Fn(&Ref) -> Option<Ref>;

fn unchanged(it: &Ref, now: Now) -> bool {
    now(it).is_some_and(|now| now.id == it.id && now.version == it.version)
}

/// All the topics of an account, the one that was changed last first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Topics(pub Vec<Topic>);

impl Topics {
    /// None where the text is not to be read, which is not the same as following nothing.
    pub fn read(text: &str) -> Option<Self> {
        Json::read(text)?.list()?.iter().map(Topic::read).collect::<Option<_>>().map(Self)
    }

    pub fn written(&self) -> String {
        Json::List(self.0.iter().map(Topic::written).collect()).to_string()
    }

    /// The key it is kept under: one for each account, by its hub id and address.
    pub fn key(id: &str, address: Option<&str>) -> String {
        format!("local_topics_v1_{}", digest(vec![id.into(), address.into()]))
    }

    pub fn named(&self, name: &str) -> Option<&Topic> {
        self.0.iter().find(|it| it.name == name)
    }

    fn save(&mut self, topic: Topic) {
        self.0.retain(|it| it.name != topic.name);
        if !topic.refs.is_empty() {
            self.0.insert(0, topic);
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.0.retain(|it| it.name != name);
    }

    /// Takes a message out of a topic, for as long as it says the same.
    pub fn take_out(&mut self, name: &str, it: &Ref) {
        let Some(mut topic) = self.named(name).cloned() else { return };
        topic.refs.retain(|had| had.id != it.id);
        topic.settle();
        self.save(topic);
        self.dismiss(name, &it.version);
    }

    /// Whether more is looked for, for a topic.
    pub fn suggest(&mut self, name: &str, on: bool) {
        if let Some(topic) = self.named(name).cloned() {
            self.save(Topic { suggests: on, ..topic });
        }
    }

    /// Does not suggest this for the topic again, as long as it says the same.
    pub fn dismiss(&mut self, name: &str, version: &str) {
        let Some(mut topic) = self.named(name).cloned() else { return };
        topic.dismissed.truncate(DISMISSED - 1);
        topic.dismissed.retain(|it| it != version);
        topic.dismissed.insert(0, version.into());
        self.save(topic);
    }

    fn may_add(topic: &Topic, it: &Ref) -> bool {
        topic.suggests && !topic.dismissed.contains(&it.version)
    }

    /// Puts a message into a topic, and makes the topic where there is none. One that was only suggested goes into one that
    /// still asks for more. It has to say yet what the person saw.
    pub fn attach(&mut self, name: &str, it: Ref, suggested: bool, now: Now) -> bool {
        let name = units::trim(name);
        let had = self.named(name).cloned();
        let wanted = !suggested || had.as_ref().is_some_and(|topic| Self::may_add(topic, &it));
        if name.is_empty() || units::length(name) > NAME || !wanted || !unchanged(&it, now) {
            return false;
        }
        let mut topic = had.unwrap_or_else(|| Topic::named(name, Vec::new(), true));
        topic.refs.retain(|one| one.id != it.id);
        topic.refs.push(it);
        topic.refs.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        self.save(topic);
        true
    }

    /// Takes what a message of a topic says since it was edited, which the person has seen.
    pub fn review(&mut self, name: &str, it: Ref, now: Now) -> bool {
        let Some(mut topic) = self.named(name).cloned() else { return false };
        let Some(had) = topic.refs.iter_mut().find(|had| had.id == it.id) else { return false };
        if !unchanged(&it, now) {
            return false;
        }
        *had = it;
        topic.settle();
        self.save(topic);
        true
    }

    /// Notes that what the first said was replaced by what the second says. The second may be one that was suggested.
    pub fn confirm(&mut self, name: &str, before: Ref, after: Ref, suggested: bool, now: Now) -> bool {
        let Some(mut topic) = self.named(name).cloned() else { return false };
        let has = |it: &Ref| topic.refs.iter().any(|one| one.id == it.id);
        let may = has(&before) && (has(&after) || suggested && Self::may_add(&topic, &after));
        if !may || before.at >= after.at || !unchanged(&before, now) || !unchanged(&after, now) {
            return false;
        }
        topic.change = Some((before.version.clone(), after.version.clone()));
        for it in [before, after] {
            match topic.refs.iter_mut().find(|one| one.id == it.id) {
                Some(had) => *had = it,
                None => topic.refs.push(it),
            }
        }
        topic.refs.sort_by_key(|it| it.at);
        self.save(topic);
        true
    }

    pub fn undo(&mut self, name: &str) {
        if let Some(topic) = self.named(name).cloned() {
            self.save(Topic { change: None, ..topic });
        }
    }

    /// Whether the person may write to whoever they told `to`, an earlier message of theirs, that this has changed: the change
    /// is still the one they confirmed, and all three messages are as they were.
    pub fn may_tell(&self, name: &str, change: &(String, String), to: &Ref, now: Now) -> bool {
        let Some(topic) = self.named(name).filter(|topic| topic.change.as_ref() == Some(change) && topic.has(&to.version)) else { return false };
        let of = |version: &str| topic.refs.iter().find(|it| it.version == version);
        let (Some(earlier), Some(later)) = (of(&change.0), of(&change.1)) else { return false };
        earlier.at < later.at && to.at < later.at && [earlier, later, to].into_iter().all(|it| unchanged(it, now))
    }

    /// The topics as the lines that the person's devices share.
    pub fn lines(&self) -> Map {
        let mut lines = Map::default();
        for topic in self.0.iter().filter(|topic| topic.refs.iter().any(Ref::shared)) {
            lines.set(&format!("t:{}", topic.name), json!({"suggest": topic.suggests}));
            for it in topic.refs.iter().filter(|it| it.shared()) {
                lines.set(&it.line(&topic.name), it.written());
            }
        }
        lines
    }

    /// Takes the lines as the devices have them together, with nothing for one that was taken away. What only this device
    /// can have in a topic stays in it.
    pub fn take(&mut self, lines: &Map) {
        let (mut refs, mut suggest, mut gone) = (Vec::<(&str, Vec<Ref>)>::new(), Vec::new(), HashSet::new());
        for (key, value) in &lines.0 {
            let (name, short) = if let Some(name) = key.strip_prefix("t:") {
                suggest.extend(value.get("suggest").and_then(Json::bool).map(|on| (name, on)));
                (name, None)
            } else if let Some((name, short)) = key.strip_prefix("r:").and_then(|key| key.rsplit_once(BETWEEN)).filter(|(name, _)| !name.is_empty()) {
                if *value == Json::Null {
                    gone.insert(key.as_str());
                    continue;
                }
                (name, Some(short))
            } else {
                continue;
            };
            let it = short.and_then(|short| Ref::read(value).filter(|it| it.shared() && it.id.starts_with(short)));
            if short.is_some() && it.is_none() {
                continue;
            }
            match refs.iter_mut().find(|(one, _)| *one == name) {
                Some((_, all)) => all.extend(it),
                None => refs.push((name, it.into_iter().collect())),
            }
        }
        let asks = |name: &str| suggest.iter().rev().find(|(one, _)| *one == name).map(|(_, on)| *on);
        let refs = refs.into_iter().map(|(name, refs)| (name.to_owned(), refs)).collect();
        self.join(refs, &asks, &|name, it| gone.contains(it.line(name).as_str()));
    }

    pub(super) fn join(&mut self, mut refs: Vec<(String, Vec<Ref>)>, asks: &dyn Fn(&str) -> Option<bool>, gone: &dyn Fn(&str, &Ref) -> bool) {
        for topic in &mut self.0 {
            topic.refs.retain(|it| !gone(&topic.name, it));
            if let Some(at) = refs.iter().position(|(name, _)| *name == topic.name) {
                for it in refs.remove(at).1 {
                    if topic.refs.iter().all(|had| had.id != it.id) {
                        topic.refs.push(it);
                    }
                }
            }
            topic.settle();
            topic.suggests = asks(&topic.name).unwrap_or(topic.suggests);
        }
        self.0.extend(refs.into_iter().map(|(name, refs)| Topic::named(&name, refs, asks(&name).unwrap_or(true))));
        self.0.retain(|topic| !topic.refs.is_empty());
    }
}
