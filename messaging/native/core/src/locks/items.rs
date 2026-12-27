//! What is in a vault: logins, PINs and notes, the collections they are in, and which of either is shared with whom.
//! Every item is sealed under a key of its own, made anew each time it is saved.
use crate::crypto::{BOUND, random, seal, unseal};
use crate::files::{hex, is_hex};
use crate::json;
use crate::json::{Json, Map};
use crate::text::{base64, units};
use crate::time::{DAY, MINUTE};
use zeroize::{Zeroize, Zeroizing};

/// The most items in a collection, which is also the most that are ever handed to a friend at once.
const MOST_TOGETHER: usize = 12;
/// How long a share may hold, in milliseconds; 0 until it is taken back.
pub(super) const LASTS: [i64; 3] = [10 * MINUTE, DAY, 0];

/// What an item may be.
const KINDS: [&str; 4] = ["login", "pin", "wifi", "note"];

/// One item, open.
pub struct Item {
    pub id: String,
    pub title: String,
    pub kind: String,
    /// The name it goes with, or the network's.
    pub user: String,
    pub value: String,
    pub collection: Option<String>,
}

impl Drop for Item {
    fn drop(&mut self) {
        [&mut self.title, &mut self.user, &mut self.value].into_iter().for_each(Zeroize::zeroize);
    }
}

/// That a friend may ask for an item, or for a whole collection as it is when they ask.
#[derive(Clone, Debug, PartialEq)]
pub struct Grant {
    pub id: String,
    pub friend: String,
    pub target: String,
    pub collection: bool,
    /// Taken back by the first asking, whether the friend got the answer or not.
    pub once: bool,
    /// Until when; 0 until it is taken back.
    pub expires: i64,
}

/// What a person does with their vault.
pub enum Act {
    /// Makes a collection of this name.
    Collect {
        id: String,
        name: String,
    },
    /// Puts an item in, or in the place of the one with its id.
    Save(Item),
    Delete(String),
    Share {
        target: String,
        friend: String,
        /// For how long, of [`LASTS`].
        lasts: i64,
        collection: bool,
        once: bool,
    },
    Revoke(String),
}

/// What is handed to a friend who asked.
pub struct Handed {
    pub items: Vec<Item>,
    pub expires: i64,
    pub once: bool,
}

/// All of it, as it is kept.
#[derive(Clone)]
pub struct Items(Zeroizing<Json>);

/// What an act came to: the share it made, and the friends to tell that theirs changed.
#[derive(Default)]
pub struct Did {
    pub made: Option<Grant>,
    pub tell: Vec<Grant>,
}

/// The id of an account, an item, a collection, a share or an asking.
pub fn is_id(text: &str) -> bool {
    is_hex(text, 32)
}
pub fn new_id() -> String {
    hex(&random::<16>())
}

impl Item {
    pub(super) fn is_whole(&self) -> bool {
        let short = |text: &str, most| units::length(text) <= most;
        is_id(&self.id)
            && KINDS.contains(&&*self.kind)
            && self.collection.as_deref().is_none_or(is_id)
            && !units::trim(&self.title).is_empty()
            && short(&self.title, 80)
            && short(&self.user, 160)
            && (1..=2048).contains(&self.value.len())
    }

    fn read(it: &Json) -> Option<Self> {
        let text = |key| it.get_text(key);
        let (id, title, kind, user, value) = (text("id")?, text("title")?, text("kind")?, text("user")?, text("value")?);
        Some(Self { id, title, kind, user, value, collection: it.maybe_str("folder")? }).filter(Self::is_whole)
    }

    /// As it is handed to a friend, who isn't told of the collection.
    pub(super) fn json(&self) -> Json {
        json!({"id": &*self.id, "title": &*self.title, "kind": &*self.kind, "user": &*self.user, "value": &*self.value})
    }
}

impl Grant {
    fn read(it: &Json) -> Option<Self> {
        let (text, yes) = (|key| it.get_text(key), |key| it.get(key)?.bool());
        let (id, friend, target) = (text("id")?, text("peer")?, text("target")?);
        Some(Self { id, friend, target, collection: yes("collection")?, once: yes("once")?, expires: it.get("expires")?.int()? })
    }

    pub(super) fn json(&self) -> Json {
        let (id, friend, target) = (&*self.id, &*self.friend, &*self.target);
        json!({"id": id, "peer": friend, "target": target, "collection": self.collection, "once": self.once, "expires": self.expires})
    }

    pub fn holds(&self, now: i64) -> bool {
        is_on(self.expires, now)
    }

    /// The message that tells the friend of it. It says nothing of what is shared, and gives nobody a right to it.
    #[cfg(test)]
    pub fn card(&self) -> String {
        card_text(&self.id, self.once, self.expires)
    }
}

/// Whether something that ends then is on yet; 0 is no end.
pub fn is_on(expires: i64, now: i64) -> bool {
    expires == 0 || expires > now
}

pub fn card_text(id: &str, once: bool, expires: i64) -> String {
    format!("{CARD}{id}:{}:{expires}", u8::from(once))
}

const CARD: &str = "🔐 Shared login · Uplink Vault\nvault:1:";

/// The share a message tells of: its id, whether it is for once, and until when.
pub fn read_card(text: &str) -> Option<(&str, bool, i64)> {
    let (id, rest) = text.strip_prefix(CARD)?.split_once(':')?;
    let (once, expires) = rest.split_once(':')?;
    let is_time = expires == "0" || expires.len() == 13 && expires.bytes().all(|c| c.is_ascii_digit());
    let fits = is_id(id) && is_time && matches!(once, "0" | "1");
    Some((id, once == "1", expires.parse().ok()?)).filter(|_| fits)
}

impl Handed {
    pub fn read(it: &Json) -> Option<Self> {
        let rows = it.get("items")?.list()?;
        let once = it.get("once")?.bool()?;
        let fits = (1..=if once { 1 } else { MOST_TOGETHER }).contains(&rows.len());
        let items = rows.iter().filter(|_| fits).map(Item::read).collect::<Option<Vec<_>>>()?;
        fits.then_some(Self { items, expires: it.get("expires")?.int()?, once })
    }

    pub fn text(&self) -> Zeroizing<String> {
        let items: Vec<_> = self.items.iter().map(Item::json).collect();
        Zeroizing::new(json!({"items": items, "expires": self.expires, "once": self.once})).secret()
    }

    /// Which item stands open now that this came in the place of what was handed before, and whether its secret may go on
    /// being shown: only where it is the very one the person had chosen to see.
    #[allow(dead_code)] // Used by the vault screen.
    pub fn open(&self, before: Option<&Self>, chosen: Option<&str>) -> (Option<&Item>, bool) {
        let find = |all: &[Item]| all.iter().position(|it| Some(&*it.id) == chosen);
        let now = if self.items.len() == 1 { Some(0) } else { find(&self.items) }.map(|at| &self.items[at]);
        let was = before.and_then(|it| Some(&it.items[find(&it.items)?]));
        (now, was.zip(now).is_some_and(|(was, now)| (&was.id, &was.value) == (&now.id, &now.value)))
    }
}

impl Items {
    pub fn none() -> Self {
        Self(Zeroizing::new(json!({"items": Map::default(), "folders": Map::default(), "grants": Map::default()})))
    }

    pub fn read(text: &[u8]) -> Option<Self> {
        let it = Zeroizing::new(Json::read(std::str::from_utf8(text).ok()?)?);
        let is_whole = ["items", "folders", "grants"].iter().all(|part| it.get(part).is_some_and(|part| part.map().is_some()));
        is_whole.then_some(Self(it))
    }

    pub fn text(&self) -> Zeroizing<String> {
        self.0.secret()
    }

    fn part(&self, part: &str) -> &[(String, Json)] {
        self.0.get(part).map_or(&[], Json::members)
    }
    fn part_mut(&mut self, part: &str) -> &mut Vec<(String, Json)> {
        let Json::Map(all) = &mut *self.0 else { unreachable!("it is read as a map") };
        match all.0.iter_mut().find(|(key, _)| key == part) {
            Some((_, Json::Map(it))) => &mut it.0,
            _ => unreachable!("it is read with its parts"),
        }
    }

    /// Puts it in the place of the one that is there, which is wiped, or last.
    fn put(&mut self, part: &str, id: &str, one: Json) {
        let all = self.part_mut(part);
        match all.iter_mut().find(|(had, _)| had == id) {
            Some((_, had)) => {
                had.zeroize();
                *had = one;
            }
            None => all.push((id.into(), one)),
        }
    }
    fn drop(&mut self, part: &str, is_gone: impl Fn(&str, &Json) -> bool) {
        self.part_mut(part).retain_mut(|(id, one)| {
            let gone = is_gone(id, one);
            if gone {
                one.zeroize();
            }
            !gone
        });
    }

    /// Every collection's id and name.
    pub fn collections(&self) -> impl Iterator<Item = (&str, &str)> {
        self.part("folders").iter().filter_map(|(id, name)| Some((&**id, name.str()?)))
    }
    pub fn grants(&self) -> impl Iterator<Item = Grant> {
        self.part("grants").iter().filter_map(|(_, one)| Grant::read(one))
    }

    pub fn item(&self, id: &str) -> Option<Item> {
        let (_, kept) = self.part("items").iter().find(|(it, _)| it == id)?;
        let key = Zeroizing::new(base64::decode(kept.get_str("key")?)?);
        let clear = Zeroizing::new(unseal(&key, BOUND, &base64::decode(kept.get_str("box")?)?)?);
        let it = Zeroizing::new(Json::read(std::str::from_utf8(&clear).ok()?)?);
        Item::read(&it).filter(|it| it.id == id)
    }
    /// All of them; none where any can't be opened, so that none is taken for gone.
    pub fn all(&self) -> Option<Vec<Item>> {
        self.part("items").iter().map(|(id, _)| self.item(id)).collect()
    }
    fn together(&self, collection: &str) -> Option<Vec<Item>> {
        Some(self.all()?.into_iter().filter(|it| it.collection.as_deref() == Some(collection)).collect())
    }

    /// What someone who asks for a share is handed.
    pub fn handed(&self, grant: &Grant) -> Option<Handed> {
        let items = if grant.collection { self.together(&grant.target)? } else { vec![self.item(&grant.target)?] };
        (!items.is_empty()).then_some(Handed { items, expires: grant.expires, once: grant.once })
    }

    /// Does it to what is in memory; none where it may not be. `account` is whose vault it is.
    pub fn act(&mut self, act: Act, account: &str, now: i64) -> Option<Did> {
        match act {
            Act::Collect { id, name } => {
                let name = units::trim(&name);
                let is_new = !self.collections().any(|(_, had)| had == name);
                let fits = is_id(&id) && is_new && (1..=60).contains(&units::length(name)) && !self.collections().any(|(had, _)| had == id);
                fits.then(|| self.put("folders", &id, name.into()))?;
                Some(Did::default())
            }
            Act::Save(mut item) => {
                item.title = units::trim(&item.title).into();
                self.save(&item)
            }
            Act::Delete(id) => {
                let from = self.item(&id).and_then(|it| it.collection.clone());
                let tell = self.told(&[Some(&id), from.as_deref()]);
                self.drop("items", |it, _| it == id);
                self.drop("grants", |_, one| Grant::read(one).is_some_and(|it| !it.collection && it.target == id));
                Some(Did { made: None, tell })
            }
            Act::Share { target, friend, lasts, collection, once } => {
                let is_there = if collection {
                    self.collections().any(|(id, _)| id == target) && !self.together(&target)?.is_empty()
                } else {
                    self.part("items").iter().any(|(id, _)| *id == target)
                };
                let may = is_there && is_id(&friend) && friend != account && !(collection && once) && LASTS.contains(&lasts);
                let id = may.then(new_id)?;
                let made = Grant { id, friend, target, collection, once, expires: if lasts == 0 { 0 } else { now + lasts } };
                self.put("grants", &made.id, made.json());
                Some(Did { made: Some(made), tell: Vec::new() })
            }
            Act::Revoke(id) => {
                let tell = self.grants().filter(|it| it.id == id).collect();
                self.drop("grants", |it, _| it == id);
                Some(Did { made: None, tell })
            }
        }
    }

    fn save(&mut self, item: &Item) -> Option<Did> {
        if let Some(to) = &item.collection {
            let is_there = self.collections().any(|(id, _)| id == to);
            let others = self.together(to)?.iter().filter(|it| it.id != item.id).count();
            (is_there && others < MOST_TOGETHER).then_some(())?;
        }
        let was = self.item(&item.id).and_then(|it| it.collection.clone());
        let tell = self.told(&[Some(&item.id), item.collection.as_deref(), was.as_deref()]);
        let mut said = Zeroizing::new(item.is_whole().then(|| item.json())?.into_map().into());
        if let Json::Map(said) = &mut *said {
            said.set("folder", item.collection.as_deref());
        }
        let key = Zeroizing::new(random::<32>());
        let sealed = seal(&key[..], BOUND, said.secret().as_bytes());
        self.put("items", &item.id, json!({"key": base64::encode(&key[..]), "box": base64::encode(&sealed)}));
        Some(Did { made: None, tell })
    }

    /// The shares of any of these.
    fn told(&self, targets: &[Option<&str>]) -> Vec<Grant> {
        self.grants().filter(|it| targets.contains(&Some(&*it.target))).collect()
    }
}

const LETTERS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz!@#%*-_=+?";

/// A password nobody could guess, or a PIN, which is `digits` alone.
pub fn new_password(length: usize, digits: bool) -> Option<Zeroizing<String>> {
    let letters = &LETTERS[..if digits { 10 } else { LETTERS.len() }];
    // The bytes past the last whole round of the letters are passed over: they would make some letters likelier.
    let fair = 256 / letters.len() * letters.len();
    let some = std::iter::repeat_with(|| usize::from(random::<1>()[0])).filter(|it| *it < fair).map(|it| char::from(letters[it % letters.len()]));
    (6..=128).contains(&length).then(|| {
        let mut out = Zeroizing::new(String::with_capacity(length));
        out.extend(some.take(length));
        out
    })
}
