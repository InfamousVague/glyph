//! A circle's record: its name and look, its spaces, its admins, and what later parts of the app put beside them, as one
//! text signed by its owner or an admin. Every member keeps the newest, and passes it on as it was written.
//!
//! Three things hold it together. A record is judged by its text, which is never written anew from what was read of it.
//! Whatever this version does not know in it is kept and passed on. And the list of admins is the owner's alone: each time
//! it changes it gets the next number, which counts before the record's own, so that no one taken off it can bring back
//! a list that had them.
use super::pay::Terms;
use super::rights::{Exceptions, Role, exceptions, given, roles};
use crate::crypto::{derive, is_key, name_of, sha256, verify};
use crate::files::{hex, is_hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::names;
use crate::text::units;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

/// The colours a circle or an agent may have.
pub const HUES: [&str; 12] = ["blue", "purple", "coral", "green", "amber", "indigo", "orange", "cyan", "rose", "mint", "magenta", "slate"];

/// The longest a record may be: its text by letters, and the whole of it by bytes as it is sent.
pub(crate) const LONGEST: usize = 60_000;
pub const LONGEST_PICTURE: usize = 24_000;
pub const LONGEST_BANNER: usize = 26_000;
pub(crate) const MOST_GROUPINGS: usize = 50;
const MOST_MOVES: usize = 8;

/// No record or list is numbered this high, for a browser counts no further.
pub(super) const TOP: i64 = 1 << 53;

names! {
    /// What a space is for. In an open one people walk about and hear who is near.
    pub enum SpaceKind { Voice, Text, Files, Open }
    /// Who writes in a space: people alone, agents too, or agents alone.
    pub enum SpaceWriters { People, Both, Agents }
}

impl SpaceWriters {
    pub fn from_wire(wire: Option<&str>) -> Self {
        match wire {
            Some("h" | "human") => SpaceWriters::People,
            Some("a" | "agents") => SpaceWriters::Agents,
            _ => SpaceWriters::Both,
        }
    }
}

impl SpaceKind {
    pub fn word(self) -> &'static str {
        ["voice", "text", "files", "open"][self as usize]
    }
    /// The kind a word is, as Dart had it: a voice space for any other.
    pub fn of(word: &str) -> Self {
        Self::known(word).unwrap_or(Self::Voice)
    }
    fn known(word: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|kind| kind.word() == word)
    }
    pub fn has_voice(self) -> bool {
        matches!(self, Self::Voice | Self::Open)
    }
}

/// One space of a circle.
#[derive(Clone, Debug)]
pub struct Space {
    /// What its room, its key and its files come from.
    pub seed: String,
    pub name: String,
    pub kind: SpaceKind,
    /// A kind of a later version's, kept as it came. Until then it is a text space here.
    pub odd_kind: Option<String>,
    pub order: i64,
    /// The heading it stands under.
    pub grouping: Option<String>,
    /// All else said of it.
    pub rest: Map,
}

impl Space {
    pub fn new(seed: &str, name: &str, kind: SpaceKind, order: i64) -> Self {
        Self { seed: seed.into(), name: name.into(), kind, odd_kind: None, order, grouping: None, rest: Map::default() }
    }

    fn read(j: &Json) -> Option<Self> {
        let mut rest = j.map()?.clone();
        let seed = rest.remove("s")?.str().filter(|seed| is_hex(seed, 64))?.to_owned();
        let name = words(rest.remove("n"), 100)?;
        let (kind, odd_kind) = match rest.remove("k") {
            None | Some(Json::Null) => (SpaceKind::Voice, None),
            Some(word) => match word.str().and_then(SpaceKind::known) {
                Some(kind) => (kind, None),
                None => (SpaceKind::Text, Some(word.text().map_or_else(|| word.to_string(), Into::into))),
            },
        };
        let order = rest.remove("o").and_then(|order| order.int()).unwrap_or(0);
        Some(Self { seed, name, kind, odd_kind, order, grouping: words(rest.remove("g"), usize::MAX), rest })
    }

    pub fn write(&self) -> Json {
        let mut all = self.rest.clone();
        all.0.retain(|(_, one)| !one.is_null());
        let mut put = |key: &str, one: Json| all.0.push((key.into(), one));
        put("s", self.seed.as_str().into());
        put("n", self.name.as_str().into());
        match &self.odd_kind {
            Some(word) => put("k", word.as_str().into()),
            None if self.kind == SpaceKind::Voice => {}
            None => put("k", self.kind.word().into()),
        }
        put("o", self.order.into());
        if let Some(grouping) = &self.grouping {
            put("g", grouping.as_str().into());
        }
        all.into()
    }

    pub(super) fn is(&self, key: &str) -> bool {
        self.rest.get(key) == Some(&Json::Bool(true))
    }

    /// A call only those who may sign the record are let into.
    pub fn admins_only(&self) -> bool {
        self.is("adm") && self.kind.has_voice()
    }

    pub fn writers(&self) -> SpaceWriters {
        SpaceWriters::from_wire(self.rest.get("agm").and_then(Json::str))
    }

    /// When it was opened to the web; 0 once it was closed.
    pub fn web(&self) -> Option<i64> {
        self.rest.get("web")?.int()
    }
    /// Whether it can be: a plain text space, that is no one else's too.
    pub fn may_be_on_web(&self) -> bool {
        let plain = self.kind == SpaceKind::Text && self.odd_kind.is_none() && !self.read_only();
        plain && self.rest.get("sms").is_none_or(Json::is_null) && self.writers() != SpaceWriters::Agents && !self.is_blend()
    }
    pub fn is_on_web(&self) -> bool {
        self.web() > Some(0) && self.may_be_on_web()
    }
}

/// A circle's record. What it says of people is read once, as it comes, and what a key has to say of them when it is
/// first asked: a page of messages asks of each who wrote it.
#[derive(Clone, Debug)]
pub struct Record {
    /// The owner's public key in hex, which is in the circle's link, and the id it makes.
    pub owner: String,
    pub owner_id: String,
    pub version: i64,
    pub name: String,
    pub hue: String,
    pub icon: String,
    pub picture: Option<String>,
    pub spaces: Vec<Space>,
    /// The owner's signature for each admin, by their ids. One that does not hold makes no one an admin.
    pub admins: BTreeMap<String, String>,
    /// How often the owner has changed that list, and their signature over the list as it is.
    pub list: i64,
    pub list_signature: Option<String>,
    /// All else in it, some of it another version's.
    pub rest: Map,
    /// Who signed it: their id, their key and the signature, both in hex.
    pub by: Option<String>,
    pub key: Option<String>,
    pub signature: Option<String>,
    text: String,

    pub roles: Vec<Role>,
    pub given: BTreeMap<String, Vec<String>>,
    pub exceptions: Exceptions,
    pub banned: BTreeSet<String>,
    /// When each of those put out was, until they came back.
    pub kicked: BTreeMap<String, i64>,

    list_holds: OnceCell<bool>,
    admin_holds: RefCell<BTreeMap<String, bool>>,
    terms: OnceCell<Option<Terms>>,
}

impl Record {
    /// What is known of a circle before its record has come: what a link says.
    pub fn blank(owner: &str, name: &str, hue: &str) -> Self {
        let mut it = Self::of(owner.into(), Map::default());
        (it.name, it.hue) = (name.into(), hue.into());
        it.write_text();
        it
    }

    fn of(owner: String, rest: Map) -> Self {
        Self {
            owner,
            owner_id: String::new(),
            version: 0,
            name: "Circle".into(),
            hue: "indigo".into(),
            icon: "users".into(),
            picture: None,
            spaces: vec![],
            admins: BTreeMap::new(),
            list: 0,
            list_signature: None,
            rest,
            by: None,
            key: None,
            signature: None,
            text: String::new(),
            roles: vec![],
            given: BTreeMap::new(),
            exceptions: BTreeMap::new(),
            banned: BTreeSet::new(),
            kicked: BTreeMap::new(),
            list_holds: OnceCell::new(),
            admin_holds: RefCell::default(),
            terms: OnceCell::new(),
        }
    }

    /// A record as it is kept and sent: its text, and who signed it.
    pub fn read(j: &Json) -> Option<Self> {
        let text = j.get("b")?.str().filter(|text| units::length(text) <= LONGEST)?;
        let Json::Map(mut rest) = Json::read(text)? else { return None };
        let mut take = |key: &str| rest.remove(key);
        let (owner, version, name) = (take("o")?, take("v")?.int()?, take("n")?);
        name.text()?;
        let list = take("gv").and_then(|list| list.int()).unwrap_or(0);
        [version, list].iter().all(|number| (0..TOP).contains(number)).then_some(())?;
        let (hue, icon, picture, spaces, admins, list_signature) = (take("h"), take("i"), take("p"), take("sp"), take("g"), take("gs"));

        let mut it = Self::of(owner.str()?.into(), rest);
        (it.version, it.list, it.by, it.key, it.signature) = (version, list, j.maybe_str("by")?, j.maybe_str("k")?, j.maybe_str("s")?);
        it.name = words(Some(name), usize::MAX).unwrap_or(it.name);
        it.hue = known_hue(hue.as_ref()).unwrap_or(&it.hue).into();
        it.icon = icon.as_ref().and_then(Json::text).map_or(it.icon, Into::into);
        it.picture = picture.as_ref().and_then(Json::text).filter(|it| units::length(it) <= LONGEST_PICTURE).map(Into::into);
        // A space named twice is there once.
        let mut had = BTreeSet::new();
        let spaces = spaces.as_ref().and_then(Json::list).unwrap_or_default().iter();
        it.spaces = spaces.filter_map(Space::read).filter(|space| had.insert(space.seed.clone())).collect();
        let admins = admins.iter().flat_map(Json::members);
        it.admins = admins.filter_map(|(id, signature)| Some((id.clone(), signature.str()?.to_owned()))).collect();
        it.list_signature = list_signature.and_then(|it| Some(it.str()?.to_owned()));
        it.text = text.into();
        it.read_people();
        Some(it)
    }

    /// As [`Self::read`] reads it, letter for letter what came.
    pub fn write(&self) -> Json {
        json!({"b": self.text.as_str(), "by": self.by.as_deref(), "k": self.key.as_deref(), "s": self.signature.as_deref()})
    }

    /// Whether it can still be sent to the others.
    pub fn fits(&self) -> bool {
        json!({"t": "circle", "m": self.write()}).to_string().len() <= LONGEST
    }

    /// The bytes a first page takes before the owner and the signature are known.
    pub(crate) fn first_page_bytes(name: &str, rest: Map, spaces: Vec<Space>) -> usize {
        let mut draft = Self::of("0".repeat(66), rest);
        draft.version = 1;
        draft.name = name.into();
        draft.spaces = spaces;
        draft.write_text();
        draft.text.len()
    }

    /// Reads who is what out of [`Self::rest`], again after any of it was changed.
    pub(super) fn read_people(&mut self) {
        self.owner_id = unhex(&self.owner).and_then(|key| name_of(&key)).unwrap_or_default();
        self.roles = roles(&self.rest);
        self.given = given(&self.rest, &self.roles);
        self.exceptions = exceptions(&self.rest, &self.roles);
        let banned = self.rest.get("rm").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str);
        self.banned = banned.filter(|id| *id != self.owner_id).map(Into::into).collect();
        let kicked = self.rest.get("kk").into_iter().flat_map(Json::members);
        self.kicked = kicked.filter(|(id, _)| *id != self.owner_id).filter_map(|(id, at)| Some((id.clone(), at.int()?))).collect();
        (self.list_holds, self.admin_holds, self.terms) = (OnceCell::new(), RefCell::default(), OnceCell::new());
    }

    /// Writes its text from what it now is: only for one that is still to be signed. What this version does not know of
    /// goes first, as every version has written it.
    pub(super) fn write_text(&mut self) {
        let mut all = self.rest.clone();
        let mut put = |key: &str, one: Json| all.0.push((key.into(), one));
        put("o", self.owner.as_str().into());
        put("v", self.version.into());
        put("n", self.name.as_str().into());
        put("h", self.hue.as_str().into());
        put("i", self.icon.as_str().into());
        if let Some(picture) = &self.picture {
            put("p", picture.as_str().into());
        }
        put("sp", self.spaces.iter().map(Space::write).collect::<Vec<_>>().into());
        put("g", self.admins_by_id());
        if self.list > 0 {
            put("gv", self.list.into());
        }
        if let Some(signature) = &self.list_signature {
            put("gs", signature.as_str().into());
        }
        self.text = Json::Map(all).to_string();
        self.signature = None;
        self.read_people();
    }

    pub(super) fn admins_by_id(&self) -> Json {
        by_key(Map(self.admins.iter().map(|(id, signature)| (id.clone(), signature.as_str().into())).collect()))
    }

    // Who is believed.

    /// What is signed of it: the text as it was written.
    pub(super) fn words(&self) -> String {
        let [by, key] = [&self.by, &self.key].map(|it| it.as_deref().unwrap_or_default());
        format!("ghost-circle manifest|{}|{by}|{key}", self.text)
    }
    pub(super) fn list_words(&self) -> String {
        list_words(&self.owner, self.list, &self.admins_by_id())
    }

    /// Whether the owner made someone an admin: their signature for this one, in a list that is theirs too.
    pub fn is_admin(&self, id: &str) -> bool {
        let Some(signature) = self.admins.get(id).filter(|_| self.list_holds()) else { return false };
        let mut known = self.admin_holds.borrow_mut();
        *known.entry(id.into()).or_insert_with(|| signed(&self.owner, &admin_words(&self.owner, id), signature))
    }

    pub(super) fn list_holds(&self) -> bool {
        let holds = || self.list == 0 || self.list_signature.as_ref().is_some_and(|it| signed(&self.owner, &self.list_words(), it));
        *self.list_holds.get_or_init(holds)
    }

    /// The owner and the admins, whose changes to the record are believed.
    pub fn can_sign(&self, id: &str) -> bool {
        !id.is_empty() && (id == self.owner_id || self.is_admin(id))
    }

    /// Whether it is truly of the circle of `owner`, and signed by someone who may.
    pub fn trusted_for(&self, owner: &str) -> bool {
        let (Some(by), Some(key), Some(signature)) = (&self.by, &self.key, &self.signature) else { return false };
        !owner.is_empty() && self.owner == owner && signed_by(by, key, &self.words(), signature) && self.can_sign(by)
    }

    /// Whether it takes the place of `held` in the circle of `owner`. An admin's never does where the list of admins is
    /// another than in the one held.
    pub fn follows(&self, held: &Self, owner: &str) -> bool {
        (self.list, self.version) > (held.list, held.version)
            && self.trusted_for(owner)
            && (self.by.as_ref() == Some(&self.owner_id) || held.signature.is_none() || (self.list, &self.admins) == (held.list, &held.admins))
    }

    /// What the circle asks for, where its owner signed it and it is paid where this version can pay.
    pub fn terms(&self) -> Option<&Terms> {
        let read = || Terms::read(self.rest.get("pay")?).filter(|terms| terms.is_here() && terms.is_signed_by(&self.owner));
        self.terms.get_or_init(read).as_ref()
    }
    /// It asks for something, and no one can say what: nobody is let in for nothing, and nobody can pay.
    pub fn terms_broken(&self) -> bool {
        self.rest.get("pay").is_some_and(|it| !it.is_null()) && self.terms().is_none()
    }
    /// Those let in for nothing.
    pub fn comped(&self) -> BTreeSet<&str> {
        self.rest.get("pc").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str).collect()
    }

    // An owner who started over.

    pub fn has_owner_move(&self) -> bool {
        matches!(self.rest.get("om"), Some(Json::Map(_) | Json::List(_)))
    }

    /// The owner's moves from key to key up to the one it now has, the oldest first; none where one of them does not
    /// hold for the circle of this seed.
    pub fn owner_moves(&self, seed: &str, now: i64) -> Option<Vec<Move>> {
        let hops = self.hops();
        let mut all: Vec<Move> = vec![];
        (hops.len() <= MOST_MOVES).then_some(())?;
        for hop in hops {
            let made = Move::read(hop.get("mv")?, now).filter(|made| all.last().is_none_or(|last| last.to == made.from))?;
            let signature = unhex(hop.get("s")?.str().filter(|it| it.len() <= 200)?)?;
            verify(&unhex(&made.from)?, &owner_move_words(seed, &unhex(&made.to)?), &signature).then_some(())?;
            all.push(made);
        }
        (all.last()?.to == self.owner).then_some(all)
    }
    pub(super) fn hops(&self) -> &[Json] {
        match self.rest.get("om") {
            Some(Json::List(all)) => all,
            Some(one @ Json::Map(_)) => std::slice::from_ref(one),
            _ => &[],
        }
    }
    /// Those of the moves that lead here from the key `from`.
    pub fn owner_moves_from(&self, from: &str, seed: &str, now: i64) -> Option<Vec<Move>> {
        if from == self.owner {
            return Some(vec![]);
        }
        let mut all = self.owner_moves(seed, now)?;
        let at = all.iter().position(|one| one.from == from)?;
        Some(all.split_off(at))
    }

    // How it looks.

    pub fn space(&self, seed: &str) -> Option<&Space> {
        self.spaces.iter().find(|space| space.seed == seed)
    }

    /// The spaces as they are listed.
    pub fn ordered(&self) -> Vec<&Space> {
        let mut all: Vec<_> = self.spaces.iter().collect();
        all.sort_by_cached_key(|space| (space.order, space.name.to_lowercase().encode_utf16().collect::<Vec<_>>()));
        all
    }

    /// The headings the spaces stand under, those with none under them too.
    pub fn groupings(&self) -> Vec<String> {
        let kept = self.rest.get("gp").and_then(Json::list).unwrap_or_default().iter().take(MOST_GROUPINGS).filter_map(Json::str);
        let kept = kept.filter(|name| !units::trim(name).is_empty() && units::length(name) <= 100);
        let mut all: Vec<String> = vec![];
        for name in kept.chain(self.ordered().iter().filter_map(|space| space.grouping.as_deref())) {
            if all.iter().all(|had| had != name) {
                all.push(name.into());
            }
        }
        all
    }

    pub fn banner(&self) -> Option<&str> {
        self.rest.get("bn")?.str().filter(|it| units::length(it) <= LONGEST_BANNER)
    }
    /// Where the whole banner is, and the whole picture: the record itself holds a small one.
    pub fn banner_file(&self) -> Option<&Map> {
        self.rest.get("bf")?.map()
    }
    /// None where an older version has put another picture in place since.
    pub fn picture_file(&self) -> Option<&Map> {
        let of = picture_mark(self.picture.as_ref()?);
        self.rest.get("pf")?.map().filter(|file| file.get("of").and_then(Json::str) == Some(&of))
    }
    /// The word the circle is found by.
    pub fn word(&self) -> Option<&str> {
        self.rest.get("iw")?.str().filter(|it| units::length(it) <= 32)
    }
    /// The number of the newest key the circle's words are sealed with; 0 before it had any.
    pub fn key_epoch(&self) -> i64 {
        self.rest.get("ke").and_then(Json::int).unwrap_or(0).max(0)
    }

    /// What a plugin is set to for the whole circle.
    pub fn plugin(&self, id: &str) -> Option<&Map> {
        self.rest.get("pl")?.get(id)?.map()
    }
    pub fn plugin_on(&self, id: &str) -> Option<bool> {
        Some(self.plugin(id)?.get("on") == Some(&Json::Bool(true)))
    }
}

/// An identity that started over with new keys: the old one said so, and the new one that it is them.
#[derive(Clone, Debug, PartialEq)]
pub struct Move {
    /// The two public keys, in hex.
    pub from: String,
    pub to: String,
    pub at: i64,
    /// Which of the account's devices it was made on, where it is known.
    pub device: String,
}

impl Move {
    pub(super) fn read(j: &Json, now: i64) -> Option<Self> {
        let it = crate::signed::Move::check(j, now, None)?;
        Some(Self { from: hex(&it.old_key), to: hex(&it.new_key), at: it.at, device: it.device })
    }
}

/// A map in the order of its keys, as whoever signed it wrote it.
pub(super) fn by_key(mut all: Map) -> Json {
    all.0.sort_by(|a, b| units::order(&a.0, &b.0));
    all.into()
}

/// What an owner signs with the old key to hand the circle of this seed to the new one.
pub fn owner_move_words(seed: &str, new: &[u8]) -> Vec<u8> {
    [&b"ghost-circle-owner v1\n"[..], &unhex(seed).unwrap_or_default(), new].concat()
}

/// What an owner signs to make someone an admin.
pub(super) fn admin_words(owner: &str, id: &str) -> String {
    format!("ghost-circle admin|{owner}|{id}")
}
pub(super) fn list_words(owner: &str, number: i64, admins: &Json) -> String {
    format!("ghost-circle grants|{owner}|{number}|{admins}")
}

/// Whether `signature` over `words` is the holder's of `key`, both in hex.
pub(super) fn signed(key: &str, words: &str, signature: &str) -> bool {
    unhex(key).zip(unhex(signature)).is_some_and(|(key, signature)| verify(&key, words.as_bytes(), &signature))
}
/// The same, where `name` is also to be the one that key goes by.
pub(super) fn signed_by(name: &str, key: &str, words: &str, signature: &str) -> bool {
    let bytes = unhex(key).zip(unhex(signature));
    bytes.is_some_and(|(key, signature)| crate::crypto::signed_by(name, &key, words.as_bytes(), &signature))
}

/// Which small picture a whole one goes with.
pub fn picture_mark(picture: &str) -> String {
    hex(&sha256(picture.as_bytes())[..6])
}

/// The colour a circle has until it is given one.
pub fn hue_of_seed(seed: &str) -> &'static str {
    let sum = seed.encode_utf16().fold(0u32, |sum, unit| sum.wrapping_mul(31).wrapping_add(unit.into()) & 0x7fff_ffff);
    HUES[sum as usize % HUES.len()]
}
pub(super) fn known_hue(j: Option<&Json>) -> Option<&str> {
    j?.str().filter(|hue| HUES.contains(hue))
}

/// A text with no gaps around it, cut to `most`; none where nothing is left.
pub(super) fn words(j: Option<Json>, most: usize) -> Option<String> {
    let text = j?.text()?.into_owned();
    Some(units::cut(units::trim(&text), most).to_owned()).filter(|it| !it.is_empty())
}

/// A circle as this device holds it.
#[derive(Clone, Debug)]
pub struct Circle {
    /// What its room, its key and its token come from: who has it is in the circle.
    pub seed: String,
    /// The owner's key as the circle's link or its record said it first; every record is judged by it. Empty where a
    /// link from long ago named none.
    pub owner: String,
    pub record: Record,
    /// It was made by this identity.
    pub mine: bool,
}

impl Circle {
    pub fn read(j: &Json) -> Option<Self> {
        let seed = j.get("s")?.str().filter(|seed| is_hex(seed, 64))?;
        let owner = j.get("o").and_then(Json::str).filter(|owner| is_key(owner)).unwrap_or_default();
        let record = Record::read(j.get("m")?).filter(|record| record.owner == owner)?;
        Some(Self { seed: seed.into(), owner: owner.into(), record, mine: j.get("mine").and_then(Json::int) == Some(1) })
    }
    pub fn write(&self) -> Json {
        let mut all = json!({"s": self.seed.as_str(), "o": self.owner.as_str(), "m": self.record.write()});
        if let (Json::Map(all), true) = (&mut all, self.mine) {
            all.set("mine", 1);
        }
        all
    }

    /// Only its link is known yet.
    pub fn is_waiting(&self) -> bool {
        self.record.signature.is_none() && self.record.version == 0 && self.record.spaces.is_empty()
    }

    /// The circle under a record that was heard; none where it keeps the one it has. A record of another owner is taken
    /// only where the moves in it lead there from this one.
    pub fn with(&self, heard: Record, now: i64) -> Option<Self> {
        let same = heard.owner == self.owner || heard.owner.is_empty() || self.owner.is_empty();
        let taken = if same {
            heard.follows(&self.record, &self.owner)
        } else {
            heard.trusted_for(&heard.owner) && heard.owner_moves_from(&self.owner, &self.seed, now).is_some()
        };
        taken.then(|| Self { owner: heard.owner.clone(), record: heard, ..self.clone() })
    }

    /// Its room on the relay, what lets one into it, and what is sealed there until the circle has keys.
    pub fn room(&self) -> String {
        hex(&derived(&self.seed, "circle room")[..16])
    }
    pub fn token(&self) -> String {
        hex(&derived(&self.seed, "circle token"))
    }
    pub fn key(&self) -> Vec<u8> {
        derived(&self.seed, "circle key")
    }

    pub fn channel(&self, space: &Space) -> Channel {
        let guest = space.guest();
        let blend = space.is_blend();
        let web = |at| if space.is_on_web() && self.record.rest.get("pay").is_none_or(Json::is_null) { at } else { 0 };
        Channel {
            only_admins_of: Some(&self.record.owner).filter(|owner| space.admins_only() && !blend && is_key(owner)).cloned(),
            owner: guest.map_or_else(|| self.owner.clone(), |guest| guest.owner),
            blend,
            web: space.web().map(web),
        }
    }
}

/// What the room of a space is opened with, beside the space's own seed.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    /// Whose word counts there: the circle's owner, or the owner of the blend's host.
    pub owner: String,
    pub blend: bool,
    /// The key that says who is let into the call, where only admins are.
    pub only_admins_of: Option<String>,
    pub web: Option<i64>,
}

/// One of the things a seed comes to.
pub(crate) fn derived(seed: &str, what: &str) -> Vec<u8> {
    derive(&unhex(seed).unwrap_or_default(), what).to_vec()
}
