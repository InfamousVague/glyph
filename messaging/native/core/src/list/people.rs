//! Which chats are one person's, as the person said on any of their devices, and the one row those are drawn as.
use super::Row;
use crate::crypto::random;
use crate::files::hex;
use crate::text::units;
use std::collections::HashMap;

/// What stands between two things said in the text they are kept as (`inbox_links`), and between the parts of one: when,
/// of what, and what.
const ITEM: char = '\u{1f}';
const PART: char = '\u{1e}';

/// What was said last of each chat, `m:` and its address: whose it is; and of each person, `v:` and their id: which chat
/// their next message goes to. Nothing where it was taken back. A chat's address is its network and id
/// (`telegram:12`), or `text:` and the one it is with.
#[derive(Clone, Default)]
pub struct Links {
    /// As they are kept.
    text: String,
    said: HashMap<String, Word>,
    people: HashMap<String, Vec<String>>,
    /// The order of each person’s first link.
    order: Vec<String>,
}

#[derive(Clone)]
struct Word {
    /// Which it is in the text.
    place: usize,
    /// In microseconds.
    at: i64,
    value: String,
}

/// The newest of each. Of two said at one time the larger, so that every device ends with the same.
fn words(text: &str) -> HashMap<String, Word> {
    let mut all = HashMap::<String, Word>::new();
    for item in text.split(ITEM) {
        let parts: Vec<_> = item.splitn(4, PART).collect();
        let [at, of, value] = parts[..] else { continue };
        let Ok(at) = units::trim(at).parse() else { continue };
        let place = all.len();
        let had = all.entry(of.into()).or_insert_with(|| Word { place, at, value: value.into() });
        if at.cmp(&had.at).then_with(|| units::order(value, &had.value)).is_gt() {
            (had.at, had.value) = (at, value.into());
        }
    }
    all
}

fn text_of<'a>(all: impl Iterator<Item = (&'a String, &'a Word)>) -> String {
    let all: Vec<_> = all.map(|(of, Word { at, value, .. })| format!("{at}{PART}{of}{PART}{value}")).collect();
    all.join(&ITEM.to_string())
}

/// What two devices keep, made one: the same text whichever of them does it.
pub fn merge(own: &str, other: &str) -> String {
    let words = words(&format!("{own}{ITEM}{other}"));
    let mut all: Vec<_> = words.iter().collect();
    all.sort_unstable_by(|a, b| a.1.at.cmp(&b.1.at).then_with(|| units::order(a.0, b.0)));
    text_of(all.into_iter())
}

impl Links {
    /// Takes in the text they are kept as.
    pub fn read(&mut self, text: &str) {
        // A no-op must leave exactly what another version of the app kept.
        self.text = text.into();
        self.said = words(text);
        self.gather();
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn gather(&mut self) {
        self.order.clear();
        let linked = self.said.iter().filter_map(|(of, word)| Some((of.strip_prefix("m:")?, word)));
        let mut linked: Vec<_> = linked.filter(|(_, word)| !word.value.is_empty()).collect();
        linked.sort_unstable_by_key(|(_, word)| (word.at, word.place));
        self.people.clear();
        for (address, word) in linked {
            self.people
                .entry(word.value.clone())
                .or_insert_with(|| {
                    self.order.push(word.value.clone());
                    vec![]
                })
                .push(address.into());
        }
    }

    fn word(&self, of: &str, name: &str) -> Option<&Word> {
        self.said.get(&format!("{of}:{name}")).filter(|it| !it.value.is_empty())
    }

    pub fn person_of(&self, address: &str) -> Option<&str> {
        self.word("m", address).map(|it| it.value.as_str())
    }

    /// The person's chats, in the order they were linked.
    pub fn chats_of(&self, person: &str) -> &[String] {
        self.people.get(person).map_or(&[], Vec::as_slice)
    }

    pub fn people(&self) -> impl Iterator<Item = &String> {
        self.order.iter()
    }

    /// The chat that the person's next message was last chosen to go to, and when.
    pub fn chosen(&self, person: &str) -> Option<(&str, i64)> {
        self.word("v", person).map(|it| (it.value.as_str(), it.at))
    }

    /// Makes both one person's, with all that either is linked to already. Whose.
    pub fn link(&mut self, one: &str, other: &str, now: i64) -> String {
        self.link_as(one, other, || hex(&random::<6>()), now)
    }

    pub fn link_as(&mut self, one: &str, other: &str, new: impl FnOnce() -> String, now: i64) -> String {
        let [a, b] = [one, other].map(|it| self.person_of(it).map(str::to_owned));
        let person = a.clone().or_else(|| b.clone()).unwrap_or_else(new);
        let mut moved = vec![];
        if a.is_none() {
            moved.push(one.to_owned());
        }
        if b.as_ref() != Some(&person) && one != other {
            moved.push(other.into());
            moved.extend(b.iter().flat_map(|it| self.chats_of(it)).filter(|it| *it != other).cloned());
        }
        if !moved.is_empty() {
            self.say(moved.into_iter().map(|it| (format!("m:{it}"), person.clone())), now);
        }
        person
    }

    /// Lets a chat stand by itself again. One that would be left alone does so too.
    pub fn unlink(&mut self, address: &str, now: i64) {
        let Some(person) = self.person_of(address).map(str::to_owned) else { return };
        let rest: Vec<_> = self.chats_of(&person).iter().filter(|it| *it != address).cloned().collect();
        self.say([(format!("m:{address}"), String::new())], now);
        if rest.len() < 2 {
            self.separate(&person, now);
        }
    }

    pub fn separate(&mut self, person: &str, now: i64) {
        let chats = self.chats_of(person).iter().map(|it| format!("m:{it}"));
        let all: Vec<_> = chats.chain([format!("v:{person}")]).map(|of| (of, String::new())).collect();
        self.say(all, now);
    }

    /// Said again with its new time even where it was chosen already, for a newer message elsewhere outdoes an old choice.
    pub fn choose(&mut self, person: &str, address: &str, now: i64) {
        self.say([(format!("v:{person}"), address.into())], now);
    }

    /// Each is later than all there is, however the clock reads: another device takes the newest, and the order in which a
    /// person's chats were linked says which of them gives the name and the picture.
    fn say(&mut self, all: impl IntoIterator<Item = (String, String)>, now: i64) {
        let mut at = self.said.values().map(|it| it.at).max().map_or(now, |newest| now.max(newest.saturating_add(1)));
        for (of, value) in all {
            let place = self.said.get(&of).map_or(self.said.len(), |it| it.place);
            self.said.insert(of, Word { place, at, value });
            at = at.saturating_add(1);
        }
        self.remember();
    }

    fn remember(&mut self) {
        let mut all: Vec<_> = self.said.iter().collect();
        all.sort_unstable_by_key(|(_, word)| word.place);
        self.text = text_of(all.into_iter());
        self.gather();
    }
}

/// The key of a person's row.
pub fn key_of(person: &str) -> String {
    format!("n:linked:{person}")
}

/// The row a person's `chats` are drawn as, of which there have to be two. It is made of those that aren't archived while
/// there are any.
pub fn row_of(person: &str, chats: &[&Row]) -> Option<Row> {
    if chats.len() < 2 {
        return None;
    }
    let archived = chats.iter().all(|it| it.archived);
    let drawn: Vec<&Row> = chats.iter().copied().filter(|it| it.archived == archived).collect();
    let (first, last) = (drawn.first()?, newest(&drawn)?);
    Some(Row {
        key: key_of(person),
        title: first.title.clone(),
        names: chats.iter().flat_map(|it| [&it.title].into_iter().chain(&it.names)).cloned().collect(),
        numbers: chats.iter().flat_map(|it| &it.numbers).cloned().collect(),
        said: if last.phone && last.mine { last.said.strip_prefix("You: ").unwrap_or(&last.said).into() } else { last.said.clone() },
        mine: last.mine,
        at: last.at,
        unread: drawn.iter().fold(0, |sum, it| sum.saturating_add(it.unread)),
        picture: drawn.iter().find_map(|it| it.picture.clone()),
        pinned: drawn.iter().any(|it| it.pinned),
        muted: drawn.iter().all(|it| it.muted),
        archived,
        ..Row::default()
    })
}

fn newest<'a>(chats: &[&'a Row]) -> Option<&'a Row> {
    chats.iter().copied().reduce(|a, b| if b.at > a.at { b } else { a })
}

/// The address of the chat a person's next message goes to: the one that was chosen, unless something newer has come in
/// another since, or else the one with the newest message.
#[cfg(test)]
pub fn target<'a>(chosen: Option<(&str, i64)>, chats: &[&'a Row]) -> Option<&'a str> {
    let rows = chats.iter().map(|it| (it.address.as_str(), it.at.saturating_mul(1000)));
    target_micros(chosen, rows)
}

/// The list has millisecond rows, but an open conversation can also have more precise
/// local dates. Compare both with the original choice time in microseconds.
pub(crate) fn target_micros<'a>(chosen: Option<(&str, i64)>, chats: impl Iterator<Item = (&'a str, i64)>) -> Option<&'a str> {
    let mut picked = None;
    let (newest, at) = chats
        .inspect(|&(address, _)| {
            if let Some((_, when)) = chosen.filter(|(it, _)| *it == address) {
                picked = Some((address, when));
            }
        })
        .reduce(|a, b| if b.1 > a.1 { b } else { a })?;
    Some(picked.filter(|(_, when)| at <= *when).map_or(newest, |(address, _)| address))
}

/// How a message to a linked chat goes out.
#[derive(Debug, PartialEq)]
pub enum Way<'a> {
    /// To this chat of another app, which is named first.
    App(&'a str, &'a str),
    /// To a friend over Uplink. Only where they are friends by their number may it go as a text when that fails: a username
    /// has none, and its words must never go unsealed.
    Uplink {
        to: &'a str,
        or_text: bool,
    },
    Text(&'a str),
}

/// None for what is no address. `friend`: whether that is whom it is with.
pub fn way(address: &str, friend: bool) -> Option<Way<'_>> {
    let (app, chat) = address.split_once(':')?;
    Some(match app {
        "text" if chat.starts_with('@') => Way::Uplink { to: chat, or_text: false },
        "text" if friend => Way::Uplink { to: chat, or_text: true },
        "text" => Way::Text(chat),
        _ => Way::App(app, chat),
    })
}
