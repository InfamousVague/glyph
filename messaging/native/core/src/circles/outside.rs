//! What the circles ask of the rest of the app: a signature, their rooms on the relay, the key store, the paired device,
//! and what is known elsewhere of people. All of it is in this one place.
use super::engine::{finish, terms_of};
use super::room::heard_access;
use crate::json::Json;
use crate::money::passes::paid_until;
use crate::running::{Core, ask_invite_word, sign, tell_pair};
pub(super) use crate::running::{
    circle_done, circle_joined, circle_key, circle_put_out, circle_room_again, circle_room_close, circle_room_open, circle_room_send,
    keep_circle_keys,
};

/// What is done once an answer has come.
pub(super) type Then<T> = Box<dyn FnOnce(&mut Core, T) + Send>;

/// Has the account `by` sign.
pub(super) fn signed(core: &mut Core, by: &str, words: &[u8], then: Then<Option<Vec<u8>>>) {
    sign(core, by, words, |core, signature| {
        then(core, signature.filter(|it| it.len() == 64));
        finish(core);
    });
}

/// Has it looked up until when these people have paid for a circle.
pub(super) fn read_access(core: &mut Core, seed: &str, ids: Vec<String>) {
    let Some(terms) = terms_of(core, seed) else { return };
    for id in ids {
        let (seed, who) = (seed.to_owned(), id.clone());
        paid_until(core, &terms, &id, move |core, until| {
            heard_access(core, &seed, who, until);
            finish(core);
        });
    }
}

/// Tells the computer or phone this one is paired with, where it is.
pub(super) fn to_pair(core: &mut Core, what: &Json) {
    tell_pair(core, &what.to_string());
}

/// Asks any relay about an invite word.
pub(super) fn ask_word(core: &mut Core, ask: &Json, then: Then<Option<Json>>) {
    ask_invite_word(core, &ask.to_string(), |core, said| {
        then(core, said.and_then(|said| Json::read(&said)));
        finish(core);
    });
}
