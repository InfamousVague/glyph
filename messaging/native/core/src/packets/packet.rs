//! An envelope as a route carries it, sealed or not, and in pieces where the route takes no more at a time.
//!
//! ```text
//! [version and how it is sealed][16: who it is from][the envelope]
//! [the same, and that it is a piece][16: who it is from][4: of which packet][which piece][of how many][a piece of the envelope]
//! ```
use super::{MINUTE, Name};
use crate::crypto::random;

/// The most any route carries in one.
pub const MOST: usize = 60 * 1024;
/// What comes before the envelope, and before a piece of it.
pub const HEAD: usize = 17;
const PIECE_HEAD: usize = HEAD + 6;

/// The first byte: the version above, how it is sealed below.
const VERSION: u8 = 1 << 4;
const SEALED: u8 = 1;
const PIECE: u8 = 2;
const DEVICES: u8 = 4;
/// Passed on, where it is for devices; else one way.
const EIGHT: u8 = 8;

/// How a packet is sealed (sealed.rs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    Clear,
    /// With the key the two share, which reads the same from either end.
    Shared,
    /// By the one for the other. A version that doesn't know it drops it.
    Directed,
    /// For devices, by the keys they offered: forward secret.
    Secret,
    /// The same, passed on unopened by one device of the account it is for to the others.
    Passed,
}

impl Form {
    fn of(first: u8) -> Self {
        match (first & SEALED, first & DEVICES, first & EIGHT) {
            (0, ..) => Self::Clear,
            (_, 0, 0) => Self::Shared,
            (_, 0, _) => Self::Directed,
            (.., 0) => Self::Secret,
            _ => Self::Passed,
        }
    }

    fn flags(self) -> u8 {
        match self {
            Self::Clear => 0,
            Self::Shared => SEALED,
            Self::Directed => SEALED | EIGHT,
            Self::Secret => SEALED | DEVICES,
            Self::Passed => SEALED | DEVICES | EIGHT,
        }
    }

    pub fn for_devices(self) -> bool {
        matches!(self, Self::Secret | Self::Passed)
    }
}

#[derive(Debug, PartialEq)]
pub struct Packet {
    pub from: Name,
    pub form: Form,
    pub body: Vec<u8>,
    pub piece: Option<Piece>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub of: [u8; 4],
    pub index: u8,
    pub count: u8,
}

pub fn wrap(from: &Name, form: Form, body: &[u8]) -> Vec<u8> {
    [&[VERSION | form.flags()], &from[..], body].concat()
}

/// How many pieces of no more than `max` bytes a packet of this length goes in. None where that is more than `most`.
pub fn pieces(length: usize, max: usize, most: usize) -> Option<u8> {
    if length <= max {
        return Some(1);
    }
    let room = max.checked_sub(PIECE_HEAD).filter(|&room| room > 0)?;
    u8::try_from((length - HEAD).div_ceil(room)).ok().filter(|&count| usize::from(count) <= most)
}

/// A packet in pieces of no more than `max` bytes, or itself where it fits. None where it would take more than `most`.
pub fn split(packet: &[u8], max: usize, most: usize) -> Option<Vec<Vec<u8>>> {
    let count = pieces(packet.len(), max, most)?;
    if packet.len() <= max {
        return Some(vec![packet.to_vec()]);
    }
    let (room, (head, body)) = (max - PIECE_HEAD, packet.split_at(HEAD));
    let head = [&[head[0] | PIECE], &head[1..], &random::<4>()].concat();
    Some(body.chunks(room).zip(0..count).map(|(piece, index)| [&head[..], &[index, count], piece].concat()).collect())
}

impl Packet {
    /// None for another version, or for one cut short.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let (head, mut body) = bytes.split_at_checked(HEAD).filter(|(head, _)| head[0] & 0xf0 == VERSION)?;
        let mut piece = None;
        if head[0] & PIECE != 0 {
            let (&[a, b, c, d, index, count], rest) = body.split_first_chunk()?;
            if index >= count {
                return None;
            }
            (piece, body) = (Some(Piece { of: [a, b, c, d], index, count }), rest);
        }
        let from = head[1..].try_into().ok()?;
        (!body.is_empty()).then(|| Self { from, form: Form::of(head[0]), body: body.to_vec(), piece })
    }
}

/// How long the pieces of a packet that isn't whole are kept, and of how many packets at most: a route that anyone can
/// send by must not be a way to fill a device.
const KEPT: i64 = 10 * MINUTE;
const MOST_OPEN: usize = 64;
/// The most different pieces for one place.
const MOST_RIVALS: usize = 4;

/// Puts packets together from their pieces, in whatever order they come.
///
/// Nothing vouches for what a piece says before the whole is opened. So where two different ones claim one place, both
/// are kept, and every way of putting them together is there to be tried. A packet is done not when it has a piece for
/// every place but when one of these opened ([`Joiner::done`]): until then a forged piece loses nothing.
#[derive(Default)]
pub struct Joiner {
    /// The oldest first.
    open: Vec<Open>,
}

struct Open {
    from: Name,
    of: [u8; 4],
    since: i64,
    /// For each place, what came for it.
    places: Vec<Vec<(Form, Vec<u8>)>>,
}

impl Joiner {
    /// The wholes there are with this piece in its place: none while another is missing or where it came before, and more
    /// than one only where two claimed one place.
    pub fn join(&mut self, now: i64, from: Name, form: Form, piece: Piece, body: Vec<u8>) -> impl Iterator<Item = Vec<u8>> + '_ {
        let (at, count) = (usize::from(piece.index), usize::from(piece.count));
        self.open.retain(|it| now - it.since <= KEPT);
        let open = self.open.iter().position(|it| it.from == from && it.of == piece.of).unwrap_or_else(|| {
            if self.open.len() == MOST_OPEN {
                self.open.remove(0);
            }
            self.open.push(Open { from, of: piece.of, since: now, places: vec![Vec::new(); count] });
            self.open.len() - 1
        });
        let places = &mut self.open[open].places;
        // All pieces but the last are of one length, so a longer one than this is of no packet that any route takes.
        let new = places.len() == count
            && body.len() * (count - 1) < MOST
            && places[at].len() < MOST_RIVALS
            && !places[at].iter().any(|(is, had)| *is == form && *had == body);
        if new {
            places[at].push((form, body));
        }
        let places = &*places;
        // Counted through like a number with a digit for each place but this piece's.
        let choices = move |i: usize| if i == at { 1 } else { places[i].len() };
        let ways = if new { (0..count).fold(1, |ways: usize, i| ways.saturating_mul(choices(i))) } else { 0 };
        // To open one for devices costs a key agreement.
        let most = if form.for_devices() { 16 } else { 256 };
        (0..ways.min(most)).map(move |mut way| {
            let mut whole = Vec::new();
            for (i, rivals) in places.iter().enumerate() {
                let pick = if i == at { rivals.len() - 1 } else { way % rivals.len() };
                way /= choices(i);
                whole.extend(&rivals[pick].1);
            }
            whole
        })
    }

    /// A whole of this packet opened: its pieces are let go.
    pub fn done(&mut self, from: &Name, of: [u8; 4]) {
        self.open.retain(|it| it.from != *from || it.of != of);
    }
}
