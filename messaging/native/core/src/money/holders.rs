//! Who holds a username on the chain, as the running core has it: for whoever asks in the core, and for the app.
use super::names::{Act, Do, Holder, Holding, Names, Proof, Verdict, words_to_sign};
use super::outside::ask;
use super::run;
use super::told::Why;
use super::tx::read_word;
use super::wallet::to_app;
use crate::json::Json;
use crate::running::{Core, name_compared, name_holding_said, name_proved};
use crate::{calls, names, wire};
use std::collections::HashMap;

names! {
    /// How the relay's word on a name stands beside the chain's.
    pub enum NameStands {
        Same,
        /// Nobody holds it there, or not yet: a name goes there once it was held for a week.
        NotThere,
        /// The holder goes on under the key that the relay names, by their own word, and the chain hasn't that yet.
        Moving,
        /// Someone else holds it there, and they are who is written to.
        Differs,
        /// The chain couldn't be read.
        Unknown,
    }
}
wire! {
    pub struct NameHolder {
        pub id: String,
        pub key: Vec<u8>,
        /// In seconds.
        pub since: Option<i64>,
    }
    /// What an identity's key is to sign about a name, and when that runs out, in seconds.
    pub struct NameWords {
        pub words: Vec<u8>,
        pub until: i64,
    }
}

calls! {
    now {
        /// What the holder's key signs to claim a name on the chain, or to let go of it. `name`: its hash in hex, as in all
        /// that follow. `nonce`: how many the key signed before, by the chain's own word.
        pub fn name_words(letting_go: bool, name: &str, key: &[u8], nonce: i64, now: i64) -> Option<NameWords> {
            let act = if letting_go { Act::Release } else { Act::Claim };
            let (words, until) = words_to_sign(act, &read_word(&format!("0x{name}"))?, key.try_into().ok()?, nonce.try_into().ok()?, now);
            Some(NameWords { words, until })
        }
    }
    turn {
        /// Holds what the relay says of a name to the chain: `name_compared` says how it stands. `moved`: the statement by
        /// which whoever it names went on under this key, where there is one.
        pub fn name_compare(core: &mut Core, number: u32, name: &str, id: &str, key: &[u8], moved: Option<&str>) {
            let moved = moved.and_then(Json::read).unwrap_or(Json::Null);
            compare(core, name, id, key, moved, move |core, verdict| {
                let (stands, holder) = match verdict {
                    Verdict::Same(it) => (NameStands::Same, Some(it)),
                    Verdict::NotThere => (NameStands::NotThere, None),
                    Verdict::Moving(it) => (NameStands::Moving, Some(it)),
                    Verdict::Differs(it) => (NameStands::Differs, Some(it)),
                    Verdict::Unknown => (NameStands::Unknown, None),
                };
                name_compared(core, number, stands, holder.map(seen));
            });
        }
        /// Learns what name an identity holds on the chain: `name_holding_said` says it, or `money_did` why not.
        pub fn name_ask_holding(core: &mut Core, number: u32, id: &str) {
            holding(core, id, move |core, held| match held {
                Ok(it) => name_holding_said(core, number, it.name.as_deref(), it.nonce.try_into().unwrap_or(i64::MAX)),
                Err(why) => to_app(number)(core, Err(super::no(why))),
            });
        }
        /// Reads a name's record, and finds the transaction that made it: `name_proved` has them, or `money_did` why not.
        pub fn name_prove(core: &mut Core, number: u32, name: &str) {
            prove(core, name, move |core, proof| match proof {
                Ok(it) => {
                    let (holder, claim) = it.map(|it| (seen(it.holder), it.claim)).unzip();
                    name_proved(core, number, holder, claim.flatten().as_deref());
                }
                Err(why) => to_app(number)(core, Err(super::no(why))),
            });
        }
        /// Reads something from a contract, straight from the chain: `money_did` has the answer in hex.
        pub fn chain_read(core: &mut Core, number: u32, contract: &str, data: &str) {
            let now = core.now;
            let work = core.money.holders.names.read(contract, data, now);
            wait(core, work, move |core, said| {
                if let Do::Read(_, said) = said {
                    to_app(number)(core, said.map_err(super::no));
                }
            });
        }
    }
}

fn seen(it: Holder) -> NameHolder {
    NameHolder { id: it.id, key: it.key, since: it.since }
}

type Then = Box<dyn FnOnce(&mut Core, Do) + Send>;

#[derive(Default)]
pub struct Holders {
    names: Names,
    waiting: HashMap<u64, Then>,
}

impl Holders {
    pub fn next(&self) -> Option<i64> {
        self.names.next()
    }
}

/// Holds what the relay says of a name to the chain.
pub fn compare(core: &mut Core, name: &str, id: &str, key: &[u8], moved: Json, then: impl FnOnce(&mut Core, Verdict) + Send + 'static) {
    let now = core.now;
    let work = core.money.holders.names.compare(name, id, key, moved, now);
    wait(core, work, |core, said| {
        if let Do::Compared(_, verdict) = said {
            then(core, verdict);
        }
    });
}
/// Learns what an identity holds. Nothing is signed for a name before that is known.
pub fn holding(core: &mut Core, id: &str, then: impl FnOnce(&mut Core, Result<Holding, Why>) + Send + 'static) {
    let now = core.now;
    let work = core.money.holders.names.ask_holding(id, now);
    wait(core, work, |core, said| {
        if let Do::Holding(_, held) = said {
            then(core, held);
        }
    });
}
fn prove(core: &mut Core, name: &str, then: impl FnOnce(&mut Core, Result<Option<Proof>, Why>) + Send + 'static) {
    let now = core.now;
    let work = core.money.holders.names.prove(name, now);
    wait(core, work, |core, said| {
        if let Do::Proof(_, proof) = said {
            then(core, proof);
        }
    });
}
fn wait(core: &mut Core, work: u64, then: impl FnOnce(&mut Core, Do) + Send + 'static) {
    core.money.holders.waiting.insert(work, Box::new(then));
    run(core);
}

pub fn tick(core: &mut Core) {
    let now = core.now;
    core.money.holders.names.tick(now);
}

/// Does what is to be done.
pub fn work(core: &mut Core) {
    for one in core.money.holders.names.take() {
        let number = match one {
            Do::Ask(work, at, what) => {
                let heard = move |core: &mut Core, said| {
                    let now = core.now;
                    core.money.holders.names.hear(work, at, said, now);
                    run(core);
                };
                ask(core, what, None, Box::new(heard));
                continue;
            }
            Do::Compared(number, _) | Do::Proof(number, _) | Do::Holding(number, _) | Do::Read(number, _) => number,
        };
        if let Some(then) = core.money.holders.waiting.remove(&number) {
            then(core, one);
        }
    }
}
