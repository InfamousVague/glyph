//! What a person shuts on their own device: the app itself, behind a PIN and a second step ([`lock`]), and the vault of
//! logins and notes they keep in it and share with friends ([`vault`]).
//!
//! A PIN, a password and a key are in memory only while they are used, are overwritten there after, and stand in no
//! error. So nothing here that holds one can be printed.
mod code;
mod items;
mod key;
mod lock;
pub mod outside;
mod record;
pub mod screens;
#[cfg(test)]
pub mod tests;
mod vault;
#[cfg(test)]
mod vault_tests;
pub mod views;

use crate::json::Json;
use crate::running::{Core, Engine, lock_write};
use crate::{calls, wire};
use lock::{Do, Lock, Trouble};
use vault::Vault;

#[derive(Default)]
pub struct Locks {
    lock: Lock,
    said: String,
    work: u32,
    busy: bool,
    vault: Option<Vault>,
    session: u32,
    items: bool,
    handed: bool,
}

impl Engine for Locks {
    fn settle(&mut self) {
        self.items = false;
        self.handed = false;
    }
}

wire! {
    pub struct LockKey {
        pub id: String,
        pub name: String,
    }
    /// What is on the lock screen and in its settings. The record itself stays in the key store.
    pub struct LockState {
        pub is_set: bool,
        pub locked: bool,
        pub second: bool,
        pub after: i64,
        pub biometric: bool,
        pub has_code: bool,
        pub keys: Vec<LockKey>,
        pub fails: i64,
        pub until: i64,
        pub said: String,
    }
    /// The arguments to argon2id, to run aside from turns.
    pub struct LockStretch {
        pub number: u32,
        pub salt: Vec<u8>,
        pub memory: u32,
        pub passes: u32,
    }
    pub struct KeyPrompt {
        pub challenge: Vec<u8>,
        pub user: Vec<u8>,
    }
}

wire! {

    pub struct LockDisplay {
        pub accept:bool, pub locked:bool, pub has_second:bool, pub after:i64, pub ask_finger:bool, pub ask_key:bool,
    }
    pub struct LockStorage {
        pub delete:bool, pub keychain:bool, pub file:Option<String>,
    }

}

calls! {
    now {

        /// During recovery the initial empty feed cannot unlock a device that had a PIN.
        pub fn lock_display(state: Option<LockState>, loading:bool, loaded:bool) -> LockDisplay {
            let set=state.as_ref().is_some_and(|s|s.is_set);
            let key=state.as_ref().is_some_and(|s|!s.keys.is_empty());
            LockDisplay {
                accept: !loading || set, locked: loading && loaded && set || state.as_ref().is_some_and(|s|s.locked),
                has_second: key || state.as_ref().is_some_and(|s|s.has_code),
                after:state.as_ref().map_or_else(||Lock::default().after(),|s|s.after), ask_finger:set, ask_key:set && key,
            }
        }
        pub fn lock_pin_needed(is_set:bool, setting:bool) -> bool { is_set || setting }
        pub fn lock_file_read(text:&str, keychain:bool) -> LockStorage {
            let marker=crate::text::units::trim(text)=="keychain";
            LockStorage{delete:false,keychain:marker && keychain,file:(!marker).then(||text.into())}
        }
        pub fn lock_file_write(value:&str,keychain:bool,saved:Option<bool>) -> LockStorage {
            let delete=value.is_empty();
            let file=if delete || (keychain && saved.is_none()) {None}
                else if keychain && saved==Some(true) {Some("keychain".into())} else {Some(value.into())};
            LockStorage{delete,keychain:keychain && saved.is_none(),file}
        }

        pub fn lock_valid(pin: &str) -> bool {
            lock::is_pin(pin)
        }
        pub fn lock_wait(fails: i64, until: i64, now: i64) -> i64 {
            until.saturating_sub(now).clamp(0, record::wait_after(fails))
        }
        pub fn lock_secret() -> String {
            code::new_secret().to_string()
        }
        pub fn lock_link(secret: &str, who: &str) -> String {
            code::link(secret, who).to_string()
        }
        pub fn lock_client_hash(challenge: &[u8]) -> Vec<u8> {
            key::client_hash(challenge)
        }
    }
    turn {
        pub fn lock_begin(core: &mut Core, record: Option<&str>) {
            core.locks.lock = Lock::new(record, core.now);
            core.locks.said.clear();
            core.locks.busy = false;
            run(core)
        }
        /// Whether the new settings reached the key store.
        pub fn lock_changed(core: &mut Core, kept: bool) {
            core.locks.lock.changed(kept);
            run(core)
        }
        pub fn lock_now(core: &mut Core) {
            core.locks.lock.lock();
            run(core)
        }
        pub fn lock_leave(core: &mut Core, behind: bool) {
            core.locks.lock.leave(behind, core.now);
            run(core)
        }
        pub fn lock_back(core: &mut Core) {
            core.locks.lock.come_back(core.now);
            run(core)
        }
        pub fn lock_tick(core: &mut Core) {
            core.locks.lock.tick(core.now);
            run(core)
        }
        pub fn lock_pin(core: &mut Core, pin: &str, set: bool, opens: bool) -> Option<LockStretch> {
            let locks = &mut *core.locks;
            if locks.busy {
                return None;
            }
            let work = if set { locks.lock.set_pin(pin) } else { locks.lock.try_pin(pin, opens, core.now) };
            let task = work.map(|it| {
                locks.work = locks.work.wrapping_add(1);
                locks.busy = true;
                LockStretch { number: locks.work, salt: it.salt, memory: it.memory, passes: it.passes }
            });
            run(core);
            task
        }
        pub fn lock_stretched(core: &mut Core, number: u32, hash: &[u8]) -> bool {
            if !core.locks.busy || core.locks.work != number {
                return false;
            }
            core.locks.busy = false;
            let right = !hash.is_empty() && core.locks.lock.stretched(hash, core.now);
            run(core);
            right
        }
        pub fn lock_finger(core: &mut Core, unlock: bool) -> bool {
            if unlock { core.locks.lock.ask_finger() } else { core.locks.lock.begin_prompt() }
        }
        pub fn lock_finger_given(core: &mut Core, unlock: bool, given: bool) -> bool {
            let took = if unlock {
                core.locks.lock.finger(given)
            } else {
                core.locks.lock.end_prompt();
                given
            };
            run(core);
            took
        }
        pub fn lock_code(core: &mut Core, typed: &str) -> bool {
            let ok = core.locks.lock.code(typed, core.now);
            run(core);
            ok
        }
        pub fn lock_use_code(core: &mut Core, secret: Option<&str>, typed: &str) -> bool {
            let ok = match secret {
                Some(secret) => core.locks.lock.ask_for_code(secret, typed, core.now),
                None => core.locks.lock.ask_for_no_code(),
            };
            run(core);
            ok
        }
        pub fn lock_key(core: &mut Core, add: bool) -> Option<KeyPrompt> {
            let it = &mut core.locks.lock;
            let prompt = if add {
                it.ask_new_key().map(|key| KeyPrompt { user: key.user, challenge: key.challenge.to_vec() })
            } else {
                it.ask_key(core.now).map(|challenge| KeyPrompt { challenge: challenge.to_vec(), user: vec![] })
            };
            run(core);
            prompt
        }
        /// Empty for success, none if cancelled, otherwise why the system refused.
        pub fn lock_key_given(core: &mut Core, name: Option<&str>, reply: Option<&str>) -> Option<String> {
            let answer = reply.and_then(Json::read).map(|it| key::Answer {
                id: it.get_text("id").unwrap_or_default(),
                public: it.get_text("pub"),
                seen: it.get_text("authData"),
                signature: it.get_text("sig"),
                client: it.get_text("clientData"),
                error: it.get_text("error"),
            });
            let said = match name {
                None => core.locks.lock.key(answer.as_ref(), core.now),
                Some(name) => core.locks.lock.add_key(name, answer.as_ref()),
            };
            run(core);
            Some(
                match said {
                    Ok(true) => "",
                    Ok(false) => return None,
                    Err(Trouble::Bad) => "bad",
                    Err(Trouble::Pin) => "pin",
                    Err(Trouble::OtherKey) => "otherKey",
                    Err(Trouble::NoKey) => "noKey",
                }
                .into(),
            )
        }
        pub fn lock_name_key(core: &mut Core, id: &str, name: Option<&str>) {
            match name {
                Some(name) => core.locks.lock.rename_key(id, name),
                None => core.locks.lock.remove_key(id),
            };
            run(core)
        }
        pub fn lock_after(core: &mut Core, seconds: i64) {
            core.locks.lock.lock_after(seconds);
            run(core)
        }
        pub fn lock_biometric(core: &mut Core, on: bool) {
            core.locks.lock.take_finger(on);
            run(core)
        }
        pub fn lock_remove(core: &mut Core) {
            core.locks.lock.remove();
            run(core)
        }
    }
    watch {
        pub fn lock_state(core: &Core) -> LockState {
            let it = &core.locks.lock;
            LockState {
                is_set: it.is_set(),
                locked: it.locked(),
                second: it.is_halfway(),
                after: it.after(),
                biometric: it.takes_finger(),
                has_code: it.has_code(),
                keys: it.keys().map(|(id, name)| LockKey { id: id.into(), name: name.into() }).collect(),
                fails: it.fails(),
                until: it.until(),
                said: core.locks.said.clone(),
            }
        }
    }
}

fn run(core: &mut Core) {
    for job in core.locks.lock.todo() {
        match job {
            Do::Keep(text) => lock_write(core, &text, false),
            Do::Change(text) => lock_write(core, text.as_deref().map_or("", String::as_str), true),
            Do::Say(said) => core.locks.said = said,
        }
    }
    if core.locks.lock.locked() {
        outside::vault_close(core)
    }
    match core.locks.lock.wake() {
        Some(when) => core.later("lock", when - core.now, lock_tick),
        None => core.not_later("lock"),
    }
}

#[test]
fn the_keychain_marker_survives_reloads_and_failed_writes() {
    let answers: serde_json::Value = serde_json::from_str(include_str!("../../vectors/device_adapters_v1.json")).unwrap();
    for case in answers["lock"].as_array().unwrap() {
        let text = case[0].as_str().unwrap();
        let read = lock_file_read(text, true);
        assert_eq!(read.keychain, case[1].as_bool().unwrap());
        assert_eq!(read.file.is_some(), !read.keychain);
    }
    assert!(lock_file_write("", true, None).delete);
    assert_eq!(lock_file_write("old", true, Some(true)).file.as_deref(), Some("keychain"));
    assert_eq!(lock_file_write("old", true, Some(false)).file.as_deref(), Some("old"));
    assert!(!lock_display(None, true, true).accept);
    assert_eq!(lock_display(None, false, false).after, 60);
}
