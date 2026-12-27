//! What the app's Dart did before the core had its money (vectors/money_v1.json), done again, the examples that the
//! standards themselves give, and each rule that a recording does not show, in its own words.
mod cards;
mod connect;
mod engine;
mod names;
mod odd;
mod passes;
mod payments;
mod replayed;
mod shown;
mod standards;
mod stardust;

use super::chain::{Fault, Question};
use super::connect::Setup;
use super::tx::Word;
use crate::crypto::chain_sign;
use crate::files::{hex, unhex};
use crate::json::Json;
use std::sync::LazyLock;

static FILE: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/money_v1.json")).unwrap());

const NOW: i64 = 1_764_000_000_000;

/// The wallet of the words that every example on the web has ("test test … junk"), and a friend's.
const OWN: &str = "0x70997970C51812dc3A010C7d01b50e0d17dc79C8";
const OWN_KEY: &str = "59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d";
const MAYA: &str = "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed";
const HASH: &str = "0x1111111111111111111111111111111111111111111111111111111111111111";

fn at<'a>(from: &'a Json, key: &str) -> &'a Json {
    from.get(key).unwrap_or(&Json::Null)
}
fn list(from: &Json) -> &[Json] {
    from.list().unwrap_or_else(|| panic!("a list, not {from}"))
}
fn all(key: &str) -> &'static [Json] {
    list(at(&FILE, key))
}
fn text(from: &Json) -> &str {
    from.str().unwrap_or_else(|| panic!("a text, not {from}"))
}
fn number(from: &Json) -> i64 {
    from.int().unwrap_or_else(|| panic!("a number, not {from}"))
}
fn key(from: &Json) -> [u8; 32] {
    unhex(text(from)).unwrap().try_into().unwrap()
}

/// The own wallet's signature over a hash, as the host hands it in.
fn signed(hash: &Word) -> Json {
    signed_by(OWN_KEY, hash)
}
fn signed_by(key: &str, hash: &Word) -> Json {
    format!("0x{}", hex(&chain_sign(&unhex(key).unwrap(), hash).unwrap())).into()
}

/// What a chain says to a question, from a recorded table: a method's answer, its refusal, or nothing.
fn from_table(table: &Json, question: &Question) -> Result<Json, Fault> {
    let said = table.get(question.method).ok_or(Fault::Silent)?;
    match said.get_str("refused") {
        Some(words) => Err(Fault::Refused(words.into())),
        None => Ok(said.clone()),
    }
}

fn setup() -> Setup {
    Setup { project: "0123456789abcdef".repeat(2), agent: "wc-2/uplink-dart-test/test/test".into(), app: None }
}
