//! Which chats a map is made of before the person opens them: those in view, and the newest. It opens none, marks none as
//! read and joins no room.
use crate::time::MINUTE;
use std::cmp::Reverse;
use std::collections::{HashMap, VecDeque};

/// A chat with fewer messages has no map.
pub const FEWEST: usize = 12;
/// How many of a chat's messages are read for it, and how many of its threads have one too.
pub const NEWEST: usize = 400;
pub(super) const THREADS: usize = 2;
/// How many chats at once: on a phone only what is in view, on a computer what may be next too.
pub(super) const PHONE: usize = 4;
pub(super) const LINKED: usize = 16;
pub(super) const JOINED: usize = 4;
pub(super) const EACH: usize = 12;
pub(super) const SPACES: usize = 8;
/// How many chats are remembered to be in view.
pub(super) const VIEW: usize = 10;
/// A chat's history is asked for once in this time, and one chat's a second.
pub(super) const AGAIN: i64 = 15 * MINUTE;
pub(super) const APART: i64 = 1_000;

/// What stands against reading a chat for the person where they did not open it. Any of it does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Closed {
    /// Here, or on its network with its channel, category or workspace.
    pub muted: bool,
    pub blocked: bool,
    pub archived: bool,
    pub snoozed: bool,
    pub deleted: bool,
    /// The person left it out of this page, or is no member of it.
    pub hidden: bool,
    /// It is held back as spam, or for a check of who writes.
    pub held: bool,
    pub scam: bool,
    /// A network's own account or bot: sign-in codes come from those.
    pub service: bool,
    /// Its account is signed out, or its workspace is not kept here.
    pub away: bool,
}

impl Closed {
    pub fn may_read(self) -> bool {
        self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    Texts,
    Linked,
    Space,
}

/// A chat, and how it stands.
#[derive(Clone, Debug)]
pub struct Chat {
    pub key: String,
    pub of: Of,
    pub network: String,
    pub closed: Closed,
    pub at: i64,
    /// A channel of the workspace that the person was in last.
    pub joined: bool,
    /// How many of its messages are here, and what changes with any of them.
    pub held: usize,
    pub stamp: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Make the sections of this chat, for a model to be asked as [`super::kept::Why::Ahead`].
    Read(String),
    /// Ask its service for its history.
    Load(String),
}

pub struct Ahead {
    phone: bool,
    /// The last that came into view first.
    view: VecDeque<String>,
    /// The chats that were read, and how each stood.
    done: HashMap<String, String>,
    asked: HashMap<String, i64>,
}

impl Ahead {
    pub fn new(phone: bool) -> Self {
        Self { phone, view: VecDeque::new(), done: HashMap::new(), asked: HashMap::new() }
    }

    /// A chat's row or its screen can be seen.
    pub fn in_view(&mut self, chat: &str) {
        self.view.retain(|it| it != chat);
        self.view.push_front(chat.into());
        self.view.truncate(VIEW);
    }

    /// Who is blocked, which model there is or what the person chose has changed: all is looked at again.
    pub fn forget(&mut self) {
        self.done.clear();
        self.asked.clear();
    }

    /// What to do now, and when to ask again where a chat's history has to wait for another's.
    pub fn look(&mut self, chats: &[Chat], now: i64) -> (Vec<Do>, Option<i64>) {
        let picked = [Of::Texts, Of::Linked, Of::Space].map(|of| self.pick(chats, of)).concat();
        self.done.retain(|key, _| picked.iter().any(|it| it.key == *key));
        self.asked.retain(|_, at| now - *at < AGAIN);
        let mut free = self.asked.values().max().map_or(now, |last| (last + APART).max(now));
        let (mut all, mut wake) = (Vec::new(), None);
        for it in picked {
            if self.done.get(&it.key) == Some(&it.stamp) {
                continue;
            }
            // Discord watches for programs that use an account, and a chat read that nobody opened is one: its history comes when
            // it is opened. The others have theirs whole, and a phone saves its power.
            let loads = it.held < FEWEST && it.of == Of::Linked && !self.phone && !["discord", "claude", "merged"].contains(&it.network.as_str());
            if loads && !self.asked.contains_key(&it.key) {
                if free > now {
                    wake = Some(free);
                    continue;
                }
                self.asked.insert(it.key.clone(), now);
                free = now + APART;
                all.push(Do::Load(it.key.clone()));
                continue;
            }
            self.done.insert(it.key.clone(), it.stamp.clone());
            if it.held >= FEWEST {
                all.push(Do::Read(it.key.clone()));
            }
        }
        (all, wake)
    }

    fn pick<'a>(&self, chats: &'a [Chat], of: Of) -> Vec<&'a Chat> {
        let seen = |it: &Chat| self.view.iter().position(|key| *key == it.key);
        let mut all: Vec<&Chat> = chats.iter().filter(|it| it.of == of && it.closed.may_read()).collect();
        all.sort_by_key(|it| (seen(it).unwrap_or(usize::MAX), Reverse(it.at)));
        let (mut joined, mut each) = (0, HashMap::<&str, usize>::new());
        // A few of the workspace just visited, then the newest of each network.
        let mut rank = |it: &'a Chat| {
            if seen(it).is_some() {
                return Some(0);
            }
            if self.phone && of != Of::Texts {
                return None;
            }
            joined += usize::from(it.joined);
            if it.joined && joined <= JOINED {
                return Some(1);
            }
            let each = each.entry(&it.network).or_default();
            *each += 1;
            (*each <= EACH).then_some(2)
        };
        let mut picked: Vec<(i32, &Chat)> = all.iter().filter_map(|it| Some((rank(it)?, *it))).collect();
        picked.sort_by_key(|(rank, _)| *rank);
        let most = match of {
            _ if self.phone => PHONE,
            Of::Texts => EACH,
            Of::Linked => LINKED,
            Of::Space => SPACES,
        };
        picked.into_iter().take(most).map(|(_, it)| it).collect()
    }
}

/// The parts of a chat that have a map: itself, and the threads that were written in last. Each is given with the thread it is
/// of, by where its messages are among them, which are the oldest first.
pub fn parts(threads: &[Option<&str>]) -> Vec<(Option<String>, Vec<usize>)> {
    let mut found: Vec<(Option<&str>, Vec<usize>)> = Vec::new();
    let mut at: HashMap<Option<&str>, usize> = HashMap::new();
    for (i, thread) in threads.iter().enumerate().rev() {
        let at = *at.entry(*thread).or_insert(found.len());
        if at == found.len() {
            found.push((*thread, Vec::new()));
        }
        if found[at].1.len() < NEWEST {
            found[at].1.push(i);
        }
    }
    found.retain(|(_, all)| all.len() >= FEWEST);
    found.sort_by_key(|(thread, _)| thread.is_some());
    let own = usize::from(found.first().is_some_and(|(thread, _)| thread.is_none()));
    let part = |(thread, mut all): (Option<&str>, Vec<usize>)| {
        all.reverse();
        (thread.map(str::to_owned), all)
    };
    found.into_iter().take(own + THREADS).map(part).collect()
}
