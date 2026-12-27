//! Whether this device signs in to a network with the sign-in that the account keeps for it. Plain answers from what is
//! known, held to a table that every app shares (vectors/sign_in_vectors.json).
use super::MINUTE;

/// What is to be done with a sign-in the account keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Use {
    Leave,
    SignIn,
    /// The network is made ready and asks for its passcode, which is never kept. The rest is there.
    AskPasscode,
}

/// A sign-in that failed here, and when it is tried again. A service that turned it away can't be told from one that could
/// not be reached.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Failed {
    /// The fingerprint of the sign-in, how often it failed, and when it last did.
    pub mark: String,
    pub times: i64,
    pub at: i64,
}

impl Failed {
    /// The waits after each. The last falls a day after the first try, and then no more.
    const WAITS: [i64; 4] = [5 * MINUTE, 30 * MINUTE, 180 * MINUTE, 1200 * MINUTE];

    /// `<mark>:<times>:<ms>`, as it is kept on the device.
    pub fn read(words: &str) -> Self {
        let mut parts = words.split(':');
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some(mark), Some(times), Some(at), None) => Self { mark: mark.into(), times: times.parse().unwrap_or(0), at: at.parse().unwrap_or(0) },
            _ => Self::default(),
        }
    }
    pub fn words(&self) -> String {
        format!("{}:{}:{}", self.mark, self.times, self.at)
    }
    /// The same once `mark` has failed again.
    pub fn again(self, mark: &str, now: i64) -> Self {
        let times = if self.mark == mark { self.times.saturating_add(1) } else { 1 };
        Self { mark: mark.into(), times, at: now }
    }
    pub fn due(&self, now: i64) -> bool {
        let wait = usize::try_from(self.times.saturating_sub(1)).ok().and_then(|it| Self::WAITS.get(it));
        wait.is_some_and(|wait| now.saturating_sub(self.at) >= *wait)
    }
}

/// A sign-in the account keeps, and this device.
#[derive(Clone, Copy, Debug)]
pub struct Case<'a> {
    /// The sign-in's fingerprint, and when it was made: 0 where that is not known.
    pub mark: &'a str,
    pub at: i64,
    pub now: i64,
    pub phone: bool,
    /// The network is switched on here, and can be at all.
    pub on: bool,
    pub can_connect: bool,
    /// Its helper always runs where there is one (Discord's).
    pub always: bool,
    /// It asks for a passcode, which only the person has.
    pub passcode: bool,
    /// The person switched it off, here or on another device.
    pub switched_off: bool,
    /// The person has it on on another device, and when they switched it on or signed in to it there. 0 where that is not
    /// known.
    pub asked: bool,
    pub asked_at: i64,
    /// The last sign-in this device was signed in with, and the last one it dealt with at all.
    pub done: &'a str,
    pub tried: &'a str,
    /// When that one was made.
    pub applied: i64,
    pub failed: &'a Failed,
}

/// Whether this device, not signed in to the network, signs in with it.
pub fn choose(it: Case) -> Use {
    // What the person did last stands. A phone then switches it on by itself, and a computer keeps its own switch.
    if it.switched_off && !(it.phone && it.asked_at > 0)
        // It was signed in with this one before, and signed out of it.
        || it.done == it.mark
        // Dealt with by a build that did not say how it went. Signed in to again since, on another device, it is news.
        || it.tried == it.mark && it.at <= it.applied
        || it.failed.mark == it.mark && !it.failed.due(it.now)
        // Another that is older than the last one dealt with.
        || it.applied > 0 && it.at <= it.applied
    {
        return Use::Leave;
    }
    // A phone switches on, by itself, what the person has on elsewhere.
    let by_itself = it.phone && it.asked && it.can_connect;
    match it.passcode {
        true if by_itself => Use::AskPasscode,
        false if by_itself || it.on || it.always => Use::SignIn,
        _ => Use::Leave,
    }
}
