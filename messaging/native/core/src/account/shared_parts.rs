//! Turn what one device kept into the account's lines and back. Only keys requested by a part cross the host boundary.
//! In particular a map bookmark or followed topic must never leak phone texts or call recordings.
use crate::json::{Json, Map};
use crate::settings::{settings_accepts, settings_catalog};
use crate::text::units::trim;
use crate::{calls, json, wire};
use std::collections::HashSet;
use std::sync::LazyLock;

wire! {
    pub struct PartStore {
        pub keys: Vec<String>, pub prefixes: Vec<String>, pub covers: Option<Vec<String>>, pub quiet: Vec<String>, pub ready: bool,
    }
    pub struct PartSnapshot {
        pub lines: String, pub damaged: bool,
    }
    pub struct PartCandidate {
        pub key: String, pub value: String, pub valid: bool, pub own: String, pub own_valid: bool,
    }
    pub struct PartWrite {
        pub key: String, pub value: String, pub workspace: Option<String>, pub network: String, pub on: bool, pub active: bool,
    }
}
calls! {
    now {
        pub fn part_watched(key: &str, prefixes: Vec<&str>) -> bool {
            prefixes.into_iter().any(|prefix| key.starts_with(prefix))
        }
        pub fn part_missing(prefixes: Vec<&str>) -> String {
            if prefixes.is_empty() { "\0".into() } else { String::new() }
        }
        pub fn part_needs_read(account: &str) -> bool {
            !account.is_empty()
        }
        pub fn part_candidates(candidates: Vec<PartCandidate>, prefixes: Vec<String>, read: bool) -> String {
            let mut result = Map::default();
            for c in candidates {
                if !c.valid {
                    continue;
                }
                let prefixed = !prefixes.is_empty();
                if prefixed && !prefixes.iter().any(|p| c.key.starts_with(p)) {
                    continue;
                }
                if !prefixed && (read && c.value == "\0" || !read && c.own != "\0" && !c.own_valid) {
                    continue;
                }
                if read || c.value != c.own {
                    result.set(&c.key, c.value);
                }
            }
            Json::from(result).to_string()
        }
        pub fn part_store(part: &str, who: &str) -> PartStore {
            store(part, who)
        }
        /// Select inbox metadata by key before the host fetches any values. Inbox links and sign-ins stay in their store.
        pub fn part_keys(part: &str, candidates: Vec<String>) -> Vec<String> {
            let spec = store(part, "");
            candidates
                .into_iter()
                .filter(|key| if part == "blocked_names" { network(key).is_some() } else { spec.prefixes.iter().any(|p| key.starts_with(p)) })
                .collect()
        }
        pub fn part_read(part: &str, kept: &str) -> PartSnapshot {
            read(part, &Json::read(kept).unwrap_or_default())
        }
        pub fn part_apply(part: &str, kept: &str, lines: &str) -> Vec<PartWrite> {
            apply(part, &Json::read(kept).unwrap_or_default(), &Json::read(lines).unwrap_or_default())
        }
        pub fn part_lines(part: &str, local: &str) -> String {
            lines(part, &Json::read(local).unwrap_or_default()).to_string()
        }
        pub fn part_take(part: &str, incoming: &str, local: &str) -> String {
            take(part, &Json::read(incoming).unwrap_or_default(), &Json::read(local).unwrap_or_default()).to_string()
        }
        pub fn part_gone(gone: Vec<String>, name: &str, id: &str) -> bool {
            id.get(..24).is_some_and(|short| gone.contains(&format!("{name}{BETWEEN}{short}")))
        }
        pub fn part_topics_ready(owner: Option<&str>, readable: bool) -> bool {
            owner.is_some() && readable
        }
        pub fn part_workspace_needed(kept: &str, step: PartWrite) -> bool {
            step.workspace.is_some_and(|id| spaces(kept).contains(&id) != step.on)
        }
        pub fn part_saved_damaged(kept: &str) -> bool {
            bad_list(kept)
        }
    }
}

const BETWEEN: char = '\u{1f}';
const MAP: &str = "map_bookmarks_";
const ASSISTANTS: [&str; 2] = ["claude", "codex"];

// Each snapshot asks for keys, coverage and validation. Keep only the portable settings metadata between requests.
static SETTINGS: LazyLock<Vec<(String, String, bool)>> =
    LazyLock::new(|| settings_catalog(false, false).into_iter().filter(|r| !r.shared.is_empty()).map(|r| (r.shared, r.name, r.prefix)).collect());

fn store(part: &str, who: &str) -> PartStore {
    let mut out = PartStore { keys: vec![], prefixes: vec![], covers: None, quiet: vec![], ready: true };
    match part {
        "audience" => out.covers = Some(vec!["listed".into(), "presence".into()]),
        "blocked_names" => out.prefixes.push("inbox_".into()),
        "workspaces_off" | "workspaces_hidden" => out.keys.push(format!("discord_{part}")),
        "assistant_read" => {
            out.keys = ASSISTANTS.map(|id| format!("{id}_dm_read")).into();
            out.quiet = out.keys.clone();
            out.quiet.push("local_dm_read".into());
        }
        "shop_saved" => {
            out.ready = !who.is_empty();
            out.keys.push(format!("shop_saved_{who}"));
            out.quiet.push("shop_saved_".into());
        }
        "bookmarks" => {
            out.prefixes.push(MAP.into());
            out.quiet = out.prefixes.clone();
        }
        "look" | "css" | "set" | "keys" | "front" | "channels" => {
            for (_, name, prefix) in SETTINGS.iter().filter(|(p, _, _)| p == part) {
                if *prefix {
                    out.prefixes.push(name.clone());
                } else {
                    out.keys.push(name.clone());
                }
            }
            if matches!(part, "look" | "css") {
                out.covers = Some(vec!["all".into()]);
            }
            if matches!(part, "set" | "keys") {
                out.covers = Some(out.keys.clone());
            }
            if part == "set" {
                for a in ["claude", "codex", "local"] {
                    out.quiet.extend([format!("{a}_dm_pinned"), format!("{a}_pick_")]);
                }
            }
        }
        _ => {}
    }
    out
}

fn sorted(v: &mut [String]) {
    v.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
}

fn distinct<'a>(values: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen = HashSet::new();
    values.filter(|v| seen.insert(*v)).map(String::from).collect()
}
fn spaces(raw: &str) -> Vec<String> {
    distinct(raw.split(',').map(trim).filter(|v| !v.is_empty()))
}
fn saved(raw: &str) -> Vec<String> {
    distinct(raw.split(',').filter(|v| !v.is_empty()))
}
fn marks(raw: &str) -> Vec<String> {
    let kept = Json::read(raw).unwrap_or_default();
    distinct(kept.list().unwrap_or_default().iter().filter_map(Json::str))
}
fn bad_list(raw: &str) -> bool {
    !raw.is_empty() && !matches!(Json::read(raw), Some(Json::List(_)))
}
fn shared_chat(chat: &str) -> bool {
    chat.starts_with("inbox:") || chat.starts_with("space:") || chat.starts_with("thread:") && !chat.contains("sms:")
}
fn network(key: &str) -> Option<&str> {
    let n = key.strip_prefix("inbox_")?.strip_suffix("_blocked_names")?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())).then_some(n)
}
fn allowed(part: &str, key: &str, value: &str) -> bool {
    if key == "custom_theme" { crate::themes::theme_read(value).is_some() } else { settings_accepts(part, key, value) }
}
pub(super) fn integer(v: &str) -> Option<i64> {
    let v = trim(v);
    let digits = v.strip_prefix(['+', '-']).unwrap_or(v);
    if let Some(hex) = digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
        if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let n = u64::from_str_radix(hex, 16).ok()? as i64;
        return Some(if v.starts_with('-') { n.wrapping_neg() } else { n });
    }
    v.parse().ok()
}
fn choice<'a>(here: &'a Json, key: &str) -> &'a str {
    here.get_str(key).unwrap_or(if key == "theme" { "dark" } else { "" })
}
fn read(part: &str, here: &Json) -> PartSnapshot {
    let mut out = Map::default();
    let mut damaged = false;
    match part {
        "blocked_names" => {
            for (key, raw) in here.members() {
                let Some(n) = network(key) else { continue };
                let raw = raw.str().unwrap_or_default();
                let names = Json::read(raw);
                damaged |= !raw.is_empty() && names.is_none();
                for (id, name) in names.unwrap_or_default().members() {
                    if name.text().is_some() {
                        out.set(&format!("{n}:{id}"), name.clone());
                    }
                }
            }
        }
        "workspaces_off" | "workspaces_hidden" => {
            for id in spaces(choice(here, &format!("discord_{part}"))) {
                out.set(&format!("discord:{id}"), true);
            }
        }
        "assistant_read" => {
            for a in ASSISTANTS {
                if let Some(at) = integer(choice(here, &format!("{a}_dm_read"))) {
                    out.set(a, at);
                }
            }
        }
        "shop_saved" => {
            if let Some((_, raw)) = shop(here) {
                for id in saved(raw) {
                    out.set(&id, true);
                }
            }
        }
        "bookmarks" => {
            for (key, raw) in here.members() {
                let Some(chat) = key.strip_prefix(MAP) else { continue };
                let raw = raw.str().unwrap_or_default();
                damaged |= bad_list(raw);
                if shared_chat(chat) {
                    for id in marks(raw) {
                        out.set(&format!("{chat}{BETWEEN}{id}"), true);
                    }
                }
            }
        }
        "look" | "css" => {
            let keys = store(part, "").keys;
            if keys.iter().any(|k| here.get_str(k).is_some_and(|v| !v.is_empty())) {
                out.set("all", Map(keys.iter().map(|k| (k.clone(), choice(here, k).into())).collect()));
            }
        }
        "set" | "keys" => {
            for k in store(part, "").keys {
                if let Some(v) = here.get_str(&k).filter(|v| *v != "\0" && allowed(part, &k, v)) {
                    out.set(&k, v);
                }
            }
        }
        "front" | "channels" => {
            for prefix in store(part, "").prefixes {
                for (k, v) in here.members() {
                    if k.starts_with(&prefix) && v.str().is_some_and(|v| allowed(part, k, v)) {
                        out.set(k, v.clone());
                    }
                }
            }
        }
        _ => {}
    }
    PartSnapshot { lines: Json::from(out).to_string(), damaged }
}
fn shop(here: &Json) -> Option<(&str, &str)> {
    here.members().iter().find_map(|(k, v)| k.starts_with("shop_saved_").then_some((k.as_str(), v.str()?)))
}
fn write(key: &str, value: &str) -> PartWrite {
    PartWrite { key: key.into(), value: value.into(), workspace: None, network: String::new(), on: false, active: false }
}
fn toggle(here: &mut Vec<String>, id: &str, on: bool) -> bool {
    if here.iter().any(|i| i == id) == on {
        return false;
    }
    if on {
        here.push(id.into())
    } else {
        here.retain(|i| i != id)
    }
    true
}
fn apply(part: &str, here: &Json, incoming: &Json) -> Vec<PartWrite> {
    let mut writes = vec![];
    let lines = incoming.members();
    match part {
        "workspaces_off" | "workspaces_hidden" => {
            let key = format!("discord_{part}");
            let mut own = spaces(choice(here, &key));
            for (k, value) in lines {
                let Some(id) = k.strip_prefix("discord:") else { continue };
                let on = value.bool() == Some(true);
                if !(1..=64).contains(&id.len())
                    || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                    || !toggle(&mut own, id, on)
                {
                    continue;
                }
                sorted(&mut own);
                let active = if part == "workspaces_off" { !on } else { on };
                writes.push(PartWrite { workspace: Some(id.into()), network: "discord".into(), on, active, ..write(&key, &own.join(",")) });
            }
        }
        "blocked_names" => {
            let mut next = Vec::<(String, Map)>::new();
            let names = |key: &str| Json::read(choice(here, key)).unwrap_or_default().into_map();
            for (k, value) in lines {
                let Some((n, id)) = k.split_once(':') else { continue };
                let key = format!("inbox_{n}_blocked_names");
                if network(&key).is_none() {
                    continue;
                }
                let at = next.iter().position(|(k, _)| k == &key).unwrap_or_else(|| {
                    next.push((key.clone(), names(&key)));
                    next.len() - 1
                });
                let map = &mut next[at].1;
                if value.text().is_some() {
                    map.set(id, value.clone());
                } else {
                    map.remove(id);
                }
            }
            for (k, map) in next {
                if names(&k) != map {
                    writes.push(write(&k, &Json::from(map).to_string()));
                }
            }
        }
        "assistant_read" => {
            for a in ASSISTANTS {
                let key = format!("{a}_dm_read");
                if let Some(at) = incoming.get(a).and_then(Json::int).filter(|t| *t > integer(choice(here, &key)).unwrap_or(0)) {
                    writes.push(write(&key, &at.to_string()));
                }
            }
        }
        "shop_saved" => {
            if let Some((k, raw)) = shop(here) {
                let mut own = saved(raw);
                for (id, v) in lines {
                    if !id.contains(',') {
                        toggle(&mut own, id, v.bool() == Some(true));
                    }
                }
                if own != saved(raw) {
                    writes.push(write(k, &own.join(",")));
                }
            }
        }
        "bookmarks" => {
            let mut next = Vec::<(String, Vec<String>)>::new();
            for (k, v) in lines {
                let Some((chat, id)) = k.rsplit_once(BETWEEN) else { continue };
                if !shared_chat(chat) {
                    continue;
                }
                let key = format!("{MAP}{chat}");
                let at = next.iter().position(|(k, _)| k == &key).unwrap_or_else(|| {
                    next.push((key.clone(), marks(choice(here, &key))));
                    next.len() - 1
                });
                toggle(&mut next[at].1, id, v.bool() == Some(true));
            }
            for (k, ids) in next {
                if ids != marks(choice(here, &k)) {
                    writes.push(write(&k, &Json::from(ids).to_string()));
                }
            }
        }
        "look" | "css" => {
            let Some(next) = incoming.get("all") else { return writes };
            for k in store(part, "").keys {
                let Some(value) = next.get(&k).filter(|v| !v.is_null()) else { continue };
                let Some(v) = value.str().filter(|v| v.is_empty() || allowed(part, &k, v)) else { return vec![] };
                if v != choice(here, &k) {
                    writes.push(write(&k, v));
                }
            }
        }
        "set" | "keys" | "front" | "channels" => {
            let spec = store(part, "");
            for (k, v) in lines {
                let Some(v) = v.str().filter(|v| allowed(part, k, v)) else { continue };
                if spec.keys.contains(k) {
                    let own = here.get_str(k).unwrap_or("\0");
                    if own != v && (own == "\0" || allowed(part, k, own)) {
                        writes.push(write(k, v));
                    }
                } else if spec.prefixes.iter().any(|p| k.starts_with(p)) && choice(here, k) != v {
                    writes.push(write(k, v));
                }
            }
        }
        _ => {}
    }
    writes
}

fn list<'a>(v: &'a Json, k: &str) -> &'a [Json] {
    v.get(k).and_then(Json::list).unwrap_or_default()
}
fn flag(v: &Json, k: &str) -> bool {
    v.get(k).and_then(Json::bool) == Some(true)
}

/// Only references to portable messages are shared. The first five fields, without the revision, identify a message.
fn reference(r: &Json) -> Option<String> {
    let [Json::Text(provider), Json::Text(_), Json::Text(_), Json::Text(_), Json::Int(_), Json::Text(_)] = r.list()? else { return None };
    if matches!(provider.as_str(), "text" | "call") {
        return None;
    }
    let identity = Json::List(r.list()?[..5].to_vec()).to_string();
    Some(crate::files::hex(&crate::crypto::sha256(identity.as_bytes())))
}

fn lines(part: &str, here: &Json) -> Json {
    let mut out = Map::default();
    match part {
        "topics" => {
            for topic in here.list().unwrap_or_default() {
                let Some(name) = topic.get_str("name") else { continue };
                for r in list(topic, "refs") {
                    let Some(id) = reference(r) else { continue };
                    out.set(&format!("t:{name}"), json!({"suggest":topic.get("suggest").and_then(Json::bool).unwrap_or(true)}));
                    out.set(&format!("r:{name}{BETWEEN}{}", &id[..24]), r.clone());
                }
            }
        }
        "audience" => {
            if flag(here, "chosen") || flag(here, "listed") {
                out.set("listed", flag(here, "listed"))
            }
            if !choice(here, "raw").is_empty() {
                out.set("presence", choice(here, "presence"));
            }
        }
        "lists" => {
            if let Some(k) = here.str().filter(|s| !s.is_empty()) {
                out.set("key", k);
            }
        }
        "spaces_own" => {
            for (k, at) in here.get("said").into_iter().flat_map(Json::members) {
                out.set(k, json!({"gone":at.clone()}));
            }
            for c in list(here, "own") {
                if c.get("group").is_none_or(Json::is_null) && c.get("circle").is_none_or(Json::is_null) {
                    out.set(choice(c, "seed"), json!({"at":c.get("at").cloned(),"c":c.get("c").cloned()}));
                }
            }
        }
        "spaces" => {
            let groups = list(here, "groups");
            if !groups.is_empty() {
                out.set("order", groups.iter().map(|g| choice(g, "id")).collect::<Vec<_>>());
            }
            for g in groups {
                out.set(&format!("g:{}", choice(g, "id")), choice(g, "name"));
            }
            for (k, v) in here.get("filed").into_iter().flat_map(Json::members) {
                out.set(&format!("in:{k}"), v.clone());
            }
        }
        "names" => {
            for key in here.list().unwrap_or_default().iter().filter_map(Json::str) {
                out.set(key, true);
            }
        }
        _ => {}
    }
    out.into()
}

fn take(part: &str, incoming: &Json, here: &Json) -> Json {
    let mut out = Map::default();
    match part {
        "topics" => {
            let mut refs = Map::default();
            let mut gone = vec![];
            let mut suggest = Map::default();
            for (k, v) in incoming.members() {
                if let Some(name) = k.strip_prefix("t:") {
                    if refs.get(name).is_none() {
                        refs.set(name, Json::List(vec![]));
                    }
                    if let Some(on) = v.get("suggest").and_then(Json::bool) {
                        suggest.set(name, on);
                    }
                }
                let Some((name, short)) = k.strip_prefix("r:").and_then(|s| s.rsplit_once(BETWEEN)) else { continue };
                if v.is_null() {
                    gone.push(format!("{name}{BETWEEN}{short}"));
                    continue;
                }
                if reference(v).is_some_and(|id| id.starts_with(short)) {
                    if let Some((_, Json::List(all))) = refs.0.iter_mut().find(|(n, _)| n == name) {
                        all.push(v.clone());
                    } else {
                        refs.set(name, vec![v.clone()]);
                    }
                }
            }
            return json!({"refs":refs,"gone":gone,"suggest":suggest});
        }
        "audience" => {
            if let Some(on) = incoming.get("listed").and_then(Json::bool).filter(|on| *on != flag(here, "listed") || !flag(here, "chosen")) {
                out.set("listed", on);
            }
            if let Some(mode) =
                incoming.get_str("presence").filter(|m| *m != choice(here, "presence") && list(here, "modes").iter().any(|it| it.str() == Some(*m)))
            {
                out.set("presence", mode);
            }
        }
        "lists" => {
            if let Some(key) = incoming.get_str("key") {
                out.set("key", key);
            }
        }
        "spaces_own" => {
            let mut left = Map::default();
            let mut held = vec![];
            for (k, v) in incoming.members() {
                if let Some(at) = v.get("gone").and_then(Json::int) {
                    left.set(k, at);
                } else if let (Some(at), Some(c)) = (v.get("at").and_then(Json::int), v.get("c"))
                    && crate::talk::Channel::read(c).is_some_and(|space| space.seed == *k)
                {
                    held.push(json!({"at":at,"c":c.clone()}));
                }
            }
            return json!({"left":left,"held":held});
        }
        "spaces" => {
            let mut names = Map::default();
            let mut filed = Map::default();
            for (k, v) in incoming.members() {
                let Some(v) = v.str().filter(|v| !v.is_empty()) else { continue };
                if let Some(id) = k.strip_prefix("g:") {
                    names.set(id, v);
                }
                if let Some(id) = k.strip_prefix("in:") {
                    filed.set(id, v);
                }
            }
            let mut ids = names.0.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
            sorted(&mut ids);
            let order = list(incoming, "order").iter().filter_map(Json::str).filter(|id| names.get(id).is_some());
            let groups = distinct(order.chain(ids.iter().map(String::as_str)))
                .into_iter()
                .map(|id| json!({"id":id.as_str(),"name":names.get(&id).cloned()}))
                .collect::<Vec<_>>();
            return json!({"groups":groups,"filed":filed});
        }
        "names" => {
            let names: HashSet<_> = here.list().unwrap_or_default().iter().filter_map(Json::str).collect();
            for (k, v) in incoming.members() {
                let on = v.bool() == Some(true);
                if names.contains(k.as_str()) != on {
                    out.set(k, on);
                }
            }
        }
        _ => {}
    }
    out.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_writes_match_only_registered_prefixes() {
        assert!(part_watched("chat_name", vec!["chat_", "rooms_"]));
        assert!(!part_watched("other_chat_name", vec!["chat_", "rooms_"]));
        assert_eq!(part_missing(vec![]), "\0");
        assert_eq!(part_missing(vec!["chat_"]), "");
        assert!(!part_needs_read(""));
    }
    use crate::account::testing::{int, list, text};

    #[test]
    fn workspace_effects_and_topic_readiness_match_the_old_host() {
        let rows = Json::read(include_str!("../../vectors/account_adapter_v1.json")).unwrap();
        for row in list(rows.get("workspaces").unwrap()) {
            let [part, on, called] = list(row) else { panic!() };
            let mut local = Map::default();
            let (part, on) = (text(part), on.bool().unwrap());
            local.set(&format!("discord_{part}"), if on { "" } else { "ws" });
            let step = apply(part, &local.into(), &json!({"discord:ws":on})).pop().unwrap();
            assert_eq!(step.on, on);
            assert_eq!(step.active, called.bool().unwrap());
            assert!(!part_workspace_needed(&step.value.clone(), step));
        }
        for row in list(rows.get("topics").unwrap()) {
            let [owner, readable, ready] = list(row) else { panic!() };
            assert_eq!(part_topics_ready(owner.str(), readable.bool().unwrap()), ready.bool().unwrap());
        }
    }

    #[test]
    fn captured_dart_install() {
        let fixture = Json::read(include_str!("../../vectors/account_install_v1.json")).unwrap();
        for (at, row) in list(fixture.get("parts").unwrap()).iter().enumerate() {
            let v = list(row);
            let part = text(&v[0]);
            let mut here = v[1].clone().into_map();
            if part == "topics" {
                let parse =
                    |choices: &Json| Json::read(text(&choices.members().iter().find(|(k, _)| k.starts_with("local_topics_v1_")).unwrap().1)).unwrap();
                assert_eq!(lines(part, &parse(&v[1])).to_string(), text(&v[3]));
                assert_eq!(lines(part, &parse(&v[5])).to_string(), text(&v[6]));
                let taken = take(part, &v[4], &Json::Null);
                assert_eq!(taken.get("suggest").unwrap().get("one"), Some(&Json::Bool(false)));
                assert_eq!(taken.get("refs").unwrap().get("one").unwrap().list(), Some([].as_slice()));
                continue;
            }
            let before = read(part, &v[1]);
            assert_eq!(before.damaged, v[2].bool().unwrap(), "{part} {at}");
            assert_eq!(before.lines, text(&v[3]), "{part} {at}");
            for step in apply(part, &v[1], &v[4]) {
                here.set(&step.key, step.value);
            }
            let here = Json::from(here);
            assert_eq!(here, v[5], "{part} {at}");
            assert_eq!(read(part, &here).lines, text(&v[6]), "{part} {at}");
        }
        use crate::account::install::*;
        for row in list(fixture.get("left").unwrap()) {
            let v = list(row);
            let before = standings_load(r#"{"a":10,"b":-15,"c":"oops"}"#, vec![], 0);
            let next = standings_left(&before.kept, "a", Some(int(&v[0])), 0, v[1].bool().unwrap(), 0);
            assert_eq!(next.said, v[2].to_string());
            assert_eq!(standings_since(&next.kept, "b", int(&v[0])), v[3].bool().unwrap());
            if next.write {
                assert_eq!(next.kept, text(&v[4]));
            } else {
                assert_eq!(text(&v[4]), r#"{"a":10,"b":-15,"c":"oops"}"#);
            }
        }
        for row in list(fixture.get("account").unwrap()) {
            let v = list(row);
            let it = account_install(text(&v[0]), "yes", text(&v[1]), false);
            assert_eq!(it.signed_in, v[2].bool().unwrap());
            assert_eq!(it.automatic, v[3].bool().unwrap());
            assert_eq!(it.joined, int(&v[4]));
            assert_eq!(recovery_why(it.signed_in, false, false, false, None).as_deref(), v[5].str());
        }
    }

    #[test]
    fn only_blocked_names_are_requested_from_the_inbox() {
        let keys = ["inbox_links", "inbox_teams_blocked_names", "inbox_A_blocked_names", "inbox_empty_token"].map(String::from);
        assert_eq!(part_keys("blocked_names", keys.into()), ["inbox_teams_blocked_names"]);
    }

    #[test]
    fn shared_order_ignores_missing_and_untrusted_names() {
        let incoming = Json::read(r#"{"order":["g","missing","a","a"],"g:b":"B","g:g":"G","g:a":"A","g:x":"","in:s":"a","in:t":7}"#).unwrap();
        let result = take("spaces", &incoming, &Json::Null);
        assert_eq!(lines("spaces", &result).to_string(), r#"{"order":["g","a","b"],"g:g":"G","g:a":"A","g:b":"B","in:s":"a"}"#);
        let local = Json::read(r#"{"listed":false,"chosen":false,"raw":"","presence":"online","modes":["online","away"]}"#).unwrap();
        assert_eq!(lines("audience", &local).to_string(), "{}");
        assert_eq!(take("audience", &json!({"presence":"bad","listed":false}), &local).to_string(), r#"{"listed":false}"#);
    }
    #[test]
    fn shared_message_must_match_its_name() {
        let r = json!(["discord", "scope", "room", "m", 10, "v1"]);
        let id = reference(&r).unwrap();
        let mut incoming = Map::default();
        incoming.set(&format!("r:good{BETWEEN}{}", &id[..24]), r.clone());
        incoming.set(&format!("r:wrong{BETWEEN}badid"), r.clone());
        incoming.set(&format!("r:gone{BETWEEN}{}", &id[..24]), Json::Null);
        let changes = take("topics", &incoming.into(), &Json::Null);
        assert_eq!(changes.get("refs"), Some(&json!({"good":vec![r]})));
        assert!(part_gone(vec![format!("gone{BETWEEN}{}", &id[..24])], "gone", &id));
        assert!(reference(&json!(["call", "", "", "", 5, ""])).is_none());
        assert!(reference(&json!(["text", "", "", "", 5, ""])).is_none());
    }
}
