//! A workspace's channels as the person arranged them. Nothing of it is told to the service, whose own order is where it
//! starts: only what the person changed is kept, so a channel or a category that is new there comes in where the service
//! has it.
//!
//! The group with no name (`""`) is of the channels in no category: the first ones on Discord, and all of Slack's until
//! the person makes a section.
use crate::json;
use crate::json::{Json, Map};
use crate::text::{fold, units};
use crate::{calls, wire};
use std::collections::{HashMap, HashSet};

wire! {
    /// A channel where the service has it.
    pub struct PlacedChannel {
        pub id: String,
        pub group: String,
        pub group_name: String,
        pub group_position: i64,
        /// Among those of its group, with voice channels numbered apart from the rest.
        pub position: i64,
        pub name: String,
        pub voice: bool,
    }

    /// A group as it is drawn.
    pub struct ChannelGroup {
        pub id: String,
        pub name: String,
        /// Made by the person.
        pub own: bool,
        /// Its channels in order.
        pub channels: Vec<String>,
    }
}

const LAYOUT_PREFIX: &str = "workspace_layout:";

calls! {
    now {
        pub fn channel_layout_key(workspace: &str) -> String { format!("{LAYOUT_PREFIX}{workspace}") }
        pub fn channel_layout_workspace(key: &str) -> Option<String> { key.strip_prefix(LAYOUT_PREFIX).map(str::to_owned) }
        /// As written in the user's synced layout since 0.16.6.
        pub fn channel_group_id(micros: i64) -> String { format!("own:{}", crate::rail::base36(micros)) }
        /// Channels in their groups, by what is kept of what the person changed.
        pub fn channel_groups(kept: &str, channels: Vec<PlacedChannel>) -> Vec<ChannelGroup> {
            Layout::read(kept).arrange(&channels)
        }
        /// What is to be kept once a channel was put into a group as drawn now, before another one or at its end.
        pub fn channel_moved(kept: &str, drawn: Vec<ChannelGroup>, channel: &str, group: &str, before: Option<&str>) -> String {
            changed(kept, |it| it.move_channel(&drawn, channel, group, before))
        }
        /// The same once a group was put at a place among those drawn now.
        pub fn channel_group_moved(kept: &str, drawn: Vec<ChannelGroup>, group: &str, to: u32) -> String {
            changed(kept, |it| it.move_group(&drawn, group, to as usize))
        }
        /// The same once a row was moved in the list as one column, with each group's heading over its channels.
        pub fn channel_row_moved(kept: &str, drawn: Vec<ChannelGroup>, from: u32, to: u32) -> String {
            changed(kept, |it| it.move_row(&drawn, from as usize, to as usize))
        }
        /// The same once the person made a group, the last of all.
        pub fn channel_group_made(kept: &str, drawn: Vec<ChannelGroup>, id: &str, name: &str) -> String {
            changed(kept, |it| it.add_group(&drawn, id, name))
        }
        pub fn channel_group_named(kept: &str, group: &str, name: &str) -> String {
            changed(kept, |it| it.rename_group(group, name))
        }
        /// The same once the person took a group of theirs away.
        pub fn channel_group_dropped(kept: &str, group: &str) -> String {
            changed(kept, |it| it.remove_group(group))
        }
    }
}

fn changed(kept: &str, change: impl FnOnce(&mut Layout)) -> String {
    let mut it = Layout::read(kept);
    change(&mut it);
    it.text()
}

/// What the person changed of one workspace's list.
#[derive(Default, PartialEq)]
struct Layout {
    /// The groups in the order they were left in.
    groups: Vec<String>,
    /// The group of each channel that was moved.
    placed: Pairs<String>,
    /// The channels of each group in the order they were left in.
    order: Pairs<Vec<String>>,
    /// The groups the person made, with their names.
    own: Pairs<String>,
}

/// What stands under each name, in the order it was first put there.
type Pairs<T> = Vec<(String, T)>;

fn of<'a, T>(all: &'a Pairs<T>, name: &str) -> Option<&'a T> {
    all.iter().find(|it| it.0 == name).map(|it| &it.1)
}
fn put<T>(all: &mut Pairs<T>, name: &str, one: T) {
    match all.iter_mut().find(|it| it.0 == name) {
        Some(had) => had.1 = one,
        None => all.push((name.into(), one)),
    }
}

impl Layout {
    /// An empty one for what makes no sense.
    fn read(text: &str) -> Self {
        let json = Json::read(text).unwrap_or(Json::Null);
        let texts = |it: Option<&Json>| it.and_then(Json::list).unwrap_or_default().iter().filter_map(|it| Some(it.text()?.into())).collect();
        let pairs = |key: &str| json.get(key).and_then(Json::map).map(|it| it.0.as_slice()).unwrap_or_default();
        let names = |key| pairs(key).iter().filter_map(|(id, one)| Some((id.clone(), one.text()?.into()))).collect();
        Self {
            groups: texts(json.get("groups")),
            placed: names("placed"),
            order: pairs("order").iter().map(|(id, all)| (id.clone(), texts(Some(all)))).collect(),
            own: names("own"),
        }
    }

    /// Empty where nothing was changed.
    fn text(&self) -> String {
        if *self == Self::default() {
            return String::new();
        }
        let names = |all: &Pairs<String>| Map(all.iter().map(|(id, one)| (id.clone(), one.clone().into())).collect());
        let order = Map(self.order.iter().map(|(id, all)| (id.clone(), all.clone().into())).collect());
        json!({"groups": self.groups.clone(), "placed": names(&self.placed), "order": order, "own": names(&self.own)}).to_string()
    }

    /// Channels in their groups: those the person placed first and as they were left, then the rest as the service has
    /// them. A group of the person's is there with nothing in it too, so that something can be put in it.
    fn arrange(&self, channels: &[PlacedChannel]) -> Vec<ChannelGroup> {
        let mut service: Pairs<(i64, &str)> = Vec::new();
        for it in channels {
            if of(&service, &it.group).is_none() {
                let position = if it.group.is_empty() { i64::MIN } else { it.group_position };
                service.push((it.group.clone(), (position, &it.group_name)));
            }
        }
        service.sort_by(|a, b| a.1.0.cmp(&b.1.0).then_with(|| units::order(&a.0, &b.0)));
        let exists = |group: &str| group.is_empty() || of(&service, group).is_some() || of(&self.own, group).is_some();
        let moved: HashMap<_, _> = self.placed.iter().map(|it| (it.0.as_str(), it.1.as_str())).collect();
        let mut members: HashMap<&str, Vec<&PlacedChannel>> = HashMap::new();
        for it in channels {
            let group = moved.get(it.id.as_str()).copied().filter(|group| exists(group)).unwrap_or(&it.group);
            members.entry(group).or_default().push(it);
        }

        let placed = self.groups.iter().map(String::as_str).filter(|group| exists(group));
        let named = service.iter().map(|it| it.0.as_str()).chain(self.own.iter().map(|it| it.0.as_str()));
        // Those in no group stand before every group the person has not placed.
        let ids: Vec<_> = placed.chain([""]).chain(named).collect();
        let mut seen = HashSet::new();
        let mut drawn = Vec::new();
        for id in ids.into_iter().filter(|id| seen.insert(*id)) {
            let own = of(&self.own, id);
            let mut channels = members.remove(id).unwrap_or_default();
            if channels.is_empty() && own.is_none() {
                continue;
            }
            let left = of(&self.order, id).map(Vec::as_slice).unwrap_or_default();
            let left: HashMap<_, _> = left.iter().enumerate().map(|(at, id)| (id.as_str(), at)).collect();
            channels.sort_by_cached_key(|it| {
                let group = of(&service, &it.group).map(|it| it.0);
                let name: Vec<u16> = fold(&it.name).collect::<String>().encode_utf16().collect();
                (left.get(it.id.as_str()).copied().unwrap_or(usize::MAX), group, it.voice, it.position, name, it.id.clone())
            });
            let name = own.map(String::as_str).or_else(|| Some(of(&service, id)?.1)).unwrap_or_default();
            let channels = channels.into_iter().map(|it| it.id.clone()).collect();
            drawn.push(ChannelGroup { id: id.into(), name: name.into(), own: own.is_some(), channels });
        }
        drawn
    }

    /// Puts a channel into a group as drawn now, before another one or at its end.
    fn move_channel(&mut self, drawn: &[ChannelGroup], channel: &str, group: &str, before: Option<&str>) {
        self.keep_groups(drawn);
        for it in drawn {
            put(&mut self.order, &it.id, it.channels.iter().filter(|it| *it != channel).cloned().collect());
        }
        let mut order = of(&self.order, group).cloned().unwrap_or_default();
        let at = before.and_then(|before| order.iter().position(|it| it == before)).unwrap_or(order.len());
        order.insert(at, channel.into());
        put(&mut self.order, group, order);
        put(&mut self.placed, channel, group.into());
    }

    /// Puts a group at a place among those drawn now.
    fn move_group(&mut self, drawn: &[ChannelGroup], group: &str, to: usize) {
        self.keep_groups(drawn);
        self.groups.retain(|it| it != group);
        self.groups.insert(to.min(self.groups.len()), group.into());
    }

    /// A move in the list as one column: each group's heading, and its channels under it. The row at `from` is put where
    /// `to` is once it is taken out. A heading takes its channels along, and a channel goes into the group whose heading
    /// is above it.
    fn move_row(&mut self, drawn: &[ChannelGroup], from: usize, to: usize) {
        let mut rows: Vec<(&str, Option<&str>)> = Vec::new();
        for group in drawn {
            rows.push((&group.id, None));
            rows.extend(group.channels.iter().map(|it| (group.id.as_str(), Some(it.as_str()))));
        }
        if from == to || from.max(to) >= rows.len() {
            return;
        }
        let moved = rows.remove(from);
        rows.insert(to, moved);
        if let Some(channel) = moved.1 {
            let above = rows[..to].iter().rev().find(|it| it.1.is_none()).map_or(drawn[0].id.as_str(), |it| it.0);
            let next = rows.get(to + 1).and_then(|it| it.1);
            self.move_channel(drawn, channel, above, next);
        } else {
            let place = rows[..to].iter().filter(|it| it.1.is_none()).count();
            self.move_group(drawn, moved.0, place);
        }
    }

    /// Makes a group of the person's, the last of all.
    fn add_group(&mut self, drawn: &[ChannelGroup], id: &str, name: &str) {
        put(&mut self.own, id, name.into());
        self.keep_groups(drawn);
        self.groups.push(id.into());
    }

    fn rename_group(&mut self, group: &str, name: &str) {
        if of(&self.own, group).is_some() {
            put(&mut self.own, group, name.into());
        }
    }

    /// Takes away a group the person made. Its channels go back to where the service has them.
    fn remove_group(&mut self, group: &str) {
        if of(&self.own, group).is_some() {
            self.own.retain(|it| it.0 != group);
            self.groups.retain(|it| it != group);
            self.order.retain(|it| it.0 != group);
            self.placed.retain(|it| it.1 != group);
        }
    }

    /// The groups are kept in the order they are drawn in, all of them, so that moving one leaves the rest where they are.
    fn keep_groups(&mut self, drawn: &[ChannelGroup]) {
        let mut now: Vec<_> = drawn.iter().map(|it| it.id.clone()).collect();
        for group in std::mem::take(&mut self.groups) {
            if !now.contains(&group) {
                now.push(group);
            }
        }
        self.groups = now;
    }
}
