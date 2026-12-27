//! Usernames on the chain: who holds one there, by a record that only the holder's own key can change. It is what the
//! relay's word on a name is held to, so it is read straight from the chain and never through the relay
//! ([`Way::Straight`]); where the two don't agree, the chain is right.
use super::amount::Amount;
use super::chain::{Fault, OWN, Question, Receipt, Way, count, same_address};
use super::told::{Ask, Halt, Runs, Told, Why};
use super::tx::{Word, read_word, word};
use crate::crypto::name_of;
use crate::files::{hex, unhex};
use crate::json;
use crate::json::Json;
use crate::signed::Move;
use std::collections::HashMap;

pub const CONTRACT: &str = "0x012a2b1770c26b3134190013f3326D9935745407";

/// `holderOf(bytes32)`, `nameOf(bytes16)` and `nonceOf(bytes16)`.
const HOLDER_OF: &str = "0xfe6a9a8c";
const NAME_OF: &str = "0xcf1d369e";
const NONCE_OF: &str = "0xfdf545a4";
/// `Claimed(bytes32,bytes16,bytes)`, by which the contract says that a name was claimed.
const CLAIMED: &str = "0xb1947c4d0ce8f7bb93560a42135d90d296d74a39e8f24a83ee77ec1cf5f995f1";

/// How long a look at the chain may take, in milliseconds, and the search for the transaction of a claim.
const LOOK: i64 = 6_000;
const SEARCH: i64 = 40_000;
/// The blocks that a search reads for their time, and the blocks of one second that it reads whole.
const READS: u32 = 48;
const BLOCKS: i64 = 16;
/// How long a claim or a release may be on its way, in seconds.
const GOOD_FOR: i64 = 3600;

/// What a key signs about its name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Claim = 1,
    Release = 2,
}

/// The bytes that an identity's key signs for the contract, and when they run out, in seconds. `name`: the name's hash.
/// `nonce`: how many the key signed before, by the chain's own word.
pub fn words_to_sign(act: Act, name: &Word, key: &[u8; 33], nonce: u64, now: i64) -> (Vec<u8>, i64) {
    let deadline = now / 1000 + GOOD_FOR;
    (signed_bytes(OWN.id, CONTRACT, act, name, key, nonce, deadline), deadline)
}

pub(super) fn signed_bytes(chain: i64, contract: &str, act: Act, name: &Word, key: &[u8; 33], nonce: u64, deadline: i64) -> Vec<u8> {
    let chain = Amount::from(chain.unsigned_abs()).word();
    let rest = [&nonce.to_be_bytes()[..], &deadline.to_be_bytes()].concat();
    [b"ghost-name-chain v1\n", &chain[..], &word(contract)[12..], &[act as u8], name, key, &rest].concat()
}

/// Who holds a name on the chain.
#[derive(Clone, Debug, PartialEq)]
pub struct Holder {
    pub id: String,
    pub key: Vec<u8>,
    /// Since when, in seconds: the time of the block that it was claimed in, or of the statement by which it moved. None
    /// where that is no time.
    pub since: Option<i64>,
}

/// What `holderOf` answers: none where that is no answer, and no holder where nobody holds it.
pub fn read_holder(said: &str) -> Option<Option<Holder>> {
    let all = unhex(&said.strip_prefix("0x").unwrap_or(said).to_lowercase()).filter(|all| all.len() >= 128)?;
    let number = |at: usize| Amount::from_word(all.get(at..at.checked_add(32)?)?.try_into().ok()?).int().and_then(|it| usize::try_from(it).ok());
    let id = &all[32..48];
    let at = number(0)?;
    let length = number(at)?;
    if length == 0 && id.iter().all(|byte| *byte == 0) {
        return Some(None);
    }
    let key = all.get(at + 32..at + 32 + 33).filter(|key| length == 33 && name_of(key).as_deref() == Some(&*hex(id)))?;
    let since = i64::from_be_bytes(all[88..96].try_into().ok()?);
    let since = Some(since).filter(|since| all[64..88].iter().all(|byte| *byte == 0) && *since >= 0);
    Some(Some(Holder { id: hex(id), key: key.into(), since }))
}

/// How the relay's word on a name stands beside the chain's.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Same(Holder),
    /// Nobody holds it there, or not yet: a name goes there once it was held for a week.
    NotThere,
    /// The holder goes on under the key that the relay names, by their own word, and the chain hasn't that yet.
    Moving(Holder),
    /// Someone else holds it there, and they are who is written to.
    Differs(Holder),
    /// The chain couldn't be read.
    Unknown,
}

/// A name's record, with the transaction that made it where that was found.
#[derive(Clone, Debug, PartialEq)]
pub struct Proof {
    pub holder: Holder,
    pub claim: Option<String>,
    /// The search for it came to its end. One that didn't is made again when the name is next looked at.
    is_searched: bool,
}

/// What the chain says of an identity: the hash of the name it holds, and how many acts its key signed.
#[derive(Clone, Debug, PartialEq)]
pub struct Holding {
    pub name: Option<String>,
    pub nonce: u64,
}

/// What whoever runs this is to do. The numbers are those that [`Names`]' functions give back.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Its answer goes to [`Names::hear`] with both numbers.
    Ask(u64, usize, Ask),
    Compared(u64, Verdict),
    Proof(u64, Result<Option<Proof>, Why>),
    Holding(u64, Result<Holding, Why>),
    Read(u64, Result<String, Why>),
}

enum Job {
    Compare {
        name: String,
        /// Who the relay says it is, their key, and the statement by which they moved, if there is one.
        id: String,
        key: Vec<u8>,
        moved: Json,
    },
    Prove(String),
    Hold(String),
    /// A contract, and what it is asked.
    Read(String, String),
}

#[derive(Default)]
pub struct Names {
    /// What was found of names, while the app runs.
    proofs: HashMap<String, Proof>,
    /// When each piece of work began.
    runs: Runs<(Job, i64)>,
    out: Vec<Do>,
}

impl Names {
    pub fn take(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }
    pub fn next(&self) -> Option<i64> {
        self.runs.wake()
    }
    pub fn tick(&mut self, now: i64) {
        for number in self.runs.numbers() {
            self.step(number, now);
        }
    }
    pub fn hear(&mut self, run: u64, ask: usize, answer: Result<Json, Fault>, now: i64) {
        self.runs.hear(run, ask, answer, now);
        self.step(run, now);
    }

    /// Holds what the relay said of a name to the chain. `name`: its hash in hex, as in all that follow.
    pub fn compare(&mut self, name: &str, id: &str, key: &[u8], moved: Json, now: i64) -> u64 {
        self.start(Job::Compare { name: name.into(), id: id.into(), key: key.into(), moved }, now)
    }
    /// Reads a name's record, and finds the transaction that made it.
    pub fn prove(&mut self, name: &str, now: i64) -> u64 {
        self.start(Job::Prove(name.into()), now)
    }
    /// Learns what an identity holds. Nothing is signed for a name before that is known.
    pub fn ask_holding(&mut self, id: &str, now: i64) -> u64 {
        self.start(Job::Hold(id.into()), now)
    }

    /// Reads something from a contract. What it answers, in hex.
    pub fn read(&mut self, contract: &str, data: &str, now: i64) -> u64 {
        self.start(Job::Read(contract.into(), data.into()), now)
    }

    fn start(&mut self, job: Job, now: i64) -> u64 {
        let number = self.runs.begin((job, now));
        self.step(number, now);
        number
    }
    fn step(&mut self, number: u64, now: i64) {
        let Some((job, mut told)) = self.runs.take(number) else { return };
        let is_done = self.work(number, &job.0, job.1, &mut told, now).is_some();
        let asks = self.runs.leave(number, job, told, is_done);
        self.out.extend(asks.into_iter().map(|(ask, what)| Do::Ask(number, ask, what)));
    }
    /// Goes on with a job as far as it can. None while it waits.
    fn work(&mut self, number: u64, job: &Job, since: i64, told: &mut Told, now: i64) -> Option<()> {
        let done = match job {
            Job::Compare { name, id, key, moved } => {
                let holder = told.run(now, |told| holder(told, name, since))?;
                Do::Compared(number, holder.map_or(Verdict::Unknown, |holder| compare(holder, id, key, moved, now)))
            }
            Job::Prove(name) => {
                let known = self.proofs.get(name);
                let proof = told.run(now, |told| prove(told, name, since, known))?;
                match &proof {
                    Ok(Some(proof)) => drop(self.proofs.insert(name.clone(), proof.clone())),
                    Ok(None) => drop(self.proofs.remove(name)),
                    Err(_) => {}
                }
                Do::Proof(number, proof)
            }
            Job::Hold(id) => Do::Holding(number, told.run(now, |told| holding(told, id, since))?),
            Job::Read(contract, data) => {
                let read = |told: &mut Told| {
                    told.until(Some(since.saturating_add(LOOK)));
                    Ok(told.chain(call(contract, data.clone()), |said| Some(said.str()?.into()))??)
                };
                Do::Read(number, told.run(now, read)?)
            }
        };
        self.out.push(done);
        Some(())
    }
}

fn compare(holder: Option<Holder>, id: &str, key: &[u8], moved: &Json, now: i64) -> Verdict {
    let Some(holder) = holder else { return Verdict::NotThere };
    if holder.id == id && holder.key == key {
        return Verdict::Same(holder);
    }
    match Move::check(moved, now, Some(&holder.id)) {
        Some(it) if it.old_key[..] == holder.key && it.new == id && it.new_key[..] == *key => Verdict::Moving(holder),
        _ => Verdict::Differs(holder),
    }
}

// What each job asks, in its order.

fn question(method: &'static str, params: Json) -> Question {
    Question { way: Way::Straight, chain: OWN, method, params }
}
fn call(contract: &str, data: String) -> Question {
    question("eth_call", json!([json!({"to": contract, "data": data}), "latest"]))
}
fn ask(what: &str, given: &str) -> Question {
    call(CONTRACT, format!("{what}{given:0<64}"))
}

fn holder(told: &mut Told, name: &str, since: i64) -> Result<Option<Holder>, Halt> {
    told.until(Some(since.saturating_add(LOOK)));
    Ok(told.chain(ask(HOLDER_OF, name), |said| read_holder(said.str()?))??)
}

fn holding(told: &mut Told, id: &str, since: i64) -> Result<Holding, Halt> {
    told.until(Some(since.saturating_add(LOOK)));
    let read = |said: &Json| read_word(said.str()?);
    let (name, nonce) = (told.chain(ask(NAME_OF, id), read)??, told.chain(ask(NONCE_OF, id), read)??);
    let nonce = Amount::from_word(&nonce).int().ok_or(Why::Silent)?.unsigned_abs();
    Ok(Holding { name: Some(hex(&name)).filter(|_| name != Word::default()), nonce })
}

fn prove(told: &mut Told, name: &str, since: i64, known: Option<&Proof>) -> Result<Option<Proof>, Halt> {
    let Some(holder) = holder(told, name, since)? else { return Ok(None) };
    let Some(at) = holder.since else { return Ok(None) };
    if let Some(known) = known.filter(|known| known.is_searched && known.holder == holder) {
        return Ok(Some(known.clone()));
    }
    told.until(Some(told.heard().saturating_add(SEARCH)));
    let found = match find_claim(told, name, &holder.id, at) {
        Err(Halt::Waiting) => return Err(Halt::Waiting),
        found => found,
    };
    Ok(Some(Proof { holder, is_searched: found.is_ok(), claim: found.unwrap_or(None) }))
}

fn block(told: &mut Told, number: i64, is_whole: bool) -> Result<Result<Json, Fault>, Halt> {
    told.chain(question("eth_getBlockByNumber", json!([Amount::from(number.unsigned_abs()).hex(), is_whole])), |block| Some(block.clone()))
}
fn time_of(block: &Json) -> Option<i64> {
    count(block.get("timestamp")?)
}

/// The transaction by which `id` claimed a name in a block of that time: one to the contract that names it, went through,
/// and had the contract say so. None for a name that came by a move, whose time is no block's.
fn find_claim(told: &mut Told, name: &str, id: &str, at: i64) -> Result<Option<String>, Halt> {
    let Some(first) = first_block(told, at)? else { return Ok(None) };
    for number in first..first.saturating_add(BLOCKS) {
        let block = block(told, number, true)??;
        if time_of(&block) != Some(at) {
            return Ok(None);
        }
        for one in block.get("transactions").and_then(Json::list).unwrap_or_default() {
            let is_it = one.get_str("to").is_some_and(|to| same_address(to, CONTRACT))
                && one.get_str("input").and_then(|input| input.get(10..74)).is_some_and(|it| it.eq_ignore_ascii_case(name));
            let Some(hash) = one.get_str("hash").filter(|_| is_it) else { continue };
            let receipt = told.chain(question("eth_getTransactionReceipt", json!([hash])), |said| Some(Receipt::read(said)))??;
            if receipt.is_some_and(|it| it.went_through && says_claimed(&it, name, id)) {
                return Ok(Some(hash.into()));
            }
        }
    }
    Ok(None)
}

fn says_claimed(receipt: &Receipt, name: &str, id: &str) -> bool {
    receipt.said.iter().any(|it| {
        let named = |topic: &String, what: &str| topic.strip_prefix("0x").is_some_and(|topic| topic.starts_with(&what.to_lowercase()));
        same_address(&it.contract, CONTRACT)
            && matches!(&it.topics[..], [what, whom, by, ..] if what == CLAIMED && named(whom, name) && named(by, id))
    })
}

/// The first block of that time or later: back from the newest in steps that double, and then between the blocks on either
/// side of it, by the pace of blocks and by halves in turn.
fn first_block(told: &mut Told, at: i64) -> Result<Option<i64>, Halt> {
    let newest = told.chain(question("eth_getBlockByNumber", json!(["latest", false])), |block| Some(block.clone()))??;
    let end = newest.get("number").and_then(count).zip(time_of(&newest)).filter(|end| end.1 >= at);
    let Some((mut high, mut high_time)) = end else { return Ok(None) };
    let mut left = READS;
    let mut time = |told: &mut Told, number: i64| -> Result<Option<i64>, Halt> {
        if left == 0 {
            return Ok(None);
        }
        left -= 1;
        Ok(time_of(&block(told, number, false)??))
    };
    // Two and a half blocks a second, as a first guess.
    let mut step = ((high_time - at).saturating_mul(5) / 2).clamp(1, high.max(1));
    let (mut low, mut low_time) = loop {
        let number = high.saturating_sub(step).max(0);
        let Some(there) = time(told, number)? else { return Ok(None) };
        if there < at {
            break (number, there);
        }
        (high, high_time) = (number, there);
        if number == 0 {
            return Ok(Some(0));
        }
        step = step.saturating_mul(2);
    };
    let mut by_pace = true;
    while high - low > 1 {
        let (span, seconds) = (i128::from(high - low), i128::from(high_time) - i128::from(low_time));
        let ahead = if by_pace && seconds > 0 { i128::from(at - low_time) * span / seconds } else { span / 2 };
        let number = (i128::from(low) + ahead).clamp(i128::from(low) + 1, i128::from(high) - 1) as i64;
        by_pace = !by_pace;
        let Some(there) = time(told, number)? else { return Ok(None) };
        if there < at { (low, low_time) = (number, there) } else { (high, high_time) = (number, there) }
    }
    Ok(Some(high))
}
