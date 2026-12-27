//! What a circle says to those who come in, the spaces where only its admins write, the wait between two messages in a
//! space, and the lines of news each member's own app writes into a space of the circle.
use super::record::{Record, Space, SpaceKind, derived};
use crate::crypto::{is_key, sha256};
use crate::files::{hex, unhex};
use crate::json::{Json, Map};
use crate::text::units;
use crate::{json, names};

pub const LONGEST_WELCOME: usize = 1000;
/// Where newcomers are greeted in a circle whose admins chose nowhere: no space has such a seed.
pub(super) const NOWHERE: &str = "none";
/// The waits between two messages of one person that a space can ask for, in seconds. None is 0.
pub const SLOW: [i64; 12] = [0, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600];

impl Space {
    /// Only those who may sign the record write in it.
    pub fn read_only(&self) -> bool {
        self.is("rdo")
    }
    /// How long each person waits before they write again; whoever manages the spaces does not.
    pub fn slow(&self) -> i64 {
        self.rest.get("slow").and_then(Json::int).filter(|wait| SLOW.contains(wait)).unwrap_or(0)
    }
}

impl Record {
    pub fn welcome_text(&self) -> String {
        let text = self.rest.get("wl").and_then(|said| said.get("t")?.text()).unwrap_or_default();
        units::cut(units::trim(&text), LONGEST_WELCOME).into()
    }
    /// Where newcomers land, and where the welcome is shown.
    pub fn welcome_space(&self) -> Option<&str> {
        Some(&self.space(self.rest.get("wl")?.get("s")?.str()?)?.seed)
    }
    /// The read-only space its comings and goings are told in.
    pub fn system_space(&self) -> Option<&str> {
        let space = self.space(self.rest.get("sy")?.str()?).filter(|space| space.read_only())?;
        Some(&space.seed)
    }
    /// The space where each app greets who comes in. Where no one ever chose, it is the general chat.
    pub fn greet_space(&self) -> Option<&str> {
        match self.rest.get("gr").and_then(Json::str) {
            Some(NOWHERE) => None,
            chosen => chosen.and_then(|seed| self.space(seed)).map(|space| space.seed.as_str()).or_else(|| self.general()),
        }
    }
    /// The first space of that name where every member of this circle, and nobody of another, may write.
    pub fn general(&self) -> Option<&str> {
        let own = |space: &Space| ["bl", "bg"].iter().all(|key| space.rest.get(key).is_none_or(Json::is_null));
        let is = |space: &&&Space| {
            units::trim(&space.name).eq_ignore_ascii_case("general") && space.kind != SpaceKind::Files && !space.read_only() && own(space)
        };
        self.ordered().iter().find(is).map(|space| space.seed.as_str())
    }
}

/// The welcome as one newcomer reads it.
pub fn welcome_for(text: &str, name: &str) -> String {
    let name = units::trim(name);
    text.replace("{name}", if name.is_empty() { "friend" } else { name })
}

/// A room the relay itself guards: its name is made of the owner's key, so the relay can check whose list of admins says
/// who may write there, or come in.
#[derive(Clone, Debug, PartialEq)]
pub struct Guarded {
    pub room: String,
    /// What a device joins it with.
    pub join: Json,
}

/// The chat of a space where only admins write.
pub fn read_only_room(record: &Record, space: &Space) -> Option<Guarded> {
    space.read_only().then(|| guarded(record, space, "read-only room", "ghost-ro|"))?
}
/// The call only admins are let into.
pub fn admins_only_room(record: &Record, space: &Space) -> Option<Guarded> {
    let mut it = (space.admins_only() && !space.is_blend()).then(|| guarded(record, space, "admins-only room", "ghost-adm|"))??;
    if let Json::Map(join) = &mut it.join {
        join.0.insert(2, ("only".into(), true.into()));
    }
    Some(it)
}

/// The name of a room that is bound to an owner's key.
pub(crate) fn guarded_name(mark: &str, base: &[u8], owner: &str) -> Option<String> {
    Some(hex(&sha256(&[mark.as_bytes(), base, &unhex(owner)?].concat())[..16]))
}

fn guarded(record: &Record, space: &Space, what: &str, mark: &str) -> Option<Guarded> {
    is_key(&record.owner).then_some(())?;
    let base = &derived(&space.seed, what)[..16];
    let room = guarded_name(mark, base, &record.owner)?;
    let mut join = json!({"base": hex(base), "owner": record.owner.as_str(), "gv": record.list, "g": record.admins_by_id()});
    if let (Json::Map(join), Some(signature)) = (&mut join, &record.list_signature) {
        join.set("gs", signature.as_str());
    }
    Some(Guarded { room, join })
}

names! {
    /// What a line of news is of.
    pub enum CircleNews {
        Joined, Banned, Kicked, Admin, NoAdmin,
        /// Told in a blend, of another circle.
        BlendIn, BlendOut,
        /// Told in a circle, of a blend another circle hosts.
        BlendAdded, BlendLeft,
        RelayOffered, RelayAccepted, RelayWithdrawn, RelayDeclined,
    }
}

const NEWS: [&str; 13] = ["j", "r", "k", "a", "u", "bi", "bo", "ba", "bl", "ro", "ra", "rw", "rd"];

/// One line of news, kept on this device alone.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub news: CircleNews,
    /// Whom or what it is of, and the name it went by.
    pub id: String,
    pub name: String,
    /// The host of a blend.
    pub more: String,
    pub at: i64,
}

impl Note {
    pub fn read(j: &Json) -> Option<Self> {
        let news = j.get("k")?.str().and_then(|word| NEWS.iter().position(|one| *one == word))?;
        let (name, more) = (j.get_text("n").unwrap_or_default(), j.get_text("x").unwrap_or_default());
        Some(Self { news: CircleNews::ALL[news], id: j.get_text("i")?, name, more, at: j.get("at")?.int()? })
    }
    pub fn write(&self) -> Json {
        let mut all = json!({"k": NEWS[self.news as usize], "i": self.id.as_str(), "n": self.name.as_str(), "at": self.at});
        if let (Json::Map(all), false) = (&mut all, self.more.is_empty()) {
            all.set("x", self.more.as_str());
        }
        all
    }
}

/// What a new record tells of people and blends that the one before did not.
pub fn news(was: &Record, now: &Record, name_of: impl Fn(&str) -> String, at: i64) -> Vec<Note> {
    let of = |news, id: &str| Note { news, id: id.into(), name: name_of(id), more: String::new(), at };
    let gone = was.admins.keys().filter(|id| was.is_admin(id) && !now.is_admin(id));
    let mut all: Vec<_> = gone.map(|id| of(CircleNews::NoAdmin, id)).collect();
    all.extend(now.banned.difference(&was.banned).map(|id| of(CircleNews::Banned, id)));
    let kicked = |(id, at): &(&String, &i64)| !now.banned.contains(*id) && was.kicked.get(*id).is_none_or(|before| before < at);
    all.extend(now.kicked.iter().filter(kicked).map(|(id, _)| of(CircleNews::Kicked, id)));
    all.extend(now.admins.keys().filter(|id| now.is_admin(id) && !was.is_admin(id)).map(|id| of(CircleNews::Admin, id)));

    let blends = |all: &Record| -> Vec<(String, String, String)> {
        let guests = all.spaces.iter().filter(|space| space.rest.get("bl").is_none_or(Json::is_null));
        let host = |by: &Map| by.get("hn").and_then(Json::text).unwrap_or_default().into_owned();
        guests.filter_map(|space| Some((space.seed.clone(), space.name.clone(), host(space.rest.get("bg")?.map()?)))).collect()
    };
    let (had, has) = (blends(was), blends(now));
    let mut told = |news, these: Vec<(String, String, String)>, others: &[(String, String, String)]| {
        let fresh = these.into_iter().filter(|one| others.iter().all(|other| other.0 != one.0));
        all.extend(fresh.map(|(id, name, more)| Note { news, id, name, more, at }));
    };
    told(CircleNews::BlendAdded, has.clone(), &had);
    told(CircleNews::BlendLeft, had, &has);
    all
}
