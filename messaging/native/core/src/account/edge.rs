//! What is taken back from the copy a satellite has of the things kept for an account, where the relay's own is the word on
//! everything else: only what the person chose and when, never a sign-in.
use super::kept::{KeptNot, Thing, opened, read_first};
use super::profile::is_notes;
use crate::json;
use crate::json::{Json, Map};
use crate::sign_ins::switches::{Line, has_line};

/// What to ask the relay for the copy.
pub fn ask(thing: Thing, rid: i64) -> Json {
    json!({"dir": "edge-read", "index": thing.index(), "rid": rid})
}

/// The copy, opened with the `key` of the thing, and which it is; none where there is none.
pub fn copy(answer: &Json, thing: Thing, key: &[u8]) -> Result<Option<(String, Map)>, KeptNot> {
    let text = |name| answer.get(name).and_then(Json::str);
    let Some(rev) = text("rev") else { return Err(KeptNot::Unreadable) };
    if rev == "0" && answer.get("blob").is_none_or(Json::is_null) {
        return Ok(None);
    }
    let mut it = read_first(text("blob").and_then(|blob| opened(key, blob)))?;
    if thing == Thing::Blob {
        it.0.retain(|(name, _)| matches!(name.as_str(), "v" | "plugins" | "profile"));
    }
    let epoch = text("epoch").ok_or(KeptNot::Unreadable)?;
    Ok(Some((format!("{epoch}:{rev}"), it)))
}

/// The blob as it was just read, or none, with what the copy has newer of the profile and, where `plugins` are asked for, of
/// which are on. None where it has nothing newer. `changed` says when the person last changed a part of the profile.
pub fn recovered(home: Option<&Map>, edge: &Map, plugins: bool, changed: impl Fn(&str) -> i64) -> Result<Option<Map>, KeptNot> {
    if home.is_some_and(|home| home.get("v").and_then(Json::int) != Some(1)) {
        return Err(KeptNot::Newer);
    }
    // The blob has the sign-ins in it, or says that there are none.
    let mut next = Map(vec![("v".into(), Json::Int(1)), ("entries".into(), Map::default().into())]);
    home.into_iter().flat_map(|home| &home.0).for_each(|(name, one)| next.set(name, one.clone()));
    let mut any = false;
    if let Some(list) = edge.get("plugins").filter(|list| plugins && !list.is_null())
        && let Some(joined) = join(home.and_then(|home| home.get("plugins")), list)?
    {
        next.set("plugins", joined);
        any = true;
    }
    let mut profile = home.and_then(|home| home.get("profile")).and_then(Json::map).cloned().unwrap_or_default();
    for part in ["words", "callsign"] {
        let Some(there) = edge
            .get("profile")
            .and_then(|profile| profile.get(part))
            .filter(|there| part != "callsign" || there.get_str("key").is_some_and(is_notes))
        else {
            continue;
        };
        let at = |it: Option<&Json>| it?.get("t")?.int();
        if at(Some(there)).is_some_and(|there| there > at(profile.get(part)).unwrap_or(0) && there > changed(part)) {
            profile.set(part, there.clone());
            next.set("profile", profile.clone());
            any = true;
        }
    }
    Ok(any.then_some(next))
}

/// The list of plugins with the lines of `edge` that are newer; none where none is.
fn join(home: Option<&Json>, edge: &Json) -> Result<Option<Json>, KeptNot> {
    let first = |list: &Json| list.get("v").and_then(Json::int) == Some(1);
    if home.is_some_and(|home| !home.is_null() && !first(home)) {
        return Err(KeptNot::Newer);
    }
    let mut section = home.and_then(Json::map).cloned().unwrap_or_default();
    let mut list = section.get("list").and_then(Json::map).cloned().unwrap_or_default();
    let mut any = false;
    for (id, there) in edge.get("list").filter(|_| first(edge)).and_then(Json::map).into_iter().flat_map(|list| &list.0) {
        let Some(line) = Line::read(there).filter(|_| has_line(id)) else { continue };
        if list.get(id).and_then(Line::read).is_none_or(|had| line.wins(&had)) {
            list.set(id, there.clone());
            any = true;
        }
    }
    section.set("v", Json::Int(1));
    section.set("list", list);
    Ok(any.then(|| section.into()))
}
