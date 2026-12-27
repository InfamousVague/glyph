//! One open call. The platform supplies the clock, member ids and timer ticks.
use crate::json::Json;
use crate::talk::floor::*;
use crate::{json, names, wire};
use std::collections::{BTreeMap, BTreeSet};

names! {
    pub enum SpaceStep { Head, Walk, Tick, Beat }
    pub enum SpaceGroupEdit { Add, Rename, Move, Remove }
}
wire! {
    pub struct SpaceMotion {
        pub me: FloorPlace, pub way: FloorPoint, pub target: Option<FloorPoint>,
        pub stepped: Option<i64>, pub said: Option<i64>, pub tick_ms: Option<u32>,
    }
    pub struct SpaceMotionPlan {
        pub motion: SpaceMotion, pub packet: Option<String>, pub settle: bool, pub notify: bool,
    }
    pub struct SpaceFloorLevel { pub id: String, pub gain: f64 }
    pub struct SpaceFloorMix {
        pub room: FloorRoom, pub counts: Vec<u32>, pub levels: Vec<SpaceFloorLevel>, pub apply: Vec<SpaceFloorLevel>,
    }
    pub struct SpaceVisitors { pub arrived: bool, pub left: Vec<String> }
    pub struct SpaceFloorNews { pub place: Option<FloorPlace>, pub groups: Option<String> }
}
fn zero() -> FloorPoint {
    FloorPoint { x: 0.0, y: 0.0 }
}

pub(super) fn arrive(angle: f64, range: f64) -> SpaceMotion {
    let a = angle * std::f64::consts::TAU;
    let d = 40.0 + range * 110.0;
    let center = FloorPoint::center();
    let at = FloorPoint { x: center.x + a.cos() * d, y: center.y + a.sin() * d };
    SpaceMotion { me: FloorPlace { at, facing: 0.0, walking: false }, way: zero(), target: None, stepped: None, said: None, tick_ms: None }
}

pub(super) fn move_on(
    mut motion: SpaceMotion,
    event: SpaceStep,
    point: Option<FloorPoint>,
    seconds: Option<f64>,
    now: i64,
    joined: bool,
) -> SpaceMotionPlan {
    let mut settle = false;
    let mut send = event == SpaceStep::Beat;
    let mut notify = false;
    match event {
        SpaceStep::Head => {
            let p = point.unwrap_or_else(zero);
            let len = (p.x * p.x + p.y * p.y).sqrt();
            motion.way = if len == 0.0 {
                zero()
            } else {
                motion.target = None;
                FloorPoint { x: p.x / len, y: p.y / len }
            };
        }
        SpaceStep::Walk => {
            motion.way = zero();
            motion.target = point.map(|p| FloorPoint::bounded(p.x, p.y));
        }
        SpaceStep::Tick if motion.tick_ms.is_some() => {
            let elapsed = now.saturating_sub(motion.stepped.unwrap_or(now));
            let dt = seconds.unwrap_or_else(|| (elapsed as f64 / 1e6).min(0.1));
            motion.stepped = Some(now);
            if dt > 0.0 {
                motion.me = floor_walk(motion.me.at, motion.me.facing, motion.way.clone(), motion.target.clone(), dt);
                if !motion.me.walking {
                    motion.target = None;
                }
                settle = true;
                send = motion.said.is_none_or(|at| now.saturating_sub(at) >= 100_000);
                notify = true;
            }
        }
        _ => {}
    }
    motion.tick_ms = (motion.way != zero() || motion.target.is_some()).then_some(16);
    if motion.tick_ms.is_none() {
        motion.stepped = None;
        if motion.me.walking {
            motion.me.walking = false;
            send = true;
            notify = true;
        }
    }
    let packet = (send && joined).then(|| {
        motion.said = Some(now);
        let p = &motion.me;
        json!({"t":"os", "x":p.at.x.round() as i64,"y":p.at.y.round() as i64,
               "d":(p.facing * 180.0 / std::f64::consts::PI).round() as i64})
        .and("w", p.walking.then_some(1_i64))
        .to_string()
    });
    SpaceMotionPlan { motion, packet, settle, notify }
}

pub(super) fn edit(action: SpaceGroupEdit, old: Option<FloorGroup>, count: u32, at: FloorPoint, name: &str, now: i64) -> Option<FloorGroup> {
    let words = || Some(floor_name(name)).filter(|n| !n.is_empty());
    if action == SpaceGroupEdit::Add {
        if !floor_can_add_group(count) {
            return None;
        }
        let name = words()?;
        let bytes = crate::crypto::random::<6>();
        let hue = HUES[usize::from(u16::from_be_bytes([bytes[0], bytes[1]])) % HUES.len()].into();
        return Some(FloorGroup { id: crate::files::hex(&bytes), name, at, hue, changed: now.max(1), gone: false });
    }
    let mut group = old.filter(|g| !g.gone)?;
    match action {
        SpaceGroupEdit::Rename => group.name = words()?,
        SpaceGroupEdit::Move => group.at = at,
        SpaceGroupEdit::Remove => group.gone = true,
        SpaceGroupEdit::Add => return None,
    }
    group.changed = now.max(group.changed.saturating_add(1));
    Some(group)
}

pub(super) fn group(g: &FloorGroup) -> Json {
    json!({"i":g.id.as_str(),"n":g.name.as_str(),"x":g.at.x.round() as i64,
           "y":g.at.y.round() as i64,"h":g.hue.as_str(),"at":g.changed})
    .and("gone", g.gone.then_some(1_i64))
}

pub(super) fn groups(items: Vec<FloorGroup>, packet: bool) -> String {
    let list = Json::List(items.iter().map(group).collect());
    if packet { json!({"t":"osg", "g":list}) } else { list }.to_string()
}

pub(super) fn heard(raw: &str, previous: Option<FloorPlace>) -> Option<SpaceFloorNews> {
    let packet = Json::read(raw)?;
    match packet.get_str("t")? {
        "os" => {
            let place = floor_place(raw)?;
            (previous.as_ref() != Some(&place)).then_some(SpaceFloorNews { place: Some(place), groups: None })
        }
        "osg" => Some(SpaceFloorNews { place: None, groups: Some(packet.get("g")?.to_string()) }),
        _ => None,
    }
}

pub(super) fn visitors(known: Vec<String>, present: Vec<String>) -> SpaceVisitors {
    let before: BTreeSet<_> = known.iter().collect();
    let arrived = present.iter().any(|id| !before.contains(id));
    let now: BTreeSet<_> = present.into_iter().collect();
    SpaceVisitors { arrived, left: known.into_iter().filter(|id| !now.contains(id)).collect() }
}

pub(super) fn mix(groups: Vec<FloorGroup>, guests: Vec<FloorGuest>, previous: Vec<SpaceFloorLevel>) -> SpaceFloorMix {
    let room = floor_room(groups, guests);
    let counts = room.groups.iter().map(|g| room.guests.iter().filter(|p| p.group.as_ref() == Some(&g.id)).count() as u32).collect();
    let mut old: BTreeMap<_, _> = previous.iter().map(|p| (p.id.as_str(), p.gain)).collect();
    let mut levels = Vec::new();
    let mut apply = Vec::new();
    for guest in room.guests.iter().skip(1) {
        let g = guest.gain;
        let had = old.remove(guest.id.as_str());
        let same = had.filter(|v| *v == g || (g != 0.0 && g != 1.0 && (*v - g).abs() < 0.01));
        let level = SpaceFloorLevel { id: guest.id.clone(), gain: same.unwrap_or(g) };
        if same.is_none() {
            apply.push(level.clone());
        }
        levels.push(level);
    }
    for prior in &previous {
        if old.contains_key(prior.id.as_str()) {
            apply.push(SpaceFloorLevel { id: prior.id.clone(), gain: 1.0 });
        }
    }
    SpaceFloorMix { room, counts, levels, apply }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walking_ticks_throttle_and_release() {
        let a = move_on(arrive(0.0, 0.0), SpaceStep::Head, Some(FloorPoint { x: 3.0, y: 0.0 }), None, 0, true);
        let b = move_on(a.motion, SpaceStep::Tick, None, None, 5, true);
        assert!(!b.settle);
        let c = move_on(b.motion, SpaceStep::Tick, None, None, 500005, true);
        let book = Json::read(include_str!("../../../vectors/space_adapters_v1.json")).unwrap();
        assert_eq!(Json::read(&c.packet.unwrap()).as_ref(), book.get("floor").unwrap().get("place"));
        let d = move_on(c.motion, SpaceStep::Tick, None, None, 600004, true);
        assert!(d.packet.is_none());
        let e = move_on(d.motion, SpaceStep::Head, None, None, 600005, true);
        assert!(e.notify && e.packet.is_some() && e.motion.tick_ms.is_none());
    }

    #[test]
    fn simultaneous_removal_and_hearing_reset() {
        let mut g = edit(SpaceGroupEdit::Add, None, 0, arrive(0.0, 0.0).me.at, " Chess ", 10).unwrap();
        g.id = "c".into();
        g.hue = "purple".into();
        let deleted = edit(SpaceGroupEdit::Remove, Some(g), 1, zero(), "", 5).unwrap();
        let book = Json::read(include_str!("../../../vectors/space_adapters_v1.json")).unwrap();
        assert_eq!(Json::read(&groups(vec![deleted], true)).as_ref(), book.get("floor").unwrap().get("deleted"));
        let out = mix(vec![], vec![], vec![SpaceFloorLevel { id: "a".into(), gain: 0.4 }]);
        assert_eq!(out.apply[0].gain, 1.0);
        assert!(out.levels.is_empty());
    }

    #[test]
    fn position_repeats_and_group_updates() {
        let tape = Json::read(include_str!("../../../vectors/space_adapters_v1.json")).unwrap();
        let floor = tape.get("floor").unwrap();
        let packet = floor.get("place").unwrap().to_string();
        let first = heard(&packet, None).unwrap().place;
        assert!(first.is_some());
        assert!(heard(&packet, first).is_none());
        let raw = heard(&floor.get("deleted").unwrap().to_string(), None).unwrap().groups.unwrap();
        let groups = floor_groups(vec![], &raw, false, 11).unwrap();
        assert!(groups[0].gone);
        assert!(floor_groups(groups, &raw, false, 12).is_none());
    }
}
