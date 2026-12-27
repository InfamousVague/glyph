//! Desktop cache lifetime. A disk read, a phone reply and its eventual save
//! belong to one generation. Clearing the cache keeps this phone's pending
//! messages and receipts. Replacing the phone invalidates those as well.
use super::texts::*;
use crate::json;
use crate::running::Core;
use crate::{calls, names, wire};
use std::collections::{HashMap, VecDeque};

#[derive(Default)]
pub(super) struct Mirror {
    cache: u32,
    phone: u32,
    readers: HashMap<i64, u32>,
    open: Option<i64>,
    serial: u32,
    pending: HashMap<u32, Replay>,
}

impl Mirror {
    fn epoch(&self) -> PairEpoch {
        PairEpoch { cache: self.cache, phone: self.phone }
    }

    fn clear(&mut self, phone: bool) -> PairEpoch {
        self.cache = self.cache.wrapping_add(1);
        self.readers.clear();
        if phone {
            self.phone = self.phone.wrapping_add(1);
            self.open = None;
            self.pending.clear();
        }
        self.epoch()
    }

    fn release(&mut self, thread: i64) {
        if let Some(count) = self.readers.get_mut(&thread) {
            *count -= 1;
            if *count == 0 {
                self.readers.remove(&thread);
            }
        }
    }

    fn busy(&self, mut pending: Vec<i64>) -> Vec<i64> {
        pending.extend(self.open);
        pending.extend(self.readers.keys().copied());
        pending
    }
}

names! {
    pub enum PairRowEvent { All, Gone, Read, Notify, Silent }
}

wire! {
    pub struct PairReadTicket {
        pub phone: u32,
        pub thread: i64,
        pub through: Option<i64>,
        pub previous: Option<i64>,
        pub changed: bool,
    }
    pub struct PairReplayWork {
        pub token: u32,
        pub method: String,
        pub args: String,
        pub inspect: bool,
    }
    pub struct PairReplayNext {
        pub next: Option<PairReplayWork>,
        pub waiting: u32,
        pub changed: Option<i64>,
        pub save: Option<String>,
    }
    pub struct PairQueued {
        pub thread: i64,
        pub waiting: u32,
    }
    pub struct PairEpoch {
        pub cache: u32,
        pub phone: u32,
    }
    pub struct PairCacheStamp {
        pub thread: i64,
        pub revision: u32,
    }
    pub struct PairCachedThread<'a> {
        pub items: &'a str,
        pub limit: u32,
        pub ended: bool,
    }
    pub struct PairFetchJob {
        pub epoch: PairEpoch,
        pub thread: i64,
        pub read: PairRead,
        pub quiet: bool,
        pub retried: bool,
    }
    pub struct PairFetchNext {
        pub retry: Option<PairFetchJob>,
        pub record: Option<String>,
        pub revision: u32,
        pub notify: bool,
    }
    pub struct PairListBatch {
        pub ask: Option<String>,
        pub invalid: bool,
        pub gone: Vec<i64>,
        pub save: bool,
        pub notify: bool,
    }
}

// One callback may advance each request. A reply belongs to its original
// phone even when the cache is independently cleared while it is in flight.
enum Replay {
    Send { key: String, thread: i64, remaining: u32 },
    Receipt { ticket: PairReadTicket, mark: bool, rest: VecDeque<PairReadTicket> },
}

impl Mirror {
    fn issue(&mut self, replay: Replay, method: &str, args: String) -> PairReplayWork {
        self.serial = self.serial.wrapping_add(1);
        let token = self.serial;
        let inspect = matches!(replay, Replay::Receipt { mark: false, .. });
        self.pending.insert(token, replay);
        PairReplayWork { token, method: method.into(), args, inspect }
    }
}

impl PairReadTicket {
    fn current(&self, core: &Core) -> bool {
        self.phone == core.pair.mirror.phone && self.through == core.pair.texts.read.get(&self.thread).copied()
    }
}

fn replay_send(core: &mut Core, key: Option<&str>, failed: bool, remaining: u32) -> Option<PairReplayWork> {
    // Settle the last send even if this pass has no further work. New sends
    // appended while the phone was answering wait for the next reconnect.
    let (key, thread, args) = next_send(core, key, failed)?;
    let remaining = remaining.checked_sub(1)?;
    Some(core.pair.mirror.issue(Replay::Send { key, thread, remaining }, "send", args))
}

fn replay_read(core: &mut Core, mut rest: VecDeque<PairReadTicket>) -> Option<PairReplayWork> {
    let ticket = loop {
        let ticket = rest.pop_front()?;
        if ticket.current(core) {
            break ticket;
        }
    };
    let args = json!({"thread":ticket.thread}).to_string();
    Some(core.pair.mirror.issue(Replay::Receipt { ticket, mark: false, rest }, "conversation", args))
}

calls! {
    turn {
        pub fn pair_mirror_queue(core: &mut Core, phone: u32, key: &str, addresses: Vec<String>, body: &str) -> Option<PairQueued> {
            if core.pair.mirror.phone != phone { return None }
            let thread = pair_queue(core, key, addresses, body)?;
            Some(PairQueued { thread, waiting: pair_wait_count(core) })
        }
        pub fn pair_mirror_mark(core: &mut Core, thread: i64) -> PairReadTicket {
            let previous = core.pair.texts.read.get(&thread).copied();
            let changed = pair_mark_here(core, thread).changed;
            PairReadTicket { phone: core.pair.mirror.phone, thread, through: core.pair.texts.read.get(&thread).copied(), previous, changed }
        }
        /// Only a lost link adds a receipt to the retry queue. Refusals
        /// leave the local row read and restore any earlier debt for this thread.
        pub fn pair_mirror_refused(core: &mut Core, ticket: PairReadTicket) -> Option<String> {
            if !ticket.current(core) { return None }
            if let Some(previous) = ticket.previous {
                core.pair.texts.read.insert(ticket.thread, previous);
            } else {
                core.pair.texts.read.remove(&ticket.thread);
            }
            Some(core.pair.texts.read_waiting())
        }
        /// Persist the current set, never a snapshot taken before an async call.
        pub fn pair_mirror_settle(core: &mut Core, ticket: PairReadTicket, accepted: bool) -> Option<String> {
            if ticket.phone != core.pair.mirror.phone { return None }
            if accepted && ticket.current(core) {
                core.pair.texts.read.remove(&ticket.thread);
            }
            Some(core.pair.texts.read_waiting())
        }
        pub fn pair_replay_begin(core: &mut Core, phase: PairReconnect, phone: u32) -> Option<PairReplayWork> {
            if core.pair.mirror.phone != phone { return None }
            let mut pending = core.pair.mirror.pending.values();
            match phase {
                PairReconnect::Sends if !pending.any(|p| matches!(p, Replay::Send { .. })) => {
                    let remaining = pair_wait_count(core);
                    replay_send(core, None, false, remaining)
                }
                PairReconnect::Reads if !pending.any(|p| matches!(p, Replay::Receipt { .. })) => {
                    let rest = core.pair.texts.read.iter().map(|(&thread, &date)| PairReadTicket {
                        phone, thread, through: Some(date), previous: None, changed: false
                    }).collect();
                    replay_read(core, rest)
                }
                _ => None,
            }
        }
        pub fn pair_replay_abort(core: &mut Core, token: u32) {
            core.pair.mirror.pending.remove(&token);
        }
        pub fn pair_replay_next(core: &mut Core, token: u32, status: PairReplayStatus, row: Option<&str>) -> Option<PairReplayNext> {
            let replay = core.pair.mirror.pending.remove(&token)?;
            let plan = pair_replay(status);
            if !plan.advance { return None }
            let mut changed = None;
            let mut save = None;
            let next = match replay {
                Replay::Send { key, thread, remaining } => {
                    changed = Some(thread);
                    replay_send(core, Some(&key), plan.failed, remaining)
                }
                Replay::Receipt { ticket, mark, rest } => {
                    if !mark && !plan.failed && ticket.current(core) && row.is_some_and(|r| pair_owe_read(core, ticket.thread, r)) {
                        let args = json!({"thread": ticket.thread}).to_string();
                        Some(core.pair.mirror.issue(Replay::Receipt { ticket, mark: true, rest }, "markRead", args))
                    } else {
                        save = pair_mirror_settle(core, ticket, true);
                        replay_read(core, rest)
                    }
                }
            };
            Some(PairReplayNext { next, waiting: pair_wait_count(core), changed, save })
        }

        pub fn pair_mirror_start(core: &mut Core, read_waiting: &str) -> PairEpoch {
            pair_texts(core, read_waiting);
            core.pair.mirror.clear(true)
        }
        pub fn pair_mirror_clear(core: &mut Core, forget: bool) -> PairEpoch {
            pair_clear_cache(core);
            if forget { pair_texts(core, "{}") }
            core.pair.mirror.clear(forget)
        }
        /// Protect a conversation for the whole opening read, including any
        /// disk wait. Prefetch and notification probes need no such lease.
        pub fn pair_mirror_resident(core: &mut Core, epoch: PairEpoch, thread: i64, opening: bool) -> Option<bool> {
            if epoch != core.pair.mirror.epoch() { return None }
            if opening {
                *core.pair.mirror.readers.entry(thread).or_default() += 1;
            }
            Some(pair_resident(core, thread))
        }
        pub fn pair_mirror_focus(core: &mut Core, thread: Option<i64>) {
            core.pair.mirror.open = thread;
        }
        pub fn pair_mirror_recall(core: &mut Core, epoch: PairEpoch, thread: i64, kept: PairCachedThread<'_>) -> bool {
            epoch == core.pair.mirror.epoch() && pair_rows(core, thread, kept.items, kept.limit, false, Some(kept.ended))
        }
        /// Release the reader or acknowledge a save in the same turn that
        /// selects evictions. Pending hosts supply only their active futures.
        pub fn pair_mirror_trim(core: &mut Core, epoch: PairEpoch, pending: Vec<i64>, constrained: bool, release: Option<i64>, saved: Option<PairCacheStamp>) -> Vec<i64> {
            if epoch != core.pair.mirror.epoch() { return vec![] }
            if let Some(thread) = release { core.pair.mirror.release(thread); }
            if let Some(stamp) = saved && !pair_saved(core, stamp.thread, stamp.revision) { return vec![] }
            let busy = core.pair.mirror.busy(pending);
            pair_trim(core, None, busy, constrained)
        }
        /// The original revision and notification choice travel with the
        /// fetch. Only the count changes when a window needs a full retry.
        pub fn pair_mirror_fetch(core: &mut Core, epoch: PairEpoch, thread: i64, limit: u32, quiet: bool) -> Option<PairFetchJob> {
            if epoch != core.pair.mirror.epoch() { return None }
            let read = pair_read(core, thread, limit, false);
            (read.limit != 0).then_some(PairFetchJob { epoch, thread, read, quiet, retried: false })
        }
        pub fn pair_mirror_fetched(core: &mut Core, job: PairFetchJob, items: &str) -> Option<PairFetchNext> {
            let mut job = job;
            if job.epoch != core.pair.mirror.epoch() { return None }
            let got = pair_fetched(core, job.thread, job.read.clone(), items, job.retried, job.quiet);
            let retry = if let Some(limit) = got.retry_limit {
                job.read.limit = limit;
                job.retried = true;
                Some(job)
            } else if got.accepted { None } else { return None };
            Some(PairFetchNext { retry, record: got.record, revision: got.revision, notify: got.notify })
        }
        /// A disk snapshot cannot replace even a partial list already read
        /// from this phone. Check and merge atomically.
        pub fn pair_mirror_list(core: &mut Core, epoch: PairEpoch, items: &str, disk: bool) {
            if epoch == core.pair.mirror.epoch() && !(disk && core.pair.texts.loaded) {
                pair_list(core, items, disk);
            }
        }
        pub fn pair_mirror_page(core: &mut Core, epoch: PairEpoch, reply: Option<&str>, quiet: bool) -> Option<PairListBatch> {
            if epoch != core.pair.mirror.epoch() { return None }
            Some(match pair_page(core, reply) {
                None => PairListBatch { ask: None, invalid: true, gone: vec![], save: false, notify: false },
                Some(page) => PairListBatch {
                    ask: page.ask, invalid: false, gone: page.gone,
                    save: page.changed, notify: page.changed && !quiet,
                },
            })
        }
        pub fn pair_mirror_changed(core: &mut Core, epoch: PairEpoch, thread: i64, row: Option<&str>) -> Option<PairRowEvent> {
            if epoch != core.pair.mirror.epoch() { return None }
            Some(changed_row(core, thread, row))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_during_a_read_discards_disk_pages_phone_rows_and_their_acknowledgements() {
        let d = &mut Core::default();
        let old = pair_mirror_start(d, "{}");
        let job = pair_mirror_fetch(d, old.clone(), 7, 120, false).unwrap();
        assert!(pair_mirror_page(d, old.clone(), None, false).unwrap().ask.is_some());
        let next = pair_mirror_clear(d, false);
        assert_eq!(old.phone, next.phone);
        assert_ne!(old.cache, next.cache);
        assert!(pair_mirror_fetched(d, job, "[1]").is_none());
        assert!(!pair_mirror_recall(d, old.clone(), 7, PairCachedThread { items: "[1]", limit: 120, ended: true }));
        assert!(pair_mirror_page(d, old.clone(), Some(r#"{"items":[{"id":1}]}"#), false).is_none());
        assert!(pair_mirror_changed(d, old.clone(), 7, Some(r#"{"id":7}"#)).is_none());
        pair_mirror_list(d, old, r#"[{"id":1}]"#, true);
        assert!(!pair_index(d).loaded);
        assert_eq!(pair_messages(d, 7, None), "[]");
        let request = pair_mirror_fetch(d, next.clone(), 7, 120, false).unwrap();
        let current = pair_mirror_fetched(d, request, "[2]").unwrap();
        assert!(current.notify && current.record.is_some());
        assert_eq!(pair_messages(d, 7, None), "[2]");
        assert_ne!(pair_mirror_clear(d, true).phone, next.phone);
    }

    #[test]
    fn an_open_reader_releases_only_its_own_hold_on_saved_rows() {
        let d = &mut Core::default();
        let epoch = pair_mirror_start(d, "{}");
        for thread in 1..=10 {
            assert!(pair_mirror_recall(d, epoch.clone(), thread, PairCachedThread { items: "[1]", limit: 120, ended: true }));
        }
        pair_mirror_focus(d, Some(1));
        for _ in 0..2 {
            assert_eq!(pair_mirror_resident(d, epoch.clone(), 2, true), Some(true));
        }
        let mut busy = d.pair.mirror.busy(vec![4, 7]);
        busy.sort_unstable();
        assert_eq!(busy, [1, 2, 4, 7]);
        let stale = PairCacheStamp { thread: 3, revision: 0 };
        assert!(pair_mirror_trim(d, epoch.clone(), vec![], true, None, Some(stale)).is_empty());
        assert_eq!(pair_mirror_trim(d, epoch.clone(), vec![4, 7], true, Some(2), None), [3, 5]);
        assert!(d.pair.mirror.busy(vec![]).contains(&2));
        pair_mirror_trim(d, epoch, vec![], true, Some(2), None);
        assert_eq!(d.pair.mirror.busy(vec![]), [1]);
    }

    #[test]
    fn partial_answers_win_over_a_late_disk_snapshot_and_quiet_pages_still_save() {
        let d = &mut Core::default();
        let epoch = pair_mirror_start(d, "{}");
        pair_mirror_list(d, epoch.clone(), r#"[{"id":1}]"#, false);
        pair_mirror_list(d, epoch.clone(), r#"[{"id":2}]"#, true);
        assert_eq!(pair_order(d), [1]);
        assert!(!pair_index(d).whole);
        let start = pair_mirror_page(d, epoch.clone(), None, true).unwrap();
        assert!(start.ask.is_some() && !start.save && !start.notify);
        let done = pair_mirror_page(d, epoch.clone(), Some(r#"{"items":[{"id":3}]}"#), true).unwrap();
        assert!(done.ask.is_none() && !done.invalid && done.save && !done.notify);
        assert_eq!(done.gone, [1]);
        assert_eq!(pair_mirror_changed(d, epoch, 3, None), Some(PairRowEvent::Gone));
    }

    #[test]
    fn sends_are_ordered_and_callbacks_are_single_use() {
        use PairReplayStatus::*;
        let d = &mut Core::default();
        let phone = pair_mirror_start(d, "{}").phone;
        pair_list(d, r#"[{"id":4,"people":[{"address":"+1 (555) 000-1000"}]}]"#, true);
        for (name, n) in [("first", 1), ("second", 2)] {
            assert_eq!(pair_mirror_queue(d, phone, name, vec!["5550001000".into()], name), Some(PairQueued { thread: 4, waiting: n }));
        }
        let first = pair_replay_begin(d, PairReconnect::Sends, phone).unwrap();
        assert_eq!(first.method, "send");
        assert!(first.args.contains("first") && !first.inspect);
        assert!(pair_replay_begin(d, PairReconnect::Sends, phone).is_none());
        assert!(pair_replay_next(d, first.token, Offline, None).is_none());
        let retry = pair_replay_begin(d, PairReconnect::Sends, phone).unwrap();
        assert_eq!(first.args, retry.args);
        let next = pair_replay_next(d, retry.token, Refused, None).unwrap();
        assert_eq!((next.waiting, next.changed), (1, Some(4)));
        let second = next.next.unwrap();
        assert!(second.args.contains("second"));
        assert!(pair_replay_next(d, retry.token, Accepted, None).is_none());
        let done = pair_replay_next(d, second.token, Accepted, None).unwrap();
        assert_eq!(done.waiting, 0);
        assert!(done.next.is_none());
        assert!(pair_waiting(d, 4).contains("first"));
    }

    #[test]
    fn read_replay_observes_current_rows_and_stops_on_disconnect() {
        use PairReplayStatus::*;
        let d = &mut Core::default();
        let phone = pair_mirror_start(d, r#"{"5":2,"3":1}"#).phone;
        let ask = pair_replay_begin(d, PairReconnect::Reads, phone).unwrap();
        assert!(ask.inspect);
        assert_eq!(ask.args, r#"{"thread":5}"#);
        let unread = Some(r#"{"unread":true,"date":1}"#);
        let mark = pair_replay_next(d, ask.token, Accepted, unread).unwrap().next.unwrap();
        assert_eq!(mark.method, "markRead");
        assert!(pair_replay_next(d, mark.token, Offline, None).is_none());
        assert_eq!(pair_read_debts(d), [5, 3]);
        let ask = pair_replay_begin(d, PairReconnect::Reads, phone).unwrap();
        let newer = Some(r#"{"unread":true,"date":3}"#);
        let next = pair_replay_next(d, ask.token, Accepted, newer).unwrap();
        assert_eq!(next.save.as_deref(), Some(r#"{"3":1}"#));
        let last = next.next.unwrap();
        assert_eq!(last.method, "conversation");
        assert_eq!(last.args, r#"{"thread":3}"#);
        assert_eq!(pair_replay_next(d, last.token, Refused, None).unwrap().save.as_deref(), Some("{}"));
    }

    #[test]
    fn late_receipts_cannot_settle_a_new_read_or_a_new_phone() {
        let d = &mut Core::default();
        let phone = pair_mirror_start(d, "{}").phone;
        pair_list(d, r#"[{"id":4,"unread":true,"date":42}]"#, true);
        let ticket = pair_mirror_mark(d, 4);
        let ask = pair_replay_begin(d, PairReconnect::Reads, phone).unwrap();
        pair_list(d, r#"[{"id":4,"unread":true,"date":43}]"#, true);
        let latest = pair_mirror_mark(d, 4);
        assert_eq!(pair_mirror_settle(d, ticket, true).as_deref(), Some(r#"{"4":43}"#));
        assert!(pair_replay_next(d, ask.token, PairReplayStatus::Accepted, Some(r#"{"unread":true,"date":42}"#)).unwrap().next.is_none());
        let pending = pair_replay_begin(d, PairReconnect::Reads, phone).unwrap();
        pair_mirror_clear(d, true);
        assert!(pair_replay_next(d, pending.token, PairReplayStatus::Accepted, None).is_none());
        assert!(pair_mirror_settle(d, latest, false).is_none());
        assert!(pair_mirror_queue(d, phone, "k", vec!["1".into()], "body").is_none());
    }
}
