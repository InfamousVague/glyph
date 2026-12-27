//! A chat space as a reader sees it. Indexes are into the handles supplied by the view.
use super::message::FILES_MOST;
use super::pages::space_row_order;
use super::roster::{ADMIN, MEMBER, MODERATOR, Roster};
use crate::json::Json;
use crate::text::{is_gap, small, units};
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

names! {
    pub enum GatheringAttach { Device, Files, Ok }
}

wire! {
    pub struct GatheringMentionsInput<'a> {
        pub me: &'a str,
        pub username: Option<&'a str>,
        pub members: Vec<String>,
        pub writers: Vec<GatheringWriter>,
        pub circle: Vec<String>,
        pub banned: Vec<String>,
        pub installs: Vec<GatheringInstall>,
        pub assistants: Vec<GatheringAssistant>,
    }
    pub struct GatheringFeed {
        pub welcome: bool,
        pub system: bool,
        pub greet: bool,
        pub sorted: bool,
        pub loading: bool,
    }
    pub struct GatheringAlias {
        pub id: String,
        pub name: String,
    }
    pub struct GatheringWriter {
        pub id: String,
        pub name: String,
        pub at: i64,
    }
    pub struct GatheringInstall {
        pub id: String,
        pub username: Option<String>,
        pub here: bool,
    }
    pub struct GatheringAssistant {
        pub id: String,
        pub answers: bool,
        pub allowed: bool,
    }
    pub struct GatheringMention {
        pub id: String,
        pub username: Option<String>,
        pub here: bool,
        pub last: i64,
        pub written: Option<String>,
        pub assistant: Option<u32>,
    }
    pub struct GatheringChange {
        pub at: i64,
        pub id: String,
        pub came: bool,
    }
    pub struct GatheringHistory {
        pub here: Option<Vec<String>>,
        pub events: Vec<GatheringChange>,
    }
    pub struct GatheringPerson {
        pub id: String,
        pub voice: bool,
        pub own: bool,
    }
    pub struct GatheringGroup {
        pub role: String,
        pub ids: Vec<String>,
    }
    pub struct GatheringAttendance { pub id: String, pub away: bool }
    pub struct GatheringName {
        pub id: String,
        pub name: String,
        pub voice: bool,
        pub here: bool,
    }
    pub struct GatheringRole {
        pub admin: bool,
        pub edit: bool,
        pub rename: bool,
        pub delete: bool,
    }
    pub struct GatheringRoleDraft {
        pub id: String,
        pub rank: i64,
    }
    pub struct GatheringPlus {
        pub enabled: bool,
        pub direct: bool,
        pub polls: bool,
        pub create: bool,
    }
}

calls! {
    now {
        /// Preserve each identity's first slot. A present install beats a newer
        /// absent one, and an exact tie never displaces an existing candidate.
        pub fn gathering_mentions(input: GatheringMentionsInput) -> Vec<GatheringMention> {
            let GatheringMentionsInput { me, username, members, writers, circle, banned, installs, assistants } = input;
            let mut ids = members;
            let mut last = HashMap::new();
            let mut written = HashMap::new();
            for w in writers {
                if last.insert(w.id.clone(), w.at).is_none() {
                    ids.push(w.id.clone());
                }
                if !w.name.is_empty() {
                    written.insert(w.id, w.name);
                }
            }
            let mut known: HashMap<String, (Option<String>, bool)> = HashMap::new();
            for it in installs {
                let slot = known.entry(it.id).or_default();
                if it.username.is_some() && (it.here || slot.0.is_none()) {
                    slot.0 = it.username;
                }
                slot.1 |= it.here;
            }
            let mut seen: HashSet<_> = banned.into_iter().collect();
            let mut by_user = HashMap::<String, usize>::new();
            let mut people = Vec::<GatheringMention>::new();
            for id in ids.into_iter().chain(circle) {
                if id.is_empty() || id == me || !seen.insert(id.clone()) {
                    continue;
                }
                let (user, here) = known.remove(&id).unwrap_or_default();
                let login = user.as_deref().filter(|s| !s.is_empty());
                if login.is_some() && login == username {
                    continue;
                }
                let at = *last.get(&id).unwrap_or(&0);
                let slot = if let Some(user) = login {
                    if let Some(&slot) = by_user.get(user) {
                        let old = &people[slot];
                        if (here, at) <= (old.here, old.last) {
                            continue;
                        }
                        Some(slot)
                    } else {
                        by_user.insert(user.to_owned(), people.len());
                        None
                    }
                } else {
                    None
                };
                let it = GatheringMention { written: written.remove(&id), id, username: user, here, last: at, assistant: None };
                if let Some(i) = slot {
                    people[i] = it;
                } else {
                    people.push(it);
                }
            }
            for (index, a) in assistants.into_iter().enumerate() {
                if !a.answers || !a.allowed {
                    continue;
                }
                people.retain(|p| p.id != a.id);
                people.push(GatheringMention { id: a.id, username: None, here: false, last: 0, written: None, assistant: Some(index as u32) });
            }
            people
        }
        pub fn gathering_people(
            me: &str,
            other_me: Option<&str>,
            call: bool,
            joined: bool,
            voice: Vec<String>,
            present: Vec<GatheringPerson>,
        ) -> Vec<GatheringPerson> {
            let mut out = vec![];
            if !call || joined {
                out.push(GatheringPerson { id: me.into(), voice: joined, own: true });
            }
            if call {
                let mut seen = HashSet::new();
                for id in voice.into_iter().chain(present.into_iter().filter(|p| p.voice).map(|p| p.id)) {
                    if id != me && id != "me" && Some(id.as_str()) != other_me && seen.insert(id.clone()) {
                        out.push(GatheringPerson { id, voice: true, own: false });
                    }
                }
            } else {
                let speaking: HashSet<_> = voice.into_iter().collect();
                for p in present {
                    if p.id != me {
                        out.push(GatheringPerson { voice: p.voice || speaking.contains(&p.id), id: p.id, own: false });
                    }
                }
            }
            out
        }
        pub fn gathering_history(
            previous: Option<GatheringHistory>,
            people: Vec<GatheringPerson>,
            opened: bool,
            first: bool,
            now: i64,
        ) -> GatheringHistory {
            let mut result = previous.unwrap_or(GatheringHistory { here: None, events: vec![] });
            let was = result.here.take();
            if !opened {
                return result;
            }
            let here: Vec<_> = people.into_iter().filter(|p| !p.own).map(|p| p.id).collect();
            if let Some(was) = was {
                for (group, against, came) in [(&here, &was, true), (&was, &here, false)] {
                    let other: HashSet<_> = against.iter().collect();
                    result.events.extend(group.iter().filter(|id| !other.contains(*id)).map(|id| GatheringChange { at: now, id: id.clone(), came }));
                }
                result.events.drain(..result.events.len().saturating_sub(200));
            } else if first && here.is_empty() {
                return result;
            }
            result.here = Some(here);
            result
        }
        pub fn gathering_incoming(me: &str, writers: Vec<&str>) -> Vec<u32> {
            writers.into_iter().enumerate().rev().filter_map(|(i, w)| (w != me).then_some(i as u32)).collect()
        }
        pub fn gathering_outgoing(threads: Vec<Option<String>>, thread: Option<&str>) -> Vec<u32> {
            threads.into_iter().enumerate().rev().filter_map(|(i, id)| (id.as_deref() == thread).then_some(i as u32)).collect()
        }
        pub fn gathering_rows(times: Vec<i64>, sorted: bool) -> Vec<u32> {
            if !sorted {
                return (0..times.len() as u32).rev().collect();
            }
            let mut rows = space_row_order(times, false);
            rows.reverse();
            rows
        }
        pub fn gathering_members(roster: &str, candidates: Vec<String>) -> Vec<GatheringGroup> {
            let Some(book) = Json::read(roster).and_then(|j| Roster::read(&j)) else {
                return vec![];
            };
            let mut groups = Vec::new();
            let mut by_role = HashMap::new();
            let mut seen = HashSet::new();
            for id in candidates {
                if id.is_empty() || book.banned.contains(&id) || !seen.insert(id.clone()) {
                    continue;
                }
                let role = &book.role_of(&id).id;
                let slot = *by_role.entry(role).or_insert_with(|| {
                    groups.push(GatheringGroup { role: role.clone(), ids: vec![] });
                    groups.len() - 1
                });
                groups[slot].ids.push(id);
            }
            groups
        }
        pub fn gathering_order(people: Vec<GatheringName>, omit: Option<&str>) -> Vec<GatheringAttendance> {
            let mut rows: Vec<_> = people
                .into_iter()
                .filter(|p| Some(p.id.as_str()) != omit)
                .map(|p| {
                    let rank = if p.voice {
                        0
                    } else if p.here {
                        1
                    } else {
                        2
                    };
                    (rank, p.name.chars().map(small).collect::<String>(), p.id)
                })
                .collect();
            rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| units::order(&a.1, &b.1)));
            rows.into_iter().map(|(rank, _, id)| GatheringAttendance { id, away: rank == 2 }).collect()
        }
        pub fn gathering_role(id: &str, manage: bool, newcomer: &str) -> GatheringRole {
            let admin = id == ADMIN;
            let edit = manage && !admin;
            let rename = edit && !matches!(id, ADMIN | MODERATOR | MEMBER);
            GatheringRole { admin, edit, rename, delete: rename && id != newcomer }
        }
        pub fn gathering_assign(owner: bool, mine: i64, ranks: Vec<i64>, ids: Vec<&str>, joining: bool) -> Vec<u32> {
            let ceiling = if owner { 1000 } else { mine };
            ranks
                .into_iter()
                .zip(ids)
                .enumerate()
                .filter_map(|(i, (rank, id))| {
                    let allowed = if joining { id != ADMIN } else { rank < ceiling || id == ADMIN && owner };
                    allowed.then_some(i as u32)
                })
                .collect()
        }
        pub fn gathering_new_role(now: i64) -> GatheringRoleDraft {
            let mut n = now.unsigned_abs();
            let mut digits = vec![];
            loop {
                digits.push(char::from_digit((n % 36) as u32, 36).unwrap());
                n /= 36;
                if n == 0 {
                    break;
                }
            }
            if now < 0 {
                digits.push('-');
            }
            digits.push('r');
            GatheringRoleDraft { id: digits.into_iter().rev().collect(), rank: 15 }
        }
        pub fn gathering_about(text: &str) -> String {
            let mut out = String::new();
            let mut gap = false;
            for c in text.chars() {
                if !is_gap(c) {
                    out.push(c);
                    gap = false;
                } else if !gap {
                    out.push(' ');
                    gap = true;
                }
            }
            out
        }
        /// The same window used to decide which joins are still news.
        pub fn gathering_wave(now: i64, at: i64, write: bool, waved: bool, post: bool) -> bool {
            now.saturating_sub(at) < crate::circles::NEWS_FOR && write && !waved && post
        }
        pub fn gathering_invite(room: Option<bool>, circle: bool) -> bool {
            room.unwrap_or(true) && circle
        }
        pub fn gathering_thread(aside: Option<&str>, prefix: &str) -> Option<String> {
            aside?.strip_prefix(prefix).map(str::to_owned)
        }
        pub fn gathering_feed(
            seed: &str, welcome: Option<&str>, system: Option<&str>, greet: Option<&str>,
            blend_notes: bool, loading: bool, outgoing: bool,
        ) -> GatheringFeed {
            let system = system == Some(seed);
            let greet = greet == Some(seed);
            GatheringFeed {
                welcome: welcome == Some(seed), system, greet,
                sorted: system || greet || blend_notes,
                loading: loading && !outgoing,
            }
        }
        pub fn gathering_circle_members(seen: Vec<String>, present: Vec<String>) -> Vec<String> {
            let mut already = HashSet::new();
            seen.into_iter().chain(present).filter(|id| already.insert(id.clone())).collect()
        }
        /// One pass per transcript snapshot. A later blank leaves the last name intact.
        pub fn gathering_written(messages: Vec<GatheringAlias>) -> Vec<GatheringAlias> {
            let mut writers = HashSet::new();
            messages.into_iter().rev().filter(|m| !m.name.is_empty() && writers.insert(m.id.clone())).collect()
        }
        pub fn gathering_alias(present: Option<&str>, written: Option<&str>) -> Option<String> {
            present.filter(|name| !name.is_empty()).or(written).map(str::to_owned)
        }
        pub fn gathering_fallback(id: &str, voice: &str) -> String {
            if voice == "Someone" { format!("Someone ({})", units::start(id, 6)) } else { voice.to_owned() }
        }
        pub fn gathering_attach(available: bool, attach: bool) -> GatheringAttach {
            if !available { GatheringAttach::Device } else if !attach { GatheringAttach::Files } else { GatheringAttach::Ok }
        }
        pub fn gathering_voice(attach: bool, outside: bool, waiting: bool) -> bool {
            attach && !outside && !waiting
        }
        pub fn gathering_held(same: bool, sent: bool, files: bool, held: bool) -> bool {
            same && sent && !files && held
        }
        pub fn gathering_files(picked: u32) -> u32 {
            (FILES_MOST as u32).saturating_sub(picked)
        }
        pub fn gathering_plus(files: bool, polls: bool, write: bool, picked: u32, images: bool) -> GatheringPlus {
            let polls = polls && write && picked == 0;
            let create = files && images;
            GatheringPlus { enabled: files || polls, direct: files && !polls && !create, polls, create }
        }
        pub fn gathering_image(attach: bool, editing: bool, picked: u32, outside: bool, reaction: bool, react: bool) -> bool {
            attach && !editing && gathering_files(picked) > 0 && !outside && (!reaction || react)
        }
    }
}

#[cfg(test)]
mod tests;
