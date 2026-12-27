//! How an account's devices keep one profile between them: each tells the others a part it changed, and asks for what they have
//! that is newer. All of it goes sealed, by the identity they share. A part goes in pieces, taken in once all are here.
use super::{Part, Profile};
use crate::json;
use crate::json::{Json, Map};
use crate::text::units;
use crate::time::MINUTE;
use std::mem::take;

/// What such a word is, among all that is sent; and where the parts are kept that the others weren't told yet.
pub const KIND: &str = "profile-mine";
pub const UNTOLD: &str = "me_untold";

/// How long a change waits for the next, and how rarely a part is told, or the others are asked, for having been asked: two
/// devices never go on answering each other.
const SOON: i64 = 2_000;
const RARELY: i64 = 30_000;
/// How long nothing more must have come before a device that said it is here is asked, how often that is put off while the
/// room still hands over, and how rarely it is done.
const PAUSE: i64 = 10_000;
const PUT_OFF: u8 = 6;
/// In how many pieces a part may come, how many unfinished parts are waited for, and how many letters are in a piece.
const MOST_PIECES: i64 = 4;
const MOST_HELD: usize = 6;
const MOST_LETTERS: usize = 60_000;

#[derive(Debug, PartialEq)]
pub enum Do {
    /// Tell the account's other devices a part, in these pieces, and say to [`Siblings::told`] whether every one was taken on.
    /// `is_kept`: for those who are away too.
    Tell { part: Part, at: i64, pieces: Vec<Json>, is_kept: bool },
    /// Ask them this, and say to [`Siblings::asked`] whether it was taken on.
    Ask { body: Json, is_kept: bool },
    /// Put the profile and what the account's record has of it together ([`Profile::with_record`]).
    Record,
    /// Keep this under [`UNTOLD`].
    Keep(String),
}

/// A part that comes in pieces: the numbers of those that are here, and all that they said.
struct Pieces {
    part: Part,
    at: i64,
    here: Vec<i64>,
    said: Map,
}

pub struct Siblings {
    untold: [bool; 4],
    /// When a part changed here is told, and when each was told last.
    soon: [Option<i64>; 4],
    told: [Option<i64>; 4],
    has_asked: bool,
    asked_back: Option<i64>,
    pieces: Vec<Pieces>,
    /// The devices that said they are here, when one was last asked for that, and when it is to be: how often that was put off.
    here: Vec<String>,
    asked_here: Option<i64>,
    ask_here: Option<(i64, u8)>,
    out: Vec<Do>,
}

impl Siblings {
    /// `untold`: what is kept under [`UNTOLD`].
    pub fn new(untold: &str) -> Self {
        let untold = Part::ALL.map(|part| untold.split(',').any(|it| it == part.name()));
        let (soon, told, pieces, here) = ([None; 4], [None; 4], vec![], vec![]);
        Self { untold, soon, told, has_asked: false, asked_back: None, pieces, here, asked_here: None, ask_here: None, out: vec![] }
    }

    pub fn todo(&mut self) -> Vec<Do> {
        take(&mut self.out)
    }

    fn set_untold(&mut self, part: Part, on: bool) {
        if self.untold[part as usize] != on {
            self.untold[part as usize] = on;
            let all: Vec<_> = Part::ALL.into_iter().filter(|it| self.untold[*it as usize]).map(Part::name).collect();
            self.out.push(Do::Keep(all.join(",")));
        }
    }

    /// The person changed a part here.
    pub fn changed(&mut self, part: Part, now: i64) {
        self.set_untold(part, true);
        self.soon[part as usize] = Some(now + SOON);
    }

    /// Another device of the account came into the account's room. It is asked, once a run for each device, but only when what
    /// the room hands over with its word is in: what is asked before that is answered with all of it again.
    pub fn is_here(&mut self, device: &str, now: i64) {
        let is_lately = self.asked_here.is_some_and(|at| (0..MINUTE).contains(&(now - at)));
        if is_lately || self.here.len() >= 64 || self.here.iter().any(|it| it == device) {
            return;
        }
        self.here.push(device.into());
        self.ask_here = Some((now + PAUSE, self.ask_here.map_or(0, |it| it.1)));
    }

    pub fn wake(&self) -> Option<i64> {
        self.soon.iter().flatten().copied().chain(self.ask_here.map(|it| it.0)).min()
    }
    /// `is_handing_over`: the account's room still gives this device what it kept.
    pub fn tick(&mut self, profile: &Profile, is_handing_over: bool, now: i64) {
        for part in Part::ALL {
            if self.soon[part as usize].is_some_and(|at| at <= now) {
                self.soon[part as usize] = None;
                self.tell(profile, part, true, now);
                if matches!(part, Part::Words | Part::Notes) {
                    self.out.push(Do::Record);
                }
            }
        }
        let Some((_, waited)) = self.ask_here.filter(|it| it.0 <= now) else { return };
        if is_handing_over && waited < PUT_OFF {
            self.ask_here = Some((now + PAUSE, waited + 1));
            return;
        }
        (self.ask_here, self.asked_here) = (None, Some(now));
        self.ask(profile, true);
    }

    /// A little after the app opened, and every few minutes: what wasn't told is told, and what wasn't asked is asked.
    pub fn catch_up(&mut self, profile: &Profile, now: i64) {
        let is_asking_here = self.ask_here.is_some() || self.asked_here.is_some_and(|at| (0..MINUTE).contains(&(now - at)));
        if !self.has_asked && !is_asking_here {
            self.ask(profile, false);
        }
        for part in Part::ALL {
            if self.untold[part as usize] && self.soon[part as usize].is_none() {
                self.tell(profile, part, true, now);
            }
        }
        self.out.push(Do::Record);
    }

    fn tell(&mut self, profile: &Profile, part: Part, is_kept: bool, now: i64) {
        let at = profile.at(part);
        if at == 0 {
            return;
        }
        self.told[part as usize] = Some(now);
        let pieces = profile.pieces(part);
        let of = pieces.len() as i64;
        let piece = |(n, it): (i64, Json)| {
            let mut body = json!({"m": part.name(), "t": at, "i": n, "of": of}).into_map();
            body.0.extend(it.into_map().0);
            body.into()
        };
        self.out.push(Do::Tell { part, at, pieces: (0..).zip(pieces).map(piece).collect(), is_kept });
    }
    /// Whether a part that was to be told, and kept, was taken on whole. One changed again since is told again.
    pub fn told(&mut self, part: Part, at: i64, went: bool, profile: &Profile) {
        if went && profile.at(part) == at {
            self.set_untold(part, false);
        }
    }

    fn ask(&mut self, profile: &Profile, is_kept: bool) {
        let mut has = Map::default();
        for part in Part::ALL {
            has.set(part.name(), profile.at(part));
        }
        let mut body = json!({"q": has}).into_map();
        if is_kept {
            body.set("k", 1);
        }
        self.out.push(Do::Ask { body: body.into(), is_kept });
    }
    pub fn asked(&mut self, went: bool) {
        self.has_asked |= went;
    }

    /// What another device of the account said. Only what came sealed from this identity itself is given here. True where a
    /// part of the profile was taken.
    pub fn heard(&mut self, body: &Json, profile: &mut Profile, now: i64) -> bool {
        if let Some(it) = &mut self.ask_here {
            it.0 = now + PAUSE;
        }
        match body.get("q").filter(|it| it.map().is_some()) {
            Some(has) => {
                self.answer(has, body.get("k").and_then(Json::int) == Some(1), profile, now);
                false
            }
            None => self.piece(body, profile).is_some_and(|it| profile.take(it.part, it.at, &it.said.into())),
        }
    }

    /// Tells a device what it is behind on, and asks it where it is ahead.
    fn answer(&mut self, has: &Json, is_kept: bool, profile: &Profile, now: i64) {
        // It is the one that was to be asked: it said what it has.
        self.ask_here = None;
        let is_long_ago = |at: Option<i64>| at.is_none_or(|at| !(0..RARELY).contains(&(now - at)));
        let mut is_behind = false;
        for part in Part::ALL {
            let (theirs, mine) = (has.get(part.name()).and_then(Json::int).unwrap_or(0), profile.at(part));
            if mine > theirs && is_long_ago(self.told[part as usize]) {
                self.tell(profile, part, is_kept, now);
            }
            is_behind |= theirs > mine;
        }
        if is_behind && is_long_ago(self.asked_back) {
            self.asked_back = Some(now);
            self.ask(profile, false);
        }
    }

    /// One piece of a part; the part, once this was the last of them.
    fn piece(&mut self, body: &Json, profile: &Profile) -> Option<Pieces> {
        let number = |key: &str| body.get(key).and_then(Json::int);
        let part = Part::named(body.get_str("m")?)?;
        let (at, n, of) = (number("t")?, number("i")?, number("of")?);
        let is_one = (1..=MOST_PIECES).contains(&of) && (0..of).contains(&n) && (part != Part::Notes || of == 1);
        let local = profile.at(part);
        if !is_one || at < local || at == local && part != Part::Notes || units::length(&body.to_string()) > MOST_LETTERS {
            return None;
        }
        let place = self.pieces.iter().position(|it| it.part == part && it.at == at);
        let mut it = place.map_or(Pieces { part, at, here: vec![], said: Map::default() }, |place| self.pieces.remove(place));
        if !it.here.contains(&n) {
            it.here.push(n);
        }
        for (key, one) in body.members().iter().filter(|(key, _)| !["m", "t", "i", "of"].contains(&key.as_str())) {
            it.said.set(key, one.clone());
        }
        if (it.here.len() as i64) < of {
            self.pieces.push(it);
            if self.pieces.len() > MOST_HELD {
                self.pieces.remove(0);
            }
            return None;
        }
        self.pieces.retain(|it| it.part != part);
        Some(it)
    }
}
