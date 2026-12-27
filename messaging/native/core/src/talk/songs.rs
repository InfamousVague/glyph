//! Spotify's buttons, and what the queue looks like after each press.
use super::music::{Deck, Heard, NoAdd, Press, Song, State, is_cover, is_track, song_in};
use crate::json::Json;
use crate::running::Core;
use crate::{calls, names, wire};

names! { pub enum SongButton { Play, Pause, Resume } }
wire! {
    pub struct DeckChange {
        pub state: State,
        pub ours: bool,
        pub button: Option<SongButton>,
        pub track: Option<String>,
        pub added: Option<i64>,
        pub why: Option<NoAdd>,
    }
}

fn change(deck: &Deck, now: i64, press: Option<Press>) -> DeckChange {
    let (button, track) = match press {
        Some(Press::Play(track)) => (Some(SongButton::Play), Some(track)),
        Some(Press::Pause) => (Some(SongButton::Pause), None),
        Some(Press::Resume) => (Some(SongButton::Resume), None),
        None => (None, None),
    };
    DeckChange { state: deck.state(now, None), ours: deck.ours_playing(), button, track, added: None, why: None }
}

calls! {
    now {
        pub fn song_id(text: &str) -> Option<String> { song_in(text).map(Into::into) }
        pub fn song_track(track: &str) -> bool { is_track(track) }
        pub fn song_cover(cover: &str) -> bool { is_cover(cover) }
        pub fn song_missing(title: &str, track: &str) -> Option<String> {
            title.is_empty().then(|| track.to_owned())
        }
        pub fn song_resolved(current: bool, added: Option<i64>, title: &str) -> Option<i64> {
            added.filter(|_| current && !title.is_empty())
        }
        pub fn song_lookup(track: &str, data: &str) -> Song { Song::looked_up(track, &Json::read(data).unwrap_or(Json::Null)) }
        pub fn song_read(data: &str, named: bool) -> Option<Song> { Song::read(&Json::read(data)?, named) }
        pub fn song_write(song: Song) -> String { song.json().to_string() }
        pub fn song_load(data: &str) -> Heard { Heard::read(&Json::read(data).unwrap_or(Json::Null)) }
        pub fn song_ad(heard: Heard) -> bool { heard.ad() }
        pub fn song_loaded(heard: Heard) -> Option<String> { heard.track().map(Into::into) }
        pub fn song_state(data: &str, now: i64) -> Option<State> { State::read(&Json::read(data)?, now) }
        pub fn song_say(state: State) -> String { state.write().to_string() }
        pub fn song_place(state: State, now: i64) -> i64 { state.place(now) }
    }
    turn {
        pub fn deck_begin(core: &mut Core, call: u32, me: &str, opens: bool) {
            if let Some(it) = core.talk.calls.get_mut(&call) { it.deck = Some(Deck::new(me, opens)); }
        }
        pub fn deck_end(core: &mut Core, call: u32) {
            if let Some(it) = core.talk.calls.get_mut(&call) { it.deck = None; }
        }
        pub fn deck_heard(core: &mut Core, call: u32, heard: Option<Heard>, now: i64) -> Option<DeckChange> {
            let deck = core.talk.calls.get_mut(&call)?.deck.as_mut()?;
            let press = match heard {
                Some(it) => deck.heard(&it, now),
                None => { deck.stopped(); None }
            };
            Some(change(deck, now, press))
        }
        pub fn deck_ask(core: &mut Core, call: u32, from: &str, data: &str, now: i64) -> Option<DeckChange> {
            let deck = core.talk.calls.get_mut(&call)?.deck.as_mut()?;
            let packet = Json::read(data)?;
            let press = deck.asked(from, &packet, now);
            Some(change(deck, now, press))
        }
        pub fn deck_add(core: &mut Core, call: u32, by: &str, song: Song, now: i64) -> Option<DeckChange> {
            let deck = core.talk.calls.get_mut(&call)?.deck.as_mut()?;
            let (added, why, press) = match deck.add(song, by, now) {
                Ok((id, press)) => (Some(id), None, press),
                Err(why) => (None, Some(why), None),
            };
            Some(DeckChange { added, why, ..change(deck, now, press) })
        }
        pub fn deck_known(core: &mut Core, call: u32, id: i64, song: Song, now: i64) -> Option<DeckChange> {
            let deck = core.talk.calls.get_mut(&call)?.deck.as_mut()?;
            deck.known(id, &song);
            Some(change(deck, now, None))
        }
    }
}

#[test]
fn unnamed_tracks_are_resolved_only_on_the_adding_deck() {
    assert_eq!(song_missing("", "abc").as_deref(), Some("abc"));
    assert_eq!(song_missing(" ", "abc"), None);
    assert_eq!(song_resolved(false, Some(8), "name"), None);
    assert_eq!(song_resolved(true, Some(8), ""), None);
    assert_eq!(song_resolved(true, None, "name"), None);
    assert_eq!(song_resolved(true, Some(8), "name"), Some(8));
}
