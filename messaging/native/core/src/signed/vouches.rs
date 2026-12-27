//! Vouches: one account's signed word that another is who they say, or its taking back. The newest word of one about
//! another stands, and is good for a year.
use super::{DAY, NAME, Signature, bytes, is_hex, signed_by};
use crate::crypto::sha256;
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::text::base64;
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::HashSet;

const YEAR: i64 = 365 * DAY;
/// The most vouches said that are kept of one account, and as many taken back; and the most a device tells another of.
const MOST: usize = 64;
const MOST_TOLD: usize = 2 * MOST;

#[derive(Clone, Debug, PartialEq)]
pub struct Vouch {
    pub by: String,
    pub of: String,
    /// Said, or taken back.
    pub said: bool,
    pub at: i64,
    pub signature: Signature,
}

impl Vouch {
    /// The word `json` is; whether it is theirs [`Self::is_from`] says. `of` where what brought it says whom it is of.
    pub fn read(json: &Json, of: Option<&str>) -> Option<Self> {
        let (by, of) = (json.get_str("b")?, of.or_else(|| json.get_str("f"))?);
        let at = json.get("t")?.int().filter(|&at| at > 0)?;
        let word = Self { by: by.into(), of: of.into(), said: !json.get("x").is_some_and(Json::is_one), at, signature: bytes(json, "s")? };
        (is_hex(by, NAME) && is_hex(of, NAME)).then_some(word)
    }

    /// The key it is about is in it: a word about one key says nothing of another that takes the same username.
    pub fn words_to_sign(&self, key_of: &str) -> Vec<u8> {
        let said = if self.said { "yes" } else { "no" };
        format!("ghost-vouch v1\n{}\n{}\n{key_of}\n{said}\n{}", self.by, self.of, self.at).into()
    }

    /// Whether the holder of `key_by` signed it, about the holder of `key_of`.
    pub fn is_from(&self, key_by: &str, key_of: &str) -> bool {
        let whom = base64::exactly::<33>(key_of).is_some_and(|key| super::name(&key) == self.of);
        whom && signed_by(&self.by, key_by, &self.words_to_sign(key_of), &self.signature)
    }

    /// Whether it has not run out, and was not signed further ahead than a clock is wrong.
    pub fn is_good(&self, now: i64) -> bool {
        lasts(self.at, now) && self.at <= now.saturating_add(DAY)
    }

    pub fn until(&self) -> i64 {
        self.at.saturating_add(YEAR)
    }

    /// As it is sent to whom it is of, and kept.
    pub fn whole(&self) -> Json {
        let mut all = json!({"b": self.by.as_str(), "f": self.of.as_str(), "t": self.at, "s": base64::encode(&self.signature)});
        if let (Json::Map(all), false) = (&mut all, self.said) {
            all.set("x", 1);
        }
        all
    }

    /// As the profile of whom it is of carries it, which says itself whom that is.
    fn short(&self) -> Json {
        let mut all = self.whole();
        if let Json::Map(all) = &mut all {
            all.remove("f");
        }
        all
    }
}

/// Whether a year has not gone by since. A time that no year can be added to is none.
fn lasts(at: i64, now: i64) -> bool {
    at.checked_add(YEAR).is_some_and(|until| until > now)
}

/// Things by their names, in the order they came: what is kept is written in it.
#[derive(Clone, Debug, PartialEq)]
struct Named<T>(Vec<(String, T)>);

impl<T> Default for Named<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Named<T> {
    fn get(&self, name: &str) -> Option<&T> {
        self.0.iter().find(|(its, _)| its == name).map(|(_, one)| one)
    }
    fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
    fn set(&mut self, name: String, one: T) {
        match self.0.iter_mut().find(|(its, _)| *its == name) {
            Some(had) => had.1 = one,
            None => self.0.push((name, one)),
        }
    }
    fn remove(&mut self, name: &str) -> Option<T> {
        let at = self.0.iter().position(|(its, _)| its == name)?;
        Some(self.0.remove(at).1)
    }
    /// Reads each that a map holds under a name, but those that are no such thing.
    fn read(json: Option<Json>, one: impl Fn(&str, &Json) -> Option<T>) -> Self {
        let map = json.map(Json::into_map).unwrap_or_default();
        Self(map.0.into_iter().filter_map(|(name, it)| one(&name, &it).map(|it| (name, it))).collect())
    }
    fn write(&self, one: impl Fn(&T) -> Json) -> Json {
        Json::Map(Map(self.0.iter().map(|(name, it)| (name.clone(), one(it))).collect()))
    }
    /// Leaves the newest `most` of those that `when` gives a time of.
    fn leave_newest(&mut self, most: usize, when: impl Fn(&T) -> Option<i64>) {
        let mut times: Vec<_> = self.0.iter().filter_map(|(name, one)| Some((Reverse(when(one)?), name.clone()))).collect();
        times.sort_by_key(|(at, _)| *at);
        for (_, name) in times.iter().skip(most) {
            self.remove(name);
        }
    }
}

/// The vouches of one account: those it gave, those its friends gave it, and those its friends' profiles say they hold.
/// It is read from what was kept, and after any change [`Self::write`] is what to keep.
#[derive(Default)]
pub struct Vouches {
    me: String,
    key: String,
    /// The newest word of this account about each friend, by the friend.
    given: Named<Vouch>,
    /// The newest word of each friend about this account, by the friend. One taken back is held too, or the vouch before it
    /// would be believed when someone sends it again.
    held: Named<Vouch>,
    /// What each friend's profile said they hold, by the friend and then by whom it is from. Those from people who are no
    /// friends here are not checked, and nobody is shown them.
    carried: Named<Named<Vouch>>,
    /// The person chose not to tell friends what they hold.
    hidden: bool,
    /// Until when friends are told that a vouch was taken back, by whom it was from: as long as it would have lasted.
    carry_until: Named<i64>,
    /// Those who gave a vouch and are friends no more, and since when. Friends are told for a year, so that they stop
    /// counting it.
    dropped: Named<i64>,
    /// Which friends were told of each vouch held, and of each dropped. Nobody else learns that there was one.
    sent_to: Named<Vec<String>>,
    dropped_to: Named<Vec<String>>,
    /// The hash of what friends were last told.
    last_told: Option<String>,
    /// Whose vouches each friend said they dropped, and when: an older one is not counted for that friend.
    floors: Named<Named<i64>>,
    /// What a newer version kept here.
    rest: Map,
    /// The words that were found to be signed, by their hash with both keys: who vouches for someone is looked up again
    /// whenever a friend says anything.
    sure: RefCell<HashSet<Vec<u8>>>,
}

const SURE_MOST: usize = 1000;

impl Vouches {
    /// The vouches of the account `me`, whose key is `key` in base64, from what was kept of them.
    pub fn read(me: &str, key: &str, kept: &str) -> Self {
        let mut kept = Json::read(kept).map(Json::into_map).unwrap_or_default();
        let mut take = |name: &str| kept.remove(name);
        let words = |json: Option<&Json>, of: Option<&str>, by_whom: bool| {
            let mut all = Named::default();
            for word in json.and_then(Json::list).unwrap_or_default().iter().filter_map(|word| Vouch::read(word, of)) {
                all.set(if by_whom { word.by.clone() } else { word.of.clone() }, word);
            }
            all
        };
        let times = |json: Option<Json>| Named::read(json, |_, at| at.int());
        let names = |_: &str, all: &Json| {
            let mut names = Vec::<String>::new();
            for name in all.list()?.iter().filter_map(Json::str) {
                add(&mut names, name);
            }
            Some(names)
        };
        Self {
            me: me.into(),
            key: key.into(),
            given: words(take("given").as_ref(), None, false),
            held: words(take("held").as_ref(), Some(me), true),
            carried: Named::read(take("carried"), |of, all| all.list().map(|_| words(Some(all), Some(of), true))),
            hidden: take("hide") == Some(Json::Bool(true)),
            carry_until: times(take("cu")),
            dropped: times(take("dr")),
            sent_to: Named::read(take("st"), names),
            dropped_to: Named::read(take("dt"), names),
            last_told: take("lc").and_then(|hash| hash.str().map(Into::into)),
            floors: Named::read(take("fl"), |_, all| all.map().map(|_| times(Some(all.clone())))),
            rest: kept,
            sure: RefCell::default(),
        }
    }

    /// Whether `word` is signed, as [`Vouch::is_from`] says, found out once.
    fn is_sure(&self, word: &Vouch, key_by: &str, key_of: &str) -> bool {
        let hash = sha256(&[key_by.as_bytes(), &word.signature, &word.words_to_sign(key_of)].concat());
        let mut sure = self.sure.borrow_mut();
        if sure.contains(&hash) {
            return true;
        }
        let signed = word.is_from(key_by, key_of);
        if signed {
            if sure.len() >= SURE_MOST {
                sure.clear();
            }
            sure.insert(hash);
        }
        signed
    }

    /// What to keep of them.
    pub fn write(&mut self, now: i64) -> String {
        self.tidy(now);
        let words = |all: &Named<Vouch>| Json::List(all.0.iter().map(|(_, word)| word.short()).collect());
        let times = |all: &Named<i64>| all.write(|&at| at.into());
        let names = |all: &Named<Vec<String>>| all.write(|names| names.clone().into());
        let given = Json::List(self.given.0.iter().map(|(_, word)| word.whole()).collect());
        let mut all = Map(vec![("given".into(), given), ("held".into(), words(&self.held)), ("carried".into(), self.carried.write(words))]);
        let parts = [
            ("hide", self.hidden, true.into()),
            ("cu", !self.carry_until.0.is_empty(), times(&self.carry_until)),
            ("dr", !self.dropped.0.is_empty(), times(&self.dropped)),
            ("st", !self.sent_to.0.is_empty(), names(&self.sent_to)),
            ("dt", !self.dropped_to.0.is_empty(), names(&self.dropped_to)),
            ("lc", self.last_told.is_some(), self.last_told.clone().unwrap_or_default().into()),
            ("fl", !self.floors.0.is_empty(), self.floors.write(times)),
        ];
        all.0.extend(parts.into_iter().filter(|(_, any, _)| *any).map(|(name, _, it)| (name.into(), it)));
        all.0.extend(self.rest.0.iter().cloned());
        Json::Map(all).to_string()
    }

    /// Lets go of all that has run out.
    fn tidy(&mut self, now: i64) {
        let Self { given, held, carried, carry_until, dropped, sent_to, dropped_to, floors, .. } = self;
        for words in [&mut *given, &mut *held].into_iter().chain(carried.0.iter_mut().map(|(_, words)| words)) {
            words.0.retain(|(_, word)| lasts(word.at, now));
        }
        carried.0.retain(|(_, words)| !words.0.is_empty());
        carry_until.0.retain(|(by, until)| *until > now && held.get(by).is_some_and(|word| !word.said));
        dropped.0.retain(|(_, at)| lasts(*at, now));
        dropped_to.0.retain(|(by, _)| dropped.has(by));
        sent_to.0.retain(|(by, _)| held.get(by).is_some_and(|word| word.said));
        for (_, floors) in &mut floors.0 {
            floors.0.retain(|(_, at)| lasts(*at, now));
        }
        floors.0.retain(|(_, floors)| !floors.0.is_empty());
    }

    /// The word of this account about the friend `of`, whose key is `key_of`, still to be signed; then [`Self::give`]. It is
    /// later than its word before it, whichever device said that and whatever the clock says.
    pub fn word(&self, of: &str, key_of: &str, said: bool, now: i64) -> Vouch {
        let before = [self.given.get(of), self.carried_back(of, key_of)].into_iter().flatten().map(|word| word.at).max();
        let at = before.map_or(now, |before| now.max(before.saturating_add(1)));
        Vouch { by: self.me.clone(), of: of.into(), said, at, signature: [0; 64] }
    }

    pub fn give(&mut self, word: Vouch) {
        self.given.set(word.of.clone(), word);
    }

    /// The word of this account that a friend's profile brought back, as another device of its own gave it.
    fn carried_back(&self, of: &str, key_of: &str) -> Option<&Vouch> {
        self.carried.get(of)?.get(&self.me).filter(|word| self.is_sure(word, &self.key, key_of))
    }

    /// The vouch of this account for a friend, if there is one.
    pub fn given_to(&self, of: &str, key_of: &str, now: i64) -> Option<&Vouch> {
        let newest = [self.carried_back(of, key_of), self.given.get(of)].into_iter().flatten().max_by_key(|word| word.at);
        newest.filter(|word| word.said && word.is_good(now))
    }

    /// A friend sent their word about this account. True where it is theirs and news.
    pub fn heard(&mut self, said: &Json, from: &str, key_from: &str, now: i64) -> bool {
        self.tidy(now);
        let Some(word) = Vouch::read(said, None).filter(|word| word.by == from && word.is_good(now)) else { return false };
        let had = self.held.get(from);
        let old = had.is_some_and(|had| had.at >= word.at) || self.dropped.get(from).is_some_and(|&at| word.at < at);
        if old || !word.is_from(key_from, &self.key) {
            return false;
        }
        if let Some(had) = had.filter(|had| had.said && had.is_good(now) && !word.said) {
            self.carry_until.set(from.into(), had.at + YEAR);
        }
        self.dropped.remove(from);
        self.held.set(from.into(), word);
        leave_most(&mut self.held);
        true
    }

    /// What this account's profile tells friends that it holds, the newest first.
    fn carry(&self, now: i64) -> Vec<Json> {
        let told = |word: &&Vouch| word.is_good(now) && (word.said || self.carry_until.get(&word.by).is_some_and(|&until| until > now));
        let mut words: Vec<_> = self.held.0.iter().map(|(_, word)| word).filter(told).collect();
        words.sort_by_key(|word| Reverse(word.at));
        if self.hidden { Vec::new() } else { words.into_iter().map(Vouch::short).collect() }
    }

    /// What `friend` is told, to go with the profile or alone.
    pub fn to_tell(&self, friend: &str, now: i64) -> Map {
        let told = |by: &str| self.dropped_to.get(by).is_some_and(|friends| friends.iter().any(|one| one == friend));
        let dropped = self.dropped.0.iter().filter(|(by, at)| told(by) && lasts(*at, now));
        let dropped = Map(dropped.map(|(by, at)| (by.clone(), (*at).into())).collect());
        let mut all = Map(vec![("vo".into(), self.carry(now).into())]);
        if self.hidden {
            all.set("vh", 1);
        }
        if !dropped.0.is_empty() {
            all.set("vd", dropped);
        }
        all
    }

    /// `friend` was told, and so is told of any of these that is dropped.
    pub fn told(&mut self, friend: &str, now: i64) {
        for (by, _) in self.held.0.iter().filter(|(_, word)| !self.hidden && word.said && word.is_good(now)) {
            let mut friends = self.sent_to.get(by).cloned().unwrap_or_default();
            add(&mut friends, friend);
            self.sent_to.set(by.clone(), friends);
        }
    }

    /// Whether friends are still to be told of a change: then what [`Self::told_all`] is given once they were.
    pub fn owes(&self, now: i64) -> Option<String> {
        let carry = self.carry(now);
        let nothing = self.last_told.is_none() && carry.is_empty() && !self.hidden && self.dropped.0.is_empty();
        let to = self.dropped_to.write(|friends| {
            let mut friends = friends.clone();
            friends.sort();
            friends.into()
        });
        let all = json!({"vo": carry, "vh": self.hidden, "dr": self.dropped.write(|&at| at.into()), "dt": to});
        let hash = hex(&sha256(all.to_string().as_bytes()));
        (!nothing && self.last_told.as_ref() != Some(&hash)).then_some(hash)
    }

    pub fn told_all(&mut self, hash: String) {
        self.last_told = Some(hash);
    }

    pub fn hide(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    pub fn are_hidden(&self) -> bool {
        self.hidden
    }

    /// What the profile of `friend` said they hold. `key_of` gives the key of this account's own friends: a word of one of
    /// those is checked as it comes, once, and only the newest that is there.
    pub fn heard_carried(&mut self, friend: &str, key: &str, said: &Json, now: i64, key_of: impl Fn(&str) -> Option<String>) {
        let Some(list) = said.get("vo").and_then(Json::list) else { return };
        self.tidy(now);
        let mut floors = self.floors.get(friend).cloned().unwrap_or_default();
        for (by, at) in said.get("vd").into_iter().flat_map(Json::members).take(MOST_TOLD) {
            let Some(at) = at.int().filter(|&at| is_hex(by, NAME) && at <= now.saturating_add(DAY) && lasts(at, now)) else { continue };
            if floors.get(by).is_none_or(|&before| before < at) {
                floors.set(by.clone(), at);
            }
        }
        floors.leave_newest(MOST_TOLD, |&at| Some(at));
        let counts = |word: &Vouch| floors.get(&word.by).is_none_or(|&at| word.at >= at);
        let mut newest = Named::<Vouch>::default();
        for word in list.iter().take(MOST_TOLD).filter_map(|word| Vouch::read(word, Some(friend))) {
            if word.by != friend && word.is_good(now) && counts(&word) && newest.get(&word.by).is_none_or(|had| had.at < word.at) {
                newest.set(word.by.clone(), word);
            }
        }
        let mut words = self.carried.get(friend).cloned().unwrap_or_default();
        for (by, word) in newest.0 {
            if words.get(&by).is_some_and(|had| had.at >= word.at) {
                continue;
            }
            let key_by = if by == self.me { Some(self.key.clone()) } else { key_of(&by) };
            match key_by {
                Some(key_by) if !word.is_from(&key_by, key) => {}
                // A taking back that cannot be checked yet is not kept, but the vouch before it goes: it is never to be
                // counted once whoever gave it is a friend.
                None if !word.said => drop(words.remove(&by)),
                _ => words.set(by, word),
            }
        }
        words.0.retain(|(_, word)| !word.said || (!said.get("vh").is_some_and(Json::is_one) && counts(word)));
        leave_most(&mut words);
        self.carried.set(friend.into(), words);
        self.floors.set(friend.into(), floors);
    }

    /// Who of `friends` (each a name and its key) vouches for the account `of`: for this one what is held, for another what
    /// its profile said.
    pub fn vouchers<'a>(&self, of: &str, key_of: &str, friends: impl Iterator<Item = (&'a str, &'a str)>, now: i64) -> Vec<&'a str> {
        let Some(words) = (if of == self.me { Some(&self.held) } else { self.carried.get(of) }) else { return Vec::new() };
        let floor = |by: &str| self.floors.get(of).and_then(|floors| floors.get(by)).copied().unwrap_or(0);
        let counts =
            |by: &str, key: &str, word: &Vouch| by != of && word.said && word.is_good(now) && word.at >= floor(by) && self.is_sure(word, key, key_of);
        friends.filter(|(by, key)| words.get(by).is_some_and(|word| counts(by, key, word))).map(|(by, _)| by).collect()
    }

    /// Someone is no friend any more: their vouch goes, this account's for them, and what their profile said. True where
    /// they had vouched, which friends are to stop counting.
    pub fn forget(&mut self, name: &str, now: i64) -> bool {
        self.tidy(now);
        let sent = self.sent_to.remove(name);
        let vouched = self.held.remove(name).is_some_and(|word| word.said);
        if vouched {
            self.dropped.set(name.into(), now);
            self.dropped_to.set(name.into(), sent.unwrap_or_default());
        }
        self.given.remove(name);
        self.carried.remove(name);
        self.floors.remove(name);
        vouched
    }

    /// The newest words of this account about its friends, as its other devices are told of them.
    pub fn own(&self, now: i64) -> Vec<Json> {
        self.newest_given(now).into_iter().map(Vouch::whole).collect()
    }

    fn newest_given(&self, now: i64) -> Vec<&Vouch> {
        let mut words: Vec<_> = self.given.0.iter().map(|(_, word)| word).filter(|word| word.is_good(now)).collect();
        words.sort_by_key(|word| Reverse(word.at));
        words.truncate(MOST_TOLD);
        words
    }

    /// Another device of this account told what it has given. Its words are taken where they are this account's, newer, and
    /// about a friend `key_of` gives the key of. True where any was.
    pub fn heard_own(&mut self, said: &Json, now: i64, key_of: impl Fn(&str) -> Option<String>) -> bool {
        let mut any = false;
        for word in said.list().unwrap_or_default().iter().take(MOST_TOLD).filter_map(|word| Vouch::read(word, None)) {
            let news = word.is_good(now) && self.given.get(&word.of).is_none_or(|had| had.at < word.at);
            if news && key_of(&word.of).is_some_and(|key_of| word.is_from(&self.key, &key_of)) {
                self.give(word);
                any = true;
            }
        }
        any
    }

    /// Whether this device has a word that the other's telling lacks, and so is to answer with its own.
    pub fn knows_more(&self, said: &Json, now: i64) -> bool {
        let theirs = said.list().unwrap_or_default().iter().take(MOST_TOLD);
        let theirs = Vec::from_iter(theirs.filter_map(|word| Some((word.get_str("f")?, word.get("t")?.int()?))));
        let last = |of: &str| theirs.iter().rfind(|(its, _)| *its == of).map_or(0, |(_, at)| *at);
        self.newest_given(now).iter().any(|word| last(&word.of) < word.at)
    }
}

fn leave_most(words: &mut Named<Vouch>) {
    for said in [true, false] {
        words.leave_newest(MOST, |word| (word.said == said).then_some(word.at));
    }
}

fn add(names: &mut Vec<String>, name: &str) {
    if !names.iter().any(|had| had == name) {
        names.push(name.into());
    }
}
