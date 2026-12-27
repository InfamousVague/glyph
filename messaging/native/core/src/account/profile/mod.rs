//! A person's profile: their name and a line about them, their picture and banner, their links and what the profile wears.
//! It is kept among a device's choices, told to friends, and the same on every device of the account: each of its parts has the
//! time it was last changed, and the newer one stays. The words of it are in the account's sealed record on the relay too.
//! Nothing of it is ever told to a relay but the username ([`usernames`]).
pub mod accounts;
pub mod call_sign;
pub mod links;
pub mod lookups;
#[cfg(test)]
mod name_tests;
pub mod proof;
pub mod siblings;
#[cfg(test)]
mod tests;
pub mod usernames;
pub mod worn;

use links::Link;
use worn::{Piece, Worn};

use crate::crypto::sha256;
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::text::{is_gap, units};
use std::collections::BTreeMap;
use std::mem::take;

/// The longest pictures, in letters of base64: the one shown, the small one for whoever knows no other, the large one that
/// stays on this device, and a banner. How many of the pictures before are kept.
pub const MOST_PICTURE: usize = 48_000;
pub const MOST_SMALL: usize = 24_000;
pub const MOST_LARGE: usize = 280_000;
pub const MOST_BANNER: usize = 12_000;
pub(crate) const MOST_PAST: usize = 6;
/// The longest line on how someone is now.
pub(crate) const MOST_STATUS: usize = 80;
/// How much of a profile goes to a friend at once: a relay takes 60 KB, and the seals need room of it.
const MOST_AT_ONCE: usize = 54 * 1024;

/// Under which names it is kept.
const NAME: &str = "me_display";
const ABOUT: &str = "me_bio";
const STATUS: &str = "me_status";
const SHARES: &str = "me_share_links";
const LINKS: &str = "me_own_links";
const WORN: &str = "me_cosmetics";
const PICTURE: &str = "me_picture";
const SHARP: &str = "me_picture_sharp";
const LARGE: &str = "me_picture_full";
const PAST: &str = "me_picture_past";
const BANNER: &str = "me_banner";

/// What of a profile is told by itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Words,
    Picture,
    Banner,
    /// The person's four notes, where they chose others than those of their name.
    Notes,
}

impl Part {
    pub const ALL: [Self; 4] = [Self::Words, Self::Picture, Self::Banner, Self::Notes];

    pub fn name(self) -> &'static str {
        ["words", "picture", "banner", "callsign"][self as usize]
    }
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|it| it.name() == name)
    }
}

/// The profile this device has.
pub struct Profile {
    /// The account's address, or before there is one the username: whose notes they are.
    owner: String,
    kept: BTreeMap<String, String>,
    out: Vec<(String, String)>,
}

impl Profile {
    /// `choice`: what the device keeps under a name, or nothing. To be made anew where the account or the username is another.
    pub fn new(address: &str, username: &str, choice: impl Fn(&str) -> String) -> Self {
        let owner = if address.is_empty() { username.into() } else { address.to_lowercase() };
        let mut it = Self { owner, kept: BTreeMap::new(), out: vec![] };
        let names = [NAME, ABOUT, STATUS, SHARES, LINKS, WORN, PICTURE, SHARP, LARGE, PAST, BANNER].map(str::to_owned);
        let times = Part::ALL.map(|part| it.clock(part));
        let picked = worn::chosen_about().map(choice_name);
        for name in names.into_iter().chain(times).chain(picked).chain([it.notes_name()]) {
            it.kept.insert(name.clone(), choice(&name));
        }
        it
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn kept_names(&self) -> Vec<String> {
        self.kept.keys().cloned().collect()
    }

    /// What is to be kept since this was last asked, each under its name.
    pub fn changes(&mut self) -> Vec<(String, String)> {
        take(&mut self.out)
    }

    fn get(&self, name: &str) -> &str {
        self.kept.get(name).map_or("", String::as_str)
    }
    /// Whether that is another than was kept.
    fn set(&mut self, name: &str, value: &str) -> bool {
        let is_other = self.get(name) != value;
        if is_other {
            self.kept.insert(name.into(), value.into());
            self.out.push((name.into(), value.into()));
        }
        is_other
    }
    fn json(&self, name: &str) -> Json {
        Json::read(self.get(name)).unwrap_or(Json::Null)
    }

    fn clock(&self, part: Part) -> String {
        if part == Part::Notes { format!("me_at_callsign_{}", self.owner) } else { format!("me_at_{}", part.name()) }
    }
    fn notes_name(&self) -> String {
        format!("me_callsign_{}", self.owner)
    }

    // --- as it is read

    pub fn name(&self) -> &str {
        self.get(NAME)
    }
    pub fn about(&self) -> &str {
        self.get(ABOUT)
    }
    pub fn status(&self) -> &str {
        self.get(STATUS)
    }
    /// Whether friends are told this person's number and linked accounts.
    pub fn shares_accounts(&self) -> bool {
        self.get(SHARES) == "on"
    }
    pub fn links(&self) -> Vec<Link> {
        Link::read_all(&self.json(LINKS)).unwrap_or_default()
    }
    pub fn worn(&self) -> Worn {
        Worn::read(&self.json(WORN)).unwrap_or_default()
    }
    pub fn banner(&self) -> &str {
        self.get(BANNER)
    }

    /// The picture for those who know no sharper one, and in a space's greeting.
    pub fn small(&self) -> &str {
        self.get(PICTURE)
    }
    /// The one that is shown.
    pub fn picture(&self) -> &str {
        self.shown(SHARP, self.small())
    }
    /// The one for this person's own screens, which goes nowhere else.
    pub fn large(&self) -> &str {
        self.shown(LARGE, self.picture())
    }
    fn shown<'a>(&'a self, name: &str, or: &'a str) -> &'a str {
        Some(self.get(name)).filter(|it| !it.is_empty() && !self.small().is_empty()).unwrap_or(or)
    }
    /// The large ones they had before, the last first.
    pub fn past(&self) -> Vec<String> {
        self.json(PAST).list().unwrap_or_default().iter().filter_map(Json::str).filter(|it| !it.is_empty()).map(Into::into).collect()
    }

    /// What this person's notes are made of ([`score`]): their name's own, or the ones they chose.
    pub fn notes_key(&self) -> &str {
        Some(self.own_notes()).filter(|it| !it.is_empty()).unwrap_or(&self.owner)
    }
    fn own_notes(&self) -> &str {
        Some(self.get(&self.notes_name())).filter(|it| is_notes(it)).unwrap_or_default()
    }

    /// The option chosen of each thing there is to choose about a piece.
    pub fn picked(&self, piece: &Piece) -> Vec<String> {
        let kept: Vec<&str> = self.get(&choice_name(piece)).split(',').collect();
        let one = |(at, choice): (usize, &worn::Choice)| {
            choice.options.iter().find(|it| kept.get(at) == Some(it)).unwrap_or(&choice.options[0]).to_string()
        };
        piece.choices.iter().enumerate().map(one).collect()
    }
    /// The id this person wears a piece as, at the highest level they have.
    pub fn worn_as(&self, piece: &Piece, held: &[String]) -> String {
        piece.worn_as(piece.level_for(held).max(1), &self.picked(piece))
    }

    /// When a part was last changed on any of the account's devices, as far as this one knows. 1 for one that was put here
    /// before that was kept, so that it is told at all; words that only the backup may have brought say 0.
    pub fn at(&self, part: Part) -> i64 {
        let kept = self.get(&self.clock(part)).parse().unwrap_or(0);
        let is_there = || match part {
            Part::Words => !self.status().is_empty() || !self.links().is_empty() || !self.worn().is_none(),
            Part::Picture => !self.small().is_empty(),
            Part::Banner => !self.banner().is_empty(),
            Part::Notes => false,
        };
        if kept > 0 { kept } else { is_there().into() }
    }

    // --- as it is changed here

    fn changed(&mut self, part: Part, now: i64) {
        let at = now.max(self.at(part).saturating_add(1));
        self.set(&self.clock(part), &at.to_string());
    }

    /// The words the person typed; none for those they didn't.
    pub fn set_words(&mut self, name: Option<&str>, about: Option<&str>, status: Option<&str>, now: i64) {
        if self.write_words(name, about, status) {
            self.changed(Part::Words, now);
        }
    }
    fn write_words(&mut self, name: Option<&str>, about: Option<&str>, status: Option<&str>) -> bool {
        let status = status.map(|it| one_line(it).chars().take(MOST_STATUS).collect::<String>());
        let all = [(NAME, name.map(units::trim)), (ABOUT, about.map(units::trim)), (STATUS, status.as_deref())];
        all.into_iter().filter_map(|(key, value)| Some(self.set(key, value?))).fold(false, |any, one| any | one)
    }

    pub fn set_shares_accounts(&mut self, on: bool, now: i64) {
        if on != self.shares_accounts() {
            self.changed(Part::Words, now);
        }
        self.set(SHARES, if on { "on" } else { "off" });
    }
    pub fn set_links(&mut self, links: &[Link], now: i64) {
        let all = Json::List(links.iter().map(Link::to_json).collect());
        if self.write_links(&all) {
            self.changed(Part::Words, now);
        }
    }
    fn write_links(&mut self, from: &Json) -> bool {
        let good: Vec<_> = Link::read_all(from).unwrap_or_default().iter().map(Link::to_json).collect();
        self.set(LINKS, &if good.is_empty() { String::new() } else { Json::List(good).to_string() })
    }
    pub fn set_worn(&mut self, worn: &Worn, now: i64) {
        if self.write_worn(worn) {
            self.changed(Part::Words, now);
        }
    }
    fn write_worn(&mut self, worn: &Worn) -> bool {
        self.set(WORN, &if worn.is_none() { String::new() } else { worn.to_json().to_string() })
    }
    pub fn set_picked(&mut self, piece: &Piece, picked: &[String], now: i64) {
        if self.set(&choice_name(piece), &picked.join(",")) {
            self.changed(Part::Words, now);
        }
    }

    /// A picture brought in with the words of a profile, in its old size only.
    pub fn set_small(&mut self, picture: &str, now: i64) {
        let was = self.large().to_string();
        self.set(PICTURE, if units::length(picture) <= MOST_SMALL { picture } else { "" });
        self.set(SHARP, "");
        self.set(LARGE, "");
        if self.large() != was {
            self.changed(Part::Picture, now);
        }
    }

    /// Another picture, in its three sizes, or none. A small one may be missing where the sharp one is small enough; one too
    /// long is left out.
    pub fn set_picture(&mut self, sharp: &str, small: &str, large: &str, now: i64) {
        let fits = |it: &str, most: usize| if units::length(it) <= most { it.to_owned() } else { String::new() };
        let sharp = fits(sharp, MOST_PICTURE);
        let small = Some(fits(small, MOST_SMALL)).filter(|it| !it.is_empty()).unwrap_or_else(|| fits(&sharp, MOST_SMALL));
        let or_none = |it: String, is_there: bool| if is_there { it } else { String::new() };
        let [small, sharp] = [or_none(small.clone(), !sharp.is_empty()), or_none(sharp, !small.is_empty())];
        let large = or_none(fits(large, MOST_LARGE), !small.is_empty());
        if self.write_picture(&small, &sharp, &large) {
            self.changed(Part::Picture, now);
        }
    }
    fn write_picture(&mut self, small: &str, sharp: &str, large: &str) -> bool {
        let was = self.large().to_owned();
        self.set(PICTURE, small);
        self.set(SHARP, sharp);
        self.set(LARGE, large);
        let is_other = self.large() != was;
        let before = Some(was.clone()).filter(|it| is_other && !it.is_empty());
        let others: Vec<_> = self.past().into_iter().filter(|it| *it != was && it != self.large()).collect();
        self.keep_past(before.into_iter().chain(others));
        is_other
    }
    fn keep_past(&mut self, all: impl Iterator<Item = String>) {
        let all: Vec<Json> = all.take(MOST_PAST).map(Into::into).collect();
        self.set(PAST, &if all.is_empty() { String::new() } else { Json::List(all).to_string() });
    }
    pub fn forget_past(&mut self, picture: &str) {
        let all = self.past();
        self.keep_past(all.into_iter().filter(|it| it != picture));
    }

    /// A picture for the banner, or none.
    pub fn set_banner(&mut self, picture: &str, now: i64) {
        if self.set(BANNER, if units::length(picture) <= MOST_BANNER { picture } else { "" }) {
            self.changed(Part::Banner, now);
        }
    }

    /// Other notes than those of the person's name, by the key they are made of, or that name's again.
    pub fn set_notes(&mut self, key: &str, now: i64) {
        let own = if key == self.owner { "" } else { key };
        if self.owner.is_empty() || key.is_empty() || self.notes_key() == key || !is_notes(own) {
            return;
        }
        self.set(&self.notes_name(), own);
        self.changed(Part::Notes, now);
    }

    // --- the same on every device of the account

    /// A part as it is told to the account's other devices, in pieces that each fit what a relay takes at once.
    pub fn pieces(&self, part: Part) -> Vec<Json> {
        match part {
            Part::Words => vec![self.words()],
            Part::Picture if self.small().is_empty() => vec![json!({"p": ""})],
            Part::Picture => vec![json!({"p": self.small()}), json!({"pp": self.get(SHARP)})],
            Part::Banner => vec![json!({"bp": self.banner()})],
            Part::Notes => vec![json!({"key": self.own_notes()})],
        }
    }
    fn words(&self) -> Json {
        let mut picked = Map::default();
        for piece in worn::chosen_about() {
            let kept = self.get(&choice_name(piece));
            if !kept.is_empty() {
                picked.set(piece.id, kept);
            }
        }
        let links: Vec<_> = self.links().iter().map(Link::to_json).collect();
        json!({
            "n": self.name(), "b": self.about(), "st": self.status(), "sl": self.shares_accounts(), "ol": links, "cx": self.worn().to_json(),
            "ch": picked,
        })
    }

    /// Whether notes chosen on two devices at one time are to be those: the later in the alphabet, on both.
    fn wins(&self, said: &Json) -> bool {
        said.get_str("key").is_some_and(|key| units::order(key, self.own_notes()).is_gt())
    }

    /// Takes a part as another device of the account has it, changed at that time, if that is newer. What can't be one is
    /// passed over. True where it was taken.
    pub fn take(&mut self, part: Part, at: i64, said: &Json) -> bool {
        let here = self.at(part);
        if at <= 0 || at < here || at == here && (part != Part::Notes || !self.wins(said)) {
            return false;
        }
        let text = |key: &str| said.get_text(key);
        let taken = match part {
            Part::Words => {
                self.write_words(text("n").as_deref(), text("b").as_deref(), text("st").as_deref());
                if let Some(on) = said.get("sl").and_then(Json::bool) {
                    self.set(SHARES, if on { "on" } else { "off" });
                }
                if let Some(links) = said.get("ol") {
                    self.write_links(links);
                }
                if let Some(worn) = said.get("cx") {
                    self.write_worn(&Worn::read(worn).unwrap_or_default());
                }
                for piece in worn::chosen_about() {
                    let picked = said.get("ch").and_then(|it| it.get_str(piece.id)).filter(|it| units::length(it) < 200);
                    picked.map(|it| self.set(&choice_name(piece), it));
                }
                true
            }
            Part::Picture => text("p").filter(|it| units::length(it) <= MOST_SMALL).is_some_and(|small| {
                let sharp = text("pp").filter(|it| !small.is_empty() && units::length(it) <= MOST_PICTURE).unwrap_or_default();
                self.write_picture(&small, &sharp, "");
                true
            }),
            Part::Banner => text("bp").filter(|it| it.is_empty() || is_banner(it)).is_some_and(|it| {
                self.set(BANNER, &it);
                true
            }),
            Part::Notes => text("key").filter(|it| !self.owner.is_empty() && is_notes(it)).is_some_and(|it| {
                self.set(&self.notes_name(), &it);
                true
            }),
        };
        if taken {
            self.set(&self.clock(part), &at.to_string());
        }
        taken
    }

    /// Puts this profile and what the account's sealed record has of it together: what is newer there is taken, and what is
    /// newer here comes back in the record, to be kept there. None where there is nothing to keep, or the record is one this
    /// version can't read, which is never written over.
    pub fn with_record(&mut self, record: Option<&Json>) -> Option<Json> {
        let mut all = record.cloned().unwrap_or_else(|| json!({"v": 1})).into_map();
        (all.get("v").and_then(Json::int) == Some(1)).then_some(())?;
        let is_map = |it: Option<&Json>| it.is_none_or(|it| it.is_null() || it.map().is_some());
        let mut there = all
            .get("profile")
            .cloned()
            .filter(|_| is_map(all.get("profile")))
            .or_else(|| is_map(all.get("profile")).then_some(Json::Null))?
            .into_map();
        let time = |it: Option<&Json>| match it.and_then(|it| it.get("t")).filter(|it| !it.is_null()) {
            None => Some(0),
            Some(at) => at.int(),
        };
        let parts = [Part::Words, Part::Notes];
        if parts.iter().any(|part| !is_map(there.get(part.name())) || time(there.get(part.name())).is_none()) {
            return None;
        }
        let mut is_newer = false;
        for part in parts {
            let theirs = there.get(part.name()).cloned().unwrap_or(Json::Null);
            let (at, here) = (time(Some(&theirs)).unwrap_or(0), self.at(part));
            let is_tie = at == here && at > 0 && part == Part::Notes && theirs.get_str("key").is_some_and(is_notes);
            if at > here || is_tie && self.wins(&theirs) {
                self.take(part, at, &theirs);
            } else if at < here || is_tie && theirs.get_str("key") != Some(self.own_notes()) {
                let mut ours = theirs.into_map();
                ours.set("t", here);
                for (key, value) in self.pieces(part).remove(0).into_map().0 {
                    ours.set(&key, value);
                }
                there.set(part.name(), ours);
                is_newer = true;
            }
        }
        if all.get("entries").is_none_or(Json::is_null) {
            all.set("entries", Map::default());
        }
        all.set("profile", there);
        is_newer.then(|| all.into())
    }

    // --- as friends are told of it

    /// What a friend is told, sealed. `accounts`: this person's number and linked accounts, each under its network, which go
    /// along only where they are shared.
    pub fn for_friends(&self, username: &str, accounts: &Map) -> Map {
        let mut all = self.open(username, accounts);
        all.set("ol", Json::List(self.links().iter().map(Link::to_json).collect()));
        all
    }
    /// The same for someone who isn't a friend yet, whom it reaches unsealed: without the links.
    pub fn open(&self, username: &str, accounts: &Map) -> Map {
        let mut all = json!({"u": username, "n": self.name(), "b": self.about()}).into_map();
        if !self.small().is_empty() {
            all.set("p", self.small());
        }
        if self.picture() != self.small() {
            all.set("pp", self.picture());
        }
        all.set("st", self.status());
        all.set("l", if self.shares_accounts() { accounts.clone() } else { Map::default() });
        all.set("cx", self.worn().to_json());
        all
    }

    /// Puts the banner to all else that a friend is told at once. Where there is no room it goes by itself after that, and is
    /// what comes back.
    pub fn add_banner(&self, told: &mut Map) -> Option<Json> {
        let banner = Some(self.banner()).filter(|it| is_banner(it)).unwrap_or_default();
        if !banner.is_empty() && units::length(&Json::Map(told.clone()).to_string()) + banner.len() + 8 > MOST_AT_ONCE {
            return Some(json!({"s": "bn", "bp": banner}));
        }
        told.set("bp", banner);
        None
    }
}

/// What someone said of their profile: none for each thing they said nothing of.
#[derive(Debug, Default, PartialEq)]
pub struct Said {
    pub picture: Option<String>,
    pub status: Option<String>,
    pub accounts: Option<Vec<(String, String)>>,
    pub worn: Option<Worn>,
    pub banner: Option<String>,
    pub links: Option<Vec<Link>>,
}

impl Said {
    pub fn read(from: &Json) -> Self {
        let text = |key: &str| from.get_text(key);
        let fits = |it: &String| units::length(it) <= MOST_PICTURE;
        let sharp = text("pp").filter(|it| !it.is_empty() && fits(it));
        // Who says how they are, and no picture, has none any more.
        let none = from.get("st").map(|_| String::new());
        let accounts = |all: &Map| {
            all.0.iter().take(12).filter_map(|(at, it)| Some((at.clone(), it.str().filter(|it| units::length(it) <= 80)?.into()))).collect()
        };
        Self {
            picture: sharp.or_else(|| text("p").filter(fits)).or(none),
            status: text("st"),
            accounts: from.get("l").and_then(Json::map).map(accounts),
            worn: from.get("cx").and_then(Worn::read),
            banner: text("bp").map(|it| if is_banner(&it) { it } else { String::new() }),
            links: from.get("ol").and_then(Link::read_all),
        }
    }
}

/// Where the choice about a piece is kept, whether it is worn or not.
fn choice_name(piece: &Piece) -> String {
    format!("me_choice_{}", piece.id)
}

/// Whether notes can be made of a key a person chose: nothing for their name's own, or one of ours.
pub(super) fn is_notes(key: &str) -> bool {
    let digits = key.strip_prefix("orbit-");
    key.is_empty() || digits.is_some_and(|it| (1..=10).contains(&it.len()) && it.bytes().all(|c| c.is_ascii_digit()))
}

/// Whether a picture can be a banner.
pub fn is_banner(picture: &str) -> bool {
    !picture.is_empty() && picture.len() <= MOST_BANNER && picture.bytes().all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c))
}

/// What names a picture where it doesn't go itself.
pub fn mark(picture: &str) -> String {
    if picture.is_empty() { String::new() } else { hex(&sha256(picture.as_bytes())[..6]) }
}

/// A person's name as it is said: with no `@` in front.
pub fn bare_name(name: &str) -> &str {
    units::trim(units::trim(name).trim_start_matches('@'))
}

/// A text without gaps around it, and one space for each in it.
pub(crate) fn one_line(text: &str) -> String {
    units::trim(text).split(is_gap).filter(|it| !it.is_empty()).collect::<Vec<_>>().join(" ")
}
