//! Notifications, held messages, and thread positions on a linked network.
use crate::linked::alerts::{Alert, Screen};
use crate::linked::check::{CheckStand, Errand, Look, Said};
use crate::linked::lists;
use crate::linked::threads::{InThread, Threads};
use crate::linked::{LinkedAlert, LinkedChat, LinkedMessage, Scam, scam_of};
use crate::list::people::Links;
use crate::running::Core;
use crate::strangers::ScamSign;
use crate::{calls, wire};
use std::collections::{HashMap, HashSet};

wire! {
    pub struct InboxWatch {
        pub since: Option<i64>,
        pub compare: bool,
        pub keep_alive: bool,
    }
    pub struct NoticeReading<'a> {
        pub id: &'a str,
        pub unread: i64,
        pub previous: Option<i64>,
        pub muted: bool,
    }
    pub struct NoticeDelta {
        pub index: u32,
        pub key: String,
        pub was: i64,
        pub event: bool,
    }

    pub struct IncomingAlert<'a> {
        pub network: &'a str,
        pub chat: LinkedChat,
        pub was: u32,
        pub since: i64,
        pub event: Option<AlertLine<'a>>,
        pub quiet: bool,
        pub prior: Option<String>,
        pub screen: NoticeScreen<'a>,
    }
    pub struct NoticeScreen<'a> {
        pub front: bool,
        pub chat: Option<&'a str>,
        pub thread: Option<&'a str>,
        pub links: &'a str,
    }
    pub struct AlertLine<'a> {
        pub id: &'a str,
        pub thread: Option<&'a str>,
        pub broadcast: bool,
        pub mine: bool,
        pub at: i64,
        pub text: &'a str,
        pub blocked: bool,
        pub visible: bool,
    }
    pub struct AlertUpdate {
        pub remember: Option<String>,
        pub clear: Option<String>,
        pub tell: Option<LinkedAlert>,
    }
    pub struct AlertEvent {
        pub chat: String,
        pub message: LinkedMessage,
    }
    pub struct AlertChanges {
        pub clear: Vec<String>,
        pub tell: Vec<LinkedAlert>,
    }
    pub struct ScamReason {
        pub marked: Option<String>,
        pub pretends: bool,
        pub signs: Vec<ScamSign>,
    }
    pub struct ThreadItem<'a> {
        pub id: &'a str,
        pub at: i64,
        pub sender: &'a str,
        pub root: Option<&'a str>,
        pub broadcast: bool,
        pub replies: u32,
        pub latest: Option<i64>,
        pub who: Option<&'a str>,
    }
    pub struct ThreadSummary {
        pub root: u32,
        pub replies: Vec<u32>,
        pub count: u32,
        pub last: Option<u32>,
        pub at: i64,
        pub who: String,
    }
    pub struct ThreadPositions {
        pub timeline: Vec<u32>,
        pub strays: Vec<u32>,
        pub threads: Vec<ThreadSummary>,
    }
    pub struct GuardPolicy<'a> {
        pub groups: bool,
        pub marks_strangers: bool,
        pub contacts: Vec<&'a str>,
        pub non_personal: Vec<&'a str>,
        pub gone: Vec<&'a str>,
    }
    pub struct GuardChat {
        pub id: String,
        pub title: String,
        pub stand: CheckStand,
        pub tries: u32,
        pub at: i64,
    }
    pub struct GuardWork {
        pub fetch: Vec<String>,
        pub wake: Option<i64>,
    }
    pub struct GuardLine<'a> {
        pub mine: bool,
        pub text: &'a str,
    }
}

impl InThread for ThreadItem<'_> {
    fn id(&self) -> &str {
        self.id
    }
    fn at(&self) -> i64 {
        self.at
    }
    fn from(&self) -> &str {
        self.sender
    }
    fn root(&self) -> Option<&str> {
        self.root.filter(|it| !it.is_empty() && *it != self.id)
    }
    fn is_broadcast(&self) -> bool {
        self.broadcast
    }
    fn told(&self) -> (u32, Option<i64>, Option<&str>) {
        (self.replies, self.latest, self.who)
    }
}

calls! {
    now {
        /// Keep a baseline only while the same network is ready. An initial
        /// reading (also after signing back in) never produces notifications.
        pub fn inbox_watch(ready: bool, since: Option<i64>, now: i64, previous: Vec<&str>, alive: Vec<&str>) -> InboxWatch {
            InboxWatch { since: ready.then_some(since.unwrap_or(now)), compare: ready && since.is_some(), keep_alive: previous != alive }
        }
        /// Allocate notification keys and ask for helper-specific events only for changed rows.
        pub fn inbox_deltas(network: &str, rows: Vec<NoticeReading>) -> Vec<NoticeDelta> {
            rows.iter().enumerate().filter_map(|(i, row)| {
                let was = row.previous.unwrap_or_default();
                let clear = row.unread == 0 && was > 0;
                (clear || (row.unread > was && !row.muted)).then(|| NoticeDelta {
                    index: i as u32, key: format!("{network}:{}", row.id), was, event: row.unread > was,
                })
            }).collect()
        }

        /// A changed count from a synchronous list. The host keeps the previous count and the last target.
        pub fn inbox_change(alert: IncomingAlert) -> AlertUpdate {
            let IncomingAlert { network, chat, was, since, event, quiet, prior, screen } = alert;
            let mut update = AlertUpdate { remember: None, clear: None, tell: None };
            let key = format!("{network}:{}", chat.id);
            if chat.unread == 0 && was > 0 {
                update.clear = Some(prior.unwrap_or(key));
                return update;
            }
            if chat.unread <= was || chat.muted || quiet { return update; }
            let (mine, at) = event.as_ref().map_or((chat.from_me, chat.at), |it| (it.mine, it.at));
            if mine || at <= since || event.as_ref().is_some_and(|it| it.blocked || !it.visible) || scam_of(network,&chat).is_some() {
                return update;
            }
            let thread = event.as_ref().and_then(|it| it.thread.filter(|_| !it.broadcast));
            let mut links = Links::default();
            links.read(screen.links);
            let screen = Screen { is_front: screen.front, chat: screen.chat, thread: screen.thread, links: &links };
            if screen.shows(&key, thread) { return update; }
            let mut target = key;
            if let Some(it) = &event {
                target.push('\u{1e}');
                target += it.id;
                if let Some(root) = it.thread {
                    target.push('\u{1f}');
                    target += root;
                }
            }
            if prior.as_ref() == Some(&target) { return update; }
            update.clear = prior;
            update.remember = event.as_ref().map(|_| target.clone());
            update.tell = Some(LinkedAlert {
                key: target, network: network.into(), title: chat.title, group: chat.group, count: chat.unread,
                said: event.map_or(chat.said, |it| it.text.into()), kind: chat.kind,
            });
            update
        }
        /// The timeline and each thread as places in the original rows. No message body crosses.
        pub fn thread_positions(messages: Vec<ThreadItem>) -> ThreadPositions {
            let mut index = Threads::of(&messages);
            let places = |rows: Vec<usize>|rows.into_iter().map(|it|it as u32).collect();
            // InboxThreads.roots visits the first reply of each thread in input
            // order, followed by summary-only roots in timeline order.
            let mut first = HashMap::new();
            for (position, message) in messages.iter().enumerate() {
                if let Some(root) = message.root() { first.entry(root).or_insert(position); }
            }
            let mut lines = index.lines(&messages);
            lines.sort_by_key(|line| first.get(messages[line.root].id).copied().unwrap_or(usize::MAX));
            let threads = lines.into_iter().map(|line|{
                let replies=index.replies.remove(messages[line.root].id).unwrap_or_default();
                ThreadSummary { root:line.root as u32,replies:places(replies),count:line.count,last:line.last.map(|n|n as u32),at:line.at,who:line.who }
            }).collect();
            ThreadPositions {timeline:places(index.chat),strays:places(index.strays),threads}
        }
        pub fn inbox_list_key(network: &str, what: &str) -> String { lists::linked_list_key(network, what) }
        pub fn inbox_list_with(kept: &str, id: &str, present: bool) -> String { lists::list_with(kept,id,present) }
        /// Bound the host's cache of localized reasons between list repaints.
        pub fn inbox_scam_cache_limit() -> u32 { 4000 }
        pub fn inbox_scam(network: &str, chat: LinkedChat) -> Option<ScamReason> {
            let mut reason = ScamReason {marked:None,pretends:false,signs:vec![]};
            match scam_of(network,&chat)? {
                Scam::Marked(words)=>reason.marked=Some(words),
                Scam::Pretends=>reason.pretends=true,
                Scam::Signs(signs)=>reason.signs=signs,
            }
            Some(reason)
        }
    }
    turn {
        /// One complete reading of a network's visible list, after the Human check. A missing reading means signed out.
        pub fn inbox_notices(core: &mut Core, network: &str, rows: Option<Vec<LinkedChat>>, screen: NoticeScreen,
                             events: Vec<AlertEvent>, quiet: Vec<&str>, hidden: Vec<&str>) -> AlertChanges {
            let mut changes=AlertChanges {clear:vec![],tell:vec![]};
            let Some(rows) = rows else {
                core.notices.alerts.is_away(network);
                return changes;
            };
            let mut links = Links::default();
            links.read(screen.links);
            let screen=Screen { is_front:screen.front, chat:screen.chat, thread:screen.thread, links:&links };
            let events:HashMap<_,_> = events.into_iter().map(|it|(it.chat,it.message)).collect();
            let quiet:HashSet<_> = quiet.into_iter().collect();
            let gone: HashSet<_> = hidden.into_iter().flat_map(lists::listed).collect();
            let mut rows = rows;
            rows.retain(|it| !gone.contains(it.id.as_str()) && !core.notices.guard.holds(network, &it.id));
            let out=core.notices.alerts.look(core.now,network,&rows,&screen,|chat|events.get(chat).cloned(),|chat,_|quiet.contains(chat));
            for it in out {
                match it {
                    Alert::Drop(key)=>changes.clear.push(key),
                    Alert::Tell(alert)=>changes.tell.push(alert),
                }
            }
            changes
        }
        pub fn inbox_notice_seen(core: &mut Core, network: &str, chat: &str, unread: u32) {
            core.notices.alerts.saw(network,chat,unread);
        }

        /// Begin again with the record kept for this account, or turn the check off.
        pub fn guard_network(core: &mut Core, network: &str, on: bool) {
            if on {
                let kept = core.kept(&format!("humancheck_{network}")).to_owned();
                core.notices.guard.guard(network,&kept);
            } else {core.notices.guard.let_be(network);}
        }
        pub fn guard_review(core: &mut Core, network: &str, chats: Vec<LinkedChat>, policy: GuardPolicy) -> GuardWork {
            let excluded: HashSet<_> = policy.contacts.into_iter().chain(policy.non_personal).collect();
            let gone: HashSet<_> = policy.gone.into_iter().collect();
            let strange = |it: &LinkedChat| (!policy.marks_strangers || it.stranger) && !excluded.contains(it.id.as_str());
            let look = Look { network, chats: &chats, groups: policy.groups, is_strange: &strange, is_gone: &|id|gone.contains(id) };
            let work=core.notices.guard.review(core.now,&look);
            save(core);
            let fetch=work.into_iter().filter_map(|it|match it {Errand::Fetch(chat)=>Some(chat),_=>None}).collect();
            GuardWork {fetch,wake:core.notices.guard.wake_at(network)}
        }
        /// The service answered, or did not answer in time. The chat may have changed meanwhile.
        pub fn guard_fetched(core: &mut Core, network: &str, chat: LinkedChat, policy: GuardPolicy, lines: Option<Vec<GuardLine>>) -> Option<String> {
            let strange = |it: &LinkedChat| (!policy.marks_strangers || it.stranger)
                && !policy.contacts.contains(&it.id.as_str()) && !policy.non_personal.contains(&it.id.as_str());
            let look = Look { network, chats: std::slice::from_ref(&chat), groups: policy.groups, is_strange: &strange,
                              is_gone: &|id|policy.gone.contains(&id) };
            let lines=lines.map(|all|all.into_iter().map(|it|Said {mine:it.mine,text:it.text}).collect::<Vec<_>>());
            let work=core.notices.guard.fetched(&look,&chat.id,lines.as_deref());
            save(core);
            if let Some(Errand::Say(_,words))=work {Some(words)} else {None}
        }
        pub fn guard_sent(core: &mut Core, network: &str, chat: &str, went: bool) {
            core.notices.guard.sent(network,chat,went);
            save(core);
        }
        pub fn guard_decide(core: &mut Core, network: &str, chat: &str, release: bool, unread: u32) {
            if release { inbox_notice_seen(core,network,chat,unread); }
            core.notices.guard.decide(network,chat,release);
            save(core);
        }
    }
    watch {
        /// Held conversations, newest first.
        pub fn guarded_chats(core: &Core, network: &str) -> Vec<GuardChat> {
            let mut held:Vec<_>=core.notices.guard.chats(network).filter(|(_,it)|it.stand.is_held()).map(|(id,it)|GuardChat {
                id:id.clone(),title:it.title.clone(),stand:it.stand,tries:it.tries,at:it.at,
            }).collect();
            held.sort_by_key(|it|std::cmp::Reverse(it.at));
            held
        }
    }
}

fn save(core: &mut Core) {
    for (key, value) in core.notices.guard.changed() {
        core.keep(&key, value);
    }
}

#[cfg(test)]
mod delta_tests {
    use super::*;

    #[test]
    fn do_not_read_an_event_for_a_muted_chat_or_a_partial_read() {
        // InboxAlerts.check in 0.16.6, varying the old and new counts and the mute flag.
        let mut changes = vec![];
        for was in 0..3 {
            for unread in 0..4 {
                for muted in [false, true] {
                    let row = NoticeReading { id: "chat", unread, previous: Some(was), muted };
                    for change in inbox_deltas("signal", vec![row]) {
                        changes.push(if change.event { format!("{was}->{unread}") } else { "cancel".to_owned() });
                    }
                }
            }
        }
        assert_eq!(changes, ["0->1", "0->2", "0->3", "cancel", "cancel", "1->2", "1->3", "cancel", "cancel", "2->3"]);
        assert_eq!(inbox_scam_cache_limit(), 4000);
    }

    #[test]
    fn only_changes_request_a_key_and_only_increases_request_the_latest_message() {
        let row = |id, unread, previous| NoticeReading { id, unread, previous, muted: false };
        let deltas = inbox_deltas("slack", vec![row("a", 1, Some(1)), row("b", 0, Some(2)), row("c", 2, None)]);
        assert_eq!(deltas.len(), 2);
        assert_eq!(deltas[0].key, "slack:b");
        assert!(!deltas[0].event);
        assert_eq!(deltas[1].index, 2);
        assert!(deltas[1].event);
    }
}
