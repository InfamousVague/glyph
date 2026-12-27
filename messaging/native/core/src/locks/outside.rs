//! A vault while the device holds its file lock. Only committed items are shown.
use super::items::{self, Act, Grant, Item, Items};
use super::vault::{self, Do, Saved, Vault, Why};
use crate::json::Json;
use crate::running::{Core, vault_delete_file, vault_done, vault_send, vault_shut, vault_write};
use crate::{calls, json, wire};
use zeroize::Zeroizing;

wire! {
    /// Host timer delays in milliseconds.
    pub struct VaultTimings {
        pub activity: i64,
        pub focus: i64,
        pub clipboard: i64,
    }
    pub struct VaultCollection {
        pub number: i64,
        pub id: String,
    }
    pub struct VaultCard {
        pub id: String,
        pub once: bool,
        pub expires: i64,
    }
}

calls! {
    now {
        pub fn vault_timings() -> VaultTimings {
            VaultTimings { activity: 1_000, focus: 5_000, clipboard: 30_000 }
        }
        pub fn vault_lifetimes() -> Vec<i64> {
            items::LASTS.to_vec()
        }
        pub fn vault_device(web: bool, own_network: bool) -> bool {
            !web && own_network
        }
        /// Reject unrelated or unprotected traffic before consulting the secure store.
        pub fn vault_packet(kind: &str, encrypted: bool, peer_key: bool) -> bool {
            kind == vault::KIND && encrypted && peer_key
        }
        pub fn vault_peer(active: bool, verified: bool, known_key: bool) -> bool {
            active && verified && known_key
        }
        pub fn vault_host(reviewed: bool, approved: bool, paused: bool, feature: bool) -> bool {
            reviewed && approved && !paused && feature
        }
        pub fn vault_owner(id: Option<&str>, friends: Option<&str>) -> Option<String> {
            id.filter(|id| items::is_id(id) && friends == Some(*id)).map(String::from)
        }
        /// A comparison belongs to the key, the account and the friend currently at this address.
        pub fn vault_verified(id: &str, buddy: &str, state: &str, address: Option<&str>, key: &str, kept: &str) -> bool {
            state == "yes" && buddy == id && address == Some(id)
                && crate::signed::account_key(key).and_then(|k| crate::crypto::name_of(&k)).as_deref() == Some(id)
                && crate::signed::safety_was_compared(kept, id, key)
        }
        pub fn vault_id() -> String {
            items::new_id()
        }
        pub fn vault_available(account: &str, busy: bool) -> bool {
            !busy && items::is_id(account)
        }
        pub fn vault_name(account: &str) -> Option<String> {
            items::is_id(account).then(|| vault::name(account))
        }
        pub fn vault_password(length: i64, digits: bool) -> Option<String> {
            Some(items::new_password(length.try_into().ok()?, digits)?.to_string())
        }
        pub fn vault_slot(record: &str) -> Option<u8> {
            Some(vault::read_record(record)?.0)
        }
        pub fn vault_most() -> u32 {
            vault::MOST as u32
        }
        pub fn vault_kind() -> String {
            vault::KIND.into()
        }
        pub fn vault_card(text: &str) -> Option<VaultCard> {
            let (id, once, expires) = items::read_card(text)?;
            Some(VaultCard { id: id.into(), once, expires })
        }
        pub fn vault_card_text(id: &str, once: bool, expires: i64) -> String {
            items::card_text(id, once, expires)
        }
        pub fn vault_active(expires: i64, now: i64) -> bool {
            items::is_on(expires, now)
        }
    }
    turn {
        /// No record and no file for a new vault. Either one on its own is an error.
        pub fn vault_open(core: &mut Core, account: &str, record: Option<&str>, file: Option<&[u8]>) -> bool {
            if core.locks.lock.locked() || core.locks.vault.is_some() {
                return false;
            }
            let Some(next) = Vault::open(account, record, file, core.now) else { return false };
            if next.items().all().is_none() {
                return false;
            }
            core.locks.vault = Some(next);
            core.locks.items = true;
            run(core);
            true
        }
        pub fn vault_touch(core: &mut Core) {
            if let Some(it) = core.locks.vault.as_mut() {
                it.tick(core.now);
                it.touch(core.now);
                run(core)
            }
        }
        pub fn vault_close(core: &mut Core) {
            if let Some(it) = core.locks.vault.as_mut() {
                it.shut(Why::Left);
                run(core)
            }
        }
        /// Reserve the identifier with the request. A later collection can be committed before the host
        /// resumes, so the last key in a view is not a receipt for a particular request.
        pub fn vault_collect(core: &mut Core, name: &str) -> VaultCollection {
            let id = items::new_id();
            let number = act(core, Act::Collect { id: id.clone(), name: name.into() });
            VaultCollection { number, id }
        }
        pub fn vault_save(core: &mut Core, id: &str, title: &str, kind: &str, user: &str, value: &str, folder: Option<&str>) -> i64 {
            act(
                core,
                Act::Save(Item {
                    id: id.into(),
                    title: title.into(),
                    kind: kind.into(),
                    user: user.into(),
                    value: value.into(),
                    collection: folder.map(Into::into),
                }),
            )
        }
        pub fn vault_delete(core: &mut Core, id: &str) -> i64 {
            act(core, Act::Delete(id.into()))
        }
        pub fn vault_share(core: &mut Core, target: &str, friend: &str, lasts: i64, collection: bool, once: bool) -> i64 {
            act(core, Act::Share { target: target.into(), friend: friend.into(), lasts, collection, once })
        }
        pub fn vault_revoke(core: &mut Core, id: &str) -> i64 {
            act(core, Act::Revoke(id.into()))
        }
        /// The receipt from the key store. A missing record is different from a read that failed.
        pub fn vault_saved(core: &mut Core, went: bool, read: bool, record: Option<&str>) {
            let Some(it) = core.locks.vault.as_mut() else { return };
            it.saved(Saved { went, there: read.then_some(record) }, core.now);
            core.locks.items = true;
            run(core)
        }
        /// Friends with a verified safety number and a route.
        pub fn vault_friends(core: &mut Core, friends: Vec<String>) {
            if let Some(it) = core.locks.vault.as_mut() {
                it.speak_with(friends.into_iter().filter(|id| items::is_id(id)).collect());
                run(core)
            }
        }
        pub fn vault_look(core: &mut Core, friend: &str, grant: &str) -> bool {
            let ok = core.locks.vault.as_mut().is_some_and(|it| it.look(friend, grant, core.now));
            run(core);
            ok
        }
        pub fn vault_heard(core: &mut Core, from: &str, packet: &str) {
            if let Some(it) = core.locks.vault.as_mut()
                && let Some(body) = Json::read(packet)
            {
                it.heard(from, &body, core.now);
                run(core)
            }
        }
    }
    feed {
        /// What is on screen, after each successful write. Empty once closed.
        pub fn vault_items(core: &Core, first: bool) -> Option<String> {
            (first || core.locks.items).then(|| open(core).and_then(|it| shown(it.kept())).unwrap_or_default())
        }
        /// A share while it is being looked at. Empty while a change is being checked.
        pub fn vault_handed(core: &Core, first: bool) -> Option<String> {
            (first || core.locks.handed).then(|| open(core).and_then(Vault::shown).map(|it| it.text().to_string()).unwrap_or_default())
        }
    }
}

fn shown(items: &Items) -> Option<String> {
    let folders = Json::from(crate::json::Map(items.collections().map(|(id, name)| (id.into(), name.into())).collect()));
    let grants: Vec<_> = items.grants().map(|grant| grant.json()).collect();
    let opened: Vec<_> = items
        .all()?
        .iter()
        .map(|item| {
            let mut one = item.json().into_map();
            one.set("folder", item.collection.as_deref());
            Json::from(one)
        })
        .collect();
    Some(Zeroizing::new(json!({"items":opened,"folders":folders,"grants":grants})).secret().to_string())
}

fn open(core: &Core) -> Option<&Vault> {
    core.locks.vault.as_ref().filter(|it| !it.is_shut())
}

fn act(core: &mut Core, act: Act) -> i64 {
    let Some(vault) = core.locks.vault.as_mut().filter(|it| !it.is_shut()) else { return 0 };
    let number = vault.act(act, core.now);
    run(core);
    number as i64
}

fn wake(core: &mut Core) {
    if let Some(vault) = core.locks.vault.as_mut() {
        vault.tick(core.now);
        run(core)
    }
}

fn run(core: &mut Core) {
    let Some(vault) = core.locks.vault.as_mut() else { return };
    let wake_at = vault.wake();
    let ended = vault.is_shut() && !vault.saving();
    for job in vault.todo() {
        match job {
            Do::Save { slot, sealed, record } => vault_write(core, slot, &sealed, &record),
            Do::Delete(slot) => vault_delete_file(core, slot),
            Do::Done { number, went, made } => {
                vault_done(core, number as i64, went, made.as_ref().map(Grant::json).map(|j| j.to_string()).as_deref())
            }
            Do::Send { to, body } => {
                let friend = to.clone();
                // A changed notice or an answer can fail while we await our own request.
                let request = vault::outgoing_request(&body).map(str::to_owned);
                let session = core.locks.session;
                vault_send(core, &to, vault::KIND, &body.to_string(), move |core, went| {
                    if went != Some(true)
                        && let Some(request) = request.as_deref()
                        && session == core.locks.session
                        && let Some(it) = core.locks.vault.as_mut()
                    {
                        it.unsent(&friend, request);
                        run(core)
                    }
                })
            }
            Do::Shown => core.locks.handed = true,
            Do::Shut(why) => {
                core.locks.items = true;
                core.locks.handed = true;
                vault_shut(
                    core,
                    match why {
                        Why::Left => "left",
                        Why::Changed => "changed",
                        Why::NotKept => "notKept",
                        Why::NoAnswer => "noAnswer",
                    },
                );
            }
        }
    }
    if ended {
        core.locks.vault = None;
        core.locks.session = core.locks.session.wrapping_add(1);
    }
    match wake_at {
        Some(at) => core.later("vault", at - core.now, wake),
        None => core.not_later("vault"),
    }
}
