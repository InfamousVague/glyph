//! What can be asked of what an account's devices keep the same. Where something is given a `work` of the caller's choosing,
//! `account_said` answers under it.
use super::carried::{self, CarriedConnection, CarriedDraft, CarriedNow};
use super::copies::{self, Over};
use super::kept::{KeptNot, Thing};
use super::outside::{account_said, object};
use super::parts::RECORDS;
use super::{record, shared, things};
use crate::json::Json;
use crate::packs::portable::{self, Topic};
use crate::running::Core;
use crate::{calls, wire};
use std::collections::BTreeMap;

wire! {
    /// Something the app keeps, as it is to be from now on.
    pub struct ToKeep {
        pub name: String,
        pub value: String,
    }
    pub struct ListsKeyChange {
        pub save_before: bool,
        pub save_own: bool,
        pub checked: String,
        pub announce: bool,
    }
    pub struct ThingsTurned {
        /// Whether another account was here before.
        pub other: bool,
        pub changed_owner: bool,
        pub to: Vec<ToKeep>,
    }
}

fn to_keep(all: Vec<(String, String)>) -> Vec<ToKeep> {
    all.into_iter().map(|(name, value)| ToKeep { name, value }).collect()
}

/// What becomes of an answer that is a JSON object.
fn said(core: &mut Core, work: u32, whole: Option<Json>, not: Option<KeptNot>) {
    account_said(core, work, whole.map(|whole| whole.to_string()).as_deref(), not);
}

calls! {
    now {
        /// Optional reads can ignore a missing or unusable record. A writer must
        /// never treat one of these answers as permission to replace that record.
        pub fn kept_quiet(problem: KeptNot) -> bool {
            matches!(problem, KeptNot::Unreadable | KeptNot::Old | KeptNot::Lost | KeptNot::NoAccount)
        }
        pub fn kept_optional(problem: KeptNot, strict: bool) -> bool {
            !strict && kept_quiet(problem)
        }
        pub fn lists_key_checked(checked: &str, current: &str) -> String {
            if checked == current { current.into() } else { String::new() }
        }
        /// Tell the other installs only when the key proven to open these
        /// lists changes. The previous key is kept quietly for recovery.
        pub fn lists_key_change(checked: &str, current: &str, previous: &str, own: &str, before: &str, good: bool) -> ListsKeyChange {
            let was = lists_key_checked(checked, current);
            let next = if good { own } else { "" };
            ListsKeyChange { save_before: previous != before, save_own: current != own, checked: next.to_owned(), announce: next != was }
        }
        pub fn lists_lent(paired: bool, address: &str) -> bool {
            paired && address.is_empty()
        }
        pub fn profile_callsign(owner: &str, current: &str, notes: &str, saved: &str) -> String {
            if owner == current { notes.into() } else { profile_saved_notes(owner, saved) }
        }
        pub fn profile_saved_notes(owner: &str, saved: &str) -> String {
            if !saved.is_empty() && super::profile::is_notes(saved) { saved.into() } else { owner.into() }
        }
        /// The two existing device keys. Callers of the raw form already have
        /// a split phrase (including legacy fixtures). Stored phrases are always checked.
        pub fn account_device_key(phrase: &str, mine: bool, checked: bool) -> Option<Vec<u8>> {
            let words = if checked { Some(super::words::Words::read(phrase)?) } else { None };
            let seed = zeroize::Zeroizing::new(crate::crypto::words_seed(words.as_ref().map_or(phrase, super::words::Words::text), ""));
            Some(if mine {super::kept::mine_key(&seed)} else {super::kept::blob_key(&seed)})
        }
        /// A paired computer or browser can hold only the conversation key.
        pub fn account_mine_copy(kept: Option<&str>) -> Option<Vec<u8>> {
            crate::files::unhex(kept.filter(|s| s.len() == 64)?)
        }
        /// A name that says nothing of what it is for, and is another for every account: what a line of it is called.
        pub fn hidden_name(account: &str, service: &str, user: &str, of: Option<&str>) -> String {
            portable::hidden_name(account, service, user, of)
        }
        /// Whether a choice of the filters, or of the other choices, may be this.
        pub fn choice_carried(choice: &str, value: &str) -> bool {
            [Topic::Preferences, Topic::Filters].iter().any(|topic| topic.takes(choice, value))
        }
        /// The names of the choices that are carried in a slot.
        pub fn choices_carried(slot: u8) -> Vec<String> {
            let topic = [Topic::Preferences, Topic::Filters].into_iter().find(|topic| *topic as u8 == slot);
            topic.map(Topic::choices).unwrap_or_default().iter().map(|name| (*name).into()).collect()
        }
        /// `address` is signed in to on a device that was in the account `was`, or in the one it was last signed out of; `me` is
        /// the identity of who signs in, or empty. What becomes of what is kept of a person's own, of all that is `kept`, with the
        /// `pieces` of a profile that have choices.
        pub fn own_things_turn(kept: Vec<ToKeep>, pieces: Vec<&str>, address: &str, was: Option<&str>, me: &str) -> ThingsTurned {
            let kept: BTreeMap<_, _> = kept.into_iter().map(|one| (one.name, one.value)).collect();
            let (other, to) = things::turn_to(|name| kept.get(name).cloned().unwrap_or_default(), &pieces, address, was, me);
            let owner=was.or_else(||kept.get(things::OF).map(String::as_str)).unwrap_or_default();
            ThingsTurned { other, changed_owner: other && !owner.is_empty(), to: to_keep(to) }
        }
        /// The account at `from` is at `to` now, the same person's: what is to be kept of whose the things here are, and of the
        /// records its devices share.
        pub fn account_goes_on(kept: Vec<ToKeep>, from: &str, to: &str) -> Vec<ToKeep> {
            let kept: BTreeMap<_, _> = kept.into_iter().map(|one| (one.name, one.value)).collect();
            let records = (0..RECORDS.len() as u8).filter_map(|slot| {
                let name = shared::kept_as(slot);
                let value = record::moved(kept.get(&name)?, from, to)?;
                Some((name, value))
            });
            let things = things::moved(|name| kept.get(name).cloned().unwrap_or_default(), from, to);
            to_keep(records.chain(things).collect())
        }
    }
    turn {
        /// The relay is connected anew or no more, or another account is signed in to: what was read of the account's before is of
        /// no use, and whoever waits for it is told so.
        pub fn account_afresh(core: &mut Core) {
            copies::afresh(core);
        }
        /// Reads what the relay keeps for the account, by its number there: 0 the lists, 1 the blob, and from 2 on the records. None
        /// where nothing is kept.
        pub fn kept_read(core: &mut Core, work: u32, index: i64) {
            let Some(thing) = Thing::numbered(index) else { return said(core, work, None, Some(KeptNot::Refused)) };
            copies::read(core, thing, move |core, found| match found {
                Ok(found) => said(core, work, found.whole.map(Json::from), None),
                Err(not) => said(core, work, None, Some(not)),
            });
        }
        /// Writes the lists (0) or the blob (1). `from_read`: over the one read last, and not where another device wrote since.
        pub fn kept_write(core: &mut Core, work: u32, index: i64, whole: &str, from_read: bool) {
            let Some(thing @ (Thing::Lists | Thing::Blob)) = Thing::numbered(index) else {
                return said(core, work, None, Some(KeptNot::Refused));
            };
            let over = if from_read { Over::Read } else { Over::Any };
            copies::write(core, thing, object(whole), over, move |core, went| said(core, work, None, went.err()));
        }
        /// Another device of the account opens the lists with this key.
        pub fn lists_key_take(core: &mut Core, key: &str) {
            copies::take_lists_key(core, key.into());
        }

        /// The records with these numbers are kept the same from now on, and nothing of them is before.
        pub fn records_begin(core: &mut Core, slots: Vec<i64>) {
            shared::begin(core, slots.into_iter().filter_map(|slot| u8::try_from(slot).ok()).collect());
        }
        pub fn records_end(core: &mut Core) {
            shared::end(core);
        }
        /// Something that is in them may have changed here.
        pub fn records_touched(core: &mut Core) {
            shared::touched(core);
        }
        /// They may have changed at the relay, or it is reached again.
        pub fn records_soon(core: &mut Core) {
            shared::soon(core);
        }
        /// Reads them now. No `not` in the answer: what is here is the account's as it stands, or there is none.
        pub fn records_read(core: &mut Core, work: u32) {
            shared::read_all(core, work);
        }

        /// What the devices of `account` carry to each other for whoever asks for it is kept the same from now on; an empty one is
        /// none.
        pub fn carry_begin(core: &mut Core, account: &str) {
            carried::begin(core, account);
        }
        /// The person wants a topic carried on this device, or no more: 0 for the chats of other apps, 1 choices, 2 reminders,
        /// 3 filters, 4 unfinished messages, 5 the settings of packs.
        pub fn carry(core: &mut Core, slot: u8, on: bool) {
            carried::set(core, slot, on);
        }
        /// Something that is carried may have changed here.
        pub fn carry_touched(core: &mut Core) {
            carried::touched(core);
        }
        /// It may have changed at the relay, or the relay is reached again.
        pub fn carry_soon(core: &mut Core) {
            carried::soon(core);
        }
        /// The person asks for what a relay lost to be mended.
        pub fn carry_mend(core: &mut Core) {
            carried::mend(core);
        }
        pub fn connection_first(core: &mut Core, name: &str) {
            carried::move_first(core, name);
        }
        pub fn connection_rename(core: &mut Core, name: &str, label: &str) {
            carried::rename(core, name, label);
        }
        /// Has a connection forgotten on every device, or told of again where it is here.
        pub fn connection_list(core: &mut Core, name: &str, on: bool) {
            carried::list(core, name, on);
        }
        /// Hides a connection on this device alone.
        pub fn connection_hide(core: &mut Core, name: &str, yes: bool) {
            carried::hide(core, name, yes);
        }
        /// Keeps what is being written in a chat, or that it was sent or emptied. `from`: the one that was loaded there. What is
        /// kept now, if anything.
        pub fn draft_write(core: &mut Core, chat: &str, text: &str, from: Option<CarriedDraft>) -> Option<CarriedDraft> {
            carried::write_draft(core, chat, text, from)
        }
    }
    watch {
        /// How carrying goes.
        pub fn carried_now(core: &Core) -> CarriedNow {
            carried::now(core)
        }
        /// The accounts at other apps of all the account's devices.
        pub fn carried_connections(core: &Core) -> Vec<CarriedConnection> {
            carried::connections(core)
        }
        /// The unfinished messages of them, the one that was changed last first.
        pub fn carried_drafts(core: &Core) -> Vec<CarriedDraft> {
            carried::drafts(core)
        }
    }
}

#[cfg(test)]
mod profile_bridge_tests {
    use super::*;

    #[test]
    fn lists_only_announce_a_change_of_the_checked_key() {
        // Recorded writes, onListsKey notifications and checked values from Me._listsKey.
        let write = lists_key_change("", "", "", "a", "", false);
        assert!(write.save_own && !write.save_before && !write.announce);
        let opened = lists_key_change("", "a", "", "a", "", true);
        assert!(opened.announce && !opened.save_own);
        assert_eq!(opened.checked, "a");
        let again = lists_key_change("a", "a", "", "a", "", true);
        assert!(!again.announce && !again.save_own && !again.save_before);
        let taken = lists_key_change("a", "a", "", "b", "a", false);
        assert!(taken.announce && taken.save_own && taken.save_before);
        assert_eq!(taken.checked, "");
        assert_eq!(lists_key_checked("b", "different"), "");
        assert!(lists_lent(true, ""));
        assert!(!lists_lent(true, "account"));
        assert!(kept_optional(KeptNot::NoAccount, false));
        assert!(!kept_optional(KeptNot::NoAccount, true));
        assert!(!kept_optional(KeptNot::Conflict, false));
        assert_eq!(profile_callsign("me", "me", "orbit-1", "orbit-2"), "orbit-1");
        assert_eq!(profile_callsign("you", "me", "orbit-1", "orbit-2"), "orbit-2");
    }
}
