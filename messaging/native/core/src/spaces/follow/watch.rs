//! A watch is stamped on receipt. Player times are microseconds, packets use milliseconds.
use crate::json::Json;
use crate::{json, wire};

wire! {
    pub struct SpaceWatch {
        pub id: String, pub space: String, pub by: String,
        pub position: i64, pub playing: bool, pub at: i64,
    }
    pub struct SpaceWatchNews { pub file: Option<String>, pub watch: Option<SpaceWatch> }
    pub struct SpacePlayer { pub ready: bool, pub playing: bool, pub position: i64 }
    pub struct SpacePlayback { pub seek: Option<i64>, pub playing: Option<bool> }
    pub struct SpaceHeartbeat { pub cancel: bool, pub update: Option<SpaceWatch> }
    pub struct SpaceWatchStart { pub watch: SpaceWatch, pub beat_ms: u32 }
}

pub(super) fn start(id: String, space: String, now: i64) -> SpaceWatchStart {
    SpaceWatchStart { watch: SpaceWatch { id, space, by: "me".into(), position: 0, playing: true, at: now }, beat_ms: 5000 }
}

pub(super) fn send(file: &str, state: Option<SpaceWatch>) -> String {
    let Some(w) = state else { return json!({"e":true}).to_string() };
    let file = Json::read(file).unwrap_or_default();
    json!({"f":file, "s":w.space, "p":w.position/1000, "g":w.playing}).to_string()
}

pub(super) fn receive(from: &str, raw: &str, at: i64, previous: Option<SpaceWatch>) -> Option<SpaceWatchNews> {
    let m = Json::read(raw)?;
    if m.get("e").and_then(Json::bool) == Some(true) {
        return Some(SpaceWatchNews { file: None, watch: None });
    }
    let file = m.get("f")?;
    let id = file.get_text("id")?;
    let space = m.get_text("s")?;
    let by = previous.filter(|w| w.id == id).map_or_else(|| from.into(), |w| w.by);
    let position = match m.get("p") {
        None | Some(Json::Null) => 0,
        Some(p) => p.whole()?.saturating_mul(1000),
    };
    let playing = m.get("g").and_then(Json::bool) == Some(true);
    let watch = SpaceWatch { id, space, by, position, playing, at };
    Some(SpaceWatchNews { file: Some(file.to_string()), watch: Some(watch) })
}

pub(super) fn position(w: &SpaceWatch, now: i64) -> i64 {
    if w.playing { w.position.saturating_add(now.saturating_sub(w.at)) } else { w.position }
}

pub(super) fn apply(watch: Option<SpaceWatch>, player: SpacePlayer, now: i64) -> SpacePlayback {
    let Some(w) = watch else { return SpacePlayback { seek: None, playing: Some(true) } };
    let target = position(&w, now);
    let seek = (player.ready && player.position.abs_diff(target) > 1_500_000).then_some(target);
    let playing = (player.ready && player.playing != w.playing).then_some(w.playing);
    SpacePlayback { seek, playing }
}

pub(super) fn heartbeat(watch: Option<SpaceWatch>, session: bool, player: Option<SpacePlayer>, now: i64) -> SpaceHeartbeat {
    let Some(w) = watch.filter(|w| session && w.by == "me") else { return SpaceHeartbeat { cancel: true, update: None } };
    let update = player.filter(|_| w.playing).map(|p| SpaceWatch { playing: p.playing, position: p.position, at: now, ..w });
    SpaceHeartbeat { cancel: false, update }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_starter_beats_and_same_file_keeps_starter() {
        let book = Json::read(include_str!("../../../vectors/space_adapters_v1.json")).unwrap();
        let packet = book.get("watch").unwrap().get("packet").unwrap().to_string();
        let me = start("film".into(), "sam-id".into(), 0);
        let w = receive("sam", &packet, 20, Some(me.watch)).unwrap().watch.unwrap();
        assert_eq!(w.by, "me");
        assert_eq!(send(r#"{"id":"film"}"#, Some(w.clone())), packet);
        let player = SpacePlayer { ready: true, playing: false, position: 0 };
        let mine = heartbeat(Some(w.clone()), true, Some(player.clone()), 30);
        assert!(!mine.cancel && !mine.update.unwrap().playing);
        let other = receive("sam", &packet, 20, None).unwrap().watch;
        assert!(heartbeat(other, true, Some(player.clone()), 30).cancel);
        let w = SpaceWatch { position: 0, at: 0, ..w };
        assert_eq!(apply(Some(w.clone()), player.clone(), 1_500_000).seek, None);
        assert_eq!(apply(Some(w), player, 1_500_001), SpacePlayback { seek: Some(1_500_001), playing: Some(true) });
    }
}
