//! The account as the person shows it, the names it goes by, and who may find it.
mod badges;
mod handles;
pub mod outside;
pub mod rules;
mod tasks;
#[cfg(test)]
mod tests;
mod updates;

use crate::account::profile::{
    self, Part, Profile,
    links::Link,
    usernames,
    worn::{self, Kind, Worn},
};
use crate::json::Json;
use crate::people::{
    self,
    outside::{MyPictures, MyProfile, ProfilePart},
};
use crate::running::{Core, Engine};
use crate::{calls, wire};
use badges::{BadgeChanges, BadgeFace};
use handles::{HandleChanges, Handles, WatchedHandle};

#[derive(Default)]
pub struct Me {
    profile: Option<Profile>,
    tasks: tasks::Tasks,
    changes: updates::Changes,
    handles: Handles,
    badges: badges::Book,
    directory: outside::Directory,
    generation: u64,
    device: u32,
    devices: u32,
    pictures: bool,
    holdings_changed: bool,
    mode: String,
    notes_seen: bool,
    woken: bool,
}

impl Engine for Me {
    fn settle(&mut self) {
        self.tasks.out.clear();
        self.handles.settle();
        self.pictures = false;
        self.holdings_changed = false;
        self.badges.settle();
    }
}

wire! {
    pub struct ProfileNow {
        pub username: String,
        pub taken: Option<String>,
        pub taken_at: Option<String>,
        pub chain: Option<String>,
        pub shown: String,
        pub name: String,
        pub bio: String,
        pub status: String,
        pub mode: String,
        pub owner: String,
        pub notes: String,
        pub seen: bool,
        pub shares: bool,
        pub own: String,
        pub worn: String,
        pub parts: Vec<ProfilePart>,
    }
    pub struct ProfilePhotos {
        pub small: String,
        pub sharp: String,
        pub large: String,
        pub past: Vec<String>,
        pub banner: String,
    }
    pub struct ProfileDefaults {
        pub now: ProfileNow,
        pub photos: ProfilePhotos,
        pub modes: Vec<String>,
        pub past_most: u32,
        pub status_most: u32,
    }
    pub struct HandlesNow {
        pub ready: bool,
        pub numbers: bool,
        pub reachable: bool,
        pub ways: String,
        pub links: String,
        pub listed: bool,
        pub chosen: bool,
        pub phone_said: Option<String>,
    }
    pub struct WornChoice {
        pub id: String,
        pub worn: String,
        pub level: i64,
        pub picked: Vec<String>,
    }
}

fn read_profile(core: &Core) -> Profile {
    Profile::new(core.kept("acct_address"), core.kept(usernames::NAME), |name| core.kept(name).into())
}

fn parts(profile: &Profile) -> Vec<ProfilePart> {
    Part::ALL.map(|part| ProfilePart { part: part.name().into(), at: profile.at(part) }).to_vec()
}
fn own(profile: &Profile) -> String {
    Json::List(profile.links().iter().map(Link::to_json).collect()).to_string()
}
fn seen_key(owner: &str) -> String {
    format!("me_callsign_seen_{owner}")
}
const MODES: [&str; 4] = ["online", "away", "busy", "invisible"];

fn is_mode(s: &str) -> bool {
    MODES.contains(&s)
}

fn portrait(profile: &Profile, names: Option<&usernames::Usernames>, mode: &str, seen: bool) -> ProfileNow {
    let (taken, taken_at) = names.and_then(usernames::Usernames::taken).unzip();
    let username = names.map(usernames::Usernames::name).unwrap_or_default();
    let shown = if profile.name().is_empty() { username } else { profile.name() };
    ProfileNow {
        username: username.into(),
        taken,
        taken_at,
        chain: names.and_then(usernames::Usernames::on_chain).map(Into::into),
        shown: profile::bare_name(shown).into(),
        name: profile.name().into(),
        bio: profile.about().into(),
        status: profile.status().into(),
        mode: if is_mode(mode) { mode } else { MODES[0] }.into(),
        owner: profile.owner().into(),
        notes: profile.notes_key().into(),
        seen,
        shares: profile.shares_accounts(),
        own: own(profile),
        worn: profile.worn().to_json().to_string(),
        parts: parts(profile),
    }
}

fn photos(p: &Profile) -> ProfilePhotos {
    ProfilePhotos { small: p.small().into(), sharp: p.picture().into(), large: p.large().into(), past: p.past(), banner: p.banner().into() }
}

calls! {
    now {
        /// Before the first watch, show the profile with no choices made.
        pub fn profile_defaults() -> ProfileDefaults {
            let empty = Profile::new("", "", |_| String::new());
            ProfileDefaults {
                now: portrait(&empty, None, "", false),
                photos: photos(&empty),
                modes: MODES.into_iter().map(str::to_owned).collect(),
                past_most: profile::MOST_PAST as u32,
                status_most: profile::MOST_STATUS as u32,
            }
        }
        /// The choices the profile reads before it begins.
        pub fn profile_keys(address: &str, username: &str) -> Vec<String> {
            let profile = Profile::new(address, username, |_| String::new());
            let mut keys = profile.kept_names();
            keys.push(seen_key(profile.owner()));
            keys.extend(
                handles::KEYS.into_iter().chain(usernames::KEYS).chain(badges::KEYS).chain(["acct_address", "me_presence"]).map(str::to_owned),
            );
            keys
        }
    }
    turn {
        /// The account's key changed while the connection remained open.
        pub fn profile_afresh(core: &mut Core) {
            updates::afresh(core);
            outside::cancel_requests(core);
        }
        /// Merge words and callsign, telling the caller once no further write is needed.
        pub fn profile_sync(core: &mut Core, number: u32) {
            updates::sync(core, Some(number), 3);
        }
        /// An answer supplied by a directory adapter in place of the current link.
        pub fn profile_message(core: &mut Core, text: &str) {
            if let Some(frame) = Json::read(text) {
                outside::message(core, &frame)
            }
        }
        /// An answer from the device. Only the field corresponding to the task is read.
        pub fn profile_answer(core: &mut Core, ticket: u32, yes: Option<bool>, said: Option<String>, reply: Option<outside::ProfileReply>) {
            tasks::answer(core, ticket, yes, said, reply)
        }
        /// Begins with what was kept. The public key is the one that signs a claim on a username.
        pub fn profile_begin(core: &mut Core, key: &[u8], device: u32, devices: u32, paired: bool) {
            let woken = core.own_profile.woken;
            profile_end(core);
            let profile = read_profile(core);
            let handles = Handles::read(core);
            let notes_seen = core.kept(&seen_key(profile.owner())) == "on";
            let mode = core.kept("me_presence").into();
            let generation = core.own_profile.generation;
            let tasks = std::mem::take(&mut core.own_profile.tasks);
            *core.own_profile = Me {
                tasks,
                profile: Some(profile),
                badges: badges::Book::fresh(),
                notes_seen,
                mode,
                handles,
                generation,
                woken,
                device,
                devices,
                pictures: true,
                holdings_changed: true,
                ..Me::default()
            };
            outside::begin(core, key, paired);
            mine(core, true);
        }
        /// Ends outstanding requests before this device changes accounts.
        pub fn profile_end(core: &mut Core) {
            outside::reset(core);
            core.not_later(outside::TIMER);
            let tasks = tasks::ending(core);
            *core.own_profile = Me { tasks, badges: badges::Book::fresh(), generation: core.own_profile.generation, ..Me::default() };
        }
        pub fn profile_devices(core: &mut Core, device: u32, devices: u32) {
            core.own_profile.device = device;
            core.own_profile.devices = devices;
            mine(core, false)
        }
        pub fn profile_wake(core: &mut Core) {
            core.own_profile.woken = true;
            if !core.own_profile.directory.paired {
                tasks::profile_connect(core);
                if !core.own_profile.handles.ready {
                    outside::greet(core)
                }
            }
        }
        pub fn profile_presence(core: &mut Core, mode: &str) {
            if is_mode(mode) {
                core.keep("me_presence", mode.into());
                core.own_profile.mode = mode.into();
            }
        }
        pub fn profile_words(core: &mut Core, name: Option<&str>, bio: Option<&str>, status: Option<&str>, picture: Option<&str>) {
            edit(core, |profile, now| {
                profile.set_words(name, bio, status, now);
                if let Some(small) = picture {
                    profile.set_small(small, now);
                }
            })
        }
        pub fn profile_share_links(core: &mut Core, on: bool) {
            edit(core, |profile, now| profile.set_shares_accounts(on, now))
        }
        pub fn profile_set_links(core: &mut Core, text: &str) {
            if let Some(links) = Json::read(text).and_then(|it| Link::read_all(&it)) {
                edit(core, |profile, now| profile.set_links(&links, now))
            }
        }
        pub fn profile_set_worn(core: &mut Core, text: &str) {
            if let Some(worn) = Json::read(text).and_then(|it| Worn::read(&it)) {
                edit(core, |profile, now| profile.set_worn(&worn, now))
            }
        }
        pub fn profile_pick(core: &mut Core, kind: &str, id: &str, picked: Vec<String>) {
            if let Some(piece) = Kind::ALL.into_iter().find(|it| it.key() == kind).and_then(|it| worn::find(it, id)) {
                edit(core, |profile, now| profile.set_picked(piece, &picked, now))
            }
        }
        pub fn profile_picture(core: &mut Core, sharp: &str, small: &str, large: &str) {
            edit(core, |profile, now| profile.set_picture(sharp, small, large, now))
        }
        pub fn profile_forget_past(core: &mut Core, picture: &str) {
            edit(core, |profile, _| profile.forget_past(picture))
        }
        pub fn profile_banner(core: &mut Core, picture: &str) {
            edit(core, |profile, now| profile.set_banner(picture, now))
        }
        /// Signup can give the running profile an account after it already claimed a username.
        pub fn profile_refresh_owner(core: &mut Core) {
            let current = read_profile(core);
            if core.own_profile.profile.as_ref().is_some_and(|p| p.owner() != current.owner()) {
                core.own_profile.notes_seen = core.kept(&seen_key(current.owner())) == "on";
                core.own_profile.profile = Some(current);
                mine(core, false);
            }
        }
        pub fn profile_set_notes(core: &mut Core, owner: &str, key: &str) {
            // The account can change while the person is choosing their notes.
            profile_refresh_owner(core);
            edit(core, |profile, now| {
                if owner == profile.owner() {
                    profile.set_notes(key, now)
                }
            })
        }
        pub fn profile_notes_seen(core: &mut Core, owner: &str) {
            if !owner.is_empty() && core.own_profile.profile.as_ref().is_some_and(|p| p.owner() == owner) {
                core.keep(&seen_key(owner), "on".into());
                core.own_profile.notes_seen = true;
            }
        }
        /// A sealed record the account opened. Only what has to go back is returned.
        pub fn profile_record(core: &mut Core, record: Option<&str>) -> Option<String> {
            let record = match record {
                Some(text) => Some(Json::read(text)?),
                None => None,
            };
            let next = core.own_profile.profile.as_mut()?.with_record(record.as_ref());
            save(core, false, &[]);
            next.map(|it| it.to_string())
        }
        pub fn profile_part(core: &mut Core, part: &str) -> Vec<String> {
            pieces(core, part).unwrap_or_default()
        }
        pub fn profile_take(core: &mut Core, part: &str, at: i64, said: &str) -> bool {
            let Some((part, said)) = Part::named(part).zip(Json::read(said)) else { return false };
            let changed = core.own_profile.profile.as_mut().is_some_and(|p| p.take(part, at, &said));
            if changed {
                save(core, false, &[])
            }
            changed
        }
        pub fn handle_listed(core: &mut Core, on: bool, shared: bool) {
            if core.own_profile.directory.paired {
                return outside::phone_list(core, on);
            }
            core.keep("me_listed_chosen", "on".into());
            if !shared || core.own_profile.handles.listed != on { handles::list(core, on) } else { core.own_profile.handles.listed = on }
        }
        pub fn handle_watch(core: &mut Core, network: &str, handles: Vec<&str>) -> u32 {
            handles::add(core, network, handles)
        }
        pub fn handle_remove(core: &mut Core, who: WatchedHandle) {
            handles::remove(core, who)
        }
        pub fn handle_seen(core: &mut Core) {
            handles::seen(core)
        }
        /// A batch of faces drawn together. Any answers come back on the feed.
        pub fn profile_badges(core: &mut Core, faces: Vec<BadgeFace>) {
            badges::want(core, faces)
        }
        /// A reading of the shop or the account's holdings from its own service.
        pub fn profile_holdings(core: &mut Core, said: &str) {
            if let Some(value) = Json::read(said) {
                badges::holdings(core, &value)
            }
        }
    }
    watch {
        pub fn profile_now(core: &Core) -> Option<ProfileNow> {
            let profile = core.own_profile.profile.as_ref()?;
            let names = core.own_profile.directory.names.as_ref()?;
            Some(portrait(profile, Some(names), &core.own_profile.mode, core.own_profile.notes_seen))
        }
        pub fn profile_choices(core: &Core, kind: &str) -> Vec<WornChoice> {
            let Some(profile) = core.own_profile.profile.as_ref() else { return vec![] };
            let Some(kind) = Kind::ALL.into_iter().find(|it| it.key() == kind) else { return vec![] };
            let held = badges::held(core).held;
            worn::listed(kind, &held)
                .into_iter()
                .map(|piece| WornChoice {
                    id: piece.id.into(),
                    worn: profile.worn_as(piece, &held),
                    level: piece.level_for(&held),
                    picked: profile.picked(piece),
                })
                .collect()
        }

        pub fn handles_now(core: &Core) -> HandlesNow {
            let handles = &core.own_profile.handles;
            HandlesNow {
                ready: handles.ready,
                numbers: core.own_profile.changes.numbers,
                reachable: core.own_profile.directory.up,
                ways: Json::Map(handles.ways.clone()).to_string(),
                links: Json::Map(handles.links.clone()).to_string(),
                listed: handles.listed,
                chosen: core.kept("me_listed_chosen") == "on",
                phone_said: core.own_profile.directory.phone_said.clone(),
            }
        }
    }
    feed {
        /// Subscribe once before profile_begin. Phone, browser and chain reads, and completed operations.
        pub fn profile_tasks(core: &Core, _first: bool) -> Option<Vec<tasks::ProfileTask>> {
            let tasks = &core.own_profile.tasks.out;
            (!tasks.is_empty()).then(|| tasks.clone())
        }
        pub fn profile_held(core: &Core, first: bool) -> Option<badges::ProfileHeld> {
            // Read the profile on the first turn too. The values themselves
            // come from kept choices, which don't mark this feed as a reader.
            (core.own_profile.holdings_changed || first).then(|| badges::held(core))
        }
        pub fn profile_photos(core: &Core, first: bool) -> Option<ProfilePhotos> {
            if !first && !core.own_profile.pictures {
                return None;
            }
            core.own_profile.profile.as_ref().map(photos)
        }
        pub fn handle_rows(core: &Core, first: bool) -> Option<handles::HandleRows> {
            core.own_profile.handles.rows(first)
        }
        pub fn handle_changes(core: &Core, first: bool) -> Option<HandleChanges> {
            core.own_profile.handles.changes(first)
        }
        pub fn face_badges(core: &Core, first: bool) -> Option<BadgeChanges> {
            core.own_profile.badges.shown(first)
        }
    }
}

pub fn pieces(core: &Core, part: &str) -> Option<Vec<String>> {
    Some(core.own_profile.profile.as_ref()?.pieces(Part::named(part)?).into_iter().map(|it| it.to_string()).collect())
}

/// A balance or purchase changed the packs, pieces or badge the profile shows.
pub(crate) fn holdings_changed(core: &mut Core) {
    core.own_profile.holdings_changed = true;
}

pub fn active(core: &Core) -> bool {
    core.own_profile.profile.is_some()
}

fn edit(core: &mut Core, what: impl FnOnce(&mut Profile, i64)) {
    let Some(profile) = core.own_profile.profile.as_mut() else { return };
    let before = Part::ALL.map(|part| profile.at(part));
    what(profile, core.now);
    let changed: Vec<_> = Part::ALL.into_iter().zip(before).filter_map(|(part, at)| (profile.at(part) != at).then_some(part)).collect();
    save(core, true, &changed)
}

fn save(core: &mut Core, local: bool, changed: &[Part]) {
    let Some(profile) = core.own_profile.profile.as_mut() else { return };
    let changes = profile.changes();
    if changes.is_empty() {
        return;
    }
    let pictures = changes.iter().any(|(name, _)| name.starts_with("me_picture") || name == "me_banner");
    for (name, value) in changes {
        core.keep(&name, value)
    }
    core.own_profile.pictures |= pictures;
    mine(core, pictures);
    for part in changed {
        tasks::changed(core, part.name());
    }
    if local && people::profile_ready(core) {
        for part in changed {
            people::people_changed_mine(core, part.name())
        }
        if changed.iter().any(|part| *part != Part::Notes) {
            people::friends_tell(core)
        }
    }
}

pub fn mine(core: &mut Core, pictures: bool) {
    if !people::profile_ready(core) {
        return;
    }
    let me = &core.own_profile;
    let Some(p) = me.profile.as_ref() else { return };
    let links = if p.shares_accounts() { me.handles.links.clone() } else { Default::default() };
    let mine = MyProfile {
        username: core.kept(usernames::NAME).into(),
        name: p.name().into(),
        bio: p.about().into(),
        status: p.status().into(),
        pictures: pictures.then(|| MyPictures { picture: p.small().into(), sharp: p.picture().into(), banner: p.banner().into() }),
        links: Json::Map(links).to_string(),
        cosmetics: p.worn().to_json().to_string(),
        own: own(p),
        parts: parts(p),
        device: me.device,
        devices: me.devices,
    };
    people::people_mine(core, mine)
}
