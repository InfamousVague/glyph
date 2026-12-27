//! The small exchange keeping the phone's channels in step with its computer.
//! The host holds the last full response (including the circles' pictures) until it is replaced.
use crate::circles::SpaceKind;
use crate::json::{Json, Map};
use crate::net::start::former_hub;
use crate::pair::texts::pair_stamped;
use crate::relays::address::relay_tidy;
use crate::talk::Channel;
use crate::text::units;
use crate::{calls, json, names, wire};
use std::collections::BTreeSet;

// Microseconds, like DateTime.difference in the host. Only news_from is a stored read mark in milliseconds.
const TURN: i64 = 8_000_000;
const TAKE: i64 = 120_000_000;
const WHOLE: i64 = 3_600_000_000;

names! {
    pub enum SpacePairTask { List, Add, Forget, Circle }
}
wire! {
    pub struct SpacePairList<'a> {
        pub have: Option<&'a str>, pub channels: Vec<Channel>, pub circles: &'a str, pub gone: Vec<String>,
        pub name: &'a str, pub username: Option<&'a str>, pub hub: &'a str, pub home: &'a str,
    }
    pub struct SpacePairRequest {
        pub task: SpacePairTask,
        pub channel: Option<Channel>,
        pub seed: Option<String>,
        pub have: Option<String>,
    }
    pub struct SpacePairClock {
        pub stamp: Option<String>, pub at: i64, pub taken: Option<i64>, pub failed: bool, pub missed: u32,
    }
    pub struct SpacePairTurn { pub clock: SpacePairClock, pub ask: Option<u32> }
    pub struct SpacePairReceipt {
        pub clock: SpacePairClock, pub cached: bool, pub take: bool, pub news_from: Option<i64>,
    }
    pub struct SpacePairDepartures {
        pub remove: Vec<String>, pub leave: bool, pub dropped: bool,
    }
    pub struct SpacePairChanges {
        pub channels: Vec<Channel>, pub changed: bool,
        pub send: Vec<String>, pub name: Option<String>, pub username: Option<String>,
    }
}

fn desk_row(c: &Channel) -> Json {
    json!({"s": c.seed.as_str(), "n": c.name.as_str()})
        .and("g", c.group.as_deref())
        .and("m", c.mine.then_some(1_i64))
        .and("o", (!c.owner.is_empty()).then_some(c.owner.as_str()))
        .and("k", (c.kind != SpaceKind::Voice).then(|| c.kind.word()))
}

fn invite(message: Json, c: &Channel) -> Json {
    message
        .and("s", Some(c.seed.as_str()))
        .and("n", Some(c.name.as_str()))
        .and("o", (!c.owner.is_empty()).then_some(c.owner.as_str()))
        .and("k", (c.kind != SpaceKind::Voice).then(|| c.kind.word()))
}

fn channel_key(list: &[Channel]) -> String {
    let mut key = String::new();
    for c in list {
        key.push_str(&c.seed);
        key.push_str(&c.name);
        key.push_str(c.kind.word());
    }
    key
}

fn items<'a>(reply: &'a Json, key: &str) -> Option<&'a [Json]> {
    match reply.get(key) {
        None | Some(Json::Null) => Some(&[]),
        Some(list) => list.list(),
    }
}

calls! {
    now {
        pub fn space_pair_request(request: &str) -> SpacePairRequest {
            let data = Json::read(request).unwrap_or_default();
            let task = match data.get_str("op") {
                Some("add") => SpacePairTask::Add,
                Some("forget") => SpacePairTask::Forget,
                Some("circle" | "circle-join" | "circle-forget") => SpacePairTask::Circle,
                _ => SpacePairTask::List,
            };
            let channel = Channel::read(&data).map(|c| Channel { mine: true, ..c });
            SpacePairRequest { task, channel, seed: data.get_text("s"), have: data.get_text("have") }
        }
        pub fn space_pair_ack(accepted: bool) -> String {
            json!({"ok":accepted}).and("gone", (!accepted).then_some(true)).to_string()
        }
        pub fn space_pair_answer(list: SpacePairList) -> String {
            let SpacePairList { have, channels, circles, gone, name, username, hub, home } = list;
            // Field order matters to the short stamp. Circles include their own spaces.
            let list = channels.iter().filter(|c| c.circle.is_none()).map(desk_row).collect::<Vec<_>>();
            let mut out = Map(vec![("channels".into(), list.into())]);
            if let Some(Json::Map(circles)) = Json::read(circles) {
                for (key, value) in circles.0 { out.set(&key, value); }
            }
            out.set("gone", gone);
            out.set("name", name);
            let full = Json::Map(out).and("u", username).and("hub", (hub != home && hub.starts_with("ws")).then_some(hub));
            pair_stamped(have, &full.to_string()).expect("constructed from JSON values")
        }
        pub fn space_pair_hub(said: Option<&str>, home: &str) -> Option<String> {
            let url = relay_tidy(said.filter(|s| units::length(s) <= 300)?)?;
            (url.starts_with("ws") && url != home && !former_hub(&url)).then_some(url)
        }
        pub fn space_pair_interval() -> i64 { TURN }
        pub fn space_pair_start() -> SpacePairClock {
            SpacePairClock { stamp: None, at: 0, taken: None, failed: false, missed: 0 }
        }
        pub fn space_pair_turn(clock: SpacePairClock, now: i64, visible: bool, calling: bool) -> SpacePairTurn {
            let mut clock = clock;
            let due = visible || calling || clock.failed || clock.taken.is_none_or(|at| now.abs_diff(at) >= TAKE as u64);
            let ask = due.then_some(clock.missed);
            clock.missed = if due { 0 } else { clock.missed.saturating_add(1) };
            SpacePairTurn { clock, ask }
        }
        pub fn space_pair_list(clock: SpacePairClock, now: i64) -> String {
            let have = clock.stamp.filter(|_| now.saturating_sub(clock.at) < WHOLE);
            json!({"op": "list"}).and("have", have).to_string()
        }
        pub fn space_pair_failed(clock: SpacePairClock) -> SpacePairClock {
            SpacePairClock { failed: true, ..clock }
        }
        pub fn space_pair_received(
            clock: SpacePairClock, before: Option<&str>, now: i64, missed: u32, answer: &str,
        ) -> SpacePairReceipt {
            let response = Json::read(answer).unwrap_or_default();
            let mut clock = SpacePairClock { failed: false, ..clock };
            let cached = response.get("same").is_some_and(Json::is_one);
            let take = if cached {
                before.is_some() && before == clock.stamp.as_deref() && clock.taken.is_some_and(|at| now.saturating_sub(at) >= TAKE)
            } else {
                clock.stamp = response.get_text("stamp");
                clock.at = now;
                true
            };
            if take { clock.taken = Some(now); }
            let news_from = (missed > 0).then(|| now.saturating_sub(TURN * i64::from(missed)) / 1000);
            SpacePairReceipt { clock, cached, take, news_from }
        }
        pub fn space_pair_departures(
            answer: &str, own: Vec<&str>, removed: Vec<String>, active: Option<&str>,
        ) -> Option<SpacePairDepartures> {
            let data = Json::read(answer)?;
            let mut gone = removed;
            let mut remove = Vec::new();
            let mut seen = BTreeSet::new();
            let mut dropped = false;
            let mut leave = false;
            for seed in items(&data, "gone")?.iter().filter_map(Json::str) {
                if !seen.insert(seed) { continue; }
                if own.contains(&seed) {
                    dropped = true;
                    leave |= active == Some(seed);
                }
                if !gone.iter().any(|s| s == seed) {
                    remove.push(seed.to_owned());
                    gone.push(seed.to_owned());
                    if gone.len() > super::list::GONE_MOST { gone.remove(0); }
                }
            }
            Some(SpacePairDepartures { remove, leave, dropped })
        }

        /// Start from the list as it stands after the removals. The device can gain or lose
        /// other spaces while those changes are being saved.
        pub fn space_pair_changes(
            answer: &str, own: Vec<Channel>, gone: Vec<String>, previous: Vec<Channel>,
            previous_name: Option<&str>, dropped: bool,
        ) -> Option<SpacePairChanges> {
            let data = Json::read(answer)?;
            let mut channels = Vec::new();
            let mut send = Vec::new();
            for row in items(&data, "channels")? {
                let Some(seed) = row.get_str("s") else { continue };
                if units::length(seed) != 64 || row.get_text("n").is_none() { continue; }
                if gone.iter().any(|s| s == seed) {
                    send.push(space_pair_forget(seed));
                    continue;
                }
                let Some(channel) = Channel::read(row) else { continue };
                channels.push(Channel { group: row.maybe_str("g")?, ..channel });
            }
            for c in &own {
                if !gone.contains(&c.seed) && !channels.iter().any(|p| p.seed == c.seed) {
                    send.push(invite(json!({"op":"add"}), c).to_string());
                }
            }
            let name = data.get_text("name");
            let username = data.maybe_str("u")?;
            let changed = dropped || name.as_deref() != previous_name || channel_key(&previous) != channel_key(&channels);
            Some(SpacePairChanges { channels, changed, send, name, username })
        }
        pub fn space_pair_add(channel: Channel) -> String { invite(json!({"op":"add"}), &channel).to_string() }
        pub fn space_pair_forget(seed: &str) -> String { json!({"op":"forget","s":seed}).to_string() }
        pub fn space_share_offer(channel: Channel, by: &str) -> Option<String> {
            if channel.group.is_some() { return None; }
            Some(invite(json!({"t":"channel"}), &channel).and("by", Some(if by.is_empty() { "Someone" } else { by })).to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_phone_and_computer() {
        let tape = Json::read(include_str!("../../vectors/space_pairing_v1.json")).unwrap();
        let reply = tape.get("list").unwrap();
        let rows = items(reply, "channels").unwrap();
        let channels = rows.iter().map(|row| Channel::read_whole(row).unwrap()).collect::<Vec<_>>();
        let answer = |stamp| {
            space_pair_answer(SpacePairList {
                have: stamp,
                channels: channels.clone(),
                circles: r#"{"circles":[],"circles_gone":[]}"#,
                gone: Vec::new(),
                name: "",
                username: None,
                hub: "",
                home: "",
            })
        };
        assert_eq!(space_pair_ack(false), r#"{"ok":false,"gone":true}"#);
        assert_eq!(space_pair_ack(true), r#"{"ok":true}"#);
        assert_eq!(Json::read(&answer(None)).unwrap(), *reply);
        assert_eq!(Json::read(&answer(reply.get_str("stamp"))).as_ref(), tape.get("same"));
        for row in items(&tape, "relays").unwrap() {
            assert_eq!(space_pair_hub(row.get_str("said"), "wss://deepspaceshipping.co/hub"), row.get_text("answer"));
        }
        let mut clock = space_pair_start();
        let mut previous = vec![];
        for event in items(&tape, "sync").unwrap() {
            let second = event.get("second").unwrap().int().unwrap();
            let now = second * 1_000_000;
            let mut packets = vec![Json::read(&space_pair_list(clock.clone(), now)).unwrap()];
            let before = clock.stamp.clone();
            let full = second == 0 || second == 3600;
            let receipt = space_pair_received(clock, before.as_deref(), now, 0, if full { r#"{"stamp":"one"}"# } else { r#"{"same":1}"# });
            clock = receipt.clock;
            if receipt.take {
                let changes = space_pair_changes(
                    &json!({"channels": vec![rows[1].clone(), rows[0].clone(), rows[2].clone()], "name":"House"}).to_string(),
                    vec![channels[3].clone()],
                    vec![channels[0].seed.clone()],
                    previous,
                    None,
                    false,
                )
                .unwrap();
                previous = changes.channels;
                packets.extend(changes.send.iter().map(|s| Json::read(s).unwrap()));
            }
            assert_eq!(packets, items(event, "requests").unwrap());
        }
    }

    #[test]
    fn hidden_turns_and_concurrent_answers() {
        let mut clock = space_pair_received(space_pair_start(), None, 400_000_000, 0, r#"{"stamp":"a"}"#).clock;
        for second in [408, 416, 424] {
            let turn = space_pair_turn(clock, second * 1_000_000, false, false);
            assert_eq!(turn.ask, None);
            clock = turn.clock;
        }
        let turn = space_pair_turn(clock.clone(), 432_000_000, true, false);
        assert_eq!(turn.ask, Some(3));
        let receipt = space_pair_received(turn.clock, Some("a"), 432_000_000, 3, r#"{"stamp":"b"}"#);
        assert_eq!(receipt.news_from, Some(408_000));
        assert!(!space_pair_received(receipt.clock, Some("a"), 800_000_000, 0, r#"{"same":1}"#).take);
        assert_eq!(space_pair_turn(clock.clone(), 280_000_000, false, false).ask, Some(3));
        assert_eq!(space_pair_turn(space_pair_failed(clock), 432_000_000, false, false).ask, Some(3));
    }

    #[test]
    fn departures_precede_additions() {
        let c = Channel::of_group("id", "Name");
        let row = c.json();
        let data = json!({"gone": vec![c.seed.clone(), c.seed.clone()], "channels": vec![row]});
        let removed = space_pair_departures(&data.to_string(), vec![&c.seed], vec![], Some(&c.seed)).unwrap();
        assert!(removed.leave && removed.dropped);
        assert_eq!(removed.remove, vec![c.seed.clone()]);
        let changes = space_pair_changes(&data.to_string(), vec![], removed.remove, vec![], None, removed.dropped).unwrap();
        assert!(changes.changed && changes.channels.is_empty());
        assert_eq!(changes.send, vec![space_pair_forget(&c.seed)]);
        assert_eq!(space_share_offer(c, "name"), None);
    }

    #[test]
    fn invites_follow_the_latest_personal_list() {
        let away = Channel::of_group("first", "Gone");
        let old = Channel::of_group("second", "Old");
        let current = Channel::of_group("third", "Current");
        let phone = json!({"gone": vec![away.seed.clone()], "channels": vec![old.json()]}).to_string();
        let before = space_pair_departures(&phone, vec![&away.seed, &old.seed], vec![], None).unwrap();
        assert_eq!(before.remove, vec![away.seed.clone()]);
        let after = space_pair_changes(&phone, vec![current.clone()], vec![away.seed, old.seed.clone()], vec![], None, before.dropped).unwrap();
        assert!(after.changed && after.channels.is_empty());
        assert_eq!(after.send, vec![space_pair_forget(&old.seed), space_pair_add(current)]);
    }
}
