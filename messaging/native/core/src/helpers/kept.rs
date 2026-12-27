//! What a helper keeps on this device and the app reads: its session, which it seals with the key it is given, and its log.
use super::*;
use crate::crypto::unseal;
use crate::linked::said;
use crate::sign_ins::kept::SignIn;
use std::collections::BTreeMap;

/// What a sealed file begins with. The nonce comes next, and then what was sealed, bound to this and the file's name.
pub(super) const MARK: &str = "uplink-sealed-1\n";
/// The longest a line of a log is kept.
const LINE: usize = 300;

/// The words of a file. One from before files were sealed is read as it is. None without the right key.
pub(super) fn open(file: &[u8], name: &str, key: Option<&[u8]>) -> Option<Zeroizing<String>> {
    let clear = match file.strip_prefix(MARK.as_bytes()) {
        Some(sealed) => unseal(key?, format!("{MARK}{name}").as_bytes(), sealed)?,
        None => file.to_vec(),
    };
    String::from_utf8(clear).ok().map(Zeroizing::new)
}

/// The sign-in a helper holds, whole, for the person's other devices. `name` is that of the file: `sessions.json` where it
/// has one for each workspace, or else `session.json`. None where nobody is signed in, and for a session made with a code,
/// which is this device's alone.
pub fn sign_in(service: LinkedService, file: &[u8], name: &str, key: Option<&[u8]>) -> Option<SignIn> {
    let read = Json::read(&open(file, name, key)?)?;
    let (needed, taken) = service.cookies();
    let one = |it: &Json| {
        let words = |key: &str| it.get(key).and_then(Json::str).unwrap_or_default().to_owned();
        let all = it.get("cookies").map(Json::members).unwrap_or_default();
        let mut cookies: BTreeMap<_, _> = all.iter().map(|(name, it)| (name.clone(), said(it))).collect();
        // It may keep more of the site's than it needs.
        cookies.retain(|name, it| !it.is_empty() && (needed.contains(&name.as_str()) || taken.contains(&name.as_str())));
        let token = words("token");
        if !token.is_empty() {
            cookies.insert("token".into(), token);
        }
        let is_whole = !flag(it.get("own")) && needed.iter().all(|name| cookies.contains_key(*name));
        is_whole.then(|| SignIn { cookies, agent: words("agent"), site: words("platform"), ..SignIn::default() })
    };
    let mut all = read.list().unwrap_or(std::slice::from_ref(&read)).iter().filter_map(one);
    let first = all.next()?;
    Some(SignIn { others: all.collect(), ..first })
}

/// A line of a helper's log, cut short, where the app's own log keeps it: what it says of the requests, which it names by
/// their numbers and never with a message's words, and whatever it warns of. None for the rest.
pub fn log_line(service: LinkedService, line: &str) -> Option<String> {
    let short = |line: &str| units::cut(line, LINE).to_owned();
    let Some(Json::Map(m)) = Json::read(line) else { return (!units::trim(line).is_empty()).then(|| short(line)) };
    let (level, message) = (word(m.get("level")), word(m.get("message")));
    let (more, fields): (&[&str], &[&str]) = match service {
        LinkedService::Signal => (
            &["send", "sent", "send to group", "sent to group", "group not described", "send: not connected to Signal; trying anyway"],
            &["op", "req", "took", "sent_to", "failed", "error", "action", "component", "authed_ws", "unauthed_ws", "response_status", "retry_count"],
        ),
        LinkedService::WhatsApp => (
            &["temporarily banned", "another copy of this device connected", "message not decrypted"],
            &["op", "req", "took", "error", "component", "ban"],
        ),
        LinkedService::Matrix => (&[], &["op", "req", "took", "error", "component", "room_id", "event_id"]),
        _ => (&[], &["op", "req", "took", "error", "component"]),
    };
    // The steps of a send, with their times: they show which one a slow send waited on.
    let is_step = service == LinkedService::Signal && flag(m.get("trace"));
    let is_ours = ["asked", "answered"].contains(&message.as_str()) || more.contains(&message.as_str());
    if !is_step && !is_ours && !["warn", "error", "fatal"].contains(&level.as_str()) {
        return None;
    }
    let time = Some(word(m.get("time"))).filter(|it| is_step && !it.is_empty());
    let named = fields.iter().filter_map(|key| Some(format!("{key}={}", said(m.get(key).filter(|it| !it.is_null())?))));
    let parts: Vec<String> = time.into_iter().chain([level, message]).chain(named).collect();
    Some(short(&parts.join(" ")))
}
