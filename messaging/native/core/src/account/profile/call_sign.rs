//! A person's four notes, made from a name that stays the same: a rhythm, and four steps of a scale. The same on every
//! device, and short enough to go along with a message.

/// How long each note of a rhythm is, in seconds.
const RHYTHMS: [[f64; 4]; 4] = [[0.14, 0.14, 0.14, 0.5], [0.24, 0.12, 0.24, 0.46], [0.12, 0.24, 0.12, 0.56], [0.2, 0.2, 0.1, 0.5]];

/// One note: when it starts, how long it is, and its step of the scale's eight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    pub at: f64,
    pub long: f64,
    pub step: u8,
}

/// The digits a name's notes are written in: the rhythm's, and the four steps'.
pub fn score(name: &str) -> String {
    let mut dice = Dice::new(&format!("sign {name}"));
    let rhythm = (dice.next() * 3.99) as i32;
    let mut step = (dice.next() * 5.0) as i32 + 1;
    let mut score = rhythm.to_string();
    for _ in 0..4 {
        score += &step.to_string();
        let by = [-5, -4, -3, -2, 2, 3, 4, 5][(dice.next() * 7.99) as usize];
        let by = if (0..=7).contains(&(step + by)) { by } else { -by };
        step = (step + by).clamp(0, 7);
    }
    score
}

/// The notes of a score that came with a message. None for what is none.
pub fn notes(score: &str) -> Option<[Note; 4]> {
    let digits: [u8; 5] = score.as_bytes().try_into().ok()?;
    let [rhythm, steps @ ..] = digits.map(|c| c.wrapping_sub(b'0'));
    let rhythm = RHYTHMS.get(usize::from(rhythm)).filter(|_| steps.iter().all(|it| *it < 8))?;
    let mut at = 0.0;
    Some(std::array::from_fn(|n| {
        let note = Note { at, long: rhythm[n], step: steps[n] };
        at += note.long;
        note
    }))
}

/// The same numbers for the same words, everywhere.
struct Dice(u32);

impl Dice {
    fn new(words: &str) -> Self {
        Self(words.encode_utf16().fold(0x811c_9dc5, |hash: u32, unit| (hash ^ u32::from(unit)).wrapping_mul(0x0100_0193)) | 1)
    }

    /// From 0 to 1.
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        f64::from(self.0) / f64::from(u32::MAX)
    }
}
