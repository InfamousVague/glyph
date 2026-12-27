//! A chat's messages told apart: the chat's own, and each thread's replies under the message it hangs from.
//!
//! No message is ever left out of both. A reply whose thread begins with a message that is not held stays in the chat.
use std::collections::{BTreeMap, HashMap, HashSet};

/// What this needs of a message.
pub trait InThread {
    fn id(&self) -> &str;
    fn at(&self) -> i64;
    fn from(&self) -> &str;
    /// The message its thread hangs from; none where that is itself.
    fn root(&self) -> Option<&str>;
    /// A reply that was said in the chat too.
    fn is_broadcast(&self) -> bool;
    /// How many replies its service says it has, when the newest was written and by whom, where it says so.
    fn told(&self) -> (u32, Option<i64>, Option<&str>);
}

/// Each message is here by its place among all of them.
#[derive(Debug, Default, PartialEq)]
pub struct Threads {
    /// The chat itself, oldest first.
    pub chat: Vec<usize>,
    /// The replies under a message of the chat, oldest first.
    pub replies: BTreeMap<String, Vec<usize>>,
    /// Those of the chat that answer a message it hasn't got.
    pub strays: Vec<usize>,
}

/// The line under a message a thread hangs from.
#[derive(Debug, PartialEq)]
pub struct Line {
    pub root: usize,
    pub count: u32,
    /// Its newest reply, where that is held.
    pub last: Option<usize>,
    pub at: i64,
    pub who: String,
}

impl Threads {
    /// Of messages that stand oldest first.
    pub fn of(all: &[impl InThread]) -> Self {
        let mut it = Self::default();
        if all.iter().all(|m| m.root().is_none()) {
            it.chat = (0..all.len()).collect();
            return it;
        }
        let held: HashMap<&str, usize> = all.iter().enumerate().map(|(at, m)| (m.id(), at)).collect();
        for (at, m) in all.iter().enumerate() {
            let root = m.root();
            if let Some(root) = root.filter(|root| held.contains_key(root)) {
                it.replies.entry(root.into()).or_default().push(at);
            } else {
                it.strays.extend(root.map(|_| at));
            }
            if m.is_broadcast() || it.strays.last() == Some(&at) || root.is_none() {
                it.chat.push(at);
            }
        }
        // A thread hangs from a message of the chat alone, so the replies to a reply are of the thread that one is in.
        let in_chat: HashSet<&str> = it.chat.iter().map(|&at| all[at].id()).collect();
        let mut tops: HashMap<&str, Option<&str>> = in_chat.iter().map(|id| (*id, Some(*id))).collect();
        for (root, replies) in std::mem::take(&mut it.replies) {
            let (mut path, mut at) = (Vec::new(), all[held[root.as_str()]].id());
            let top = loop {
                if let Some(top) = tops.get(at) {
                    break *top;
                }
                // None yet, so that two which name each other lead nowhere.
                tops.insert(at, None);
                path.push(at);
                match all[held[at]].root().and_then(|up| held.get(up)) {
                    Some(&up) => at = all[up].id(),
                    None => break None,
                }
            };
            tops.extend(path.into_iter().map(|id| (id, top)));
            if let Some(top) = top {
                it.replies.entry(top.into()).or_default().extend(replies);
            } else {
                it.chat.extend(&replies);
                it.strays.extend(replies);
            }
        }
        let by_time = |at: &usize| (all[*at].at(), *at);
        it.replies.values_mut().for_each(|replies| replies.sort_by_key(by_time));
        if !it.strays.is_empty() {
            it.strays.sort_unstable();
            it.chat.sort_by_key(by_time);
            it.chat.dedup();
        }
        it
    }

    /// The lines under the chat's messages. The service may know of more replies than are held.
    pub fn lines(&self, all: &[impl InThread]) -> Vec<Line> {
        let line = |&root: &usize| {
            let (told, at, who) = all[root].told();
            let held = self.replies.get(all[root].id()).map_or(&[][..], Vec::as_slice);
            let count = told.max(held.len() as u32);
            let last = held.last().copied();
            let (at, who) = last.map_or((at.unwrap_or(all[root].at()), who.unwrap_or_default()), |last| (all[last].at(), all[last].from()));
            (count > 0).then(|| Line { root, count, last, at, who: who.into() })
        };
        self.chat.iter().filter_map(line).collect()
    }
}
