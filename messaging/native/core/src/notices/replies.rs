//! A notification reply is a one-time send request. A later successful
//! database open may restore its words, never the request to send them.
use super::Notices;
use crate::{chats, running::Core, text::units};
use std::sync::atomic::{AtomicU32, Ordering};
use zeroize::Zeroizing;

#[derive(Clone, Copy)]
pub(super) struct Generation(u32);

impl Default for Generation {
    fn default() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

crate::wire! {
    /// A notification is bound before the first await. These handles are only
    /// for this process and never go into the phone notification or a backup.
    pub struct ReplyTarget {
        pub owner: u32,
        pub thread: i64,
        pub source: Option<ReplySource>,
    }
    pub struct ReplySource {
        pub opened: u32,
        pub instance: u32,
        pub database: Option<String>,
        pub address: String,
        pub made: i64,
    }
    pub struct PreparedReply {
        pub target: ReplyTarget,
        pub offer: chats::UsernameOffer,
    }
}

pub(super) struct Unsent {
    store: String,
    target: ReplyTarget,
    words: Zeroizing<String>,
}

impl Notices {
    pub(crate) fn delivery_owner(&self) -> u32 {
        self.owner.0
    }

    pub(crate) fn forget_replies(&mut self) {
        self.owner = Generation::default();
        self.replies.clear();
    }
}

pub(super) fn target(core: &Core, thread: i64) -> ReplyTarget {
    let source = core.chats.reply_source(thread).map(|(address, made, instance)| {
        #[cfg(not(target_family = "wasm"))]
        let database = core.database.as_ref().and_then(crate::linked::database_id);
        #[cfg(target_family = "wasm")]
        let database = None;
        ReplySource { opened: core.notices.opened.0, instance, database, address: address.into(), made }
    });
    let owner = if core.chats.are_open() && source.is_none() { 0 } else { core.notices.delivery_owner() };
    ReplyTarget { owner, thread, source }
}

pub(super) fn prepare(core: &mut Core, before: ReplyTarget, tries: i64, every_us: i64) -> Option<PreparedReply> {
    if before.owner != core.notices.delivery_owner() || before.thread < 1 << 40 {
        return None;
    }
    let target = target(core, before.thread);
    let source = target.source.as_ref()?;
    if !source.address.starts_with('@') || before.source.as_ref().is_some_and(|old| old != source) {
        return None;
    }
    let offer = chats::chat_offer(core, &source.address, false, Some(tries), Some(every_us))?;
    if offer.instance != source.instance {
        return None;
    }
    chats::chat_read(core, before.thread);
    Some(PreparedReply { target, offer })
}

pub(super) fn hold(core: &mut Core, store: &str, target: ReplyTarget, words: &str) {
    let words = units::trim(words);
    if target.owner != core.notices.delivery_owner() || target.thread < 1 << 40 || words.is_empty() || store.is_empty() {
        return;
    }
    let waiting = &mut core.notices.replies;
    // Same bound as the phone's pending notification buttons.
    if waiting.len() >= 50 {
        waiting.pop_front();
    }
    waiting.push_back(Unsent { store: store.into(), target, words: Zeroizing::new(words.into()) });
    recover(core, store);
}

pub(super) fn recover(core: &mut Core, store: &str) {
    if !core.chats.are_open() {
        return;
    }
    for reply in std::mem::take(&mut core.notices.replies) {
        if reply.store != store || reply.target.owner != core.notices.delivery_owner() {
            continue;
        }
        let thread = reply.target.thread;
        let Some(now) = target(core, thread).source.filter(|it| it.address.starts_with('@')) else { continue };
        if let Some(old) = &reply.target.source {
            // Even a recreated conversation with the same name can reuse an id.
            // Only a reopen of the original database may change the instance.
            let same = if old.opened == now.opened { old.instance == now.instance } else { old.database.is_some() && old.database == now.database };
            if !same || old.address != now.address || old.made != now.made {
                continue;
            }
        }
        let busy = core.chats.list_texts().any(|(id, _, _, draft)| id == thread && draft.is_some());
        if busy || reply.target.source.is_some() {
            // A reply already offered to a route is a failed row. Keep any
            // earlier draft, even when the chats were shut before we started.
            if let Some(offer) = chats::chat_offer(core, &now.address, false, None, None)
                && offer.instance == now.instance
            {
                chats::chat_not_sent(core, offer, &reply.words);
            }
        } else {
            chats::chat_draft(core, thread, &reply.words);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{prepare, recover, target};
    use crate::notices::menu::{ButtonAction, ChatButtonStep, chat_button_step};
    use crate::running::tests::Device;
    use crate::{chats, running::Core};

    fn hold(core: &mut Core, store: &str, thread: i64, words: &str) {
        let mut pressed = target(core, thread);
        // This fixture models an initial press while the chats are unavailable.
        pressed.source = None;
        super::hold(core, store, pressed, words);
    }

    #[test]
    fn retry_must_still_belong_to_this_instance_and_account() {
        let mut device = Device::new([]);
        device.turn(|core| {
            chats::chats_begin(core, None, None, 1 << 40, None, None, false).unwrap();
            let thread = chats::chat_with(core, "@river");
            let press = target(core, thread);
            let prepared = prepare(core, press.clone(), 2, 0).unwrap();
            assert!(chats::chat_offer_current(core, prepared.offer.clone()));
            chats::chats_delete(core, vec![thread]);
            assert_eq!(chats::chat_with(core, "@river"), thread);
            assert!(!chats::chat_offer_current(core, prepared.offer.clone()));
            assert!(!chats::chat_not_sent(core, prepared.offer, "old"));
            super::hold(core, "phone", prepared.target, "old");
            assert!(prepare(core, press, 2, 0).is_none());
            let next = target(core, thread);
            let prepared = prepare(core, next.clone(), 2, 0).unwrap();
            crate::running::signed_in(core, "another");
            crate::running::signed_in(core, "");
            assert!(!chats::chat_offer_current(core, prepared.offer.clone()));
            assert!(!chats::chat_not_sent(core, prepared.offer, "private"));
            assert!(prepare(core, next, 2, 0).is_none());
            super::hold(core, "phone", prepared.target, "private");
            assert!(core.notices.replies.is_empty());
            assert!(core.chats.list_texts().next().unwrap().3.is_none());
            assert!(chats::chat_rows(core, thread, 0).is_empty());
        });
    }

    #[test]
    fn leaving_retires_pending_attempts_even_before_the_identity_label_changes() {
        let mut device = Device::new([]);
        device.turn(|core| {
            chats::chats_begin(core, None, None, 1 << 40, None, None, false).unwrap();
            let thread = chats::chat_with(core, "@river");
            let press = target(core, thread);
            let prepared = prepare(core, press, 2, 0).unwrap();
            chats::chats_end(core);
            super::hold(core, "phone", prepared.target.clone(), "one");
            assert_eq!(core.notices.replies.len(), 1);
            crate::notices::notice_leave_account(core);
            super::hold(core, "phone", prepared.target, "two");
            assert!(core.notices.replies.is_empty());
            assert!(!chats::chat_offer_current(core, prepared.offer));
        });
    }

    #[test]
    fn a_button_can_retry_only_an_open_and_only_once() {
        use ChatButtonStep::*;
        let thread = (1 << 40) + 1;
        for (button, applied) in [(ButtonAction::Reply, Reply), (ButtonAction::MarkRead, Read), (ButtonAction::Mute, Mute)] {
            assert_eq!(chat_button_step(button, 7, false, false, false), Ignore);
            assert_eq!(chat_button_step(button, thread, false, true, false), Reopen);
            assert_eq!(chat_button_step(button, thread, true, true, true), applied);
            let missed = if button == ButtonAction::Reply { Unsent } else { Ignore };
            assert_eq!(chat_button_step(button, thread, false, true, true), missed);
            assert_eq!(chat_button_step(button, thread, true, false, true), missed);
        }
        assert_eq!(chat_button_step(ButtonAction::Nothing, thread, false, false, false), Ignore);
    }

    #[test]
    fn no_recovery_into_another_account_store_or_a_missing_thread() {
        let mut device = Device::new([]);
        device.turn(|core| {
            chats::chats_end(core);
            hold(core, "phone", (1 << 40) + 17, "private");
            assert_eq!(core.notices.replies.len(), 1);
            crate::running::signed_in(core, "another");
            assert!(core.notices.replies.is_empty());
            hold(core, "phone", (1 << 40) + 17, "private");
            hold(core, "elsewhere", (1 << 40) + 19, "private");
            let old = br#"{"threads":[{"id":1099511627795,"a":"@river","rows":[]}]}"#;
            chats::chats_begin(core, None, None, 1 << 40, Some(old), None, false).unwrap();
            assert_eq!(core.notices.replies.len(), 2);
            recover(core, "phone");
            assert!(core.notices.replies.is_empty());
            assert_eq!(core.chats.list_texts().count(), 1);
            assert!(core.chats.list_texts().next().unwrap().3.is_none());
        });
    }

    #[test]
    fn one_local_draft_without_delivery_or_replacing_other_words() {
        let mut device = Device::new([]);
        device.turn(|core| {
            chats::chats_begin(core, None, None, 1 << 40, None, None, false).unwrap();
            let thread = chats::chat_with(core, "@river");
            hold(core, "phone", thread, "  first  ");
            let draft = |core: &Core| core.chats.list_texts().next().unwrap().3.unwrap().to_owned();
            assert_eq!(draft(core), "first");
            assert!(chats::chat_rows(core, thread, 0).is_empty());
            hold(core, "phone", thread, "second");
            recover(core, "phone");
            assert_eq!(draft(core), "first");
            let rows = chats::chat_rows(core, thread, 0);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].body, "second");
            assert_eq!(rows[0].state, chats::ChatState::Failed);
            assert!(core.notices.replies.is_empty());
        });
    }
}
