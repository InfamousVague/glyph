//! Positions, groups, and hearing on an open floor. A place is held for the current call only.
use crate::json::Json;
use crate::text::{recap::tidy, units};
use crate::{calls, wire};

const WIDTH: f64 = 2400.0;
const HEIGHT: f64 = 1600.0;
const WALK: f64 = 300.0;
const EMPTY: f64 = 130.0;
const MAX_GROUPS: usize = 24;
pub(crate) const HUES: [&str; 8] = ["purple", "green", "blue", "amber", "rose", "cyan", "orange", "mint"];

wire! {
    pub struct FloorPoint {
        pub x: f64,
        pub y: f64,
    }
    pub struct FloorPlace {
        pub at: FloorPoint,
        pub facing: f64,
        pub walking: bool,
    }
    pub struct FloorGroup {
        pub id: String,
        pub name: String,
        pub at: FloorPoint,
        pub hue: String,
        pub changed: i64,
        pub gone: bool,
    }
    pub struct FloorRadius {
        pub id: String,
        pub radius: f64,
    }
    pub struct FloorGuest {
        pub id: String,
        pub at: FloorPoint,
    }
    pub struct FloorHearing {
        pub id: String,
        pub group: Option<String>,
        pub gain: f64,
    }
    pub struct FloorRoom {
        pub groups: Vec<FloorRadius>,
        pub guests: Vec<FloorHearing>,
    }
}

impl FloorPoint {
    pub(crate) fn center() -> Self {
        Self { x: WIDTH / 2.0, y: HEIGHT / 2.0 }
    }
    pub(crate) fn bounded(x: f64, y: f64) -> Self {
        Self { x: x.clamp(0.0, WIDTH), y: y.clamp(0.0, HEIGHT) }
    }
    fn distance(&self, other: &Self) -> f64 {
        let (x, y) = (self.x - other.x, self.y - other.y);
        (x * x + y * y).sqrt()
    }
    fn read(it: &Json) -> Option<Self> {
        let x = it.get("x")?.real().filter(|v| v.is_finite())?;
        let y = it.get("y")?.real().filter(|v| v.is_finite())?;
        Some(Self::bounded(x, y))
    }
}

impl FloorGroup {
    fn read(it: &Json) -> Option<Self> {
        let id = it.get_str("i")?;
        if id.is_empty() || units::length(id) > 32 {
            return None;
        }
        let hue = it.get_str("h").filter(|h| HUES.contains(h)).unwrap_or(HUES[0]);
        Some(Self {
            id: id.into(),
            name: units::cut(units::trim(it.get_str("n")?), 32).into(),
            at: FloorPoint::read(it)?,
            hue: hue.into(),
            changed: it.get("at")?.int()?,
            gone: it.get("gone").is_some_and(Json::is_one),
        })
    }

    fn newer(&self, old: &Self) -> bool {
        (self.changed, self.gone).cmp(&(old.changed, old.gone)).then_with(|| units::order(&self.name, &old.name)).is_gt()
    }
}

fn radius(people: usize) -> f64 {
    (EMPTY + 38.0 * (people as f64).sqrt()).min(420.0)
}

fn gain(distance: f64, together: bool, edge: bool) -> f64 {
    if together {
        return 1.0;
    }
    let weight = ((760.0 - distance) / (760.0 - 170.0)).clamp(0.0, 1.0);
    weight * weight * if edge { 0.3 } else { 1.0 }
}

/// Ties choose the first group by ID. Radii grow monotonically during a single settlement.
fn settle(mut groups: Vec<FloorGroup>, guests: Vec<FloorGuest>) -> FloorRoom {
    groups.retain(|it| !it.gone);
    groups.sort_by(|a, b| units::order(&a.id, &b.id));
    let mut sizes = vec![EMPTY; groups.len()];
    let mut members = vec![None; guests.len()];
    for _ in 0..6 {
        let mut counts = vec![0; groups.len()];
        for (member, guest) in members.iter_mut().zip(&guests) {
            let mut closest = f64::INFINITY;
            *member = None;
            for (i, group) in groups.iter().enumerate() {
                let d = guest.at.distance(&group.at);
                if d <= sizes[i] && d < closest {
                    *member = Some(i);
                    closest = d;
                }
            }
            if let Some(i) = *member {
                counts[i] += 1;
            }
        }
        let mut grew = false;
        for (size, n) in sizes.iter_mut().zip(counts) {
            let next = radius(n);
            if next > *size {
                *size = next;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    let mine = members.first().copied().flatten();
    let me = guests.first().map(|it| it.at.clone()).unwrap_or_else(FloorPoint::center);
    let guests = guests
        .into_iter()
        .zip(members)
        .map(|(person, member)| FloorHearing {
            id: person.id,
            group: member.map(|i| groups[i].id.clone()),
            gain: gain(me.distance(&person.at), mine.is_some() && member == mine, member != mine),
        })
        .collect();
    let groups = groups.into_iter().zip(sizes).map(|(it, radius)| FloorRadius { id: it.id, radius }).collect();
    FloorRoom { groups, guests }
}

fn step(at: FloorPoint, facing: f64, way: FloorPoint, target: Option<FloorPoint>, seconds: f64) -> FloorPlace {
    let reach = seconds.max(0.0) * WALK;
    let delta = if let Some(to) = target {
        let distance = at.distance(&to);
        if distance <= reach {
            return FloorPlace { at: to, facing, walking: false };
        }
        FloorPoint { x: (to.x - at.x) / distance, y: (to.y - at.y) / distance }
    } else {
        way
    };
    let facing = delta.y.atan2(delta.x);
    let at = FloorPoint::bounded(at.x + delta.x * reach, at.y + delta.y * reach);
    FloorPlace { at, facing, walking: true }
}

calls! {
    now {
        pub fn floor_can_add_group(count: u32) -> bool { (count as usize) < MAX_GROUPS }
        pub fn floor_people_order(people:Vec<String>, me:&str)->Vec<String>{
            let mut people=people;
            people.retain(|id|id!=me);
            people.push(me.to_owned());
            people
        }
        pub fn floor_radius(people: u32) -> f64 {radius(people as usize)}
        pub fn floor_gain(distance: f64, together: bool, edge: bool) -> f64 {gain(distance,together,edge)}
        /// The listener is first, followed by current call members.
        pub fn floor_room(groups: Vec<FloorGroup>, guests: Vec<FloorGuest>) -> FloorRoom {settle(groups,guests)}
        pub fn floor_walk(at: FloorPoint, facing: f64, way: FloorPoint, target: Option<FloorPoint>, seconds: f64) -> FloorPlace {
            step(at,facing,way,target,seconds)
        }
        pub fn floor_name(name: &str) -> String {units::cut(&tidy(name),32).into()}
        pub fn floor_group(raw: &str) -> Option<FloorGroup> {FloorGroup::read(&Json::read(raw)?)}
        pub fn floor_place(raw: &str) -> Option<FloorPlace> {
            let it=Json::read(raw)?;
            let facing=it.get("d").and_then(Json::real).filter(|v|v.is_finite()).unwrap_or(0.0).to_radians();
            Some(FloorPlace{at:FloorPoint::read(&it)?,facing,walking:it.get("w").is_some_and(Json::is_one)})
        }
        /// A simultaneous removal wins over a rename. A device that missed it can still learn it later.
        pub fn floor_groups(known: Vec<FloorGroup>, raw: &str, restoring: bool, now: i64) -> Option<Vec<FloorGroup>> {
            let input=Json::read(raw)?;
            let mut all=known;
            let mut changed=false;
            let limit=if restoring {usize::MAX} else {MAX_GROUPS*4};
            for group in input.list()?.iter().take(limit).filter_map(FloorGroup::read) {
                if restoring && group.gone && group.changed<now.saturating_sub(14*crate::time::DAY) {continue;}
                if let Some(old)=all.iter_mut().find(|it|it.id==group.id) {
                    if !restoring && !group.newer(old) {continue;}
                    *old=group;
                } else {
                    if !restoring && !group.gone && all.iter().filter(|it|!it.gone).count()>=MAX_GROUPS {continue;}
                    all.push(group);
                }
                changed=true;
            }
            changed.then_some(all)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_limit_and_local_presence_match_dart() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/scope_floor_dart.json")).unwrap();
        for row in cases["people"].as_array().unwrap() {
            let people = floor_people_order(serde_json::from_value(row[0].clone()).unwrap(), "self");
            assert_eq!(serde_json::json!(people), row[1]);
        }
        for row in cases["create"].as_array().unwrap() {
            assert_eq!(floor_can_add_group(row[0].as_u64().unwrap() as u32), row[1]);
        }
    }
    #[test]
    fn a_group_can_grow_to_take_in_another_person() {
        let group = FloorGroup { id: "a".into(), name: "A".into(), at: FloorPoint { x: 0.0, y: 0.0 }, hue: "mint".into(), changed: 1, gone: false };
        let guests =
            [0.0, 150.0, 650.0].into_iter().enumerate().map(|(i, x)| FloorGuest { id: i.to_string(), at: FloorPoint { x, y: 0.0 } }).collect();
        let room = settle(vec![group], guests);
        assert_eq!(room.groups[0].radius, radius(2));
        assert_eq!(room.guests[1].gain, 1.0);
        assert_eq!(room.guests[2].gain, gain(650.0, false, true));
    }

    #[test]
    fn arriving_stops_walking() {
        let there = FloorPoint { x: 10.0, y: 3.0 };
        let p = step(FloorPoint { x: 4.0, y: 4.0 }, 1.0, FloorPoint { x: 0.0, y: 0.0 }, Some(there.clone()), 1.0);
        assert_eq!(p.at, there);
        assert!(!p.walking);
    }
}
