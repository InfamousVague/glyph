//! A menu and a slash command look at the same record. Neither applies a change:
//! the person must review it, and the engine checks that same record at application.
use super::change::RoleStep;
use super::outside::circle_done;
use super::pages::CircleAuthor;
use super::record::{Record, Space, SpaceKind};
use super::rights::{CircleRight, EVERYONE, Rights};
use super::shown::CircleDid;
use super::shown::{self, CircleNote};
use super::turns::{circle_requires_post, read};
use super::welcome::Note;
use crate::json::Json;
use crate::running::Core;
use crate::text::{is_gap, small, units};
use crate::{calls, names, wire};
use std::collections::BTreeMap;

names! {
    pub enum CircleBasis { Post, Admin, Call, ReadOnly, Direct, Override, Everyone, Role, Missing }
    pub enum CircleSuggestion { Verb, Person, Role, Right, Space, Review }
}
wire! {
    pub struct CircleObservation<'a> {
        pub id: &'a str,
        pub name: &'a str,
        pub known: Option<&'a str>,
    }
    pub struct CircleNotice {
        pub gathered: bool,
        pub people: Vec<CircleAuthor>,
    }
    pub struct CircleAttention {
        pub fresh: bool,
        pub later: bool,
    }
    pub struct CircleAnswer {
        pub allowed: bool,
        pub basis: CircleBasis,
        pub role: String,
        /// The action from the member's menu and from an access check. None means review only.
        pub offer: Option<bool>,
        pub toggle: Option<bool>,
    }
    pub struct CircleEffect {
        pub gains: u32,
        pub losses: u32,
        pub spaces: Vec<String>,
    }
    pub struct CircleAccessCandidate<'a> {
        pub id: &'a str,
        pub name: &'a str,
        pub guest: bool,
        pub quick: bool,
    }
    pub struct CircleCompletion {
        pub kind: CircleSuggestion,
        pub token: String,
        pub fill: String,
        pub verb: String,
        pub person: Option<u32>,
        pub step: Option<RoleStep>,
        pub role: Option<String>,
        pub right: Option<CircleRight>,
        pub space: Option<u32>,
    }
}
calls! {
    now {
        pub fn circle_invite_index(invites: Vec<CircleAttention>) -> Option<u32> {
            invites.iter().position(|i|i.fresh && !i.later).map(|i|i as u32)
        }
        pub fn circle_notice(people: Vec<CircleObservation>, gathered: bool, complete: bool) -> Option<CircleNotice> {
            let people:Vec<_> = people.into_iter().filter_map(|p| {
                let name = crate::account::profile::bare_name(p.name);
                if p.id.is_empty() || p.known.is_some_and(|had| name.is_empty() || had==name) {return None;}
                Some(CircleAuthor {id:p.id.to_owned(),name:name.to_owned()})
            }).collect();
            (!people.is_empty() || !gathered && complete).then_some(CircleNotice { gathered: gathered || complete, people })
        }
        pub fn circle_is_out(out: Vec<&str>, id: &str, same: &str) -> bool {out.contains(&id) || out.contains(&same)}
        pub fn circle_gathering(gathered: bool, history: Vec<bool>) -> bool {
            !gathered && history.contains(&true)
        }
        pub fn circle_slow_choices() -> Vec<i64> { super::welcome::SLOW.to_vec() }
        pub fn circle_grants_json(join: &str) -> Option<String> {
            let Json::Map(mut fields) = Json::read(join)? else {return None};
            fields.remove("owner");
            fields.remove("base");
            Some(Json::Map(fields).to_string())
        }
        pub fn circle_cap_name(words: Option<&str>) -> Option<String> {
            words.map(|words| units::trim(&units::start(units::trim(words), 100)).to_owned())
        }
        pub fn circle_read_note(text: &str) -> Option<CircleNote> {
            Some(shown::note(&Note::read(&Json::read(text)?)?))
        }
        pub fn circle_write_note(note: CircleNote) -> String {
            let CircleNote { news, id, name, more, at } = note;
            Note { news, id, name, more, at }.write().to_string()
        }
        pub fn circle_rights_menu(kind: SpaceKind) -> Vec<CircleRight> {
            use CircleRight::*;
            let first = match kind {
                SpaceKind::Text => [Write, Files],
                SpaceKind::Files => [Files, Write],
                _ => [Voice, Write],
            };
            first.into_iter().chain([Invite, Claude, Codex, Delegate]).collect()
        }
        pub fn circle_right_names() -> Vec<String> {
            CircleRight::ALL.iter().map(|r| node(*r).into()).collect()
        }
        /// What it says, why, and which follow-up actions are available.
        pub fn circle_explain(record: &str, me: &str, id: &str, seed: &str, right: CircleRight, quick: bool) -> Option<CircleAnswer> {
            let m = read(record)?;
            let s = m.space(seed)?;
            let (allowed, basis, role) = explain(&m, id, s, right);
            let offer = |on| (quick && m.may_give(me, id, seed, right, on)).then_some(on);
            Some(CircleAnswer {allowed, basis, role, offer: offer(!m.direct(id, s).has(right)), toggle: offer(!allowed)})
        }
        pub fn circle_effects(before: &str, after: &str, ids: Vec<&str>) -> Vec<CircleEffect> {
            let (Some(m), Some(next)) = (read(before), read(after)) else { return vec![] };
            let spaces = m.ordered().into_iter().filter(|s| !s.is_blend() && m.exceptions.contains_key(&s.seed)).collect::<Vec<_>>();
            ids.into_iter().map(|id| {
                let (old, new) = (m.rights_of(id), next.rights_of(id));
                let changed = spaces.iter().filter(|s| {
                    let rights = |m: &Record| m.rights_in(id, &s.seed).only(Rights::in_space(s.kind));
                    rights(&m) != rights(&next)
                });
                CircleEffect {gains:new.but(old).bits(), losses:old.but(new).bits(), spaces:changed.map(|s|s.name.clone()).collect()}
            }).collect()
        }
        pub fn circle_destinations(roles: Vec<String>, step: RoleStep) -> Vec<String> {
            destinations(roles, step)
        }
        /// Only a fully resolved command offers a review. Ambiguous names use the whole list, even hidden entries.
        pub fn circle_completions(record: &str, me: &str, input: &str, people: Vec<CircleAccessCandidate>) -> Vec<CircleCompletion> {
            let Some(m) = read(record) else { return vec![] };
            if !m.rights_of(me).has(CircleRight::Roles) { return vec![]; }
            complete(&m, me, input, &people)
        }
    }
    turn {
        /// Send the snapshot sequentially. Report failed positions, so repeated addressees remain distinct.
        pub fn circle_share(core: &mut Core, work: u32, seed: &str, by: &str, friends: Vec<String>) {
            let name = if by.is_empty() {"Someone"} else {by};
            let Some(body) = core.circles.invite_to(seed,name) else {return circle_done(core,work,CircleDid::Refused,"")};
            let owner = core.circles.my_id().to_owned();
            Share {work, owner, body, friends:friends.into_iter().enumerate(), missed:vec![]}.next(core);
        }
    }
}

struct Share {
    work: u32,
    owner: String,
    body: Json,
    friends: std::iter::Enumerate<std::vec::IntoIter<String>>,
    missed: Vec<i64>,
}
impl Share {
    fn next(mut self, core: &mut Core) {
        if core.circles.my_id() != self.owner {
            self.missed.extend(self.friends.by_ref().map(|(i, _)| i as i64));
        }
        let Some((index, id)) = self.friends.next() else {
            return circle_done(core, self.work, CircleDid::Done, &Json::from(self.missed).to_string());
        };
        let envelope = crate::friends::outside::envelope(core, "voice", self.body.clone());
        crate::friends::outside::to_friend(core, &id, envelope, false, move |core, result| {
            if !result.is_some_and(|r| r.sent) {
                self.missed.push(index as i64);
            }
            core.soon(move |core| self.next(core));
        });
    }
}

fn destinations(mut roles: Vec<String>, step: RoleStep) -> Vec<String> {
    match step {
        RoleStep::Promote => roles.reverse(),
        RoleStep::Demote => roles.push(EVERYONE.to_owned()),
        _ => {}
    }
    roles
}

fn node(right: CircleRight) -> &'static str {
    use CircleRight::*;
    match right {
        Write => "chat.write",
        Files => "files.share",
        Voice => "voice.talk",
        Invite => "members.invite",
        Claude => "ai.claude",
        Codex => "ai.codex",
        Delegate => "agents.delegate",
        Circle => "circle.manage",
        Roles => "roles.manage",
        Spaces => "spaces.manage",
    }
}

fn explain(m: &Record, id: &str, s: &Space, right: CircleRight) -> (bool, CircleBasis, String) {
    use CircleBasis::*;
    let admin = m.can_sign(id);
    let rights = m.rights_in(id, &s.seed);
    let writes = rights.has(CircleRight::Write) && (!s.read_only() || admin);
    let blocked = circle_requires_post(s.kind, right) && !writes;
    let allowed = !blocked && rights.has(right) && (right != CircleRight::Write || writes);
    let because = |basis| (allowed, basis, String::new());
    if blocked {
        return because(Post);
    }
    if admin {
        return because(Admin);
    }
    if right == CircleRight::Voice && s.admins_only() {
        return because(Call);
    }
    if right == CircleRight::Write && s.read_only() {
        return because(ReadOnly);
    }
    if m.direct(id, s).has(right) {
        return because(Direct);
    }
    if let Some(exceptions) = m.exceptions.get(&s.seed) {
        let answer = |role: &str| exceptions.get(role).and_then(|e| e.of(right));
        for value in [true, false] {
            if let Some(role) = m.roles_of(id).find(|r| answer(&r.id) == Some(value)) {
                return (allowed, Override, role.name.clone());
            }
        }
        if answer(EVERYONE).is_some() {
            return (allowed, Override, "@everyone".into());
        }
    }
    if m.everyone().has(right) {
        return because(Everyone);
    }
    match m.roles_of(id).find(|r| r.rights.has(right)) {
        Some(role) => (allowed, Role, role.name.clone()),
        _ => because(Missing),
    }
}

fn slug(name: &str) -> String {
    let mut gap = false;
    units::trim(name)
        .chars()
        .filter_map(|c| {
            let separator = is_gap(c) || c == '~';
            let skip = gap && separator;
            gap = separator;
            (!skip).then(|| if separator { '-' } else { small(c) })
        })
        .collect()
}

/// Count before filtering. An ineligible namesake must never make a partial command exact.
fn tokens(entries: impl Iterator<Item = (String, String, bool)>) -> Vec<(String, usize)> {
    let entries = entries.collect::<Vec<_>>();
    let mut counts = BTreeMap::new();
    for (token, _, _) in &entries {
        *counts.entry(token).or_insert(0) += 1;
    }
    let mut indices = BTreeMap::new();
    let mut out = vec![];
    for (i, (token, suffix, eligible)) in entries.iter().enumerate() {
        if !eligible {
            continue;
        }
        let key = if counts[token] == 1 { token.clone() } else { format!("{token}~{suffix}") };
        let index = *indices.entry(key.clone()).or_insert(out.len());
        if index == out.len() {
            out.push((key, i));
        } else {
            out[index].1 = i;
        }
    }
    out
}

fn complete(m: &Record, me: &str, input: &str, people: &[CircleAccessCandidate]) -> Vec<CircleCompletion> {
    use CircleSuggestion::*;
    let lower = input.chars().map(small).collect::<String>();
    let mut words = vec![""];
    let mut gap = false;
    let mut start = 0;
    for (i, c) in lower.char_indices() {
        if is_gap(c) {
            if !gap {
                *words.last_mut().unwrap() = &lower[start..i];
                words.push("");
            }
            start = i + c.len_utf8();
        }
        gap = is_gap(c);
    }
    *words.last_mut().unwrap() = &lower[start..];
    let mut base = CircleCompletion {
        kind: Verb,
        token: String::new(),
        fill: String::new(),
        verb: String::new(),
        person: None,
        step: None,
        role: None,
        right: None,
        space: None,
    };
    let mut out = vec![];
    let extra = |at| words.iter().skip(at).any(|w| !w.is_empty());
    let mut resolve = |at: usize, entries: Vec<(String, usize)>, kind: CircleSuggestion, base: &CircleCompletion| -> Option<usize> {
        let q = words.get(at).copied().unwrap_or_default();
        if (at > 0 || words.len() > 1)
            && let Some((_, index)) = entries.iter().find(|(token, _)| token == q)
        {
            return Some(*index);
        }
        if extra(at + 1) {
            return None;
        }
        for (token, index) in entries {
            if !token.contains(q) {
                continue;
            }
            let mut fill = words.iter().take(at).copied().collect::<Vec<_>>();
            fill.extend([token.as_str(), ""]);
            let mut it = CircleCompletion { kind, fill: fill.join(" "), token, ..base.clone() };
            match kind {
                Verb => it.verb = it.token[1..].to_owned(),
                Person => it.person = Some(index as u32),
                Right => it.right = Some(CircleRight::ALL[index]),
                Space => it.space = Some(index as u32),
                _ => {}
            }
            out.push(it);
        }
        None
    };
    let verbs = [
        ("promote", Some(RoleStep::Promote)),
        ("demote", Some(RoleStep::Demote)),
        ("add", Some(RoleStep::Add)),
        ("remove", Some(RoleStep::Remove)),
        ("grant", None),
        ("revoke", None),
        ("check", None),
    ];
    let verbs_here = verbs.iter().enumerate().map(|(i, (v, _))| (format!("/{v}"), i)).collect();
    let Some(v) = resolve(0, verbs_here, Verb, &base) else { return out };
    let (verb, step) = verbs[v];
    base.verb = verb.into();
    base.step = step;
    let names = tokens(people.iter().map(|p| (format!("@{}", slug(p.name)), p.id.into(), !p.guest && (verb == "check" || p.quick))));
    let Some(p) = resolve(1, names, Person, &base) else { return out };
    base.person = Some(p as u32);
    let id = people[p].id;
    if let Some(action) = step {
        let roles = destinations(m.roles.iter().map(|r| r.id.clone()).collect(), action);
        let options = tokens(roles.iter().map(|role| {
            let name = m.roles.iter().find(|r| r.id == *role).map_or("@everyone", |r| &r.name);
            (slug(name), role.clone(), m.after_step(me, id, action, role).is_some())
        }));
        let Some(i) = resolve(2, options.clone(), Role, &base) else {
            for it in &mut out {
                it.role = options.iter().find(|(token, _)| token == &it.token).map(|(_, i)| roles[*i].clone());
            }
            return out;
        };
        base.role = Some(roles[i].clone());
        if extra(3) {
            return out;
        }
    } else {
        let spaces = m.ordered();
        let eligible = |s: &super::record::Space, right| {
            !s.is_blend() && Rights::in_space(s.kind).has(right) && (verb == "check" || m.may_give(me, id, &s.seed, right, verb == "grant"))
        };
        let rights =
            CircleRight::ALL.iter().copied().filter(|r| spaces.iter().any(|s| eligible(s, *r))).map(|r| (node(r).into(), r as usize)).collect();
        let Some(index) = resolve(2, rights, Right, &base) else { return out };
        let right = CircleRight::ALL[index];
        base.right = Some(right);
        let options = tokens(spaces.iter().enumerate().map(|(i, s)| (format!("#{}", slug(&s.name)), (i + 1).to_string(), eligible(s, right))));
        let Some(i) = resolve(3, options, Space, &base) else { return out };
        base.space = Some(i as u32);
        if extra(4) {
            return out;
        }
    }
    base.kind = Review;
    vec![base]
}
