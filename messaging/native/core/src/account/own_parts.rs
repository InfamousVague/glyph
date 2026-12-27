//! Those parts of the records that the core keeps itself: the rail, the conversations' marks, whether vouches are shown,
//! friends and circles.
use super::parts::RECORDS;
use super::record::Part;
use crate::chats::{ChatSaid, chats_take_marks};
use crate::circles::{CircleLeftAt, CircleStands, circles_stand};
use crate::friends::friends_catch_up_again;
use crate::json;
use crate::json::{Json, Map};
use crate::people;
use crate::rail::rail_heard;
use crate::running::Core;

const PREFERENCES: [&str; 3] = ["rail", "vouches", "chats"];
const CONNECTIONS: [&str; 2] = ["friends", "circles"];

fn of(slot: u8) -> &'static [&'static str] {
    match RECORDS.get(usize::from(slot)) {
        Some(&"preferences") => &PREFERENCES,
        Some(&"connections") => &CONNECTIONS,
        _ => &[],
    }
}
pub fn is_own(slot: u8, id: &str) -> bool {
    of(slot).contains(&id)
}

/// Those of a record as they are now.
pub fn parts(core: &Core, slot: u8) -> Vec<Part> {
    of(slot)
        .iter()
        .filter_map(|id| Some(Part { id: (*id).into(), ready: true, damaged: false, covers: covers(id), lines: lines(core, id)? }))
        .collect()
}
fn covers(id: &str) -> Vec<String> {
    if id == "vouches" { vec!["shown".into()] } else { vec![] }
}

/// A part's lines; none before it can be read.
fn lines(core: &Core, id: &str) -> Option<Map> {
    Some(match id {
        "rail" => Map(core.rail.shared()?.into_iter().map(|(at, order)| ("order".into(), json!({"at": at, "order": order}))).collect()),
        "vouches" => Map(vec![("shown".into(), (!core.people.hides_vouches()?).into())]),
        "chats" => Map(core.chats.marks_said()?.into_iter().map(|(name, at)| (name, json!({"at": at.abs(), "on": at > 0}))).collect()),
        "friends" => core.people.standings()?,
        _ => core.circles.standings()?,
    })
}

/// Takes the account's lines of a part, all of them.
pub fn put(core: &mut Core, id: &str, lines: &Map) {
    let int = |line: &Json, name: &str| line.get(name).and_then(Json::int);
    let gone: Vec<_> = lines.0.iter().filter_map(|(id, line)| Some((id.clone(), int(line, "gone")?))).collect();
    let here = lines.0.iter().filter_map(|(id, line)| Some((id, line, int(line, "at").filter(|_| int(line, "gone").is_none())?)));
    match id {
        "rail" => {
            if let Some((_, line, at)) = here.into_iter().find(|(id, ..)| *id == "order")
                && let Some(order) = line.get_str("order")
            {
                rail_heard(core, at, order, false);
            }
        }
        "vouches" => {
            let shown = lines.get("shown").and_then(Json::bool);
            if shown.is_some() && shown == core.people.hides_vouches() {
                people::vouches_hide(core, shown == Some(false));
            }
        }
        "chats" => {
            let on = |line: &Json| line.get("on").and_then(Json::bool);
            let said = here
                .filter(|(.., at)| *at > 0)
                .filter_map(|(name, line, at)| Some(ChatSaid { name: name.clone(), at: if on(line)? { at } else { -at } }));
            let said = said.collect();
            chats_take_marks(core, said);
        }
        "friends" => {
            let held = here.filter_map(|(id, line, at)| people::stood(id, line, at)).collect();
            if people::join(core, held, gone.into()) > 0 {
                friends_catch_up_again(core);
            }
        }
        _ => {
            let link = |id: &str, line: &Json| Some(format!("c.{}", line.get_str("l").filter(|link| link.split('.').next() == Some(id))?));
            let held: Vec<_> = here.filter_map(|(id, line, at)| Some((link(id, line)?, int(line, "mine") == Some(1), at))).collect();
            let left = gone.iter().map(|(seed, at)| CircleLeftAt { seed, at: *at }).collect();
            circles_stand(core, left, held.iter().map(|(link, mine, at)| CircleStands { link, mine: *mine, at: *at }).collect());
        }
    }
}
