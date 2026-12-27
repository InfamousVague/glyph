//! A Discord server as channels to choose from, then as a circle and a report of what had no place.
mod archive;
mod engine;
pub(crate) mod helper;
pub use engine::{CALLS, CloneTask, Copies};
mod plan;
mod roles;

use crate::circles::SpaceKind;
use crate::json::Json;
use crate::text::units;
use std::cmp::Ordering;
use std::collections::HashMap;

fn list<'a>(row: &'a Json, key: &str) -> &'a [Json] {
    row.get(key).and_then(Json::list).unwrap_or_default()
}

fn text(row: &Json, key: &str) -> String {
    match row.get(key) {
        None | Some(Json::Null) => String::new(),
        Some(value) => value.text().map_or_else(|| value.to_string(), Into::into),
    }
}

fn number(row: &Json, key: &str) -> i64 {
    row.get(key).and_then(|v| v.whole().or_else(|| units::trim(v.str()?).parse().ok())).unwrap_or(0)
}

#[derive(Clone)]
struct Channel<'a> {
    id: &'a str,
    row: &'a Json,
    parent: String,
    position: i64,
}

impl Channel<'_> {
    fn place(&self, other: &Self) -> Ordering {
        self.position
            .cmp(&other.position)
            .then_with(|| units::length(self.id).cmp(&units::length(other.id)))
            .then_with(|| units::order(self.id, other.id))
    }

    fn kind(&self) -> Option<SpaceKind> {
        match self.row.get_str("type")? {
            "text" | "announce" | "forum" | "media" => Some(SpaceKind::Text),
            "voice" | "stage" => Some(SpaceKind::Voice),
            _ => None,
        }
    }

    fn picked(&self) -> bool {
        self.row.get("visible") != Some(&Json::Bool(false)) && self.row.get("private") != Some(&Json::Bool(true))
    }
}

#[derive(Default)]
struct Layout<'a> {
    categories: Vec<Channel<'a>>,
    spaces: Vec<Channel<'a>>,
    threads: HashMap<String, Vec<Channel<'a>>>,
    other: Vec<String>,
}

impl<'a> Layout<'a> {
    fn read(server: &'a Json) -> Self {
        let mut layout = Self::default();
        let mut spaces = vec![];
        for row in list(server, "channels") {
            let Some(id) = row.get_str("id") else { continue };
            let channel = Channel { id, row, parent: text(row, "parent"), position: number(row, "position") };
            match row.get_str("type") {
                Some("category") => layout.categories.push(channel),
                Some("thread") => layout.threads.entry(channel.parent.clone()).or_default().push(channel),
                _ if channel.kind().is_some() => spaces.push(channel),
                _ => layout.other.push(text(row, "name")),
            }
        }
        layout.categories.sort_by(Channel::place);
        for threads in layout.threads.values_mut() {
            threads.sort_by(Channel::place);
        }
        // Channels without a known parent come first. In each group text comes before voice.
        let mut groups: HashMap<_, Vec<_>> = layout.categories.iter().map(|c| (c.id, vec![])).collect();
        spaces.sort_by(|a, b| {
            let voice = |c: &Channel<'_>| c.kind() == Some(SpaceKind::Voice);
            voice(a).cmp(&voice(b)).then_with(|| a.place(b))
        });
        for space in spaces {
            if let Some(group) = groups.get_mut(space.parent.as_str()) {
                group.push(space);
            } else {
                layout.spaces.push(space);
            }
        }
        for category in &layout.categories {
            layout.spaces.extend_from_slice(&groups[category.id]);
        }
        layout
    }

    fn preview(&self, server: &Json) -> Json {
        let mut report = plan::Report::default();
        let roles = roles::Roles::read(server, &mut report);
        let spaces = self
            .spaces
            .iter()
            .map(|c| {
                let threads = self
                    .threads_of(c.id)
                    .iter()
                    .map(|t| {
                        crate::json!({
                            "id": t.id, "archived": t.row.get("archived") == Some(&Json::Bool(true)),
                        })
                    })
                    .collect::<Vec<_>>();
                crate::json!({
                    "id": c.id, "name": text(c.row, "name"),
                    "voice": c.kind() == Some(SpaceKind::Voice), "picked": c.picked(),
                    "visible": c.row.get("visible") != Some(&Json::Bool(false)),
                    "private": c.row.get("private") == Some(&Json::Bool(true)), "threads": threads,
                })
            })
            .collect::<Vec<_>>();
        crate::json!({"name": text(server, "name"), "roles": roles.all.len() as i64, "channels": spaces})
    }

    fn threads_of(&self, id: &str) -> &[Channel<'a>] {
        self.threads.get(id).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    #[test]
    fn picker_order_and_defaults() {
        let cases = Json::read(include_str!("../../vectors/clone_layout_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let layout = Layout::read(case.get("layout").unwrap());
            let mut threads = vec![];
            for c in &layout.spaces {
                for t in layout.threads_of(c.id) {
                    threads.push(json!([c.id, t.id, t.row.get("archived") == Some(&Json::Bool(true))]));
                }
            }
            let order = layout.spaces.iter().map(|c| c.id).collect::<Vec<_>>();
            let chosen = layout.spaces.iter().filter(|c| c.picked()).map(|c| c.id).collect::<Vec<_>>();
            assert_eq!(Json::from(order), *case.get("order").unwrap());
            assert_eq!(Json::from(chosen), *case.get("chosen").unwrap());
            assert_eq!(Json::from(threads), *case.get("threads").unwrap());
            assert_eq!(Json::from(layout.other), *case.get("other").unwrap());
        }
    }
}
