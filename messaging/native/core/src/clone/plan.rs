//! The first circle page and the channel, topic and report that go with each space.
use super::roles::Roles;
use super::{Layout, list, text};
use crate::circles::record::{LONGEST, MOST_GROUPINGS};
use crate::circles::{Record, Role, Space, SpaceKind};
use crate::crypto::random;
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::text::units;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Leave room in the signed page for the plugin choices, signatures and message around it.
const ROOM: usize = LONGEST - 6_000;

#[derive(Default)]
pub(super) struct Report {
    pub unmatched: Vec<(u32, Vec<String>)>,
    pub hidden_brought: Vec<String>,
    pub hidden_left: Vec<String>,
    pub roles_over: Vec<String>,
    pub roles_managed: Vec<String>,
    pub member_overwrites: i64,
    pub kindless: Vec<String>,
    pub not_picked: Vec<String>,
    pub spaces_over: Vec<String>,
    pub threads_brought: i64,
    pub threads_left: i64,
}

impl Report {
    /// The report follows the first role that mentions each permission.
    pub fn unmatched(&mut self, place: u32, name: &str) {
        if let Some((_, names)) = self.unmatched.iter_mut().find(|(bit, _)| *bit == place) {
            names.push(name.into());
        } else {
            self.unmatched.push((place, vec![name.into()]));
        }
    }
}

pub(super) struct Plan {
    pub name: String,
    pub spaces: Vec<Space>,
    pub groupings: Vec<String>,
    pub extra: Map,
    pub topics: Map,
    pub space_of: Map,
    pub report: Report,
}

fn cap(name: &str) -> String {
    units::trim(&units::start(units::trim(name), 100)).to_owned()
}

impl Plan {
    pub fn words(&self) -> Json {
        let r = &self.report;
        let unmatched = Map(r.unmatched.iter().map(|(bit, names)| (bit.to_string(), names.clone().into())).collect());
        json!({
            "name": self.name.as_str(),
            "spaces": self.spaces.iter().map(Space::write).collect::<Vec<_>>(),
            "extra": self.extra.clone(),
            "topics": self.topics.clone(),
            "spaceOf": self.space_of.clone(),
            "report": json!({
                "unmatched": unmatched,
                "hiddenBrought": r.hidden_brought.clone(),
                "hiddenLeft": r.hidden_left.clone(),
                "rolesOver": r.roles_over.clone(),
                "rolesManaged": r.roles_managed.clone(),
                "memberOverwrites": r.member_overwrites,
                "kindless": r.kindless.clone(),
                "notPicked": r.not_picked.clone(),
                "spacesOver": r.spaces_over.clone(),
                "threadsBrought": r.threads_brought,
                "threadsLeft": r.threads_left,
            }),
        })
    }

    pub fn make(server: &Json, picked: Option<&[String]>, threads: bool) -> Self {
        let layout = Layout::read(server);
        let mut report = Report { kindless: layout.other.clone(), ..Report::default() };
        let roles = Roles::read(server, &mut report);
        let chosen: HashSet<&str> = match picked {
            Some(ids) => ids.iter().map(String::as_str).collect(),
            None => layout.spaces.iter().filter(|c| c.picked()).map(|c| c.id).collect(),
        };
        let category = layout.categories.iter().map(|c| (c.id, cap(&text(c.row, "name")))).collect::<HashMap<_, _>>();
        let used = layout.spaces.iter().filter(|c| chosen.contains(c.id)).filter_map(|c| category.get(c.parent.as_str())).collect::<HashSet<_>>();
        let parents = list(server, "channels")
            .iter()
            .filter(|c| c.get_str("id").is_some() && c.get_str("type") != Some("thread"))
            .map(|c| text(c, "parent"))
            .collect::<HashSet<_>>();
        let mut groups = vec![];
        let mut seen = HashSet::new();
        for c in &layout.categories {
            let name = cap(&text(c.row, "name"));
            if (used.contains(&name) || !parents.contains(c.id)) && !name.is_empty() && seen.insert(name.clone()) {
                groups.push(name);
            }
        }
        let name = text(server, "name");
        let mut extra = json!({"ro": roles.all.iter().map(Role::write).collect::<Vec<_>>(), "re": roles.everyone.list()}).into_map();
        extra.set("gp", groups.iter().take(MOST_GROUPINGS).cloned().collect::<Vec<_>>());
        let mut size = Record::first_page_bytes(&name, extra.clone(), vec![]);
        let mut spaces = vec![];
        let mut space_of = Map::default();
        let mut topics = Map::default();
        let mut overrides = BTreeMap::new();
        for c in &layout.spaces {
            let raw = text(c.row, "name");
            let private = c.row.get("private") == Some(&Json::Bool(true));
            if !chosen.contains(c.id) {
                if private {
                    report.hidden_left.push(raw.clone());
                }
                report.not_picked.push(raw);
                continue;
            }
            if private {
                report.hidden_brought.push(raw.clone());
            }
            let kind = c.kind().unwrap();
            let label = if kind == SpaceKind::Voice { "Chat and voice" } else { "Texting" };
            let title = if units::trim(&raw).is_empty() { label.to_owned() } else { cap(&raw) };
            let seed = hex(&random::<32>());
            let mut space = Space::new(&seed, &title, kind, spaces.len() as i64);
            space.grouping = category.get(c.parent.as_str()).cloned();
            let per = roles.exceptions(c.row, kind, &mut report);
            for t in layout.threads_of(c.id) {
                if !threads || t.row.get("archived") == Some(&Json::Bool(true)) {
                    report.threads_left += 1;
                } else {
                    report.threads_brought += 1;
                }
            }

            // Count each row once. Only a prefix fits, but every picked channel counts in the report.
            size += space.write().to_string().len() + usize::from(!spaces.is_empty());
            if !per.0.is_empty() {
                size += Json::from(seed.as_str()).to_string().len() + 1 + Json::from(per.clone()).to_string().len();
                size += if overrides.is_empty() { r#","po":{}"#.len() } else { 1 };
            }
            if size > ROOM {
                report.spaces_over.push(title);
                space_of.remove(c.id);
                continue;
            }
            if !per.0.is_empty() {
                overrides.insert(seed.clone(), Json::from(per));
            }
            let topic = text(c.row, "topic");
            if !units::trim(&topic).is_empty() {
                topics.0.push((seed.clone(), units::trim(&topic).into()));
            }
            space_of.set(c.id, seed);
            spaces.push(space);
        }
        if !overrides.is_empty() {
            let kept = extra.remove("gp").unwrap();
            extra.set("po", Map(overrides.into_iter().collect()));
            extra.set("gp", kept);
        }
        Self { name, spaces, groupings: groups, extra, topics, space_of, report }
    }
}

#[cfg(test)]
mod tests;
