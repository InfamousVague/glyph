//! Personal spaces, what was left and when, reading across devices, folders and sound choices.
use crate::circles::SpaceKind;
use crate::crypto::random;
use crate::files::hex;
use crate::json::{Json, Map};
use crate::running::{Core, Engine};
use crate::talk::Channel;
use crate::text::units;
use crate::{calls, json, wire};
use std::collections::BTreeSet;

const OWN: &str = "voice_channels";
const READ: &str = "voice_read";
const SEEN: &str = "voice_seen";
const LEFT: &str = "voice_left_at";
const GONE: &str = "voice_gone";
pub(super) const GONE_MOST: usize = 300;
const CAME: &str = "voice_came";
const ARCHIVED: &str = "voice_archived";
const PEOPLE: &str = "voice_people";
const KEPT: [&str; 8] = [OWN, READ, SEEN, LEFT, GONE, CAME, ARCHIVED, PEOPLE];

wire! {
    pub struct SpaceTime {
        pub seed: String,
        pub at: i64,
    }
    pub struct SpaceHeld {
        pub space: Channel,
        pub at: i64,
    }
    pub struct SpaceVolume {
        pub id: String,
        pub volume: f64,
    }
    pub struct SpaceFolder {
        pub id: String,
        pub name: String,
    }
    pub struct FiledSpace {
        pub seed: String,
        pub folder: String,
    }
    pub struct SpaceFolders {
        pub groups: Vec<SpaceFolder>,
        pub filed: Vec<FiledSpace>,
        pub folded: Vec<String>,
        pub kept: String,
        pub created: Option<String>,
        pub unread: bool,
    }
    pub struct PersonalSpaces {
        pub own: Vec<Channel>,
        pub gone: Vec<String>,
        pub came: Vec<SpaceTime>,
        pub left: Vec<SpaceTime>,
        pub archived: Vec<String>,
        pub silenced: Vec<String>,
        pub volumes: Vec<SpaceVolume>,
        pub seen: Vec<SpaceTime>,
        pub read: Vec<SpaceTime>,
        pub unread: Vec<String>,
    }
    pub struct SpaceLine<'a> {
        pub id: &'a str,
        pub author: &'a str,
        pub at: i64,
        pub thread: Option<&'a str>,
        pub mentions_me: bool,
    }
    pub struct SpaceThread {
        pub root: String,
        pub count: u32,
        pub last_at: i64,
    }
    pub struct SpaceCounts {
        pub unread: u32,
        pub mentions: u32,
        pub latest: i64,
        pub last: Option<String>,
        pub threads: Vec<SpaceThread>,
    }
    pub struct SpaceReadPage { pub take: u32, pub next: u32 }
    pub struct SpaceUnreadLine<'a> { pub author: &'a str, pub naming: bool, pub excluded: bool }
    pub struct SpaceUnreadRows { pub count: u32, pub naming: Vec<u32> }
}

#[derive(Default)]
pub struct List {
    pub ready: bool,
    own: Vec<Channel>,
    gone: Vec<String>,
    came: Marks,
    left: Marks,
    archived: Vec<String>,
    silenced: Vec<String>,
    volumes: Vec<SpaceVolume>,
    seen: Marks,
    read: Marks,
    unread: Vec<String>,
    all: BTreeSet<String>,
    changed: bool,
}
impl Engine for List {
    fn settle(&mut self) {
        self.changed = false;
    }
}
#[derive(Default)]
struct Folders {
    groups: Vec<SpaceFolder>,
    filed: Vec<FiledSpace>,
    folded: Vec<String>,
}
#[derive(Default)]
struct Marks(Vec<SpaceTime>);
impl Marks {
    fn read(j: &Json, real: bool) -> Self {
        Self(
            j.members()
                .iter()
                .filter_map(|(seed, at)| Some(SpaceTime { seed: seed.clone(), at: if real { at.whole()? } else { at.int()? } }))
                .collect(),
        )
    }
    fn write(&self) -> String {
        Json::Map(Map(self.0.iter().map(|m| (m.seed.clone(), Json::Int(m.at))).collect())).to_string()
    }
    fn get(&self, seed: &str) -> Option<i64> {
        self.0.iter().find(|m| m.seed == seed).map(|m| m.at)
    }
    fn put(&mut self, seed: &str, at: i64) {
        if let Some(m) = self.0.iter_mut().find(|m| m.seed == seed) {
            m.at = at;
        } else {
            self.0.push(SpaceTime { seed: seed.into(), at });
        }
    }
    fn after(&self, seed: &str, now: i64) -> i64 {
        now.max(self.get(seed).unwrap_or(0).saturating_abs().saturating_add(1))
    }
    fn left_since(&self, seed: &str, at: i64) -> bool {
        self.get(seed).is_some_and(|t| t.saturating_abs() >= at)
    }
    fn leave(&mut self, seed: &str, now: i64, at: Option<i64>, came: i64, mine: bool) {
        let when = at.unwrap_or_else(|| now.max(came.saturating_add(1)));
        if self.get(seed).is_some_and(|t| t.saturating_abs() > when) {
            return;
        }
        self.put(seed, if mine { when } else { when.saturating_neg() });
        if self.0.len() > 400 {
            let mut indices: Vec<_> = (0..self.0.len()).collect();
            indices.sort_by_key(|&i| self.0[i].at.saturating_abs());
            let gone: BTreeSet<_> = indices[..self.0.len() - 400].iter().copied().collect();
            let mut i = 0;
            self.0.retain(|_| {
                let keep = !gone.contains(&i);
                i += 1;
                keep
            });
        }
    }
    fn said(&self) -> Vec<SpaceTime> {
        self.0.iter().filter(|m| m.at > 0).cloned().collect()
    }
}
fn strings(j: &Json) -> Vec<String> {
    j.list().unwrap_or_default().iter().filter_map(Json::str).map(String::from).collect()
}
fn set(list: &mut Vec<String>, id: &str, on: bool) -> bool {
    match list.iter().position(|s| s == id) {
        Some(i) if !on => {
            list.remove(i);
            true
        }
        None if on => {
            list.push(id.into());
            true
        }
        _ => false,
    }
}

impl List {
    fn read(core: &Core) -> Self {
        let mut unread = vec![];
        let mut get = |key: &str, list: bool| {
            let text = core.kept(key);
            if text.is_empty() {
                return Json::Null;
            }
            if let Some(j) = Json::read(text).filter(|j| if list { j.list().is_some() } else { j.map().is_some() }) {
                return j;
            }
            unread.push(key.into());
            Json::Null
        };
        let own: Vec<_> = get(OWN, true).list().unwrap_or_default().iter().filter_map(Channel::read).collect();
        let seen = Marks::read(&get(SEEN, false), false);
        let read = Marks::read(&get(READ, false), true);
        let mut gone = strings(&get(GONE, true));
        gone.drain(..gone.len().saturating_sub(GONE_MOST));
        let mut left = Marks::read(&get(LEFT, false), false);
        for id in &gone {
            if left.get(id).is_none() {
                left.leave(id, core.now, Some(core.now), 0, false);
            }
        }
        let came = Marks::read(&get(CAME, false), false);
        let archived = strings(&get(ARCHIVED, true));
        let people = get(PEOPLE, false);
        let silenced = people.get("m").map(strings).unwrap_or_default();
        let volumes = people
            .get("v")
            .into_iter()
            .flat_map(Json::members)
            .filter_map(|(id, x)| Some(SpaceVolume { id: id.clone(), volume: x.real()? }))
            .collect();
        let all = own.iter().map(|s| s.seed.clone()).collect();
        Self { ready: true, own, gone, came, left, archived, silenced, volumes, seen, read, unread, all, changed: true }
    }
    pub fn marks(&self) -> &[SpaceTime] {
        &self.read.0
    }
    fn added(&mut self, space: Channel, when: Option<i64>, now: i64) {
        let seed = space.seed.clone();
        set(&mut self.gone, &seed, false);
        self.all.insert(seed.clone());
        if !self.own.iter().any(|c| c.seed == seed) {
            self.own.push(space);
        }
        let at = when.unwrap_or_else(|| self.left.after(&seed, now));
        if at > self.came.get(&seed).unwrap_or(0) {
            self.came.put(&seed, at);
            self.came.0.retain(|m| self.own.iter().any(|c| c.seed == m.seed));
        }
    }
    fn removed(&mut self, seed: &str, when: Option<i64>, now: i64, mine: bool) {
        self.left.leave(seed, now, when, self.came.get(seed).unwrap_or(0), mine);
        set(&mut self.gone, seed, false);
        self.gone.push(seed.into());
        if self.gone.len() > GONE_MOST {
            self.gone.remove(0);
        }
        self.own.retain(|c| c.seed != seed);
        self.all.remove(seed);
    }
}
impl Folders {
    fn read(j: &Json) -> Self {
        let groups = j
            .get("groups")
            .and_then(Json::list)
            .unwrap_or_default()
            .iter()
            .filter_map(|g| Some(SpaceFolder { id: g.get_text("id")?, name: g.get_text("n")? }))
            .collect();
        let filed = j
            .get("of")
            .into_iter()
            .flat_map(Json::members)
            .filter_map(|(seed, id)| Some(FiledSpace { seed: seed.clone(), folder: id.str()?.into() }))
            .collect();
        let folded = j.get("folded").map(strings).unwrap_or_default();
        let mut f = Self { groups, filed, folded };
        f.tidy();
        f
    }
    fn tidy(&mut self) {
        self.filed.retain(|s| self.groups.iter().any(|g| g.id == s.folder));
    }
    fn write(&self) -> String {
        let groups = self.groups.iter().map(|g| json!({"id":g.id.as_str(),"n":g.name.as_str()})).collect::<Vec<_>>();
        let filed = Map(self.filed.iter().map(|s| (s.seed.clone(), s.folder.clone().into())).collect());
        json!({"groups":groups,"of":filed,"folded":self.folded.clone()}).to_string()
    }
}
fn store(core: &mut Core, key: &str) {
    let l = &mut core.space_list;
    l.changed = true;
    let text = match key {
        OWN => Json::from(l.own.iter().map(Channel::json).collect::<Vec<_>>()).to_string(),
        GONE => Json::from(l.gone.clone()).to_string(),
        LEFT => l.left.write(),
        CAME => l.came.write(),
        SEEN => l.seen.write(),
        READ => l.read.write(),
        ARCHIVED => Json::from(l.archived.clone()).to_string(),
        PEOPLE => json!({"v":Map(l.volumes.iter().map(|v|(v.id.clone(),Json::Real(v.volume))).collect()),"m":l.silenced.clone()}).to_string(),
        _ => return,
    };
    core.keep(key, text);
}
fn save(core: &mut Core) {
    for k in [OWN, CAME, LEFT, GONE] {
        store(core, k);
    }
}
pub fn read_up_to(core: &mut Core, seed: &str, at: i64) -> bool {
    let l = &mut core.space_list;
    if !l.all.contains(seed) || l.read.get(seed).unwrap_or(0) >= at {
        return false;
    }
    l.read.put(seed, at);
    store(core, READ);
    true
}

calls! {
    now {
        pub fn space_visible_choice(key: &str) -> bool { matches!(key, OWN | ARCHIVED | GONE | LEFT) }
        pub fn space_peer_volume(volume: f64) -> f64 {
            if volume.is_nan() { 2.0 } else { volume.clamp(0.0, 2.0) }
        }
        /// A folder change is immediate: its id is used by the very next drag, even before a turn can return.
        pub fn space_folders(
            kept: &str,
            action: &str,
            id: &str,
            name: &str,
            folder: Option<&str>,
            groups: Vec<SpaceFolder>,
            filed: Vec<FiledSpace>,
        ) -> SpaceFolders {
            let old = Json::read(kept);
            let unread = !kept.is_empty() && old.as_ref().and_then(Json::map).is_none();
            let mut f = Folders::read(&old.unwrap_or_default());
            let mut created = None;
            let name = units::trim(name);
            match action {
                "take" => {
                    f.groups = groups;
                    f.filed = filed;
                    f.tidy();
                }
                "make" => {
                    let id = hex(&random::<6>());
                    created = Some(id.clone());
                    f.groups.push(SpaceFolder { id, name: if name.is_empty() { "Group".into() } else { name.into() } });
                }
                "rename" if !name.is_empty() => {
                    if let Some(g) = f.groups.iter_mut().find(|g| g.id == id) {
                        g.name = name.into();
                    }
                }
                "delete" => {
                    f.groups.retain(|g| g.id != id);
                    f.tidy();
                    set(&mut f.folded, id, false);
                }
                "file" => {
                    f.filed.retain(|x| x.seed != id);
                    if let Some(folder) = folder.filter(|n| f.groups.iter().any(|g| g.id == *n)) {
                        f.filed.push(FiledSpace { seed: id.into(), folder: folder.into() });
                    }
                }
                "fold" | "unfold" => {
                    set(&mut f.folded, id, action == "fold");
                }
                _ => {}
            }
            SpaceFolders { kept: f.write(), created, groups: f.groups, filed: f.filed, folded: f.folded, unread }
        }
        pub fn personal_space_keys() -> Vec<String> {
            KEPT.iter().map(|s| s.to_string()).collect()
        }
        /// Probe just the newest time first. Stop at the first already-read message, including ties.
        pub fn space_read_page(times: Vec<i64>, since: i64, remaining: u32) -> SpaceReadPage {
            let take = times.iter().take_while(|at| **at > since).count();
            let batch = (take as u32).saturating_mul(8).min(128);
            let next = if take == times.len() { remaining.min(batch) } else { 0 };
            SpaceReadPage { take:take as u32, next }
        }
        /// A short scan does not need a thread index, message IDs or message bodies.
        pub fn space_unread_rows(lines: Vec<SpaceUnreadLine>, me: &str) -> SpaceUnreadRows {
            let excluded: BTreeSet<_> = lines.iter().filter(|m| m.excluded).map(|m| m.author).collect();
            let mut result = SpaceUnreadRows { count:0, naming:vec![] };
            for (i,m) in lines.iter().enumerate() {
                if m.author == me || excluded.contains(m.author) { continue; }
                result.count += 1;
                if m.naming { result.naming.push(i as u32); }
            }
            result
        }
        /// The first space with a seed wins. Groups and phone spaces come before one's own, then circles.
        pub fn space_order(seeds: Vec<&str>) -> Vec<u32> {
            let mut seen = BTreeSet::new();
            seeds.into_iter().enumerate().filter_map(|(i, s)| seen.insert(s).then_some(i as u32)).collect()
        }
        /// Thread replies count toward the read mark even when the last line in the main chat is older.
        pub fn space_counts(lines: Vec<SpaceLine>, me: &str, since: i64, except: Vec<&str>) -> SpaceCounts {
            let omit: BTreeSet<_> = except.into_iter().collect();
            let ids: BTreeSet<_> = lines.iter().map(|m| m.id).collect();
            let mut roots = std::collections::BTreeMap::<&str, usize>::new();
            let mut threads = Vec::<SpaceThread>::new();
            let (mut unread, mut mentions, mut latest, mut last) = (0, 0, 0, None);
            for line in lines {
                latest = latest.max(line.at);
                if line.author != me && line.at > since && !omit.contains(line.author) {
                    unread += 1;
                    mentions += u32::from(line.mentions_me);
                }
                match line.thread {
                    None => last = Some(line.id.into()),
                    Some(root) if ids.contains(root) => {
                        let i = *roots.entry(root).or_insert_with(|| {
                            threads.push(SpaceThread { root: root.into(), count: 0, last_at: line.at });
                            threads.len() - 1
                        });
                        threads[i].count += 1;
                        threads[i].last_at = threads[i].last_at.max(line.at);
                    }
                    _ => {}
                }
            }
            threads.sort_by_key(|t| std::cmp::Reverse(t.last_at));
            SpaceCounts { unread, mentions, latest, last, threads }
        }
    }
    turn {
        pub fn personal_spaces_begin(core: &mut Core) {
            let list = List::read(core);
            let old = !list.gone.is_empty() && !list.unread.iter().any(|k| k == LEFT);
            *core.space_list = list;
            if old {
                store(core, LEFT);
            }
        }
        pub fn personal_spaces_end(core: &mut Core) {
            *core.space_list = List::default();
        }
        /// The seeds currently on the device, including those that came with circles.
        pub fn spaces_present(core: &mut Core, seeds: Vec<String>) {
            core.space_list.all = seeds.into_iter().collect();
        }
        pub fn space_make(core: &mut Core, name: &str, owner: &str, kind: SpaceKind) -> Channel {
            let name = match units::trim(name) {
                "" => match kind {
                    SpaceKind::Voice => "Voice",
                    SpaceKind::Text => "Texting",
                    SpaceKind::Files => "Files",
                    SpaceKind::Open => "Open space",
                },
                s => s,
            };
            let c = Channel::new(name, owner, kind);
            core.space_list.added(c.clone(), None, core.now);
            save(core);
            c
        }
        pub fn space_take(core: &mut Core, space: Channel, from_phone: bool) -> bool {
            if from_phone && core.space_list.gone.contains(&space.seed) {
                return false;
            }
            if !core.space_list.own.iter().any(|s| s.seed == space.seed) {
                core.space_list.added(space, None, core.now);
                save(core);
            }
            true
        }
        pub fn space_forget(core: &mut Core, seed: &str, mine: bool) {
            core.space_list.removed(seed, None, core.now, mine);
            save(core);
        }
        /// Removes first, then takes only spaces newer than their last removal.
        pub fn spaces_take_standings(core: &mut Core, left: Vec<SpaceTime>, held: Vec<SpaceHeld>) -> Vec<String> {
            let l = &mut core.space_list;
            let mut removed = vec![];
            for SpaceTime { seed, at } in left {
                let had = l.own.iter().any(|s| s.seed == seed);
                if had && l.came.get(&seed).unwrap_or(0) > at {
                    continue;
                }
                if !l.left.left_since(&seed, at) {
                    l.removed(&seed, Some(at), core.now, true);
                }
                if had {
                    l.own.retain(|s| s.seed != seed);
                    removed.push(seed);
                }
            }
            for SpaceHeld { space, at } in held {
                if !l.left.left_since(&space.seed, at) {
                    l.added(space, Some(at), core.now);
                }
            }
            save(core);
            removed
        }
        pub fn space_archive(core: &mut Core, seed: &str, on: bool) {
            if set(&mut core.space_list.archived, seed, on) {
                store(core, ARCHIVED);
            }
        }
        pub fn space_volume(core: &mut Core, id: &str, volume: f64) -> f64 {
            let volume = if volume.is_finite() { volume.clamp(0.0, 2.0) } else { 1.0 };
            let l = &mut core.space_list;
            if let Some(v) = l.volumes.iter_mut().find(|v| v.id == id) {
                v.volume = volume;
            } else {
                l.volumes.push(SpaceVolume { id: id.into(), volume });
            }
            store(core, PEOPLE);
            volume
        }
        pub fn space_silence(core: &mut Core, id: &str, on: bool) {
            if set(&mut core.space_list.silenced, id, on) {
                store(core, PEOPLE);
            }
        }
        pub fn space_seen(core: &mut Core, room: &str) {
            core.space_list.seen.put(room, core.now);
            store(core, SEEN);
        }
        pub fn space_listen(core: &mut Core, seed: &str, newest: Option<i64>) {
            core.space_list.all.insert(seed.into());
            if core.space_list.read.get(seed).is_none() {
                core.space_list.read.put(seed, newest.unwrap_or(core.now));
                store(core, READ);
            }
        }
        pub fn space_mark_read(core: &mut Core, seed: &str, newest: Option<i64>, local: bool) -> bool {
            let at = newest.unwrap_or(core.now);
            if !read_up_to(core, seed, at) {
                return false;
            }
            if local {
                crate::friends::friends_read(core, &format!("s:{seed}"), at);
            }
            true
        }
    }
    feed {
        pub fn personal_spaces(core: &Core, first: bool) -> Option<PersonalSpaces> {
            let l = &core.space_list;
            (first || l.changed).then(|| PersonalSpaces {
                own: l.own.clone(),
                gone: l.gone.clone(),
                came: l.came.0.clone(),
                left: l.left.said(),
                archived: l.archived.clone(),
                silenced: l.silenced.clone(),
                volumes: l.volumes.clone(),
                seen: l.seen.0.clone(),
                read: l.read.0.clone(),
                unread: l.unread.clone(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::running::tests::Device;
    #[test]
    fn read_cursor_stops_at_ties_and_skips_whole_authors() {
        let tape = Json::read(include_str!("../../vectors/space_windows_v1.json")).unwrap();
        let times: Vec<_> = tape.get("newest").unwrap().list().unwrap().iter().map(|v| v.int().unwrap()).collect();
        for pair in tape.get("marks").unwrap().list().unwrap() {
            let pair = pair.list().unwrap();
            let since = pair[0].int().unwrap();
            let page = space_read_page(vec![times[0]], since, (times.len() - 1) as u32);
            let more = space_read_page(times[1..1 + page.next as usize].to_vec(), since, 0);
            assert_eq!(i64::from(page.take + more.take), pair[1].int().unwrap());
        }
        assert_eq!(space_read_page(vec![5], 5, 100000).next, 0);
        assert_eq!(space_read_page(vec![6], 5, 100000).next, 8);
        assert_eq!(space_read_page(vec![6; 64], 5, 100000).next, 128);
        let line = |author, excluded| SpaceUnreadLine { author, naming: true, excluded };
        let result = space_unread_rows(vec![line("me", false), line("a", false), line("b", false), line("a", true)], "me");
        assert_eq!(result, SpaceUnreadRows { count: 1, naming: vec![2] });
    }
    #[test]
    fn standings_across_devices() {
        let mut marks = Marks::default();
        marks.leave("old", 1700000000000, Some(1700000000000), 0, false);
        let j = Json::read(include_str!("../../vectors/space_list_v1.json")).unwrap();
        for (i, row) in j.list().unwrap().iter().enumerate() {
            let now = row.get("now").unwrap().int().unwrap();
            let who = row.get_str("who").unwrap();
            let came = marks.after(who, now);
            assert_eq!(row.get("came").unwrap().int(), Some(came));
            marks.leave(who, now, (i % 4 == 0).then_some(now - 8), came, i % 5 != 0);
            assert_eq!(row.get_str("held"), Some(marks.write().as_str()));
            assert_eq!(row.get("back").unwrap().int(), Some(marks.after(who, now)));
            assert_eq!(row.get("left").unwrap().bool(), Some(marks.left_since(who, came)));
            assert_eq!(row.get("said").unwrap().to_string(), Marks(marks.said()).write());
        }
    }
    #[test]
    fn a_reply_counts_and_moves_the_mark() {
        let line = |id, thread, at| SpaceLine { id, thread, at, author: "other", mentions_me: true };
        let counts = space_counts(vec![line("a", None, 1), line("b", Some("a"), 3)], "me", 1, vec![]);
        assert_eq!((counts.unread, counts.mentions, counts.latest), (1, 1, 3));
        assert_eq!(counts.last.as_deref(), Some("a"));
        assert_eq!(counts.threads[0].count, 1);
        let mut d = Device::new([]);
        d.turn(personal_spaces_begin);
        d.turn(|c| space_listen(c, "seed", Some(1)));
        assert!(d.turn(|c| read_up_to(c, "seed", 3)));
        assert!(!d.turn(|c| read_up_to(c, "seed", 2)));
        assert_eq!(d.kept(READ), r#"{"seed":3}"#);
    }
}
