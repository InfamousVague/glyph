//! What the app answered before, replayed (`vectors/calls_v1.json`), and each rule by itself.
use super::music::{Deck, Heard, NoAdd, Press, Queued, Song, State, song_in};
use super::names::{Channel, Opened};
use super::sound::{best_opus, camera, device, picture};
use crate::circles::keys::{BlendKeys, Circle, CircleKeys};
use crate::json;
use crate::json::Json;
use std::sync::LazyLock;

static FILE: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/calls_v1.json")).unwrap());

fn all(of: &str) -> &'static [Json] {
    FILE.get(of).unwrap().list().unwrap()
}
fn row(j: &Json) -> &[Json] {
    j.list().unwrap()
}
fn text(j: &Json) -> &str {
    j.str().unwrap_or_default()
}
fn json(j: &Json) -> Json {
    Json::read(text(j)).unwrap()
}
fn int(j: &Json) -> i64 {
    j.int().unwrap()
}
/// What was made of it, or none.
fn told<T>(it: Option<T>, say: impl Fn(&T) -> Json) -> Json {
    it.map_or(Json::Null, |it| Json::Text(say(&it).to_string()))
}

#[test]
fn a_seed_comes_to_the_same_names_keys_and_links_as_ever() {
    for one in all("spaces") {
        let it = Channel::read_whole(&json(one.get("far").unwrap())).unwrap();
        assert_eq!(it.whole_json().to_string(), text(one.get("far").unwrap()));
        assert_eq!(it.json().to_string(), text(one.get("json").unwrap()));
        let link = it.link(one.get("relay").unwrap().str());
        assert_eq!(link, text(one.get("link").unwrap()));
        let names = [it.room(), it.token(), crate::files::hex(&it.key()), it.chat_room(), it.chat_token(), it.admins_only_base()];
        assert_eq!(Json::from(names.to_vec()), *one.get("names").unwrap());
        let back = Channel::from_link(&link).unwrap();
        assert_eq!((back.seed, back.owner, back.kind), (it.seed, it.owner, it.kind));
    }
    for one in all("groups") {
        assert_eq!(Channel::of_group(text(&row(one)[0]), "x").seed, text(&row(one)[1]));
    }
    for one in all("pairs") {
        let [a, b, seed] = [0, 1, 2].map(|at| text(&row(one)[at]));
        let it = Channel::of_friends(a, b, "x");
        assert!(it.seed == seed && it == Channel::of_friends(b, a, "x") && it.is_friends());
    }
}

#[test]
fn a_link_or_a_kept_space_is_read_as_ever() {
    for one in all("links") {
        assert_eq!(told(Channel::from_link(text(&row(one)[0])), Channel::json), row(one)[1], "{one}");
    }
    for one in all("read") {
        assert_eq!(told(Channel::read_whole(&json(&row(one)[0])), Channel::whole_json), row(one)[1], "{one}");
    }
}

#[test]
fn sound_pictures_and_devices_are_asked_for_as_ever() {
    for one in all("opus") {
        let [sdp, kbps, stereo, best] = row(one) else { panic!() };
        let said = best_opus(text(sdp), int(kbps) as u32, stereo.bool().unwrap());
        assert_eq!((said.as_str(), best_opus(&said, int(kbps) as u32, stereo.bool().unwrap())), (text(best), said.clone()));
    }
    for one in all("pictures") {
        let [height, others, smaller, bits] = row(one) else { panic!() };
        let it = picture(int(height) as u32, int(others) as usize);
        assert!((it.smaller - smaller.real().unwrap()).abs() < 1e-9 && i64::from(it.bits) == int(bits), "{one}");
    }
    for one in all("cameras") {
        let (width, height, _) = camera(int(&row(one)[0]) as u32);
        assert_eq!((i64::from(width), i64::from(height)), (int(&row(one)[1]), int(&row(one)[2])));
    }
    for one in all("devices") {
        let [there, id, name, chosen, missing] = row(one) else { panic!() };
        let there: Vec<_> = row(there).iter().map(|it| (text(&row(it)[0]).to_owned(), text(&row(it)[1]).to_owned())).collect();
        let it = device(text(id), text(name), &there);
        assert_eq!((it.id.as_str(), Some(it.missing)), (text(chosen), missing.bool()), "{one}");
    }
}

#[test]
fn songs_and_what_is_said_of_them_are_read_and_written_as_ever() {
    for one in all("pasted") {
        assert_eq!(song_in(text(&row(one)[0])), row(one)[1].str(), "{one}");
    }
    for one in all("songs") {
        for (at, named) in [(1, false), (2, true)] {
            assert_eq!(told(Song::read(&json(&row(one)[0]), named), Song::json), row(one)[at], "{one}");
        }
    }
    for one in all("states") {
        assert_eq!(told(State::read(&json(&row(one)[0]), 1000), State::write), row(one)[1], "{one}");
    }
    for one in all("titles") {
        assert_eq!(Some(super::music::same_title(text(&row(one)[0]), text(&row(one)[1]))), row(one)[2].bool(), "{one}");
    }
}

#[test]
fn a_queue_too_long_to_say_goes_with_its_titles_alone() {
    let cover = row(all("songs").first().unwrap())[0].str().and_then(Json::read).unwrap().get("c").unwrap().str().unwrap().to_owned();
    let queue = |title: &str, artist: &dyn Fn(usize) -> String| {
        let song =
            |at| Song { track: "7GhIk7Il098yCjg4BQjzvb".into(), title: title.into(), artist: artist(at), cover: cover.clone(), length: 180_000 };
        let next = (0..100).map(|at| Queued { id: at as i64 + 1, song: song(at), by: format!("person{}", at % 7) }).collect();
        State { at: 1000, next, ..State::default() }
    };
    let emoji = queue(&"🚀".repeat(35), &|at| "🚀".repeat(if at % 2 == 0 { 25 } else { 24 }));
    let long = queue(&"中".repeat(70), &|_| "中".repeat(50));
    for (it, hash) in [emoji, long].iter().zip(all("full")) {
        let said = it.write().to_string();
        assert!(said.len() < 56 * 1024 && crate::files::hex(&crate::crypto::sha256(said.as_bytes())) == text(hash));
    }
}

#[test]
fn a_deck_presses_what_it_always_did() {
    for run in all("decks") {
        let mut deck = Deck::new("dj", row(run)[0].bool().unwrap());
        for step in row(&row(run)[1]) {
            let [at, what, pressed, id, title, length, position, playing, trouble, waiting] = row(step) else { panic!() };
            let (now, what) = (1_000_000 + int(at), row(what));
            let press = match text(&what[0]) {
                "add" => {
                    let song = Song { track: text(&what[2]).into(), title: text(&what[3]).into(), ..Song::default() };
                    let done = deck.add(song, text(&what[1]), now);
                    assert_eq!(Some(done.is_ok()), what[4].bool());
                    done.ok().and_then(|it| it.1)
                }
                "rm" => {
                    assert_eq!(Some(deck.remove(int(&what[2]), text(&what[1]))), what[3].bool());
                    None
                }
                "mv" => {
                    assert_eq!(Some(deck.put(int(&what[1]), int(&what[2]))), what[3].bool());
                    None
                }
                "skip" => deck.skip(now),
                "pause" => deck.pause(),
                "play" => deck.resume(now),
                "heard" => deck.heard(&Heard::read(&what[1]), now),
                _ => None,
            };
            let press = match &press {
                Some(Press::Play(track)) => Some(track.as_str()),
                Some(Press::Pause) => Some("pause"),
                Some(Press::Resume) => Some("resume"),
                None => None,
            };
            assert_eq!(press, pressed.str(), "{step}");
            let it = deck.state(now, None);
            let song = it.now.as_ref();
            assert_eq!((song.map(|it| it.id), song.map(|it| it.song.title.as_str())), (id.int(), title.str()), "{step}");
            assert_eq!((song.map(|it| it.song.length), it.position, i64::from(it.playing)), (length.int(), int(position), int(playing)), "{step}");
            assert_eq!(it.trouble.map_or("", |it| it.word()), text(trouble), "{step}");
            assert_eq!(it.next.iter().map(|one| one.id.to_string()).collect::<Vec<_>>().join(" "), text(waiting), "{step}");
        }
    }
}

#[test]
fn a_queue_holds_a_hundred_songs_and_twenty_of_each_person() {
    let song = || Song { track: "7GhIk7Il098yCjg4BQjzvb".into(), ..Song::default() };
    let mut deck = Deck::new("dj", false);
    assert_eq!(deck.add(Song::default(), "ann", 0), Err(NoAdd::NotASong));
    deck.add(song(), "dj", 0).unwrap();
    for at in 0..100 {
        deck.add(song(), &format!("person{}", at / 20), 0).unwrap();
    }
    assert_eq!(deck.add(song(), "someone else", 0), Err(NoAdd::Full));
    assert!(deck.remove(2, "person0") && !deck.remove(3, "person1") && deck.remove(3, "dj"));
    deck.add(song(), "person4", 0).unwrap_err();
    assert_eq!(deck.add(song(), "person4", 0), Err(NoAdd::TheirShare));
    deck.add(song(), "someone else", 0).unwrap();
}

/// Made from the number before, the same each time.
pub(super) struct Dice(pub u64);

impl Dice {
    pub fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
        (self.0 >> 33) as usize % most
    }
    pub fn one<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())].clone()
    }
    /// An object with some of these keys, each with something that may or may not belong there.
    pub fn json(&mut self, keys: &[&str], deep: usize) -> Json {
        let count = self.below(8);
        Json::Map(crate::json::Map((0..count).map(|_| (self.one(keys).into(), self.any(keys, deep))).collect()))
    }
    fn any(&mut self, keys: &[&str], deep: usize) -> Json {
        const SEED: &str = "abababababababababababababababababababababababababababababababab";
        match self.below(14) {
            0 => Json::Null,
            1 => (self.below(2) == 1).into(),
            2 => self.one(&[0, 1, 1, 2, -1, i64::MAX, i64::MIN, 1 << 40]).into(),
            3 => self.one(&[1.0, -0.5, 1e300]).into(),
            4..9 => self.one(&["me", "ann", "", "one", SEED, "voice", "stage", "\u{202e}\u{1f600}", "0123456789abcdefABCDEF"]).into(),
            9 => "x".repeat(self.below(5_000)).into(),
            10 | 11 if deep > 0 => (0..self.below(4)).map(|_| self.any(keys, deep - 1)).collect::<Vec<_>>().into(),
            _ if deep > 0 => self.json(keys, deep - 1),
            _ => 1.into(),
        }
    }
}

const ACCOUNT: &str = "024fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5";

#[test]
fn a_call_is_sealed_under_the_circles_newest_key_or_the_blends() {
    let none = || CircleKeys::read("", "", 0).unwrap();
    let (mut circles, mut blends) = (none(), BlendKeys::default());
    let alone = Channel::of_group("g", "x");
    let sealed = alone.seal(&circles, &blends, b"hello").unwrap();
    assert_eq!(alone.open(&circles, &blends, &sealed, 0), Opened::Said(b"hello".into()));
    assert_eq!(alone.open(&circles, &blends, &sealed[1..], 0), Opened::Nothing);
    assert_eq!(Channel::of_group("h", "x").open(&circles, &blends, &sealed, 0), Opened::Nothing);

    // A circle whose key was changed: whoever has the space's own key alone neither hears nor is heard.
    let account = crate::crypto::new_key();
    let by = crate::crypto::public_key(&account).unwrap();
    let (circle, admins) = ("ab".repeat(32), [crate::crypto::name_of(&by).unwrap()]);
    let ours = Channel { circle: Some(circle.clone()), ..alone.clone() };
    let whole = |circles: &CircleKeys, blends: &BlendKeys, bytes: &[u8], now| ours.open(circles, blends, bytes, now);
    let first = ours.seal(&circles, &blends, b"first").unwrap();
    assert_eq!(whole(&circles, &blends, &first, 0), Opened::Said(b"first".into()));
    let of = Circle { seed: &circle, key: &[7; 32], admins: &admins, generation: 1 };
    let draft = circles.new_key(&of, &by, 0).unwrap();
    let signature = crate::crypto::sign(&account, draft.words().as_bytes()).unwrap();
    let before = none();
    circles.made(draft, &signature, 0).unwrap();
    let newer = ours.seal(&circles, &blends, b"newer").unwrap();
    assert_eq!(whole(&circles, &blends, &newer, 0), Opened::Said(b"newer".into()));
    assert_eq!(whole(&before, &blends, &newer, 0), Opened::KeyWanted);
    assert_eq!(whole(&circles, &blends, &first, 86_400_000 * 365), Opened::Nothing);
    // One that is known of and not held: nothing is said under the last.
    circles.hint(&circle, 2, 0);
    assert_eq!(ours.seal(&circles, &blends, b"last"), None);

    let blend = Channel { circle: Some(circle), blend: true, ..alone.clone() };
    assert_eq!(blend.seal(&circles, &blends, b"x"), None);
    blends.take(&blend.seed, 1, &[9; 32], false, 0);
    let sealed = blend.seal(&circles, &blends, b"both").unwrap();
    assert_eq!(blend.open(&circles, &blends, &sealed, 0), Opened::Said(b"both".into()));
    assert_eq!(blend.open(&circles, &BlendKeys::default(), &sealed, 0), Opened::KeyWanted);
    // A circle that was taken out of the blend has the space's own key yet.
    let old = alone.seal(&circles, &blends, b"plain").unwrap();
    assert_eq!(blend.open(&circles, &blends, &old, 0), Opened::Nothing);
}

#[test]
fn a_song_that_came_with_no_name_is_given_the_one_that_is_looked_up() {
    let track = "4uLU6hMCjMI75M1A2tKUQC";
    let cover = "ab".repeat(20);
    let page = json!({"title": "A song", "thumbnail_url": format!("https://image-cdn-ak.spotifycdn.com/image/{cover}")});
    let named = Song::looked_up(track, &page);
    assert_eq!((named.track.as_str(), named.title.as_str(), named.cover.as_str()), (track, "A song", cover.as_str()));
    assert_eq!(
        Song::looked_up(track, &json!({"title": 1, "thumbnail_url": "https://elsewhere.example/x.png"})),
        Song { track: track.into(), ..Song::default() }
    );

    let bare = Song { track: track.into(), length: 5_000, ..Song::default() };
    let mut deck = Deck::new("me", false);
    let (first, press) = deck.add(bare.clone(), "me", 0).unwrap();
    assert_eq!(press, Some(Press::Play(track.into())));
    let (second, _) = deck.add(bare, "ann", 0).unwrap();
    deck.known(first, &named);
    deck.known(second, &named);
    // What Spotify itself said of the one that plays is kept.
    assert_eq!(deck.now.as_ref().map(|it| (&it.song.title, it.song.length)), Some((&"A song".into(), 5_000)));
    assert_eq!(deck.queue.songs[0].song, named);
    deck.known(first, &Song { title: "Another".into(), ..named.clone() });
    assert_eq!(deck.now.unwrap().song.title, "A song");
}

#[test]
fn anyone_in_the_call_works_the_queue_and_takes_out_only_their_own() {
    let song = |of: &str| json!({"w": "add", "x": json!({"t": of.repeat(22), "n": of})});
    let mut deck = Deck::new("me", false);
    assert_eq!(deck.asked("ann", &song("a"), 0), Some(Press::Play("a".repeat(22))));
    for of in ["b", "c", "d"] {
        assert_eq!(deck.asked("bob", &song(of), 0), None);
    }
    let titles = |deck: &Deck| deck.queue.songs.iter().map(|it| it.song.title.clone()).collect::<String>();
    let id = |deck: &Deck, at: usize| deck.queue.songs[at].id;
    deck.asked("ann", &json!({"w": "mv", "e": id(&deck, 2), "i": 0}), 0);
    assert_eq!(titles(&deck), "dbc");
    deck.asked("ann", &json!({"w": "rm", "e": id(&deck, 0)}), 0);
    assert_eq!(titles(&deck), "dbc");
    deck.asked("bob", &json!({"w": "rm", "e": id(&deck, 0)}), 0);
    // Whoever plays the music takes out any.
    deck.asked("me", &json!({"w": "rm", "e": id(&deck, 1)}), 0);
    assert_eq!(titles(&deck), "b");
    assert_eq!(deck.asked("ann", &json!({"w": "pause"}), 1), Some(Press::Pause));
    assert_eq!(deck.asked("ann", &json!({"w": "play"}), 2), Some(Press::Resume));
    assert_eq!(deck.asked("ann", &json!({"w": "skip"}), 3), Some(Press::Play("b".repeat(22))));
    assert_eq!(deck.asked("ann", &json!({"w": "skip"}), 4), Some(Press::Pause));
    assert_eq!(deck.asked("ann", &json!({"w": "skip"}), 5), None);
}

#[test]
fn only_music_of_the_queue_is_paused_with_it() {
    let track = "a".repeat(22);
    let mut deck = Deck::new("me", false);
    assert!(!deck.ours_playing());
    deck.add(Song { track: track.clone(), ..Song::default() }, "me", 0).unwrap();
    assert!(deck.ours_playing());
    // Spotify is gone: the song is still the one that is on, and resumed once it is back.
    deck.stopped();
    assert!(!deck.ours_playing() && deck.now.is_some());
    assert_eq!(deck.resume(1), Some(Press::Resume));
}

#[test]
fn a_song_goes_on_between_two_words_of_it_and_no_further_than_its_end() {
    let song = |length| Queued { id: 1, song: Song { length, ..Song::default() }, by: "me".into() };
    let mut it = State { now: Some(song(10_000)), position: 4_000, playing: true, at: 1_000, ..State::default() };
    assert_eq!([0, 1_000, 3_000, 90_000].map(|now| it.place(now)), [3_000, 4_000, 6_000, 10_000]);
    it.now = Some(song(0));
    assert_eq!(it.place(90_000), 93_000);
    it.playing = false;
    assert_eq!(it.place(90_000), 4_000);
}

#[test]
fn nothing_that_is_read_breaks_the_readers() {
    let mut dice = Dice(3);
    let keys = ["s", "n", "m", "o", "k", "g", "c", "b", "a", "t", "i", "l", "p", "w", "q", "by", "now", "x", "e", "title", "artist", "thumbnail_url"];
    let mut deck = Deck::new("me", true);
    for now in 0..20_000 {
        let it = dice.json(&keys, 3);
        if let Some(channel) = Channel::read_whole(&it) {
            assert_eq!(Channel::read_whole(&channel.whole_json()), Some(channel));
        }
        if let Some(state) = State::read(&it, 0) {
            assert!(state.next.len() <= super::music::SONGS && state.place(i64::MAX) >= 0);
            state.write();
        }
        deck.asked("ann", &it, now);
        deck.heard(&Heard::read(&it), now);
        Song::looked_up("x", &it);
        // Links and pasted words, cut and joined anywhere.
        let parts = [
            "https://satellite.im/join/#",
            "#",
            ".",
            "ab",
            ACCOUNT,
            "\u{e9}",
            "%",
            "=",
            "stage",
            "spotify:track:",
            "open.spotify.com/track/",
            "a=rtpmap:111 opus/48000/2\r\n",
            "a=fmtp:",
        ];
        let mut words: String = (0..dice.below(12)).map(|_| dice.one(&parts)).collect();
        if dice.below(2) == 0 {
            words.insert_str(0, &format!("https://satellite.im/join/#{}", "ab".repeat(32)));
        }
        Channel::from_link(&words);
        song_in(&words);
        best_opus(&words, 128, true);
    }
}

#[test]
fn songs_can_be_matched_by_the_title_a_computer_gives_them() {
    for (a, b, same) in [
        ("Never Gonna Give You Up", "never gonna give you up (2022 Remaster)", true),
        ("Señorita", "Señorita", true),
        ("One - Live", "One", true),
        ("One", "Two", false),
        ("!!!", "!!!", true),
        ("!!!", "???", false),
        ("漢字", "漢字", true),
    ] {
        assert_eq!(super::music::same_title(a, b), same);
    }
}

#[test]
fn opus_keeps_the_released_mixed_case_mapping() {
    // v0.16.6 uplink_voice/media.dart highestOpus, with existing fmtp parameters.
    let sdp = "a=RTPMAP:111 OPUS/48000/2\r\na=fmtp:111 side=1;stereo=0\r\n";
    let wanted = concat!(
        "a=RTPMAP:111 OPUS/48000/2\r\n",
        "a=fmtp:111 side=1;stereo=1;minptime=10;useinbandfec=1;sprop-stereo=1;",
        "maxaveragebitrate=128000;maxplaybackrate=48000;cbr=1;usedtx=0\r\n"
    );
    assert_eq!(best_opus(sdp, 128, true), wanted);
    assert_eq!(best_opus(wanted, 128, true), wanted);
}
