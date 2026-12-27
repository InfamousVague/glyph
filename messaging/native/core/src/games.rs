//! Program names from the device. A library folder names the game unless the person named the program themselves.
use crate::json::{Json, Map};
use crate::text::units;
use crate::time::{DAY, HOUR, SECOND};
use crate::{calls, wire};
use std::collections::{HashMap, HashSet};

const LIBRARIES: &[&str] = &[
    "/steamapps/common/",
    "/epic games/",
    "/gog games/",
    "/gog galaxy/games/",
    "/xboxgames/",
    "/riot games/",
    "/ubisoft game launcher/games/",
    "/ea games/",
    "/origin games/",
];
const SKIP: &[&str] = &[
    "steamworks shared",
    "steamvr",
    "steam controller configs",
    "launcher",
    "epic online services",
    "directxredist",
    "riot client",
    "proton",
    "steamlinuxruntime",
    "wallpaper_engine",
    "wallpaper engine",
    "lively wallpaper",
    "desktop mate",
    "bongo cat",
    "banana",
    "lossless scaling",
    "fpsmonitor",
    "fps monitor",
    "displayfusion",
    "duet display",
    "spacedesk",
    "soundpad",
    "voicemod",
    "voicemeeter",
    "mixitup",
    "virtual desktop streamer",
    "ovr toolkit",
    "ovr advanced settings",
    "fpsvr",
    "xsoverlay",
    "vr performance toolkit",
    "blender",
    "aseprite",
    "krita",
    "obs studio",
    "pixel composer",
    "rpg maker mv",
    "rpg maker mz",
    "gamemaker studio 2",
    "source filmmaker",
    "substance painter",
    "mouse jiggler",
];
const HELPERS: &[&str] = &[
    "crash",
    "report",
    "helper",
    "updater",
    "unins",
    "install",
    "setup",
    "redist",
    "easyanticheat",
    "anticheat",
    "battleye",
    "launcher",
    "webhelper",
    "cefprocess",
    "overlay",
    "service",
];
const PLAYERS: &[&str] = &[
    "spotify",
    "deezer",
    "applemusic",
    "tidal",
    "amazon music",
    "amazonmusic",
    "zunemusic",
    "foobar2000",
    "musicbee",
    "aimp",
    "winamp",
    "itunes",
    "cider",
    "qobuz",
    "soundcloud",
    "pandora",
    "youtubemusic",
    "youtube music",
];

fn music_app(id: &str) -> bool {
    if id.is_empty() || units::length(id) > 200 {
        return false;
    }
    let id = id.to_lowercase();
    PLAYERS.iter().any(|&name| id.contains(name))
}

fn known(name: &str) -> Option<&'static str> {
    Some(match name {
        "runelite" | "osclient" | "old school runescape" => "Old School RuneScape",
        "rs2client" => "RuneScape",
        "minecraft" | "minecraft.windows" | "minecraftlauncher" => "Minecraft",
        "leagueclient" | "league of legends" => "League of Legends",
        "valorant-win64-shipping" => "VALORANT",
        "fortniteclient-win64-shipping" => "Fortnite",
        "robloxplayerbeta" | "roblox" => "Roblox",
        "overwatch" => "Overwatch 2",
        "wow" | "world of warcraft" => "World of Warcraft",
        "diablo iv" => "Diablo IV",
        "hearthstone" => "Hearthstone",
        "genshinimpact" => "Genshin Impact",
        "starrail" => "Honkai: Star Rail",
        "ffxiv_dx11" => "Final Fantasy XIV",
        "gta5" => "Grand Theft Auto V",
        "rocketleague" => "Rocket League",
        "eldenring" => "Elden Ring",
        "pathofexile" | "pathofexile_x64" => "Path of Exile",
        "osu!" => "osu!",
        "factorio" => "Factorio",
        "dwarf fortress" => "Dwarf Fortress",
        _ => return None,
    })
}

fn bundle(path: &str) -> Option<&str> {
    if ["/System/", "/usr/", "/Library/Apple/"].iter().any(|&root| path.starts_with(root)) {
        return None;
    }
    Some(&path[..path.find(".app/")? + 4])
}

fn title(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".exe") || lower.ends_with(".app") { &name[..name.len() - 4] } else { name }
}

fn game(path: &str, extra: &[&str]) -> Option<String> {
    let path = path.replace('\\', "/");
    let file = path.rsplit('/').next()?;
    let stem = file.to_lowercase();
    let stem = stem.strip_suffix(".exe").unwrap_or(&stem);
    let app = bundle(&path).and_then(|p| p.rsplit('/').next()).map(title);
    let name = app.map(str::to_lowercase);
    for &also in extra {
        let n = title(also).to_lowercase();
        if !n.is_empty() && (n == stem || Some(&n) == name.as_ref()) {
            return Some(app.unwrap_or_else(|| title(file)).into());
        }
    }
    // Folding only the ASCII separators preserves byte offsets for a path containing non-ASCII folder names.
    let lower = path.to_ascii_lowercase();
    for &library in LIBRARIES {
        let Some(at) = lower.find(library) else { continue };
        let Some((folder, _)) = path[at + library.len()..].split_once('/') else { continue };
        if folder.is_empty() {
            continue;
        }
        let word = folder.to_lowercase();
        if SKIP.contains(&word.as_str())
            || word.starts_with("proton ")
            || word.starts_with("steamlinuxruntime")
            || HELPERS.iter().any(|&part| stem.contains(part))
        {
            return None;
        }
        return Some(folder.into());
    }
    if (lower.contains("/minecraft/runtime/") || lower.contains("/.minecraft/runtime/")) && stem.starts_with("java") {
        return Some("Minecraft".into());
    }
    known(stem).or_else(|| known(name.as_deref()?)).map(str::to_owned)
}

#[derive(Default)]
struct Running(HashMap<String, i64>);

impl Running {
    fn newest(&mut self, found: &[&str], hidden: &[&str], now: i64) -> Option<&str> {
        let hidden: HashSet<_> = hidden.iter().map(|name| name.to_lowercase()).collect();
        let visible: HashSet<_> = found.iter().copied().filter(|name| !hidden.contains(&name.to_lowercase())).collect();
        self.0.retain(|name, _| visible.contains(name.as_str()));
        for game in visible {
            self.0.entry(game.into()).or_insert(now);
        }
        self.0.iter().min_by(|(a, x), (b, y)| y.cmp(x).then_with(|| units::order(a, b))).map(|(name, _)| name.as_str())
    }
}

wire! {
    pub struct GameTiming {
        pub opening: i64,
        pub interval: i64,
        pub repeat: i64,
        pub command_ms: i64,
    }
    pub struct GameElapsed {
        pub hours: i64,
        pub minutes: i64,
    }
    pub struct GameObservation {
        pub game: Option<String>,
        pub title: Option<String>,
        pub artist: Option<String>,
        pub length: Option<i64>,
        pub position: Option<i64>,
    }
    pub struct GameTurn {
        pub plan: GamePlan,
        pub current: String,
        pub found: GameObservation,
        pub previous: Option<GamePlaying>,
        pub last: Option<GameNotice>,
        pub again: i64,
        pub now: i64,
    }
    pub struct GameNoticeInput {
        pub found: Option<GamePlaying>,
        pub previous: Option<GamePlaying>,
        pub game_friends: bool,
        pub game_spaces: bool,
        pub music_friends: bool,
        pub music_spaces: bool,
        pub was_friends: bool,
        pub was_spaces: bool,
        pub told: Option<i64>,
        pub again: i64,
        pub now: i64,
    }
    pub struct GamePeer {
        pub id: String,
        pub game: GamePlaying,
        pub heard: i64,
    }
    pub struct GameRoster {
        pub members: Vec<GamePeer>,
        pub changed: bool,
    }
    pub struct GameFacts {
        pub game: bool,
        pub name: String,
    }
    pub struct GameProbe {
        pub extract: Option<String>,
        pub facts: GameFacts,
    }
    pub struct GamePrefs {
        pub on: bool,
        pub friends: bool,
        pub spaces: bool,
        pub also: String,
        pub never: String,
    }
    pub struct GamePlan {
        pub look: bool,
        pub music: bool,
        pub also: Vec<String>,
        pub never: Vec<String>,
        pub game_friends: bool,
        pub game_spaces: bool,
        pub music_friends: bool,
        pub music_spaces: bool,
        pub key: String,
    }
    pub struct GameScan {
        pub games: Vec<String>,
        pub bundles: Vec<String>,
    }
    pub struct GameSeen {
        pub name: String,
        pub at: i64,
    }
    pub struct GameList {
        pub current: Option<String>,
        pub seen: Vec<GameSeen>,
    }
    pub struct GamePlaying {
        pub name: String,
        pub since: i64,
        pub music: bool,
        pub artist: String,
        pub length: i64,
    }
    pub struct GameWatch {
        pub attach: bool,
        pub observe: bool,
    }
    pub struct GameNotice {
        pub tell: bool,
        pub mine: Option<GamePlaying>,
        pub friends: bool,
        pub spaces: bool,
        pub tell_friends: bool,
        pub tell_spaces: bool,
        pub told: Option<i64>,
    }
}

const CATEGORY: &str = "LSApplicationCategoryType";
const APP_NAME: &str = "CFBundleName";

fn line(s: &str) -> String {
    let text = s.replace(['\u{2028}', '\u{2029}', '\x7f'], " ").replace(|c: char| c < ' ', " ");
    units::trim(&text).chars().take(60).collect()
}

fn continues(game: &GamePlaying, was: &GamePlaying) -> bool {
    game.name == was.name
        && game.music == was.music
        && (!game.music || game.artist == was.artist && game.since.abs_diff(was.since) < (5 * SECOND) as u64)
}

fn received(data: &Json, now: i64) -> Option<GamePlaying> {
    game_heard(
        data.get_str("n")?,
        data.get("s").and_then(Json::int),
        data.get_str("k") == Some("m"),
        data.get_str("a").unwrap_or_default(),
        data.get("l").and_then(Json::int).unwrap_or_default(),
        now,
    )
}
fn activity(it: &GamePlaying) -> Json {
    let mut out = Map::default();
    out.set("n", it.name.as_str());
    out.set("s", it.since);
    if it.music {
        out.set("k", "m");
        if !it.artist.is_empty() {
            out.set("a", it.artist.as_str());
        }
        if it.length > 0 {
            out.set("l", it.length);
        }
    }
    Json::Map(out)
}

fn words(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text.split([',', '\n']).map(units::trim).filter(|word| !word.is_empty() && seen.insert(*word)).map(String::from).collect()
}

calls! {
    now {
        pub fn game_watch(assigned: bool, supported: bool) -> GameWatch {
            GameWatch { attach: !assigned, observe: !assigned && supported }
        }
        pub fn game_timing() -> GameTiming {
            GameTiming { opening: 20 * SECOND, interval: 30 * SECOND, repeat: 5 * 60 * SECOND, command_ms: 12 * SECOND }
        }
        pub fn game_since(now: i64, position: i64) -> i64 { now.saturating_sub(position) }
        /// Preserve sub-millisecond boundary cases for the local display.
        pub fn game_elapsed(now: i64, since: i64) -> GameElapsed {
            let minutes = now.saturating_sub(since).max(0) / 60_000_000;
            GameElapsed { hours: minutes / 60, minutes: minutes % 60 }
        }
        pub fn game_current(peer: Option<GamePeer>, now: i64) -> Option<GamePlaying> {
            peer.filter(|it| game_fresh(it.heard, now)).map(|it|it.game)
        }
        pub fn game_listen(enabled: bool, game: Option<&str>) -> bool {
            enabled && game.is_none()
        }
        pub fn game_switch(previous: &str, current: &str) -> bool { previous != current }
        /// A setting can change while waiting on either desktop sensor. Retry
        /// that reading without publishing the old audience's result.
        pub fn game_observe(turn: GameTurn) -> Option<GameNotice> {
            let GameTurn {plan,current,found,previous,last,again,now}=turn;
            if game_switch(&plan.key,&current) { return None }
            let activity = game_activity_now(found.game.as_deref(),found.title.as_deref(),found.artist.as_deref().unwrap_or_default(),
                found.length.unwrap_or_default(),found.position.unwrap_or_default(),now);
            Some(game_notice(GameNoticeInput {
                found: activity,previous,game_friends:plan.game_friends,game_spaces:plan.game_spaces,
                music_friends:plan.music_friends,music_spaces:plan.music_spaces,was_friends:last.as_ref().is_some_and(|n|n.friends),
                was_spaces:last.as_ref().is_some_and(|n|n.spaces),told:last.and_then(|n|n.told),again,now,
            }))
        }
        pub fn game_read(text: &str, now: i64) -> Option<GamePlaying> {
            received(&Json::read(text)?, now)
        }
        pub fn game_write(game: GamePlaying) -> String {
            activity(&game).to_string()
        }
        pub fn game_position(game: GamePlaying, now: i64) -> i64 {
            if !game.music {
                return 0;
            }
            now.saturating_sub(game.since).clamp(0, game.length.max(0))
        }
        pub fn game_roster(previous: Vec<GamePeer>, id: Option<&str>, text: &str, heard: i64, now: i64) -> GameRoster {
            let data = Json::read(text).unwrap_or_default();
            if let Some(id) = id {
                let game = received(&data, now);
                let mut members = previous;
                if id.is_empty() {
                    return GameRoster { members, changed: false };
                }
                let was = members.iter().position(|it| it.id == id);
                let changed = was.map(|i| &members[i].game) != game.as_ref();
                if let Some(game) = game {
                    let member = GamePeer { id: id.into(), game, heard };
                    if let Some(i) = was { members[i] = member } else { members.push(member) }
                } else if let Some(i) = was {
                    members.remove(i);
                }
                return GameRoster { members, changed };
            }
            if data.map().is_none() {
                return GameRoster { members: previous, changed: false };
            }
            let members: Vec<_> = data
                .members()
                .iter()
                .filter_map(|(id, said)| if id.is_empty() { None } else { Some(GamePeer { id: id.clone(), game: received(said, now)?, heard }) })
                .collect();
            let prior: HashMap<_, _> = previous.iter().map(|it| (&it.id, &it.game)).collect();
            let changed = prior.len() != members.len() || members.iter().any(|it| prior.get(&it.id) != Some(&&it.game));
            GameRoster { members, changed }
        }
        pub fn game_fresh(heard: i64, now: i64) -> bool {
            now.saturating_sub(heard) <= 12 * 60 * SECOND
        }
        pub fn game_facts(text: &str, fallback: &str) -> GameFacts {
            let info = Json::read(text).unwrap_or_default();
            let name = ["CFBundleDisplayName", APP_NAME]
                .into_iter()
                .filter_map(|k| info.get_str(k))
                .map(units::trim)
                .find(|s| !s.is_empty())
                .unwrap_or(fallback);
            GameFacts { game: info.get(CATEGORY).is_some_and(|it| it.displayed().contains("games")), name: name.into() }
        }
        /// Try a converted plist first. Some bundles cannot be converted, in which case
        /// read the category alone, then the name only for a game. A failed command stops.
        pub fn game_probe(bundle: &str, field: Option<&str>, output: Option<&str>) -> GameProbe {
            let mut facts = GameFacts { game: false, name: game_app_name(bundle) };
            let extract = match (field, output) {
                (None, Some(text)) if units::trim(text).starts_with('{') => {
                    facts = game_facts(text, &facts.name);
                    None
                }
                (None, Some(_)) => Some(CATEGORY.into()),
                (Some(CATEGORY), Some(value)) if value.contains("games") => Some(APP_NAME.into()),
                (Some(APP_NAME), Some(value)) => {
                    facts.game = true;
                    let name = units::trim(value);
                    if !name.is_empty() { facts.name = name.into(); }
                    None
                }
                _ => None,
            };
            GameProbe { extract, facts }
        }
        pub fn game_app_name(bundle: &str) -> String {
            let name = bundle.rsplit('/').next().unwrap_or_default();
            if name.to_ascii_lowercase().ends_with(".app") { name[..name.len() - 4].into() } else { name.into() }
        }
        pub fn game_programs(output: &str) -> Vec<String> {
            output.split(['\r', '\n']).map(units::trim).filter(|it| !it.is_empty()).map(String::from).collect()
        }
        pub fn game_plan(games: GamePrefs, music: GamePrefs) -> GamePlan {
            let (also, never) = (words(&games.also), words(&games.never));
            let key = crate::json!({"games":games.on,"gf":games.friends,"gs":games.spaces,"also":also.clone(),"never":never.clone(),
                "music":music.on,"mf":music.friends,"ms":music.spaces})
            .to_string();
            GamePlan {
                look: games.on,
                music: music.on && (music.friends || music.spaces),
                key,
                also,
                never,
                game_friends: games.on && games.friends,
                game_spaces: games.on && games.spaces,
                music_friends: music.on && music.friends,
                music_spaces: music.on && music.spaces,
            }
        }
        pub fn game_activity_now(game: Option<&str>, title: Option<&str>, artist: &str, length: i64, position: i64, now: i64) -> Option<GamePlaying> {
            if let Some(name) = game {
                return Some(GamePlaying { name: name.into(), since: now, music: false, artist: String::new(), length: 0 });
            }
            Some(GamePlaying { name: title?.into(), since: now.saturating_sub(position), music: true, artist: artist.into(), length })
        }
        pub fn game_sharing(previous: Vec<GamePeer>, now: i64) -> String {
            let mut out = Map::default();
            for it in previous {
                if !it.id.is_empty() && game_fresh(it.heard, now) {
                    out.set(&it.id, activity(&it.game));
                }
            }
            Json::Map(out).to_string()
        }
        pub fn game_detected(found: Vec<String>, facts: Vec<GameFacts>) -> Vec<String> {
            found.into_iter().chain(facts.into_iter().filter(|it| it.game && !it.name.is_empty()).map(|it| it.name)).collect()
        }
        pub fn game_song(playing: bool, title: &str, ad: bool) -> bool {
            playing && !title.is_empty() && !ad
        }
        pub fn game_session(sessions: &str) -> Option<String> {
            let source = Json::read(sessions)?;
            for entry in source.list()? {
                if !entry.get_str("app").is_some_and(music_app) {
                    continue;
                }
                let mut row = entry.clone().into_map();
                row.set("id", Json::Null);
                row.set("art", Json::Null);
                let text = Json::Map(row).to_string();
                let song = crate::talk::songs::song_load(&text);
                if game_song(song.playing, &song.title, crate::talk::songs::song_ad(song.clone())) {
                    return Some(text);
                }
            }
            None
        }
        pub fn game_program(path: &str, extra: Vec<&str>) -> Option<String> {
            game(path, &extra)
        }
        pub fn game_player(id: &str) -> bool {
            music_app(id)
        }
        /// Only the names reach presence. Unrecognised Mac programs need a local lookup in their Info.plist.
        pub fn game_scan(paths: Vec<&str>, extra: Vec<&str>, mac: bool) -> GameScan {
            let mut games = Vec::new();
            let mut bundles = Vec::new();
            let mut asked = HashSet::new();
            for path in paths {
                if let Some(name) = game(path, &extra) {
                    games.push(name);
                } else if mac && let Some(app) = bundle(path) && asked.insert(app) {
                    bundles.push(app.to_owned());
                }
            }
            GameScan { games, bundles }
        }
        pub fn game_list(seen: Vec<GameSeen>, found: Vec<&str>, hidden: Vec<&str>, now: i64) -> GameList {
            let mut running = Running(seen.into_iter().map(|g| (g.name, g.at)).collect());
            let current = running.newest(&found, &hidden, now).map(str::to_owned);
            let seen = running.0.into_iter().map(|(name, at)| GameSeen { name, at }).collect();
            GameList { current, seen }
        }
        pub fn game_heard(name: &str, since: Option<i64>, music: bool, artist: &str, length: i64, now: i64) -> Option<GamePlaying> {
            let name = line(name);
            if name.is_empty() { return None; }
            let since = since.filter(|&time| (0..=7 * DAY).contains(&now.saturating_sub(time))).unwrap_or(now);
            let length = if music && (1..=3 * HOUR).contains(&length) { length } else { 0 };
            Some(GamePlaying { name, since, music, length, artist: if music { line(artist) } else { String::new() } })
        }
        pub fn game_same_song(song: GamePlaying, previous: GamePlaying) -> bool {
            song.music && continues(&song, &previous)
        }
        /// A change of audience also clears the old audience's last announcement.
        pub fn game_notice(input: GameNoticeInput) -> GameNotice {
            let GameNoticeInput { found, previous, game_friends, game_spaces, music_friends, music_spaces, was_friends, was_spaces, told, again, now } = input;
            let same = match (&found, &previous) {
                (Some(new), Some(old)) => continues(new, old),
                (None, None) => true,
                _ => false,
            };
            let mut mine = if same { previous } else { found };
            let (friends, spaces) = match &mut mine {
                None => (false, false),
                Some(song) if song.music => {
                    if song.length > 3 * HOUR { song.length = 0; }
                    (music_friends, music_spaces)
                }
                _ => (game_friends, game_spaces),
            };
            let due = mine.is_some() && told.is_some_and(|at| now.saturating_sub(at) >= again);
            let say = due || !same || friends != was_friends || spaces != was_spaces;
            let tell_friends = say && (friends || was_friends);
            let tell_spaces = say && (spaces || was_spaces);
            GameNotice {
                mine, friends, spaces, tell: tell_friends || tell_spaces, tell_friends, tell_spaces,
                told: if say { Some(now) } else { told },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    #[test]
    fn names_and_libraries() {
        let cases = Json::read(include_str!("../vectors/small_v1.json")).unwrap();
        for row in cases.get("games").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let extra = r[1].list().unwrap().iter().map(|s| s.str().unwrap()).collect::<Vec<_>>();
            assert_eq!(game(r[0].str().unwrap(), &extra).as_deref(), r[2].str());
        }
        for row in cases.get("players").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            assert_eq!(r[0].str().is_some_and(music_app), r[1].bool().unwrap());
        }
        assert!(!music_app(&format!("Spotify{}", "🎧".repeat(97))));
    }

    #[test]
    fn a_newer_game_wins_until_it_leaves() {
        let mut running = Running::default();
        assert_eq!(running.newest(&["B", "A"], &[], 10), Some("A"));
        assert_eq!(running.newest(&["B", "A", "C"], &[], 20), Some("C"));
        assert_eq!(running.newest(&["B", "A", "C"], &["c"], 30), Some("A"));
        assert_eq!(running.newest(&[], &[], 40), None);
    }
}

#[cfg(test)]
mod activity_tests {
    use super::*;
    #[test]
    fn device_poll_and_elapsed_time() {
        let cases = Json::read(include_str!("../vectors/market_host_v1.json")).unwrap();
        for row in cases.list().unwrap() {
            let r = row.list().unwrap();
            match r[0].str().unwrap() {
                "look" => {
                    assert_eq!(Some(game_listen(r[1].bool().unwrap(), r[2].str())), r[4].bool());
                    assert_eq!(Some(game_switch("first", if r[3].bool().unwrap() { "next" } else { "first" })), r[5].bool());
                }
                "song" => assert_eq!(Some(game_since(r[1].int().unwrap(), r[2].int().unwrap())), r[3].int()),
                "elapsed" => {
                    let it = game_elapsed(r[1].int().unwrap(), 0);
                    assert_eq!(Some(it.hours), r[2].int());
                    assert_eq!(Some(it.minutes), r[3].int());
                }
                _ => {}
            }
        }
    }
    #[test]
    fn recorded_plugin_words() {
        let all = Json::read(include_str!("../vectors/api_games_v1.json")).unwrap();
        for row in all.list().unwrap() {
            let data = row.list().unwrap();
            if data[0].str() == Some("words") {
                assert_eq!(Json::from(words(data[1].str().unwrap())), data[2]);
            }
        }
    }
    #[test]
    fn recorded_mac_bundle_reads() {
        let all = Json::read(include_str!("../vectors/game_probe_v9.json")).unwrap();
        assert_eq!(game_timing().command_ms, 12_000);
        for row in all.list().unwrap() {
            let r = row.list().unwrap();
            let mut reads = Vec::new();
            let mut field: Option<String> = None;
            for output in r[0].list().unwrap() {
                reads.push(field.clone().unwrap_or_else(|| "json".into()));
                let probe = game_probe("/Users/demo/Example.ApP", field.as_deref(), output.str());
                field = probe.extract;
                if field.is_none() {
                    assert_eq!(Some(probe.facts.game), r[2].bool());
                    assert_eq!(Some(probe.facts.name.as_str()), r[3].str());
                    break;
                }
            }
            assert_eq!(field, None);
            assert_eq!(Json::from(reads), r[1]);
        }
    }

    #[test]
    fn device_recordings() {
        let all = Json::read(include_str!("../vectors/market_device_v1.json")).unwrap();
        for row in all.list().unwrap() {
            let r = row.list().unwrap();
            match r[0].str().unwrap() {
                "facts" => {
                    let f = game_facts(r[1].str().unwrap(), "App");
                    assert_eq!(Some(f.game), r[2].bool());
                    assert_eq!(Some(f.name.as_str()), r[3].str());
                }
                "activity" => {
                    let game = GamePlaying { name: "Title".into(), since: 1000, music: r[1].bool().unwrap(), artist: "Someone".into(), length: 2600 };
                    assert_eq!(Json::read(&game_write(game.clone())).as_ref(), Some(&r[3]));
                    assert_eq!(Some(game_position(game, 1000 + r[2].int().unwrap())), r[4].int());
                }
                _ => {}
            }
        }
    }
    #[test]
    fn a_peer_tells_the_same_game_again() {
        let first = game_roster(vec![], Some("one"), r#"{"n":"Game","s":50}"#, 100, 200);
        assert!(first.changed);
        let again = game_roster(first.members, None, r#"{"one":{"n":"Game","s":50}}"#, 300, 400);
        assert!(!again.changed);
        assert_eq!(again.members[0].heard, 300);
        assert!(game_fresh(300, 720300));
        assert!(!game_fresh(300, 720301));
        assert!(game_roster(again.members, Some("one"), "null", 500, 600).members.is_empty());
    }
}
