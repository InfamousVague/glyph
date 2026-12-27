//! Control traffic beside a call's music. The host holds platform handles, which are asynchronous.
use super::music::{NoAdd, Queued, Song, State, Trouble, room_for, song_in};
use super::{AudioSignal, AudioSignalKind};
use crate::crypto::random;
use crate::files::hex;
use crate::json::Json;
use crate::text::units;
use crate::{calls, json, names, wire};
use std::hash::{DefaultHasher, Hash, Hasher};

const SECOND: i64 = 1_000_000; // microseconds, like DateTime.difference
const WINDOW: i64 = 10 * SECOND;
const ASKS: usize = 12;
const LISTENERS: u32 = 60;
const SILENT: u32 = 10;
const SHARES: usize = 4;
const SDP: usize = 24000;
const CANDIDATE: usize = 800;
const LINK_INTERVAL: i64 = 2 * SECOND;

names! {
    pub enum MusicCommand { Remove, Move, Skip, Play, Pause, Toggle, Add }
    pub enum MusicIce { Hold, Ignore, Send }
    pub enum ShareTask { Offer, Answer, Listen, Source, Ear }
    pub enum MusicDenial { Quiet, Role }
    pub enum MusicTask { Ignore, Tell, Stop, Forget, State, Ask, Add, Offer, Answer, Listen, Candidate, Quality }
}
wire! {
    pub struct MusicOrder { pub packet: String, pub local: bool }
    pub struct MusicHistory { pub mark: Option<i64>, pub time: Option<i64>, pub position: i64 }
    pub struct MusicBroadcast { pub history: MusicHistory, pub packet: Option<String> }
    pub struct MusicStat {
        pub id: String, pub kind: String, pub pair: Option<String>, pub local: Option<String>,
        pub remote: Option<String>, pub route: Option<String>,
    }
    pub struct MusicReading { pub kind: String, pub level: Option<f64> }
    pub struct MusicTransport {
        pub kbps: u32, pub connect: u32, pub lost: u32, pub label: String,
    }
    pub struct ShareLimits {
        pub interval: i64, pub viewers: u32, pub shares: u32, pub sdp: u32, pub candidate: u32,
    }
    pub struct ShareSender {
        pub me: String, pub member: bool, pub source: bool, pub link: Option<String>, pub ear: Option<String>,
    }
    pub struct ShareControl {
        pub task: ShareTask, pub mark: String, pub words: String, pub relay: bool,
    }
    pub struct ShareMix { pub take: Vec<String>, pub drop_links: Vec<String>, pub gain: f64 }
    pub struct MusicAccess {
        pub here: bool, pub on: bool, pub dj: Option<String>,
        pub speaker: bool, pub grant: bool,
    }
    pub struct MusicPick {
        pub no: Option<MusicDenial>, pub why: Option<NoAdd>, pub track: Option<String>,
    }
    pub struct MusicSender {
        pub me: String, pub from: String, pub dj: Option<String>, pub mine: bool, pub since: Option<i64>,
        pub speaker: bool, pub now: i64, pub mark: Option<String>, pub times: Vec<i64>,
    }
    pub struct MusicEarState {
        pub in_call: bool, pub mine: bool, pub dj: bool, pub song: bool, pub volume: i64, pub on: bool,
        pub ear: bool, pub pending: bool, pub player: bool, pub output_known: bool, pub output: i64,
    }
    pub struct MusicLimits {
        pub level: i64, pub beat: i64, pub poll: i64, pub way: i64,
        pub timeout: i64, pub silent: u32, pub asks: u32,
    }
    pub struct MusicControl {
        pub task: MusicTask, pub add_song: Option<Song>, pub ask_times: Option<Vec<i64>>, pub replace: bool,
        pub state: Option<State>, pub mark: Option<String>, pub description: Option<String>,
        pub candidate: Option<String>, pub relay: bool, pub lossless: bool, pub slow: bool,
        pub why: Option<String>,
    }
    pub struct MusicLinkPlan {
        pub mark: String, pub relay: bool, pub wants: bool, pub can: bool, pub channel: bool,
    }
    pub struct MusicCheck {
        pub silent: u32, pub trouble: String,
    }
    pub struct MusicEarPlan {
        pub wants: bool, pub drop_link: bool, pub ask: bool, pub check: bool, pub volume: f64,
    }
    pub struct MusicPlayRequest {
        pub packet: String, pub wait: u32, pub lossless: Option<u32>,
    }
    pub struct MusicMembers {
        pub stop: bool, pub forget: bool, pub tell: Vec<String>, pub drop_links: Vec<String>,
    }
}

// A screen and a music stream use the same negotiation. Keep the old field
// order, including missing (direct) versus numeric (relayed) route flags.
impl AudioSignal {
    pub(super) fn packet(self) -> Option<Json> {
        let Self { kind, screen, to, mark, value, relay } = self;
        let stream = if screen { "ss" } else { "mu" };
        Some(match kind {
            AudioSignalKind::Hello => json!({"t":stream,"k":"hi"}),
            AudioSignalKind::Stop => json!({"t":stream,"k":"stop"}),
            AudioSignalKind::Candidate => json!({"t":stream,"k":"ice","to":to,"l":mark,"c":Json::read(&value)?}),
            AudioSignalKind::Offer => json!({"t":stream,"k":"offer","to":to,"l":mark,"sdp":value}).and("r", relay.then_some(1_i64)),
            AudioSignalKind::Answer => json!({"t":stream,"k":"ans","to":to,"l":mark,"sdp":value}),
            AudioSignalKind::Quality => json!({"t":stream,"k":"ll","to":to,"l":mark,"w":value}),
        })
    }
}

impl MusicControl {
    fn empty() -> Self {
        Self {
            task: MusicTask::Ignore,
            add_song: None,
            ask_times: None,
            replace: false,
            state: None,
            mark: None,
            description: None,
            candidate: None,
            relay: false,
            lossless: false,
            slow: false,
            why: None,
        }
    }
    fn allow(&mut self, mut times: Vec<i64>, now: i64) -> bool {
        times.retain(|at| now.saturating_sub(*at) < WINDOW);
        let yes = times.len() < ASKS;
        if yes {
            times.push(now);
        }
        self.ask_times = Some(times);
        yes
    }
}

fn candidate(m: &Json) -> Option<String> {
    let c = m.get("c")?;
    let line = c.get_str("candidate").filter(|s| units::length(s) <= CANDIDATE)?;
    let mid = c.get_str("sdpMid").filter(|s| units::length(s) < 40).unwrap_or("");
    let at = c.get("sdpMLineIndex").and_then(Json::int).filter(|i| (0..8).contains(i)).unwrap_or(0);
    Some(json!({"candidate":line,"sdpMid":mid,"sdpMLineIndex":at}).to_string())
}

fn clear(word: &str) -> &str {
    if matches!(word, "closed" | "denied" | "failed") { "" } else { word }
}

pub(super) fn music_bar(enabled: bool, output: &str, headphones: bool, rate: i64) -> Option<String> {
    if !enabled {
        return Some("off".into());
    }
    match output {
        "none" => Some("sink".into()),
        "callHeadset" | "speakers" => Some(output.into()),
        "unknown" if !headphones => Some("unknown".into()),
        _ if (1..44100).contains(&rate) => Some("callHeadset".into()),
        _ => None,
    }
}

pub(super) fn music_ask(dj: &str, tries: u32, player: bool, take: bool) -> MusicPlayRequest {
    let lossless = player.then_some(u32::from(take));
    let packet = json!({"k":"ask","to":dj,"n":i64::from(tries)}).and("ll", lossless.map(i64::from)).to_string();
    MusicPlayRequest { packet, wait: [4, 8, 16, 30][tries.min(3) as usize], lossless }
}

/// Position and clock do not distinguish two descriptions of the queue.
/// Comparing only ids would miss cover art that arrived after the song.
fn queue_mark(state: &State, trouble: &str) -> i64 {
    let mut hasher = DefaultHasher::new();
    (state.now.is_some(), state.playing, trouble).hash(&mut hasher);
    for item in state.now.iter().chain(&state.next) {
        let s = &item.song;
        (item.id, &s.track, &s.title, &s.artist, &s.cover, s.length).hash(&mut hasher);
    }
    // Kept by Dart, including on the web where an int must fit in 53 bits.
    (hasher.finish() >> 11) as i64
}

calls! {
    now {
        pub fn music_program(sessions: Vec<&str>) -> Option<u32> {
            sessions.into_iter().position(|id| {
                if units::length(id) > 200 { return false; }
                let lower = id.to_lowercase();
                lower == "spotify.exe" || lower.strip_prefix("spotifyab.spotifymusic_")
                    .and_then(|tail| tail.strip_suffix("!spotify"))
                    .is_some_and(|publisher| !publisher.is_empty() && publisher.bytes().all(|b| b.is_ascii_alphanumeric()))
            }).map(|index| index as u32)
        }
        pub fn music_transport() -> MusicTransport {
            MusicTransport { kbps: 510, connect: 15, lost: 6, label: "music".into() }
        }
        pub fn music_ice(described: bool, count: u32) -> MusicIce {
            if described { MusicIce::Send } else if count < 64 { MusicIce::Hold } else { MusicIce::Ignore }
        }
        pub fn music_audio(readings: Vec<MusicReading>) -> f64 {
            let level = readings.into_iter().filter(|r| matches!(r.kind.as_str(), "inbound-rtp" | "track"))
                .find_map(|r| r.level).unwrap_or(0.0);
            if level.is_nan() { 1.0 } else { level.clamp(0.0, 1.0) }
        }
        /// First selected transport, last value for each id, as in the
        /// platform report. A single relay end is conclusive even if its
        /// counterpart has not appeared in the stats yet.
        pub fn music_relay(reports: Vec<MusicStat>) -> Option<bool> {
            let pair = reports.iter().filter(|s| s.kind == "transport").find_map(|s| s.pair.as_deref())?;
            let by: std::collections::HashMap<_, _> = reports.iter().map(|s| (s.id.as_str(), s)).collect();
            let selected = by.get(pair)?;
            let route = |id: Option<&str>| by.get(id?).and_then(|s| s.route.as_deref());
            let local = route(selected.local.as_deref());
            let remote = route(selected.remote.as_deref());
            match (local, remote) {
                (Some("relay"), _) | (_, Some("relay")) => Some(true),
                (Some(_), Some(_)) => Some(false),
                _ => None,
            }
        }
        pub fn music_channel(closed: bool, label: Option<&str>, take: bool) -> bool {
            !closed && take && label == Some("music")
        }
        pub fn share_limits() -> ShareLimits {
            ShareLimits { interval: LINK_INTERVAL, viewers: LISTENERS, shares: SHARES as u32, sdp: SDP as u32, candidate: CANDIDATE as u32 }
        }
        /// Screen audio uses the same mark, relay alternation, SDP and ICE
        /// limits as music, but it can run in both directions simultaneously.
        pub fn share_control(packet: &str, sender: ShareSender) -> Option<ShareControl> {
            let m = Json::read(packet)?;
            if !sender.member || m.get_str("to") != Some(sender.me.as_str()) { return None; }
            let link = m.get_str("l");
            let sending = sender.source && link.is_some() && sender.link.as_deref() == link;
            let sdp = || m.get_text("sdp").filter(|s| units::length(s) <= SDP);
            let (task, words) = match m.get_str("k")? {
                "ask" if sender.source => {
                    let tries = m.get("n").and_then(Json::int);
                    (ShareTask::Offer, json!({"n":tries}).to_string())
                }
                "ans" if sending => (ShareTask::Answer, sdp()?),
                "offer" if link.is_some_and(|s| units::length(s) <= 40) => (ShareTask::Listen, sdp()?),
                "ice" if sending => (ShareTask::Source, candidate(&m)?),
                "ice" if link.is_some() && link == sender.ear.as_deref() => (ShareTask::Ear, candidate(&m)?),
                _ => return None,
            };
            Some(ShareControl {
                task, words, mark: link.unwrap_or_default().into(), relay: m.get("r").is_some_and(Json::is_one),
            })
        }
        pub fn share_mix(sharing: Vec<String>, listening: Vec<String>, volume: i64, output: i64) -> ShareMix {
            let take: Vec<_> = sharing.into_iter().take(if volume == 0 { 0 } else { SHARES }).collect();
            let drop_links = listening.into_iter().filter(|id| !take.contains(id)).collect();
            ShareMix { take, drop_links, gain: volume as f64 / 100.0 * output as f64 / 100.0 }
        }
        pub fn share_sounds(screen: bool, audio: bool, allowed: bool) -> bool { screen && audio && allowed }
        pub fn share_relay(requested: bool, direct: bool) -> bool { requested || !direct }
        pub fn share_broken(state: &str) -> bool { matches!(state, "failed" | "closed") }
        pub fn call_volume(value: &str, fallback: i64) -> i64 { units::integer(value).unwrap_or(fallback).clamp(0,100) }
        pub fn music_pick(access: MusicAccess, pasted: &str, next: Vec<Queued>, by: &str) -> MusicPick {
            let mut result = MusicPick { no: None, why: None, track: None };
            if !access.here || !access.on || access.dj.is_none() || !access.grant {
                result.no = Some(MusicDenial::Quiet);
            } else if !access.speaker {
                result.no = Some(MusicDenial::Role);
            } else if let Some(track) = song_in(pasted) {
                match room_for(&next, by) {
                    Ok(()) => result.track = Some(track.to_owned()),
                    Err(why) => result.why = Some(why),
                }
            } else {
                result.why = Some(NoAdd::NotASong);
            }
            result
        }
        /// A missing target is an attempt to start broadcasting. The same
        /// session and grant must still be present after every platform prompt.
        pub fn music_current(access: MusicAccess, target: Option<&str>) -> bool {
            access.here && access.on && access.grant && access.speaker && access.dj.as_deref() == target
        }
        pub fn music_order(
            access: MusicAccess, mine: bool, command: MusicCommand, entry: i64,
            place: i64, playing: bool, song: Option<Song>,
        ) -> Option<MusicOrder> {
            use MusicCommand::*;
            if !access.here || !access.on || !access.grant || !access.speaker { return None; }
            let dj = access.dj?;
            let word = match command {
                Remove => "rm",
                Move => "mv",
                Skip => "skip",
                Toggle if playing => "pause",
                Play | Toggle => "play",
                Pause => "pause",
                Add => "add",
            };
            let mut fields = crate::json::Map::default();
            if !mine {
                fields.set("k", "do");
                fields.set("to", dj);
            }
            fields.set("w", word);
            if matches!(command, Remove | Move) { fields.set("e", entry); }
            if command == Move { fields.set("i", place); }
            if command == Add { fields.set("x", song?.json()); }
            Some(MusicOrder { packet: Json::Map(fields).to_string(), local: mine })
        }
        pub fn music_remove(mine: bool, choose: bool, by: &str, me: Option<&str>) -> bool {
            mine || choose && Some(by) == me
        }
        pub fn music_meter(watched: bool, visible: bool, playing: bool, mine: bool, ear: bool) -> bool {
            watched && visible && playing && (mine || ear)
        }
        pub fn music_low(mine: bool, rate: f64) -> bool {
            mine && rate > 0.0 && rate < 44100.0
        }
        pub fn music_limits() -> MusicLimits {
            MusicLimits { level: 200, beat: 5000, poll: 1000, way: 2000, timeout: 4000, silent: SILENT, asks: ASKS as u32 }
        }
        /// An addressed state announcement is useful to all listeners, unlike a link negotiation.
        pub fn music_control(packet: &str, context: MusicSender) -> MusicControl {
            let MusicSender { me, from, dj, mine, since, speaker, now, mark, times } = context;
            let (me, from, dj, mark) = (me.as_str(), from.as_str(), dj.as_deref(), mark.as_deref());
            let mut action = MusicControl::empty();
            let Some(m) = Json::read(packet) else { return action };
            let to_me = m.get_str("to") == Some(me);
            let theirs = dj == Some(from) && !mine;
            let matching = mark.is_some() && mark == m.get_str("l");
            let recent = since.is_some_and(|at| now.saturating_sub(at) < WINDOW);
            let earlier = |other: &str| from.encode_utf16().cmp(other.encode_utf16()).is_lt();
            let description = || m.get_text("sdp").filter(|s| units::length(s) <= SDP);
            match m.get_str("k") {
                Some("state") if !speaker => {
                    if theirs { action.task = MusicTask::Forget; }
                }
                Some("state") if mine => {
                    if recent && earlier(me) { action.task = MusicTask::Stop; }
                }
                Some("state") => {
                    if let Some(had) = dj.filter(|who| *who != from) {
                        if !recent || !earlier(had) { return action; }
                        action.replace = true;
                    }
                    action.state = State::read(&m, now / 1000);
                    action.task = MusicTask::State;
                }
                Some("stop") if theirs => action.task = MusicTask::Forget,
                Some("hi") if mine => {
                    if action.allow(times, now) { action.task = MusicTask::Tell; }
                }
                Some("do") if mine && to_me && speaker => {
                    if action.allow(times, now) {
                        if m.get_str("w") == Some("add") {
                            action.add_song = m.get("x").and_then(|song| Song::read(song, false));
                            if action.add_song.is_some() { action.task = MusicTask::Add; }
                        } else {
                            action.task = MusicTask::Ask;
                        }
                    }
                }
                Some("ask") if mine && to_me => action.task = MusicTask::Offer,
                Some("ans") if mine && to_me && matching => {
                    if let Some(sdp) = description() {
                        action.task = MusicTask::Answer;
                        action.description = Some(sdp);
                        action.mark = mark.map(str::to_owned);
                    }
                }
                Some("offer") if theirs && to_me => {
                    if let (Some(link), Some(sdp)) = (m.get_text("l").filter(|s| units::length(s) <= 40), description()) {
                        action.task = MusicTask::Listen;
                        action.mark = Some(link);
                        action.relay = m.get("r").is_some_and(Json::is_one);
                        action.lossless = sdp.contains("m=application");
                        action.description = Some(sdp);
                    }
                }
                Some("ice") if to_me && matching && (mine || theirs) => {
                    if let Some(c) = candidate(&m) {
                        action.task = MusicTask::Candidate;
                        action.candidate = Some(c);
                    }
                }
                Some("ll") if to_me && matching && mine => {
                    if action.allow(times, now) {
                        action.task = MusicTask::Quality;
                        action.lossless = m.get("w").is_some_and(Json::is_one);
                        action.slow = m.get("s").is_some_and(Json::is_one);
                    }
                }
                Some("ll") if to_me && matching && theirs => {
                    action.task = MusicTask::Quality;
                    action.why = m.get_text("w");
                }
                _ => {}
            }
            action
        }
        pub fn music_link_plan(
            packet: &str, previous: Option<i64>, now: i64, linked: bool, count: u32, relay: bool, direct: bool,
        ) -> Option<MusicLinkPlan> {
            if previous.is_some_and(|at| now.saturating_sub(at) < LINK_INTERVAL) || !linked && count >= LISTENERS { return None; }
            let ask = Json::read(packet)?;
            let tries = ask.get("n").and_then(Json::int);
            let lossless = ask.get("ll").and_then(Json::real);
            let wants = lossless == Some(1.0);
            let can = wants || lossless == Some(0.0);
            let relay = !direct || relay && tries.is_none_or(|n| (n % 2 != 0) == wants);
            Some(MusicLinkPlan { mark: hex(&random::<8>()), relay, wants, can, channel: can && !relay })
        }
        pub fn music_check(silent: u32, trouble: &str, playing: bool, heard: bool, level: f64) -> MusicCheck {
            let silent = if playing && heard && level < 0.0005 { silent.saturating_add(1) } else { 0 };
            let trouble = if silent >= SILENT { "silent" }
                else if trouble == "silent" && silent == 0 { "" } else { trouble };
            MusicCheck { silent, trouble: trouble.into() }
        }
        pub fn music_clear(trouble: &str) -> String { clear(trouble).into() }
        pub fn music_refusal(system: bool, installed: bool, running: bool) -> Option<String> {
            if !system { Some("system".into()) } else if running { None }
            else if !installed { Some("absent".into()) } else { Some("closed".into()) }
        }
        pub fn music_members(
            here: Vec<String>, known: Vec<String>, links: Vec<String>, mine: bool,
            dj: Option<&str>, on: bool, allowed: bool,
        ) -> MusicMembers {
            let stop = mine && (!on || !allowed);
            let forget = !mine && dj.is_some_and(|id| !on || !allowed || !here.iter().any(|s| s == id));
            let (mut tell, mut drop_links) = (vec![], vec![]);
            if mine && !stop {
                drop_links = links.into_iter().filter(|id| !here.contains(id)).collect();
                tell = here.into_iter().filter(|id| !known.contains(id)).collect();
            }
            MusicMembers { stop, forget, tell, drop_links }
        }
        pub fn music_level(value: f64) -> f64 {
            if value < 0.01 { 0.0 } else { (value * 0.5).min(1.0) }
        }
        pub fn music_volume(value: &str) -> i64 {
            call_volume(value, 60)
        }
        pub fn music_listen(listener: MusicEarState) -> MusicEarPlan {
            let MusicEarState { in_call, mine, dj, song, volume, on, ear, pending, player, output_known, output } = listener;
            let drop_link = mine || !dj || volume == 0 || !on;
            let wants = in_call && song && !drop_link;
            let begin = wants && !ear && !pending;
            let check = begin && player && !output_known;
            MusicEarPlan { wants, drop_link: ear && drop_link, ask: begin && !check, check, volume: (volume as f64 / 100.0 * output as f64) / 100.0 }
        }
        pub fn music_announce(
            previous: Option<MusicHistory>, latest: Option<State>, trouble: &str, now: i64,
            forced: bool, repeat: bool, to: Option<&str>,
        ) -> MusicBroadcast {
            let mut history = previous.unwrap_or(MusicHistory { mark: None, time: None, position: 0 });
            let mut fresh = latest.unwrap_or_default();
            if !trouble.is_empty() { fresh.trouble = Trouble::of(trouble); }
            let position = fresh.position.saturating_mul(1000);
            let mark = queue_mark(&fresh, trouble);
            let due = history.time.map_or(0, |at| history.position.saturating_add(
                if fresh.playing { now.saturating_sub(at) } else { 0 }
            ));
            let send = repeat || forced || history.mark != Some(mark) || position.abs_diff(due) > 3 * SECOND as u64;
            if !repeat { history.mark = Some(mark); }
            let packet = send.then(|| {
                if to.is_none() {
                    history.time = Some(now);
                    history.position = position;
                }
                let mut message = json!({"k":"state"}).and("to", to);
                if let (Json::Map(output), Json::Map(fields)) = (&mut message, fresh.write()) {
                    output.0.extend(fields.0);
                }
                message.to_string()
            });
            MusicBroadcast { history, packet }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_from_the_audio_devices() {
        use AudioSignalKind::*;
        let send = |kind, screen, value: &str, relay| {
            AudioSignal { kind, screen, to: "sam".into(), mark: "42".into(), value: value.into(), relay }.packet().map(|p| p.to_string())
        };
        for (kind, screen, value, relay, expected) in [
            (Hello, false, "", false, r#"{"t":"mu","k":"hi"}"#),
            (Stop, false, "", false, r#"{"t":"mu","k":"stop"}"#),
            (Quality, false, "", false, r#"{"t":"mu","k":"ll","to":"sam","l":"42","w":""}"#),
            (Offer, false, "a", false, r#"{"t":"mu","k":"offer","to":"sam","l":"42","sdp":"a"}"#),
            (Offer, true, "a", true, r#"{"t":"ss","k":"offer","to":"sam","l":"42","sdp":"a","r":1}"#),
            (Answer, true, "b", false, r#"{"t":"ss","k":"ans","to":"sam","l":"42","sdp":"b"}"#),
            (
                Candidate,
                true,
                r#"{"candidate":"c","sdpMid":null}"#,
                false,
                r#"{"t":"ss","k":"ice","to":"sam","l":"42","c":{"candidate":"c","sdpMid":null}}"#,
            ),
        ] {
            assert_eq!(send(kind, screen, value, relay).as_deref(), Some(expected));
        }
        assert_eq!(send(Candidate, false, "{", false), None);
    }

    #[test]
    fn previous_player_answers() {
        let tape = Json::read(include_str!("../../vectors/music_policy_v1.json")).unwrap();
        let rows = |key| tape.get(key).unwrap().list().unwrap();
        assert_eq!(
            rows("refused"),
            [(false, true, true), (true, false, false), (true, true, false)]
                .into_iter()
                .map(|(s, i, r)| Json::from(music_refusal(s, i, r)))
                .collect::<Vec<_>>(),
        );
        for row in rows("volume") {
            let v = row.list().unwrap();
            assert_eq!(music_volume(&v[0].to_string()), v[1].int().unwrap());
        }
        let mut times = vec![];
        for row in rows("asks") {
            let v = row.list().unwrap();
            let mut count = 0;
            for _ in 0..14 {
                let answer = music_control(
                    r#"{"k":"hi"}"#,
                    MusicSender {
                        me: "anna".into(),
                        from: "sam".into(),
                        dj: Some("anna".into()),
                        mine: true,
                        since: Some(0),
                        speaker: true,
                        now: v[0].int().unwrap() * 1000,
                        mark: None,
                        times,
                    },
                );
                times = answer.ask_times.unwrap();
                if answer.task == MusicTask::Tell {
                    count += 1;
                }
            }
            assert_eq!(count, v[1].int().unwrap());
        }
        let mut previous = None;
        for row in rows("offers") {
            let v = row.list().unwrap();
            let now = v[0].int().unwrap() * 1000;
            let packet = json!({"n": v[1].clone(), "ll": v[2].clone()});
            let mut lines = vec![];
            if let Some(plan) = music_link_plan(&packet.to_string(), previous, now, true, 1, true, true) {
                previous = Some(now);
                let mut line = String::from("offer sam");
                if plan.relay {
                    line.push_str(" by the relay");
                }
                if plan.channel {
                    line.push_str(" with a channel");
                }
                lines.push(line);
            }
            assert_eq!(Json::from(lines), v[3]);
        }
        let mut check = MusicCheck { silent: 0, trouble: String::new() };
        for (i, word) in rows("silence").iter().enumerate() {
            check = music_check(check.silent, &check.trouble, true, true, if i < 11 { 0.0 } else { 0.0005 });
            assert_eq!(word.str(), Some(check.trouble.as_str()));
        }
    }

    #[test]
    fn recipient_mark_and_limits() {
        let hear = |packet| {
            music_control(
                packet,
                MusicSender {
                    me: "anna".into(),
                    from: "sam".into(),
                    dj: Some("sam".into()),
                    mine: false,
                    since: Some(0),
                    speaker: true,
                    now: 10,
                    mark: Some("link".into()),
                    times: vec![],
                },
            )
        };
        assert_eq!(hear(r#"{"k":"offer","to":"other","l":"link","sdp":"a"}"#).task, MusicTask::Ignore);
        assert_eq!(hear(r#"{"k":"ice","to":"anna","l":"old","c":{"candidate":"a"}}"#).task, MusicTask::Ignore);
        let c = hear(r#"{"k":"ice","to":"anna","l":"link","c":{"candidate":"a","sdpMLineIndex":8}}"#);
        assert_eq!(c.task, MusicTask::Candidate);
        assert_eq!(c.candidate.as_deref(), Some(r#"{"candidate":"a","sdpMid":"","sdpMLineIndex":0}"#));
        for (i, wait) in [4, 8, 16, 30, 30].into_iter().enumerate() {
            let ask = music_ask("sam", i as u32, false, true);
            assert_eq!(ask.wait, wait);
            assert_eq!(Json::read(&ask.packet).unwrap().get("ll"), None);
        }
        let as_dj = |from: &str, now| {
            music_control(
                r#"{"k":"state"}"#,
                MusicSender {
                    me: "b".into(),
                    from: from.into(),
                    dj: Some("b".into()),
                    mine: true,
                    since: Some(0),
                    speaker: true,
                    now,
                    mark: None,
                    times: vec![],
                },
            )
            .task
        };
        assert_eq!(as_dj("a", WINDOW - 1), MusicTask::Stop);
        assert_eq!(as_dj("a", WINDOW), MusicTask::Ignore);
        assert_eq!(as_dj("c", WINDOW - 1), MusicTask::Ignore);
        assert!(music_link_plan("{}", None, 0, false, LISTENERS, false, true).is_none());
        assert!(music_link_plan("{}", None, 0, true, LISTENERS, false, false).unwrap().relay);
    }
}

// Hand-recorded from SpotifyMusic.add, start, mayRemove and _tuneLevels.
#[cfg(test)]
#[test]
fn queue_permissions_before_and_after_lookup() {
    let mut access = MusicAccess { here: true, on: true, dj: Some("dj".into()), speaker: false, grant: true };
    let pasted = "spotify:track:0123456789012345678901";
    assert_eq!(music_pick(access.clone(), pasted, vec![], "me").no, Some(MusicDenial::Role));
    access.grant = false;
    assert_eq!(music_pick(access.clone(), pasted, vec![], "me").no, Some(MusicDenial::Quiet));
    access.grant = true;
    access.speaker = true;
    assert_eq!(music_pick(access.clone(), pasted, vec![], "me").track.as_deref(), Some("0123456789012345678901"));
    assert!(music_current(access.clone(), Some("dj")));
    assert!(!music_current(access.clone(), Some("new")));
    access.dj = None;
    assert!(music_current(access.clone(), None));
    access.here = false;
    assert!(!music_current(access, None));
    assert!(music_remove(true, false, "other", None));
    assert!(!music_remove(false, false, "me", Some("me")));
    assert!(!music_meter(true, false, true, true, true));
    assert!(music_meter(true, true, true, false, true));
}

#[cfg(test)]
#[test]
fn recorded_share_retries_and_candidates() {
    let requests: Vec<_> = (0..6).map(|i| music_ask("sam", i, false, false).wait).collect();
    assert_eq!(requests, [4, 8, 16, 30, 30, 30]);
    let wants = share_mix(vec!["a".into(), "b".into(), "c".into(), "d".into(), "e".into()], vec!["d".into(), "e".into()], 25, 80);
    assert_eq!(wants.take, ["a", "b", "c", "d"]);
    assert_eq!(wants.drop_links, ["e"]);
    assert_eq!(wants.gain, 0.2);
    let input = ShareSender { me: "sam".into(), member: true, source: true, link: Some("l".into()), ear: Some("e".into()) };
    let ice = r#"{"k":"ice","to":"sam","l":"e","c":{"candidate":"test","sdpMid":5,"sdpMLineIndex":8}}"#;
    let action = share_control(ice, input.clone()).unwrap();
    assert_eq!(action.task, ShareTask::Ear);
    assert_eq!(action.words, r#"{"candidate":"test","sdpMid":"","sdpMLineIndex":0}"#);
    assert!(share_control(&ice.replace("sam", "dee"), input).is_none());
}

#[cfg(test)]
#[test]
fn application_and_selected_transport() {
    let programs = ["NotSpotify.exe", "SpotifyAB.SpotifyMusic_x7!Spotify", "Spotify.exe"];
    assert_eq!(music_program(programs.to_vec()), Some(1));
    assert_eq!(music_program(vec!["Spotify.exe.lnk", "SpotifyAB.SpotifyMusic_!Spotify"]), None);
    let stat = |id: &str, kind: &str, pair: Option<&str>, local: Option<&str>, remote: Option<&str>, route: Option<&str>| MusicStat {
        id: id.into(),
        kind: kind.into(),
        pair: pair.map(Into::into),
        local: local.map(Into::into),
        remote: remote.map(Into::into),
        route: route.map(Into::into),
    };
    let mut reports = vec![
        stat("t", "transport", Some("p"), None, None, None),
        stat("p", "candidate-pair", None, Some("l"), Some("r"), None),
        stat("l", "local-candidate", None, None, None, Some("host")),
    ];
    assert_eq!(music_relay(reports.clone()), None);
    reports.push(stat("r", "remote-candidate", None, None, None, Some("relay")));
    assert_eq!(music_relay(reports.clone()), Some(true));
    reports.push(stat("r", "remote-candidate", None, None, None, Some("host")));
    assert_eq!(music_relay(reports), Some(false));
    assert_eq!(music_ice(false, 63), MusicIce::Hold);
    assert_eq!(music_ice(false, 64), MusicIce::Ignore);
    assert_eq!(music_ice(true, 64), MusicIce::Send);
}

#[cfg(test)]
#[test]
fn broadcast_position_moves_only_on_room_announcements() {
    let song = |position| Some(State { position, playing: true, ..State::default() });
    let begin = music_announce(None, song(10), "", 0, true, false, None);
    assert!(begin.packet.is_some());
    let one = music_announce(Some(begin.history), song(9000), "", 1_000_000, false, true, Some("bob"));
    assert_eq!(one.history.time, Some(0));
    let close = music_announce(Some(one.history), song(4010), "", 1_000_000, false, false, None);
    assert!(close.packet.is_none());
    let moved = music_announce(Some(close.history), song(4011), "", 1_000_000, false, false, None);
    let packet = Json::read(&moved.packet.unwrap()).unwrap();
    assert_eq!(packet.get_str("k"), Some("state"));
    assert_eq!(packet.get("p").and_then(Json::int), Some(4011));
    let changed = music_announce(Some(moved.history), song(4011), "silent", 1_000_000, false, false, None);
    assert!(changed.packet.is_some());
}

#[cfg(test)]
#[test]
fn queue_buttons_preserve_remote_keys_and_local_unaddressed_actions() {
    let mut access = MusicAccess { here: true, on: true, grant: true, speaker: true, dj: Some("maya".into()) };
    let remote = music_order(access.clone(), false, MusicCommand::Move, 7, 2, false, None).unwrap();
    assert!(!remote.local);
    assert_eq!(remote.packet, r#"{"k":"do","to":"maya","w":"mv","e":7,"i":2}"#);
    let local = music_order(access.clone(), true, MusicCommand::Toggle, 0, 0, true, None).unwrap();
    assert!(local.local);
    assert_eq!(local.packet, r#"{"w":"pause"}"#);
    access.speaker = false;
    assert!(music_order(access, false, MusicCommand::Skip, 0, 0, true, None).is_none());
}
