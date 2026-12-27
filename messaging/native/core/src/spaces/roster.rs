//! Who may do what in a space. Its roles, who has which, and who is banned or muted are one document, the roster, numbered
//! and signed by whoever changed it last: the owner, whose key the space's link names, or an admin whose being one the owner
//! signed. No server decides: every device goes by the newest roster it finds to be signed so.
use super::{holds, put, said, unhex};
use crate::crypto::{name_of, verify};
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::text::units;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{LazyLock, OnceLock};

/// What a role may allow, in the order a roster names them. A new one goes at the end.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Perm {
    Speak,
    Video,
    Chat,
    Invite,
    MuteOthers,
    RemoveMembers,
    Ban,
    ManageMessages,
    /// These two are a Files space's alone: no other space's roles name them.
    UploadFiles,
    ManageFiles,
    /// To write in a thread, under a post. Whoever may write in the chat may too, so a role with both names `Chat` alone.
    Comment,
}

pub const PERMS: [(Perm, &str); 11] = [
    (Perm::Speak, "speak"),
    (Perm::Video, "video"),
    (Perm::Chat, "chat"),
    (Perm::Invite, "invite"),
    (Perm::MuteOthers, "muteOthers"),
    (Perm::RemoveMembers, "removeMembers"),
    (Perm::Ban, "ban"),
    (Perm::ManageMessages, "manageMessages"),
    (Perm::UploadFiles, "uploadFiles"),
    (Perm::ManageFiles, "manageFiles"),
    (Perm::Comment, "comment"),
];

impl Perm {
    /// What writing in a thread takes, or in the chat itself.
    pub fn to_write(in_thread: bool) -> Self {
        if in_thread { Self::Comment } else { Self::Chat }
    }

    pub fn named(name: &str) -> Option<Self> {
        PERMS.iter().find(|it| it.1 == name).map(|it| it.0)
    }
}

pub const ADMIN: &str = "admin";
pub const MODERATOR: &str = "moderator";
pub const MEMBER: &str = "member";
/// A stage's audience: they write and listen.
pub const LISTENER: &str = "listener";

#[derive(Clone, Debug, PartialEq)]
pub struct Role {
    pub id: String,
    /// A text. As JSON, since a roster is signed with it to the letter, half letters too.
    pub name: Json,
    pub perms: BTreeSet<Perm>,
    /// A role acts on those of a lower rank: an admin is 30, a moderator 20, a member 10.
    pub rank: i64,
    /// `#rrggbb`, where one was chosen.
    pub color: Option<String>,
    /// The permissions and the fields of a later version, kept so that the roster can be written as it was signed.
    pub other_perms: Vec<String>,
    pub other: Map,
}

impl Role {
    pub fn new(id: &str, name: &str, rank: i64, perms: impl IntoIterator<Item = Perm>) -> Self {
        let perms = perms.into_iter().collect();
        Self { id: id.into(), name: name.into(), perms, rank, color: None, other_perms: Vec::new(), other: Map::default() }
    }

    /// The three roles a space starts with.
    pub fn first(files_space: bool) -> Vec<Self> {
        use Perm::{Ban, Chat, Comment, Invite, ManageFiles, Speak, UploadFiles, Video};
        let role = |id, name, rank, all: &dyn Fn(Perm) -> bool| {
            let all = PERMS.iter().map(|it| it.0).filter(|it| all(*it) && (files_space || !matches!(it, UploadFiles | ManageFiles)));
            Self::new(id, name, rank, all)
        };
        vec![
            role(ADMIN, "Admin", 30, &|it| it != Comment),
            role(MODERATOR, "Moderator", 20, &|it| !matches!(it, Comment | Ban)),
            role(MEMBER, "Member", 10, &|it| matches!(it, Speak | Video | Chat | Invite | UploadFiles)),
        ]
    }

    pub fn listener() -> Self {
        Self::new(LISTENER, "Listener", 5, [Perm::Chat])
    }

    pub fn read(j: &Json) -> Option<Self> {
        let names: Vec<_> = j.get("p")?.list()?.iter().map(said).collect();
        let known = |key: &str| matches!(key, "id" | "n" | "p" | "r" | "c");
        Some(Self {
            id: j.get_text("id")?,
            name: j.get("n").filter(|it| it.text().is_some())?.clone(),
            perms: names.iter().filter_map(|it| Perm::named(it)).collect(),
            rank: j.get("r")?.int()?,
            color: j.get_text("c").and_then(|it| color(&it)),
            other: Map(j.map()?.0.iter().filter(|(key, one)| !known(key) && !one.is_null()).cloned().collect()),
            other_perms: names.into_iter().filter(|it| Perm::named(it).is_none()).collect(),
        })
    }

    pub fn write(&self) -> Json {
        let mut out = self.other.clone();
        out.set("id", &*self.id);
        out.set("n", self.name.clone());
        let perms = PERMS.iter().filter(|it| self.perms.contains(&it.0)).map(|it| it.1);
        out.set("p", perms.chain(self.other_perms.iter().map(|it| &**it)).collect::<Vec<_>>());
        out.set("r", self.rank);
        put(&mut out, "c", self.color.as_deref());
        out.into()
    }
}

/// A colour as a role has it.
pub fn color(text: &str) -> Option<String> {
    super::cards::is_color(text).then(|| text.to_ascii_lowercase())
}

/// The roles of a roster that names none.
static USUAL: LazyLock<Vec<Role>> = LazyLock::new(|| Role::first(false));

/// It is changed by [`Roster::next`], and believed once it is found to be [`Roster::trusted`].
#[derive(Clone, Debug, Default)]
pub struct Roster {
    /// The owner's public key, in hex. Empty for a space that has none: everyone is a member there and nobody changes that.
    pub owner: String,
    pub version: i64,
    pub roles: Vec<Role>,
    /// Each person's role by their id; whoever is not named has the newcomer's.
    pub assigned: BTreeMap<String, String>,
    /// For each admin, the owner's signature that they are one.
    pub grants: BTreeMap<String, String>,
    pub banned: BTreeSet<String>,
    pub muted: BTreeSet<String>,
    pub newcomer: String,
    /// Who signed this version, their key and their signature.
    pub by: Option<String>,
    pub key: Option<String>,
    pub signature: Option<String>,
    /// Whose grant holds, found out once: every row that names somebody asks.
    granted: OnceLock<BTreeSet<String>>,
}

impl Roster {
    /// A space's roster before anyone changed it.
    pub fn first(owner: &str, files_space: bool) -> Self {
        Self { owner: owner.into(), roles: Role::first(files_space), newcomer: MEMBER.into(), ..Self::default() }
    }

    /// None for what is no roster. One that is read is not believed yet.
    pub fn read(j: &Json) -> Option<Self> {
        let there = |key| j.get(key).filter(|it| !it.is_null());
        // Nothing where nothing is said, and none at all for what isn't what it should be.
        let list = |key| there(key).map_or(Some(&[][..]), Json::list);
        let map = |key| there(key).map_or(Some(&[][..]), |it| Some(&it.map()?.0));
        let names = |key| Some(list(key)?.iter().map(said).collect());
        let named = |key| Some(map(key)?.iter().map(|(id, one)| (id.clone(), said(one))).collect());
        let signed = |key| there(key).map_or(Some(None), |it| Some(Some(it.text()?.into_owned())));
        Some(Self {
            owner: j.get_text("o")?,
            version: j.get("v")?.int()?,
            roles: list("roles")?.iter().filter_map(Role::read).collect(),
            assigned: named("a")?,
            grants: named("g")?,
            banned: names("b")?,
            muted: names("m")?,
            newcomer: j.get_text("n").unwrap_or_else(|| MEMBER.into()),
            by: signed("by")?,
            key: signed("k")?,
            signature: signed("s")?,
            granted: OnceLock::new(),
        })
    }

    pub fn write(&self) -> Map {
        let mut out = self.unsigned();
        out.set("s", self.signature.as_deref());
        out
    }

    /// Everything but the signature, in the one order it is signed in.
    fn unsigned(&self) -> Map {
        let names = |all: &BTreeSet<String>| {
            let mut all: Vec<_> = all.iter().map(|it| &**it).collect();
            all.sort_by(|a, b| units::order(a, b));
            Json::from(all)
        };
        let named = |all: &BTreeMap<String, String>| {
            let mut all: Vec<_> = all.iter().map(|(id, one)| (id.clone(), Json::from(&**one))).collect();
            all.sort_by(|a, b| units::order(&a.0, &b.0));
            Map(all)
        };
        let all = [
            ("o", (&*self.owner).into()),
            ("v", self.version.into()),
            ("roles", self.roles.iter().map(Role::write).collect::<Vec<_>>().into()),
            ("a", named(&self.assigned).into()),
            ("g", named(&self.grants).into()),
            ("b", names(&self.banned)),
            ("m", names(&self.muted)),
            ("n", (&*self.newcomer).into()),
            ("by", self.by.as_deref().into()),
            ("k", self.key.as_deref().into()),
        ];
        Map(all.map(|(key, one)| (key.into(), one)).into())
    }

    pub fn words_to_sign(&self) -> Vec<u8> {
        format!("ghost-hangout roster|{}", Json::Map(self.unsigned())).into_bytes()
    }

    /// What the owner signs to make `id` an admin.
    pub fn grant_to_sign(&self, id: &str) -> Vec<u8> {
        format!("ghost-hangout admin|{}|{id}", self.owner).into_bytes()
    }

    /// The next version, with `change` made, to be signed by the holder of `key`.
    pub fn next(&self, key: &[u8], change: impl FnOnce(&mut Self)) -> Self {
        let mut next = self.clone();
        change(&mut next);
        Self { version: self.version.saturating_add(1), by: name_of(key), key: Some(hex(key)), signature: None, granted: OnceLock::new(), ..next }
    }

    /// Whether to believe it in a space of `owner`'s: it is theirs, signed by them or by an admin they made, names no admin
    /// they didn't make, and leaves them the owner.
    pub fn trusted(&self, owner: &str) -> bool {
        let (Some(by), Some(key), Some(signature)) = (&self.by, &self.key, &self.signature) else { return false };
        let Some(owner_id) = self.owner_id().filter(|_| self.owner == owner) else { return false };
        holds(by, key, signature, &self.words_to_sign())
            && self.can_manage(by)
            && self.assigned.iter().all(|(id, role)| role != ADMIN || self.is_granted(id))
            && !self.banned.contains(&owner_id)
            && !self.muted.contains(&owner_id)
            && self.role(ADMIN).is_some()
            && self.role(&self.newcomer).is_some()
            && self.newcomer != ADMIN
    }

    /// Whether it takes the place of `held`. Of two of one version the one whose signature sorts last does, on every device.
    pub fn replaces(&self, held: &Self) -> bool {
        let signature = |it: &Self| it.signature.clone().unwrap_or_default();
        self.version > held.version || (self.version == held.version && units::order(&signature(self), &signature(held)).is_gt())
    }

    fn owner_id(&self) -> Option<String> {
        name_of(&unhex(&self.owner)?)
    }

    fn is_granted(&self, id: &str) -> bool {
        let holds = |id: &str, grant: &str| Some(verify(&unhex(&self.owner)?, &self.grant_to_sign(id), &unhex(grant)?));
        let find = || self.grants.iter().filter(|(id, grant)| holds(id, grant) == Some(true)).map(|(id, _)| id.clone()).collect();
        self.granted.get_or_init(find).contains(id)
    }

    /// The roles in force.
    fn in_force(&self) -> &[Role] {
        if self.roles.is_empty() { &USUAL } else { &self.roles }
    }
    pub fn role(&self, id: &str) -> Option<&Role> {
        self.in_force().iter().find(|it| it.id == id)
    }
    /// The roles from the highest down.
    pub fn ranked(&self) -> Vec<&Role> {
        let mut all: Vec<_> = self.in_force().iter().collect();
        all.sort_by_key(|it| std::cmp::Reverse(it.rank));
        all
    }

    /// Whoever is named an admin without the owner's grant has the newcomer's role.
    pub fn role_of(&self, id: &str) -> &Role {
        if self.is_owner(id) {
            return self.role(ADMIN).unwrap_or(&USUAL[0]);
        }
        let newcomer = &*self.newcomer;
        let named = self.assigned.get(id).map_or(newcomer, |it| it);
        let named = match named {
            ADMIN if self.is_granted(id) => ADMIN,
            ADMIN if newcomer == ADMIN => MEMBER,
            ADMIN => newcomer,
            _ => named,
        };
        self.role(named).or_else(|| self.role(MEMBER)).unwrap_or(&USUAL[2])
    }

    pub fn is_owner(&self, id: &str) -> bool {
        self.owner_id().is_some_and(|it| it == id)
    }

    pub fn can(&self, id: &str, perm: Perm) -> bool {
        if self.is_owner(id) {
            return true;
        }
        if self.banned.contains(id) || (perm == Perm::Speak && self.muted.contains(id)) {
            return false;
        }
        let role = if self.owner.is_empty() { &USUAL[2] } else { self.role_of(id) };
        role.perms.contains(&perm) || (perm == Perm::Comment && role.perms.contains(&Perm::Chat))
    }

    /// Whether someone may make and sign rosters: the owner, and the admins they made.
    pub fn can_manage(&self, id: &str) -> bool {
        self.is_owner(id) || (!self.owner.is_empty() && self.role_of(id).id == ADMIN)
    }

    /// Whether `actor` may act on `target`, to mute, remove or ban them or give them a role: from above, and never the owner.
    pub fn outranks(&self, actor: &str, target: &str) -> bool {
        actor != target && !self.is_owner(target) && (self.is_owner(actor) || self.role_of(actor).rank > self.role_of(target).rank)
    }
}

/// What the owner or an admin put over a space for everyone: its description, or the message pinned there. Numbered and
/// signed as a roster is, but apart from it, since an older version could not check a roster with more in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub kind: Kind,
    /// A text: the words, or the pinned message's id; empty where it was taken away. As JSON, for what is signed.
    pub words: Json,
    pub version: i64,
    pub by: String,
    pub key: String,
    pub signature: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    About,
    Pin,
}

impl Kind {
    /// What it is called where it is signed, the field its words are in, and the most units of them.
    fn names(self) -> (&'static str, &'static str, usize) {
        match self {
            Self::About => ("about", "d", 300),
            Self::Pin => ("pin", "m", 64),
        }
    }
}

impl Notice {
    /// The one after `held`, to be signed by the holder of `key`; none where the words are too long.
    pub fn next(kind: Kind, words: &str, held: Option<&Self>, key: &[u8]) -> Option<Self> {
        let words = Json::from(units::trim(words));
        let version = held.map_or(0, |it| it.version).saturating_add(1);
        Some(Self { kind, words, version, by: name_of(key)?, key: hex(key), signature: String::new() }).filter(Self::fits)
    }

    /// Not believed yet.
    pub fn read(kind: Kind, j: &Json) -> Option<Self> {
        let words = j.get(kind.names().1).filter(|it| it.text().is_some())?.clone();
        let it = Self { kind, words, version: j.get("v")?.int()?, by: j.get_text("by")?, key: j.get_text("k")?, signature: j.get_text("s")? };
        Some(it).filter(Self::fits)
    }

    fn fits(&self) -> bool {
        self.version >= 1 && units::length(&self.words.text().unwrap_or_default()) <= self.kind.names().2
    }

    pub fn write(&self) -> Map {
        let mut out = Map::default();
        out.set(self.kind.names().1, self.words.clone());
        out.set("v", self.version);
        out.set("by", &*self.by);
        out.set("k", &*self.key);
        out.set("s", &*self.signature);
        out
    }

    /// They name the room, so that it stands in no other.
    pub fn words_to_sign(&self, room: &str) -> Vec<u8> {
        let mut out = json!({"c": room});
        if let Json::Map(out) = &mut out {
            out.0.extend(self.write().0);
            out.remove("s");
        }
        format!("ghost-hangout {}|{out}", self.kind.names().0).into_bytes()
    }

    /// Whether it is signed by who it says, in `room`. Whether they may is the roster's.
    pub fn is_signed(&self, room: &str) -> bool {
        holds(&self.by, &self.key, &self.signature, &self.words_to_sign(room))
    }

    /// Whether it takes the place of `held`. Of two of one version the one whose signature sorts last does, on every device.
    pub fn replaces(&self, held: Option<&Self>) -> bool {
        held.is_none_or(|it| self.version > it.version || (self.version == it.version && units::order(&self.signature, &it.signature).is_gt()))
    }
}
