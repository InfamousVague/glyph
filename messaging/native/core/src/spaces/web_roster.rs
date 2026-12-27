//! What a circle says of one of its spaces that is open to websites, for the pages there: its admins, its moderators and
//! whoever it put out, as a roster of the SDK's second form (its PROTOCOL.md, "Rosters"). The app goes by the circle's own
//! list; a page has the space's link alone. This form names its room, in its grants too, so an admin here is one nowhere
//! else. The owner's signature starts an epoch, over all that was signed before; an admin's keeps the epoch and changes only
//! who is banned. `vectors/web_roster_vectors.json` has some.
use super::roster::{ADMIN, MEMBER, MODERATOR, Role};
use super::{holds, is_hex, put, said, unhex};
use crate::crypto::{name_of, verify};
use crate::files::hex;
use crate::json::{Json, Map};
use std::collections::{BTreeMap, BTreeSet};

/// The largest whole number a page can count to.
const MOST: i64 = (1 << 53) - 1;
/// What is signed, in its order.
const FIELDS: [&str; 14] = ["o", "v", "roles", "a", "g", "b", "m", "n", "rm", "sv", "e", "es", "by", "k"];

/// Checked as it is read.
#[derive(Clone, Debug)]
pub struct WebRoster {
    /// As it was said, to be kept and handed on.
    pub json: Map,
    pub epoch: i64,
    pub version: i64,
    pub by: String,
    pub assigned: BTreeMap<String, String>,
    pub banned: BTreeSet<String>,
}

/// Whom a circle names in one: its admins, its moderators and whoever it put out.
#[derive(Clone, Copy, Debug)]
pub struct Named<'a> {
    pub admins: &'a BTreeSet<String>,
    pub moderators: &'a BTreeSet<String>,
    pub removed: &'a BTreeSet<String>,
}

impl Named<'_> {
    fn assigned(&self) -> BTreeMap<String, String> {
        let all = self.moderators.iter().map(|it| (it, MODERATOR)).chain(self.admins.iter().map(|it| (it, ADMIN)));
        all.filter(|(id, _)| !self.removed.contains(*id)).map(|(id, role)| (id.clone(), role.into())).collect()
    }
}

fn grant_words(owner: &str, room: &str, id: &str) -> Vec<u8> {
    format!("ghost-hangout admin v2|{owner}|{room}|{id}").into_bytes()
}

fn epoch_words(owner: &str, room: &str, epoch: i64) -> Vec<u8> {
    format!("ghost-hangout epoch v2|{owner}|{room}|{epoch}").into_bytes()
}

impl WebRoster {
    /// None unless it is a roster of `owner`'s space `room`, signed by the owner or by an admin the owner named in it.
    pub fn read(j: &Json, owner: &str, room: &str) -> Option<Self> {
        let is_id = |it: &str| is_hex(it, 32);
        let count = |key, least| j.get(key)?.int().filter(|it| (least..=MOST).contains(it));
        let named = |key| {
            let one = |(id, it): &(String, Json)| Some((id.clone(), it.text()?.into_owned())).filter(|it| is_id(&it.0));
            j.get(key)?.map()?.0.iter().map(one).collect::<Option<BTreeMap<_, _>>>()
        };
        let mine = j.get("sv")?.real() == Some(2.0) && j.get("o")?.str() == Some(owner) && j.get("rm")?.str() == Some(room);
        let it = Self {
            json: j.map().filter(|_| mine)?.clone(),
            epoch: count("e", 1)?,
            version: count("v", 0)?,
            by: j.get_text("by")?,
            assigned: named("a")?,
            banned: j.get("b")?.list()?.iter().map(|it| it.str().filter(|it| is_id(it)).map(Into::into)).collect::<Option<_>>()?,
        };
        let (grants, owner_key) = (named("g")?, unhex(owner)?);
        let owner_id = name_of(&owner_key)?;
        let owner_signed = |words: Vec<u8>, signature: &str| unhex(signature).is_some_and(|it| verify(&owner_key, &words, &it));
        let granted = |id: &String| grants.get(id).is_some_and(|it| owner_signed(grant_words(owner, room, id), it));
        let good = !it.banned.contains(&owner_id)
            && owner_signed(epoch_words(owner, room, it.epoch), &j.get_text("es")?)
            && it.assigned.iter().all(|(id, role)| role != ADMIN || granted(id))
            && (it.by == owner_id || it.manages(&it.by))
            && holds(&it.by, &j.get_text("k")?, &j.get_text("s").filter(|it| is_hex(it, 128))?, &words(&it.json));
        good.then_some(it)
    }

    /// Whether someone other than the owner may sign the next one.
    pub fn manages(&self, id: &str) -> bool {
        self.assigned.get(id).is_some_and(|it| it == ADMIN) && !self.banned.contains(id)
    }

    /// Whether it takes the place of `held`, another of the same space: of a later epoch, or a later version by the owner or
    /// by one `held` lets, who names no admin `held` doesn't.
    pub fn replaces(&self, held: Option<&Self>) -> bool {
        let Some(held) = held.filter(|it| self.epoch <= it.epoch) else { return true };
        let owner = || self.json.get("o").and_then(|it| name_of(&unhex(it.str()?)?));
        let by_right = || held.manages(&self.by) && self.assigned.keys().filter(|it| self.manages(it)).all(|it| held.manages(it));
        self.epoch == held.epoch && self.version > held.version && (owner().is_some_and(|it| it == self.by) || by_right())
    }

    /// Whether it says all of this already.
    pub fn says(&self, named: Named) -> bool {
        named.assigned() == self.assigned && *named.removed == self.banned
    }
}

/// The next one, on its way to being signed.
#[derive(Clone, Debug)]
pub struct Draft {
    json: Map,
    /// The admins the owner has not signed for yet.
    new_admins: Vec<String>,
}

impl Draft {
    /// The owner's next one: a new epoch. `granted` says what the owner is to sign before the whole.
    pub fn by_owner(owner: &str, room: &str, held: Option<&WebRoster>, named: Named, roles: &[Role]) -> Self {
        let assigned = named.assigned();
        let had = |id: &str| held.and_then(|it| it.json.get("g")?.get(id).cloned());
        let (epoch, version) = held.map_or((0, 0), |it| (it.epoch, it.version));
        let admins = || assigned.iter().filter(|it| it.1 == ADMIN).map(|it| it.0.clone());
        let mut json = Map::default();
        json.set("o", owner);
        json.set("v", if version >= MOST { 1 } else { version + 1 });
        json.set("roles", roles.iter().map(Role::write).collect::<Vec<_>>());
        json.set("a", Map(assigned.iter().map(|(id, role)| (id.clone(), (&**role).into())).collect()));
        json.set("g", Map(admins().map(|id| (id.clone(), had(&id).into())).collect()));
        json.set("b", list(named.removed));
        json.set("m", Vec::<Json>::new());
        json.set("n", MEMBER);
        json.set("rm", room);
        json.set("sv", 2);
        json.set("e", epoch + 1);
        Self { json, new_admins: admins().filter(|id| had(id).is_none()).collect() }
    }

    /// An admin's next one, with who is put out changed; none where they may not.
    pub fn by_admin(id: &str, held: &WebRoster, removed: &BTreeSet<String>) -> Option<Self> {
        if !held.manages(id) || removed.contains(id) || held.version >= MOST {
            return None;
        }
        let mut json = held.json.clone();
        for key in ["a", "g"] {
            let left = json.get(key)?.map()?.0.iter().filter(|(id, _)| !removed.contains(id)).cloned().collect();
            json.set(key, Map(left));
        }
        json.set("v", held.version + 1);
        json.set("b", list(removed));
        Some(Self { json, new_admins: Vec::new() })
    }

    /// What the owner signs before the whole: the epoch, and that each new admin is one.
    pub fn owner_words(&self) -> Vec<Vec<u8>> {
        let one = |key| self.json.get(key).map_or_else(String::new, said);
        let (owner, room) = (one("o"), one("rm"));
        let epoch = self.json.get("e").and_then(Json::int).unwrap_or_default();
        let grants = self.new_admins.iter().map(|id| grant_words(&owner, &room, id));
        std::iter::once(epoch_words(&owner, &room, epoch)).chain(grants).collect()
    }

    /// The owner's signatures over [`Self::owner_words`], in their order.
    pub fn granted(mut self, signatures: &[Vec<u8>]) -> Self {
        let mut signatures = signatures.iter().map(|it| hex(it));
        put(&mut self.json, "es", signatures.next());
        if let Some((_, Json::Map(grants))) = self.json.0.iter_mut().find(|it| it.0 == "g") {
            for (id, signature) in self.new_admins.iter().zip(signatures) {
                grants.set(id, signature);
            }
        }
        self
    }

    /// The whole, as the holder of `key` is to sign it.
    pub fn words_to_sign(&mut self, key: &[u8]) -> Vec<u8> {
        put(&mut self.json, "by", name_of(key));
        self.json.set("k", hex(key));
        words(&self.json)
    }

    /// As it is said, once signed: to be read before it is believed, as any other.
    pub fn signed(self, signature: &[u8]) -> Json {
        let mut out = whole(&self.json);
        out.set("s", hex(signature));
        out.into()
    }
}

/// What is signed of one, `null` for what it doesn't have.
fn whole(json: &Map) -> Map {
    Map(FIELDS.iter().map(|key| ((*key).into(), json.get(key).cloned().into())).collect())
}

fn words(json: &Map) -> Vec<u8> {
    let mut out = whole(json);
    out.0.retain(|(key, one)| key != "es" || !one.is_null());
    format!("ghost-hangout roster v2|{}", Json::Map(out)).into_bytes()
}

fn list(ids: &BTreeSet<String>) -> Json {
    ids.iter().map(|it| &**it).collect::<Vec<_>>().into()
}
