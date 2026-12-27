//! Which new message of another app is worth an alert, on any of the networks. The list of a network's chats is looked at
//! each time it changes: a chat in which more waits than before is news, and one that was read has its alert taken away.
use super::shown::*;
use crate::list::people::Links;
use std::collections::HashMap;

/// What stands between a chat's name and its message in an alert's name, and before the thread the message is in.
const MESSAGE: char = '\u{1e}';
const THREAD: char = '\u{1f}';

/// What the screen shows. A chat goes by `network:chat`, and one person's chats together by `linked:person`; a thread by
/// its chat's name, a colon and its first message.
pub struct Screen<'a> {
    /// Whether the app is in front.
    pub is_front: bool,
    pub chat: Option<&'a str>,
    pub thread: Option<&'a str>,
    /// Which chats are one person's.
    pub links: &'a Links,
}

impl Screen<'_> {
    pub(crate) fn shows(&self, chat: &str, thread: Option<&str>) -> bool {
        let is_open = match thread {
            Some(root) => self.thread.and_then(|it| it.strip_prefix(chat)?.strip_prefix(':')) == Some(root),
            None => {
                let person = self.chat.and_then(|it| it.strip_prefix("linked:"));
                self.chat == Some(chat) || (person.is_some() && self.links.person_of(chat) == person)
            }
        };
        self.is_front && is_open
    }
}

/// What there is to do about alerts.
#[derive(Clone, Debug, PartialEq)]
pub enum Alert {
    Tell(LinkedAlert),
    /// The one of this name is taken away.
    Drop(String),
}

/// What was seen of a network since it was signed in.
struct Seen {
    /// Nothing from before this is news.
    since: i64,
    unread: HashMap<String, u32>,
}

#[derive(Default)]
pub struct Alerts {
    seen: HashMap<String, Seen>,
    /// The name of the alert that a chat has now.
    told: HashMap<String, String>,
}

impl Alerts {
    /// Looks at a network's chats as the list shows them ([`shown_chats`](super::lists::shown_chats)). `latest` is the
    /// newest message that was counted, where the network says which that is, and `is_quiet` says whether the person wants
    /// no alert of a chat, or of that message in it.
    pub fn look(
        &mut self,
        now: i64,
        network: &str,
        rows: &[LinkedChat],
        screen: &Screen,
        latest: impl Fn(&str) -> Option<LinkedMessage>,
        is_quiet: impl Fn(&str, Option<&LinkedMessage>) -> bool,
    ) -> Vec<Alert> {
        let unread = rows.iter().map(|it| (it.id.clone(), it.unread)).collect();
        // What was unread as the network was first looked at is not news.
        let Some(seen) = self.seen.get_mut(network) else {
            self.seen.insert(network.into(), Seen { since: now, unread });
            return Vec::new();
        };
        let (since, before) = (seen.since, std::mem::replace(&mut seen.unread, unread));
        let mut out = Vec::new();
        for row in rows {
            let was = before.get(&row.id).copied().unwrap_or(0);
            let name = || format!("{network}:{}", row.id);
            if row.unread == 0 && was > 0 {
                let chat = name();
                out.push(Alert::Drop(self.told.remove(&chat).unwrap_or(chat)));
            }
            if row.unread <= was || row.muted {
                continue;
            }
            let latest = latest(&row.id);
            let (mine, at) = latest.as_ref().map_or((row.from_me, row.at), |it| (it.mine, it.at));
            if mine || at <= since || is_quiet(&row.id, latest.as_ref()) || scam_of(network, row).is_some() {
                continue;
            }
            let chat = name();
            let thread = latest.as_ref().and_then(|it| it.thread.as_deref());
            let apart = thread.filter(|_| latest.as_ref().is_some_and(|it| !it.broadcast));
            if screen.shows(&chat, apart) {
                continue;
            }
            let mut key = chat.clone();
            if let Some(it) = &latest {
                key.push(MESSAGE);
                key += &it.id;
                if let Some(root) = thread {
                    key.push(THREAD);
                    key += root;
                }
            }
            match self.told.insert(chat, key.clone()) {
                Some(prior) if prior != key => out.push(Alert::Drop(prior)),
                Some(_) if latest.is_some() => continue,
                _ => {}
            }
            let (said, kind) = latest.map_or_else(|| (row.said.clone(), row.kind), |it| (it.text, None));
            out.push(Alert::Tell(LinkedAlert {
                key,
                network: network.into(),
                title: row.title.clone(),
                said,
                kind,
                group: row.group,
                count: row.unread,
            }));
        }
        out
    }

    /// A network is signed in no longer. What it has as it is signed in again is not news.
    pub fn is_away(&mut self, network: &str) {
        self.seen.remove(network);
    }

    /// The person has seen a chat as it is now, before it came into the list.
    pub fn saw(&mut self, network: &str, chat: &str, unread: u32) {
        if let Some(seen) = self.seen.get_mut(network) {
            seen.unread.insert(chat.into(), unread);
        }
    }
}
