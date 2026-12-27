//! Music one person plays to a call from their Spotify: whose songs wait, what plays next, and what the others are told of
//! it. A song is known by its number at Spotify and nothing else of it is believed: no address from the room is opened.
use crate::json::{Json, Map};
use crate::names;
use crate::text::{is_gap, units};

/// The most songs waiting, and the most of them one person's.
pub const SONGS: usize = 100;
pub const SONGS_EACH: usize = 20;
const TITLE: usize = 70;
const ARTIST: usize = 50;
/// The most one message about the music holds, well under what a relay carries.
const LONGEST: usize = 56 * 1024;
/// The longest a song can say it is.
const HALF_DAY: i64 = 12 * 60 * 60 * 1000;

names! {
    /// Why a song was not added.
    pub enum SongRefusal { NotASong, Full, TheirShare }
    /// What is wrong where the music comes from.
    pub enum SongTrouble { Closed, Denied, Silent, Failed, Song, Sound, Unstarted, System, Absent }
}
pub use SongEntry as Queued;
pub use SongInfo as Song;
pub use SongRefusal as NoAdd;

pub type Trouble = SongTrouble;
impl Trouble {
    const WORDS: [&str; 9] = ["closed", "denied", "silent", "failed", "song", "sound", "unstarted", "system", "absent"];

    pub fn word(self) -> &'static str {
        Self::WORDS[self as usize]
    }
    pub fn of(word: &str) -> Option<Self> {
        Some(Self::ALL[Self::WORDS.iter().position(|one| *one == word)?])
    }
}

pub(super) fn is_track(text: &str) -> bool {
    text.len() == 22 && text.bytes().all(|c| c.is_ascii_alphanumeric())
}
pub(super) fn is_cover(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// The number of the cover at an address, where that is one of Spotify's own picture servers.
fn cover_of(address: &str) -> Option<&str> {
    let (host, cover) = address.strip_prefix("https://")?.split_once("/image/")?;
    let place = host.strip_prefix("image-cdn-").and_then(|rest| rest.strip_suffix(".spotifycdn.com"));
    let theirs = host == "i.scdn.co" || place.is_some_and(|it| (1..=4).contains(&it.len()) && it.bytes().all(|c| c.is_ascii_lowercase()));
    (theirs && is_cover(cover)).then_some(cover)
}

/// Words on one line, without what turns the direction of a text, at most `most` units long.
fn words(said: Option<&Json>, most: usize) -> String {
    let Some(said) = said.and_then(Json::text) else { return String::new() };
    let hidden = |c: char| is_gap(c) || c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    // Nothing is looked at past what could be kept, however long what came is.
    let line = units::cut(&said, most * 8).split(hidden).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
    units::cut(&line, most).trim_end().into()
}

/// A length of time in milliseconds, 0 for anything else.
fn span(said: Option<&Json>, most: i64) -> i64 {
    said.and_then(Json::real).map_or(0, |it| (it as i64).clamp(0, most))
}

/// The song a pasted link or address is of.
pub fn song_in(pasted: &str) -> Option<&str> {
    let text = units::trim(pasted);
    (text.len() <= 500).then_some(())?;
    let track = if let Some(track) = text.strip_prefix("spotify:track:") {
        track
    } else {
        let rest = text.split_once("://").map_or(Some(text), |(scheme, rest)| matches!(scheme, "https" | "http").then_some(rest))?;
        let path = rest.strip_prefix("open.spotify.com/")?.split(['?', '#']).next()?;
        let mut parts = path.split('/').filter(|part| !part.is_empty()).peekable();
        parts.next_if(|part| is_tongue(part));
        (parts.next() == Some("track")).then_some(())?;
        parts.next().filter(|_| parts.next().is_none())?
    };
    is_track(track).then_some(track)
}

/// `intl-de` or `intl-pt-br`, which some of its links have.
fn is_tongue(part: &str) -> bool {
    let two = |part: &str| part.len() == 2 && part.bytes().all(|c| c.is_ascii_lowercase());
    part.strip_prefix("intl-").is_some_and(|rest| rest.split_once('-').map_or(two(rest), |(tongue, land)| two(tongue) && two(land)))
}

crate::wire! {
    /// A song, and what Spotify says of it as far as that is known.
    pub struct SongInfo {
        /// Empty for one that was chosen by hand on a computer whose Spotify names none.
        pub track: String,
        pub title: String,
        pub artist: String,
        /// The number of its picture.
        pub cover: String,
        pub length: i64,
    }
}
#[allow(clippy::derivable_impls)] // not by wire!
impl Default for Song {
    fn default() -> Self {
        Self { track: String::new(), title: String::new(), artist: String::new(), cover: String::new(), length: 0 }
    }
}

impl Song {
    /// What Spotify's own page of what a link is says of `track`.
    pub fn looked_up(track: &str, said: &Json) -> Self {
        let cover = said.get("thumbnail_url").and_then(Json::str).and_then(cover_of).unwrap_or_default();
        Self { track: track.into(), title: words(said.get("title"), TITLE), cover: cover.into(), ..Self::default() }
    }

    /// `named`: a title alone is enough.
    pub fn read(j: &Json, named: bool) -> Option<Self> {
        let title = words(j.get("n"), TITLE);
        let track = match j.get("t") {
            None | Some(Json::Null) if named && !title.is_empty() => "",
            track => track?.str().filter(|it| is_track(it))?,
        };
        let cover = j.get("c").and_then(Json::str).filter(|it| is_cover(it)).unwrap_or_default();
        Some(Self { track: track.into(), title, artist: words(j.get("a"), ARTIST), cover: cover.into(), length: span(j.get("l"), HALF_DAY) })
    }

    fn write(&self, out: &mut Map, bare: bool) {
        let more = if bare { ["", ""] } else { [self.artist.as_str(), self.cover.as_str()] };
        for (key, word) in [("t", self.track.as_str()), ("n", &self.title), ("a", more[0]), ("c", more[1])] {
            if !word.is_empty() {
                out.set(key, word);
            }
        }
        if self.length > 0 && !bare {
            out.set("l", self.length);
        }
    }
    pub fn json(&self) -> Json {
        let mut out = Map::default();
        self.write(&mut out, false);
        out.into()
    }
}

crate::wire! {
    /// A song in the queue: its own number there, never used twice, and who added it.
    pub struct SongEntry {
        pub id: i64,
        pub song: Song,
        pub by: String,
    }
}

/// The songs that wait, which only the device that plays them holds.
#[derive(Debug, Default)]
pub struct Queue {
    pub songs: Vec<Queued>,
    last: i64,
}

impl Queue {
    pub fn add(&mut self, song: Song, by: &str) -> Result<i64, NoAdd> {
        if !is_track(&song.track) {
            return Err(NoAdd::NotASong);
        }
        room_for(&self.songs, by)?;
        self.last += 1;
        self.songs.push(Queued { id: self.last, song, by: by.into() });
        Ok(self.last)
    }

    fn at(&self, id: i64) -> Option<usize> {
        self.songs.iter().position(|one| one.id == id)
    }
    /// Who plays the music takes any song out, and everyone else their own.
    fn remove(&mut self, id: i64, by: &str, plays: bool) -> bool {
        let at = self.at(id).filter(|at| plays || self.songs[*at].by == by);
        at.map(|at| self.songs.remove(at)).is_some()
    }
    /// 0 is next to play.
    fn put(&mut self, id: i64, place: i64) -> bool {
        let Some(from) = self.at(id) else { return false };
        let to = place.clamp(0, self.songs.len() as i64 - 1) as usize;
        let one = self.songs.remove(from);
        self.songs.insert(to, one);
        from != to
    }
}

/// Whether `by` may add one more to these.
pub fn room_for(songs: &[Queued], by: &str) -> Result<(), NoAdd> {
    if songs.len() >= SONGS {
        return Err(NoAdd::Full);
    }
    let theirs = songs.iter().filter(|one| one.by == by).count();
    if theirs < SONGS_EACH { Ok(()) } else { Err(NoAdd::TheirShare) }
}

crate::wire! {
    /// What plays and what waits, as it is told to the call: all of it, every time.
    pub struct SongState {
        pub now: Option<Queued>,
        /// Where it was, and whether it played, `at` this moment of this device's clock.
        pub position: i64,
        pub playing: bool,
        pub at: i64,
        pub next: Vec<Queued>,
        pub trouble: Option<Trouble>,
    }
}
pub type State = SongState;
#[allow(clippy::derivable_impls)] // not by wire!
impl Default for SongState {
    fn default() -> Self {
        Self { now: None, position: 0, playing: false, at: 0, next: Vec::new(), trouble: None }
    }
}

impl State {
    /// Where it is by now, no further than its end.
    pub fn place(&self, now: i64) -> i64 {
        let length = self.now.as_ref().map_or(0, |one| one.song.length);
        let place = if self.playing { self.position + (now - self.at) } else { self.position };
        place.clamp(0, if length > 0 { length } else { i64::MAX })
    }

    /// People are named once and pointed at. A queue too long to say whole goes without all but its titles.
    pub fn write(&self) -> Json {
        let full = self.said(false);
        if full.to_string().len() <= LONGEST { full } else { self.said(true) }
    }
    fn said(&self, bare: bool) -> Json {
        let mut people: Vec<String> = Vec::new();
        let mut one = |of: &Queued, bare| {
            let at = people.iter().position(|id| *id == of.by).unwrap_or_else(|| {
                people.push(of.by.clone());
                people.len() - 1
            });
            let mut out = Map(vec![("i".into(), of.id.into()), ("b".into(), (at as i64).into())]);
            of.song.write(&mut out, bare);
            Json::Map(out)
        };
        let mut out = Map::default();
        if let Some(now) = &self.now {
            out.set("now", one(now, false));
        }
        out.set("p", self.position);
        if self.playing {
            out.set("g", 1);
        }
        if let Some(trouble) = self.trouble {
            out.set("w", trouble.word());
        }
        out.set("q", self.next.iter().take(SONGS).map(|of| one(of, bare)).collect::<Vec<_>>());
        out.set("by", people);
        out.into()
    }

    /// One that came at `at`. What is wrong in it is left out, and no more is read than a queue can hold.
    pub fn read(j: &Json, at: i64) -> Option<Self> {
        let (waiting, people) = (j.get("q")?.list()?, j.get("by")?.list()?);
        let is_name = |it: &&str| (1..=80).contains(&it.len()) && it.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'));
        let one = |j: &Json, named| {
            let id = j.get("i")?.int().filter(|id| (1..=0x7fff_ffff).contains(id))?;
            let by = people.iter().take(SONGS + 1).nth(usize::try_from(j.get("b")?.int()?).ok()?)?;
            Some(Queued { id, song: Song::read(j, named)?, by: by.str().filter(is_name).unwrap_or_default().into() })
        };
        let now = j.get("now").and_then(|it| one(it, true));
        let mut next: Vec<Queued> = Vec::new();
        for song in waiting.iter().take(SONGS).filter_map(|it| one(it, false)) {
            if next.iter().chain(&now).all(|had| had.id != song.id) {
                next.push(song);
            }
        }
        let playing = now.is_some() && j.get("g").and_then(Json::real) == Some(1.0);
        let trouble = j.get("w").and_then(Json::str).and_then(Trouble::of);
        Some(Self { now, position: span(j.get("p"), HALF_DAY), playing, at, next, trouble })
    }
}

crate::wire! {
    /// What Spotify on this computer says it is doing.
    pub struct SongHeard {
        pub playing: bool,
        pub stopped: bool,
        /// What is loaded, as Spotify names it. Windows' says no name, only a title, an artist and mostly a length.
        pub uri: String,
        pub title: String,
        pub artist: String,
        pub cover: String,
        pub length: i64,
        pub position: i64,
    }
}
pub type Heard = SongHeard;

impl Heard {
    pub fn read(j: &Json) -> Self {
        let state = j.get("state").and_then(Json::str).unwrap_or_default();
        let text = |key| j.get(key).and_then(Json::str).unwrap_or_default();
        let time = |key| span(j.get(key), 2 * HALF_DAY);
        Self {
            playing: state == "playing",
            stopped: !matches!(state, "playing" | "paused"),
            uri: if units::length(text("id")) < 400 { text("id").into() } else { String::new() },
            title: words(j.get("name"), TITLE),
            artist: words(j.get("artist"), ARTIST),
            cover: cover_of(text("art")).unwrap_or_default().into(),
            length: time("length"),
            position: time("position"),
        }
    }

    pub(super) fn track(&self) -> Option<&str> {
        self.uri.strip_prefix("spotify:track:").filter(|it| is_track(it))
    }
    /// An advertisement between songs, which is waited out.
    pub(super) fn ad(&self) -> bool {
        let titled = self.title == "Advertisement" || (!self.title.is_empty() && self.artist == "Spotify");
        if self.uri.is_empty() { titled || (self.title == "Spotify" && self.artist.is_empty()) } else { self.uri.starts_with("spotify:ad:") }
    }
    /// Something a call can be played. A podcast or a file of theirs is not.
    fn is_song(&self) -> bool {
        if self.uri.is_empty() { !self.title.is_empty() } else { self.track().is_some() }
    }
    /// What tells one thing that plays from another.
    fn key(&self) -> String {
        match (self.uri.is_empty(), self.title.is_empty()) {
            (false, _) => self.uri.clone(),
            (true, true) => String::new(),
            _ => format!("{}\0{}\0{}", self.title, self.artist, self.length / 1000),
        }
    }
    fn song(&self) -> Song {
        let [track, title, artist, cover] = [self.track().unwrap_or_default(), &self.title, &self.artist, &self.cover].map(str::to_owned);
        Song { track, title, artist, cover, length: self.length }
    }
}

/// Whether two titles are one song's, as far as titles tell: capitals, marks, and what follows a dash or a bracket
/// ("Remastered", "feat.") count for nothing.
pub fn same_title(a: &str, b: &str) -> bool {
    let plain = |title: &str| {
        let title = title.to_lowercase();
        let dash = title.match_indices(['-', '–', '—']).map(|(at, dash)| (at, &title[at + dash.len()..]));
        let dash = dash.filter(|(at, rest)| title[..*at].ends_with(is_gap) && rest.starts_with(is_gap)).map(|(at, _)| at);
        let end = dash.chain(title.find(['(', '['])).min().unwrap_or(title.len());
        title[..end].chars().filter(|c| c.is_alphanumeric()).collect::<String>()
    };
    let (x, y) = (plain(a), plain(b));
    if x.is_empty() || y.is_empty() {
        return a.trim().to_lowercase() == b.trim().to_lowercase();
    }
    // One of them may have been cut short.
    let starts = |x: &str, y: &str| units::length(x) > 50 && y.starts_with(x);
    x == y || starts(&x, &y) || starts(&y, &x)
}

/// A button to press in Spotify.
#[derive(Clone, Debug, PartialEq)]
pub enum Press {
    Play(String),
    Pause,
    Resume,
}

/// How long Spotify has to begin a song it was asked for.
const SETTLES: i64 = 6_000;
/// A song this near its end is over when anything else plays, and where no length is known one that played this long is.
const NEAR_END: i64 = 3_000;
const UNTIMED: i64 = 30_000;
/// After the queue's end what Spotify begins by itself is paused for this long, so often.
const HOLDS: i64 = 6_000;
const HOLDS_MOST: u32 = 2;
/// Where asking may only show a song: it is asked to play after the first, and the person is told after the second.
const NUDGE: i64 = 3_000;
const UNSTARTED: i64 = 9_000;
/// After so many songs in a row that would not play it stops.
const FAILS_MOST: u32 = 3;

/// The device that plays the music. Told what Spotify says about once a second, it says which button to press.
///
/// A song that ends is followed by the next, and after the last Spotify is paused, or it would play the call songs of its
/// own. The person's own hand in Spotify is never fought: what they choose there is what plays, and the queue goes on after
/// it.
#[derive(Debug, Default)]
pub struct Deck {
    me: String,
    /// Asking for a song may only show it in Spotify, as on Windows, where it is opened as a link.
    opens: bool,
    pub queue: Queue,
    pub now: Option<Queued>,
    position: i64,
    playing: bool,
    by_hand: bool,
    couldnt: bool,
    /// Spotify showed the song and did not begin it: the person is asked to press play there.
    unstarted: bool,
    /// When the song that is to play was asked for, and what was loaded then and where in it that was. Until it begins,
    /// what Spotify says is of the one before.
    asked_at: Option<i64>,
    before: String,
    before_at: i64,
    nudged: bool,
    hushed: bool,
    /// What Spotify calls the song that plays, since when, and where it last was.
    heard_as: Option<String>,
    since: Option<i64>,
    last_at: i64,
    ended_at: Option<i64>,
    held: u32,
    failed: u32,
}

impl Deck {
    pub fn new(me: &str, opens: bool) -> Self {
        Self { me: me.into(), opens, ..Self::default() }
    }

    /// Whether a song of the queue plays: only then does ending the music pause Spotify.
    pub fn ours_playing(&self) -> bool {
        self.now.is_some() && self.playing && !self.by_hand
    }

    /// `trouble`: what is wrong with Spotify itself, which comes before what the deck knows.
    pub fn state(&self, now: i64, trouble: Option<Trouble>) -> State {
        let own = if self.unstarted { Some(Trouble::Unstarted) } else { self.couldnt.then_some(Trouble::Song) };
        let next = self.queue.songs.clone();
        State { now: self.now.clone(), position: self.position, playing: self.playing, at: now, next, trouble: trouble.or(own) }
    }

    /// Spotify refused a button or is gone.
    pub fn stopped(&mut self) {
        self.playing = false;
    }

    /// What someone in the call asked for (`do`).
    pub fn asked(&mut self, from: &str, j: &Json, now: i64) -> Option<Press> {
        let number = |key| j.get(key).and_then(Json::int);
        match j.get("w")?.str()? {
            "add" => return self.add(Song::read(j.get("x")?, false)?, from, now).ok()?.1,
            "rm" => _ = self.remove(number("e")?, from),
            "mv" => _ = self.put(number("e")?, number("i")?),
            "skip" => return self.skip(now),
            "pause" => return self.pause(),
            "play" => return self.resume(now),
            _ => {}
        }
        None
    }

    /// The number it got, and what to press: it plays at once where nothing does.
    pub fn add(&mut self, song: Song, by: &str, now: i64) -> Result<(i64, Option<Press>), NoAdd> {
        let id = self.queue.add(song, by)?;
        Ok((id, if self.now.is_none() { Some(self.advance(now)) } else { None }))
    }
    pub fn remove(&mut self, id: i64, by: &str) -> bool {
        self.queue.remove(id, by, by == self.me)
    }
    pub fn put(&mut self, id: i64, place: i64) -> bool {
        self.queue.put(id, place)
    }
    /// What was found out about a song that came with no title.
    pub fn known(&mut self, id: i64, song: &Song) {
        if let Some(one) = self.now.as_mut().filter(|one| one.id == id && one.song.title.is_empty()) {
            one.song = Song { length: one.song.length, ..song.clone() };
        }
        if let Some(at) = self.queue.at(id) {
            self.queue.songs[at].song = song.clone();
        }
    }

    pub fn skip(&mut self, now: i64) -> Option<Press> {
        (self.now.is_some() || !self.queue.songs.is_empty()).then(|| self.advance(now))
    }
    pub fn pause(&mut self) -> Option<Press> {
        let stops = self.now.is_some() && self.playing;
        stops.then(|| {
            self.playing = false;
            Press::Pause
        })
    }
    /// The paused song goes on, or the next begins.
    pub fn resume(&mut self, now: i64) -> Option<Press> {
        let Some(song) = &self.now else { return self.skip(now) };
        let track = song.song.track.clone();
        if self.unstarted {
            self.asked_at = Some(now);
            (self.nudged, self.hushed, self.unstarted, self.playing) = (false, false, false, true);
            return Some(Press::Play(track));
        }
        (!std::mem::replace(&mut self.playing, true)).then_some(Press::Resume)
    }

    /// The next of the queue, or Spotify paused.
    fn advance(&mut self, now: i64) -> Press {
        self.now = (!self.queue.songs.is_empty()).then(|| self.queue.songs.remove(0));
        (self.before_at, self.last_at, self.position) = (self.last_at, 0, 0);
        (self.since, self.heard_as) = (None, None);
        (self.by_hand, self.nudged, self.hushed, self.unstarted) = (false, false, false, false);
        self.playing = self.now.is_some();
        self.asked_at = self.playing.then_some(now);
        self.ended_at = (!self.playing).then_some(now);
        match &self.now {
            Some(song) => Press::Play(song.song.track.clone()),
            None => {
                self.held = 0;
                Press::Pause
            }
        }
    }

    pub fn heard(&mut self, it: &Heard, now: i64) -> Option<Press> {
        if self.asked_at.is_none() {
            self.before = it.key();
        }
        let Some(song) = self.now.clone() else {
            self.last_at = it.position;
            if it.playing && self.ended_at.is_some_and(|at| now - at < HOLDS) && self.held < HOLDS_MOST {
                self.held += 1;
                return Some(Press::Pause);
            }
            if it.playing && !it.ad() && it.is_song() {
                self.take(it, now);
            }
            return None;
        };
        if it.ad() {
            self.playing = it.playing;
            self.asked_at = self.asked_at.map(|_| now);
            return None;
        }
        if let Some(asked) = self.asked_at {
            if self.is_asked(it, &song.song) && (!self.opens || it.playing) {
                self.began(it, now);
            } else if self.opens {
                return self.shown(it, now, now - asked);
            } else if now - asked < SETTLES {
                return None;
            } else if it.track() == Some(&song.song.track) && !it.stopped {
                self.began(it, now);
            } else {
                return self.would_not_play(it, now);
            }
        }

        let length = if song.song.length > 0 { song.song.length } else { it.length };
        let ending = self.since.is_some_and(|since| if length > 0 { self.last_at >= length - NEAR_END } else { now - since >= UNTIMED });
        let key = it.key();
        if !key.is_empty() && self.heard_as.as_ref() == Some(&key) {
            // It stopped at its end, or began again from it, as it does where repeat is on.
            let over = it.stopped || (!it.playing && it.position == 0) || (it.position < 3_000 && it.position < self.last_at);
            if ending && length > 0 && over {
                return self.ended(it, now);
            }
            self.goes_on(it, song, now);
            return None;
        }
        if ending || it.stopped || key.is_empty() {
            return self.ended(it, now);
        }
        if it.is_song() {
            self.take(it, now);
        } else {
            // A podcast or a file of their own: the queue waits until play is pressed here.
            (self.now, self.playing, self.ended_at) = (None, false, None);
        }
        None
    }

    /// Whether what Spotify says is the song that was asked for.
    fn is_asked(&self, it: &Heard, song: &Song) -> bool {
        // It must be near its start: the one before, under the same name, is not.
        if it.stopped || !it.is_song() || it.position >= 12_000 {
            return false;
        }
        let other = it.key() != self.before;
        // Spotify keeps some songs under two numbers, and plays the one it may.
        if let Some(track) = it.track() {
            return track == song.track || other;
        }
        let titled = !song.title.is_empty();
        (!titled || same_title(&song.title, &it.title)) && (other || it.position < self.before_at || (it.playing && self.before_at == 0 && titled))
    }

    fn began(&mut self, it: &Heard, now: i64) {
        self.asked_at = None;
        self.before = it.key();
        self.heard_as = Some(it.key());
        (self.failed, self.couldnt, self.unstarted) = (0, false, false);
        (self.since, self.last_at) = (Some(now), 0);
    }

    fn would_not_play(&mut self, it: &Heard, now: i64) -> Option<Press> {
        self.couldnt = true;
        self.before = it.key();
        self.failed += 1;
        if self.failed < FAILS_MOST {
            return Some(self.advance(now));
        }
        (self.now, self.playing, self.asked_at, self.ended_at) = (None, false, None, Some(now));
        (self.failed, self.held) = (0, HOLDS_MOST);
        it.playing.then_some(Press::Pause)
    }

    /// A song that was opened as a link does not play yet: it is asked to once, and then the person is told. Whatever else
    /// plays in its place is paused once, or the call would hear one song under another's name.
    fn shown(&mut self, it: &Heard, now: i64, after: i64) -> Option<Press> {
        if after >= UNSTARTED && !self.unstarted {
            (self.unstarted, self.playing) = (true, false);
        }
        if self.unstarted {
            if it.playing && !self.hushed {
                self.hushed = true;
                return Some(Press::Pause);
            }
            if it.playing && it.is_song() && after >= UNSTARTED + HOLDS {
                self.take(it, now);
            }
            return None;
        }
        (after >= NUDGE && !self.nudged && !it.playing).then(|| {
            self.nudged = true;
            Press::Resume
        })
    }

    fn goes_on(&mut self, it: &Heard, mut song: Queued, now: i64) {
        self.playing = it.playing;
        match self.since {
            // Where no place is said it is counted from the start.
            Some(since) if it.length == 0 && it.position == 0 => {
                if it.playing {
                    self.position = now - since;
                }
            }
            _ => self.position = it.position,
        }
        self.last_at = it.position;
        self.since.get_or_insert(now);
        let known = it.song();
        let of = &mut song.song;
        for (had, known) in [(&mut of.title, known.title), (&mut of.artist, known.artist), (&mut of.cover, known.cover)] {
            if !known.is_empty() {
                *had = known;
            }
        }
        if known.length > 0 {
            of.length = known.length;
        }
        self.now = Some(song);
    }

    fn ended(&mut self, it: &Heard, now: i64) -> Option<Press> {
        self.before = it.key();
        Some(self.advance(now)).filter(|next| *next != Press::Pause || it.playing)
    }

    /// What the person chose in Spotify is what plays.
    fn take(&mut self, it: &Heard, now: i64) {
        self.queue.last += 1;
        self.now = Some(Queued { id: self.queue.last, song: it.song(), by: self.me.clone() });
        self.before = it.key();
        self.heard_as = Some(it.key());
        (self.by_hand, self.couldnt, self.unstarted, self.playing) = (true, false, false, it.playing);
        (self.asked_at, self.ended_at, self.since) = (None, None, Some(now));
        (self.last_at, self.position) = (it.position, it.position);
    }
}
