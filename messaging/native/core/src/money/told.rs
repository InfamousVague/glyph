//! Work that has to ask others on its way: a chain, the relay, the person, a wallet's key. It is written as one plain
//! function from its beginning to its end. Whenever something is heard the function is run again from its beginning: what
//! it asked before it is told from here, so nothing is asked twice, and it ends at the first thing not yet known.
use super::amount::Amount;
use super::chain::{Fault, Question};
use super::payments::Quote;
use super::stardust::Request;
use super::tx::{Signature, Word, read_signature, signer};
use crate::json::Json;
use std::collections::BTreeMap;

/// What a piece of work asks.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// To be posted to this server of the chain ([`super::chain::place`]), and given up after ten seconds.
    Chain(Question, &'static str),
    /// For the relay, given up after twenty seconds.
    Relay(Request),
    /// Whether the person agrees to this, which is then what is signed: true or false.
    Agree(Box<Quote>),
    /// The built-in wallet's signature over this hash, as `0x` and hex.
    Sign(Word),
}

/// Why nothing came of it.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    /// A chain or a relay wasn't reached, or said nothing that can be read.
    Silent,
    /// The chain or the connected wallet said no, in these words.
    Refused(String),
    /// Why no Stardust moved: the relay's word for it, such as `not_enough`, or this app's own, such as `bad_ask`.
    Stardust(String),
    /// The person said no, here or in their wallet.
    Declined,
    /// It isn't known whether it went: look before sending again.
    Unsure,
    /// More than this is held.
    TooMuch(Amount),
    /// The fee takes up to this much of the chain's own coin.
    NoFee(Amount),
    NoAmount,
    NotAnAmount,
    NotAnAddress,
    OwnAddress,
    /// The address is the coin's own contract, and no person's.
    TheContract,
    /// Not a coin that this wallet sends.
    NotItsCoin,
    /// The built-in wallet is sending something else.
    Busy,
    /// There is no wallet, or it signs nothing.
    NoWallet,
    /// The connected wallet shares no account on the chain.
    NoAccount,
    /// It was connected without a word of what is asked now: it must be connected again.
    Reconnect,
    /// It didn't answer in time, or isn't waited for any more.
    NoAnswer,
    /// It ended the connection.
    Ended,
    /// This build of the app may connect no wallet, or WalletConnect turned it away.
    TurnedAway,
}

impl From<Fault> for Why {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Refused(words) => Self::Refused(words),
            Fault::Silent => Self::Silent,
        }
    }
}

/// What ends a piece of work before its end.
#[derive(Clone, Debug, PartialEq)]
pub enum Halt {
    /// Something it asked isn't known yet.
    Waiting,
    Over(Why),
}

impl<T: Into<Why>> From<T> for Halt {
    fn from(why: T) -> Self {
        Self::Over(why.into())
    }
}

/// What a piece of work asked, and was told.
#[derive(Default)]
pub struct Told {
    asked: Vec<Asked>,
    /// How far the function has got in `asked`, and when it was last told anything of that.
    at: usize,
    heard: i64,
    now: i64,
    /// After it, what isn't known by then never will be.
    until: Option<i64>,
    wake: Option<i64>,
    /// The server that answered last on each chain.
    first: BTreeMap<i64, usize>,
    out: Vec<(usize, Ask)>,
}

struct Asked {
    ask: Ask,
    /// The server it was asked of first, how many were tried after it, and what one of them said to it.
    from: usize,
    tried: usize,
    refused: Option<String>,
    answer: Option<(i64, Result<Json, Fault>)>,
}

impl Told {
    /// Runs the work from its beginning. None while it waits.
    pub fn run<T>(&mut self, now: i64, work: impl FnOnce(&mut Self) -> Result<T, Halt>) -> Option<Result<T, Why>> {
        (self.at, self.heard, self.now, self.until, self.wake) = (0, 0, now, None, None);
        match work(self) {
            Ok(it) => Some(Ok(it)),
            Err(Halt::Over(why)) => Some(Err(why)),
            Err(Halt::Waiting) => None,
        }
    }

    /// The answer to one of `out`, by its number.
    fn hear(&mut self, number: usize, answer: Result<Json, Fault>, now: i64, first: &mut BTreeMap<i64, usize>) {
        let Some(one) = self.asked.get_mut(number).filter(|one| one.answer.is_none()) else { return };
        if let Ask::Chain(question, _) = &one.ask {
            let servers = question.chain.servers;
            match &answer {
                Ok(_) => {
                    first.insert(question.chain.id, (one.from + one.tried) % servers.len());
                }
                Err(fault) => {
                    if let Fault::Refused(words) = fault {
                        one.refused = Some(words.clone());
                    }
                    one.tried += 1;
                    if one.tried < servers.len() {
                        self.out.push((number, Ask::Chain(question.clone(), servers[(one.from + one.tried) % servers.len()])));
                        return;
                    }
                }
            }
        }
        // What one server said to it is more than that another couldn't be reached.
        one.answer = Some((now, answer.map_err(|fault| one.refused.take().map_or(fault, Fault::Refused))));
    }

    // For the work itself.

    pub fn now(&self) -> i64 {
        self.now
    }
    /// When the last thing it was told was heard.
    pub fn heard(&self) -> i64 {
        self.heard
    }
    /// From here on, only what is heard by then counts.
    pub fn until(&mut self, at: Option<i64>) {
        self.until = at;
    }
    pub fn rest_until(&mut self, at: i64) -> Result<(), Halt> {
        if self.now < at {
            self.wake = Some(at);
            return Err(Halt::Waiting);
        }
        Ok(())
    }

    /// What `ask` came to, as `read` takes it. What it takes nothing from is no answer.
    pub fn ask<T>(&mut self, ask: impl FnOnce() -> Ask, read: impl FnOnce(&Json) -> Option<T>) -> Result<Result<T, Fault>, Halt> {
        let number = self.at;
        self.at += 1;
        if number == self.asked.len() {
            let ask = ask();
            self.out.push((number, ask.clone()));
            let from = match &ask {
                Ask::Chain(q, _) => self.first.get(&q.chain.id).copied().unwrap_or_default(),
                _ => 0,
            };
            self.asked.push(Asked { ask, from, tried: 0, refused: None, answer: None });
        }
        let one = &mut self.asked[number];
        if one.answer.is_none() && self.until.is_some_and(|until| self.now >= until) {
            one.answer = Some((self.now, Err(Fault::Silent)));
        }
        let Some((at, answer)) = &one.answer else {
            self.wake = self.until;
            return Err(Halt::Waiting);
        };
        self.heard = self.heard.max(*at);
        Ok(answer.as_ref().map_err(Clone::clone).and_then(|said| read(said).ok_or(Fault::Silent)))
    }

    pub fn chain<T>(&mut self, question: Question, read: impl FnOnce(&Json) -> Option<T>) -> Result<Result<T, Fault>, Halt> {
        let at = self.first.get(&question.chain.id).copied().unwrap_or_default();
        let server = question.chain.servers[at % question.chain.servers.len()];
        self.ask(|| Ask::Chain(question, server), read)
    }

    pub fn relay<T>(&mut self, request: impl FnOnce() -> Request, read: impl FnOnce(&Json) -> Option<T>) -> Result<Result<T, Why>, Halt> {
        let why = |fault| if let Fault::Refused(word) = fault { Why::Stardust(word) } else { Why::Silent };
        Ok(self.ask(|| Ask::Relay(request()), read)?.map_err(why))
    }

    /// The signature of the own wallet over `hash`, by the key of `address` and no other.
    pub fn sign(&mut self, hash: Word, address: &str) -> Result<Signature, Halt> {
        let theirs = |it: &Signature| signer(&hash, it).is_some_and(|by| by == address);
        self.ask(|| Ask::Sign(hash), |said| read_signature(said.str()?).filter(theirs))?.map_err(|_| Why::NoWallet.into())
    }
}

/// The pieces of work that are under way, each with what it is for.
pub struct Runs<J> {
    all: BTreeMap<u64, (J, Told)>,
    last: u64,
    /// The server that answered last on each chain.
    first: BTreeMap<i64, usize>,
}

impl<J> Default for Runs<J> {
    fn default() -> Self {
        Self { all: BTreeMap::new(), last: 0, first: BTreeMap::new() }
    }
}

impl<J> Runs<J> {
    pub fn jobs(&self) -> impl Iterator<Item = &J> {
        self.all.values().map(|run| &run.0)
    }
    pub fn numbers(&self) -> Vec<u64> {
        self.all.keys().copied().collect()
    }
    /// When one of them is to go on, though nothing is heard by then.
    pub fn wake(&self) -> Option<i64> {
        self.all.values().filter_map(|run| run.1.wake).min()
    }
    pub fn begin(&mut self, job: J) -> u64 {
        self.last += 1;
        self.all.insert(self.last, (job, Told::default()));
        self.last
    }
    pub fn hear(&mut self, number: u64, ask: usize, answer: Result<Json, Fault>, now: i64) {
        if let Some((_, told)) = self.all.get_mut(&number) {
            told.hear(ask, answer, now, &mut self.first);
        }
    }
    /// One of them, to go on with.
    pub fn take(&mut self, number: u64) -> Option<(J, Told)> {
        let (job, mut told) = self.all.remove(&number)?;
        told.first.clone_from(&self.first);
        Some((job, told))
    }
    /// It went as far as it can. What it asks now.
    pub fn leave(&mut self, number: u64, job: J, mut told: Told, is_done: bool) -> Vec<(usize, Ask)> {
        let asks = std::mem::take(&mut told.out);
        if !is_done {
            self.all.insert(number, (job, told));
        }
        asks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::money::chain::{MONAD, TESTNET, Way};

    #[test]
    fn last_server_is_per_chain() {
        // v0.16.6 ChainRpc.call with three fake servers a/b/c and one testnet server d.
        let mut jobs = Runs::default();
        let mut order = Vec::new();
        for chain in [&MONAD, &TESTNET, &MONAD] {
            let id = jobs.begin(());
            loop {
                let (_, mut told) = jobs.take(id).unwrap();
                let what = Question { way: Way::Relay, chain, method: "eth_blockNumber", params: Json::List(vec![]) };
                let got = told.run(0, |told| told.chain(what, |_| Some(())).and_then(|result| result.map_err(Halt::from)));
                let asks = jobs.leave(id, (), told, got.is_some());
                if let Some(result) = got {
                    result.unwrap();
                    break;
                }
                let [(at, Ask::Chain(_, server))] = asks.as_slice() else { panic!("one read") };
                let label =
                    if *server == TESTNET.servers[0] { "d" } else { ["a", "b", "c"][MONAD.servers.iter().position(|it| it == server).unwrap()] };
                order.push(label);
                jobs.hear(id, *at, if order.len() == 1 { Err(Fault::Silent) } else { Ok(Json::Bool(true)) }, 0);
            }
        }
        assert_eq!(Json::from(order), Json::read(include_str!("../../vectors/wallet_rpc_order_v1.json")).unwrap());
    }
}
