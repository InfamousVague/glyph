//! Stardust: how an account's wallet is linked to it, how it is spent and sent, and how it goes to a wallet and back. The
//! chain alone says who has what. The relay hands on what the account's own wallet signs and pays the network for it, so
//! what it asks to be signed is held to what the person chose first, line by line: from this wallet, on the chain and for
//! the token that this version knows, that much, and for that thing or that person.
pub mod relay;
pub mod signed;
pub mod tips;

use super::chain::{Fault, OWN, STARDUST_TOKEN, same_address};
use super::payments::Order;
use super::told::{Ask, Halt, Runs, Told, Why};
use super::tx::{hexed, text_hash};
use crate::crypto::random;
use crate::files::hex;
use crate::json;
use crate::json::Json;
use crate::time::MINUTE;
use relay::{Asked, Contracts, Info, OnChain};
use signed::{BRIDGE, Chosen, Voucher, deposit, link_words, whole};
use std::collections::VecDeque;

pub use relay::Request;

/// How often the relay is asked what became of a spend, and how many times before it is left to show up by itself.
const LOOK: i64 = 2_000;
const LOOKS: u32 = 30;
/// How long a wallet isn't linked again by itself, once that was tried.
const LINK_AGAIN: i64 = 10 * MINUTE;
/// How many of the relay's own words on spends are remembered.
const HEARD: usize = 32;

/// What Stardust goes on. `id`: 32 hex digits made up for it, under which the relay does it once however often it is asked.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// A piece of the shop's, such as `frame:galaxy`.
    Piece(String),
    /// More data over the VPN.
    Data { gigabytes: i64, id: String },
    /// Sent to a friend, whose wallet it must go to where they said which is theirs.
    Gift { to: String, wallet: Option<String>, id: String },
    /// A tip to the one who wrote a message, by the message's hash ([`tips`]).
    Tip { to: String, of: String, id: String },
    /// For a first message to reach a stranger.
    FirstMessage { to: String, id: String },
}

impl What {
    fn to_json(&self, count: i64) -> Json {
        match self {
            Self::Piece(item) => json!({"kind": "shop", "item": item.as_str()}),
            Self::Data { gigabytes, id } => json!({"kind": "vpn", "gb": *gigabytes, "id": id.as_str()}),
            Self::Gift { to, id, .. } => json!({"kind": "send", "to": to.as_str(), "n": count, "id": id.as_str()}),
            Self::Tip { to, of, id } => json!({"kind": "tip", "to": to.as_str(), "n": count, "id": id.as_str(), "m": of.as_str()}),
            Self::FirstMessage { to, id } => json!({"kind": "dm", "to": to.as_str(), "n": count, "id": id.as_str()}),
        }
    }
    /// What it is signed as.
    fn name(&self) -> String {
        match self {
            Self::Piece(item) => format!("shop:{item}"),
            Self::Data { id, .. } => format!("vpn:{id}"),
            Self::Gift { id, .. } => format!("send:{id}"),
            Self::Tip { id, .. } => format!("tip:{id}"),
            Self::FirstMessage { id, .. } => format!("dm:{id}"),
        }
    }
}

/// How a spend ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Spent {
    /// It is final, by this transaction where that is known.
    Done(Option<String>),
    /// It was signed and handed on, and is not final yet as far as is known.
    Sent(Option<String>),
    /// The piece was the account's already, and nothing was spent.
    Owned,
}

/// What came of linking the wallet: when Stardust may leave the app for it, and how much moved to it at once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Linked {
    pub ready: i64,
    pub moved: i64,
}

/// What whoever runs this is to do. The numbers are those that [`Stardust`]'s functions give back.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Its answer goes to [`Stardust::hear`] with both numbers.
    Ask(u64, usize, Ask),
    /// Said of a link that nobody asked for only where it worked.
    Linked(u64, Result<Linked, Why>),
    Spent(u64, Result<Spent, Why>),
    /// A call for the account's own wallet to make, by [`super::payments::Payments::send`].
    Pay(u64, Result<Order, Why>),
    Answer(u64, Result<Json, Why>),
    /// The account's Stardust isn't as the relay last said: it is to be asked for ([`Request::account`]).
    Changed,
}

enum Job {
    Link { is_asked: bool, link: Link },
    Spend(Box<Spend>),
    Withdraw { count: i64, id: String, wallet: String },
    Claim(Box<Voucher>, String),
    Deposit(i64),
    Tips(Vec<String>),
    Read(Request),
}

/// The account, its wallet, and when they were linked.
#[derive(Clone)]
struct Link {
    account: String,
    wallet: String,
    at: i64,
}

struct Spend {
    what: What,
    count: i64,
    link: Link,
    is_linked: bool,
    may_link: bool,
    said: Option<OnChain>,
}

/// The relay's own word on a spend: its name, whether it is final or failed, and its transaction.
type Heard = (String, bool, Option<String>);

#[derive(Default)]
pub struct Stardust {
    account: String,
    wallet: Option<String>,
    said: Option<OnChain>,
    /// The wallet that was last linked without being asked to, and when.
    tried: Option<(String, i64)>,
    heard: VecDeque<Heard>,
    pub tips: tips::Book,
    runs: Runs<Job>,
    last: i64,
    out: Vec<Do>,
}

fn why<T>(word: &str) -> Result<T, Why> {
    Err(Why::Stardust(word.into()))
}

impl Stardust {
    pub fn take(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }
    /// When [`Self::tick`] is due.
    pub fn next(&self) -> Option<i64> {
        self.runs.wake().into_iter().chain(self.tips.next()).min()
    }
    pub fn tick(&mut self, now: i64) {
        while self.tips.next().is_some_and(|at| at <= now) {
            let some = self.tips.take_wanted(now);
            self.start(Job::Tips(some), now);
        }
        for number in self.runs.numbers() {
            self.step(number, now);
        }
    }

    // Whose it is.

    /// The account's name at the relay, and its own wallet once that is at hand.
    pub fn set_account(&mut self, account: &str, wallet: Option<String>, now: i64) {
        (self.account, self.wallet) = (account.into(), wallet);
        self.link_unasked(now);
    }
    /// What the relay says of it. None where the relay counts Stardust itself.
    pub fn set_on_chain(&mut self, said: Option<OnChain>, now: i64) {
        self.said = said;
        self.link_unasked(now);
    }
    /// Whether what this device holds the key of is the account's wallet, so that it can be spent from here.
    pub fn is_linked_here(&self) -> bool {
        self.said.as_ref().zip(self.wallet.as_ref()).is_some_and(|(said, wallet)| said.is_linked_to(wallet))
    }
    /// The same where the relay counts Stardust itself, and has `linked` as the account's wallet.
    pub fn is_linked_by_relay(&self, linked: &str) -> bool {
        self.said.is_none() && self.wallet.as_ref().is_some_and(|wallet| wallet.eq_ignore_ascii_case(linked))
    }
    /// The account has another wallet than this device's.
    pub fn is_linked_elsewhere(&self) -> bool {
        self.wallet.is_some() && !self.is_linked_here() && self.said.as_ref().is_some_and(|said| said.wallet.is_some())
    }
    pub fn is_linking(&self) -> bool {
        self.runs.jobs().any(|job| matches!(job, Job::Link { .. }))
    }
    /// Whether it may be linked with nobody asking: where no wallet is, and that wasn't tried just now.
    fn may_link(&mut self, now: i64) -> bool {
        let Some(wallet) = self.wallet.clone().filter(|_| self.said.as_ref().is_some_and(|said| said.wallet.is_none())) else { return false };
        let again = self.tried.as_ref().is_some_and(|(one, at)| *one == wallet && now.saturating_sub(*at) < LINK_AGAIN);
        if !again {
            self.tried = Some((wallet, now));
        }
        !again
    }
    fn link_unasked(&mut self, now: i64) {
        if self.may_link(now) {
            let _ = self.start_link(false, now);
        }
    }
    fn start_link(&mut self, is_asked: bool, now: i64) -> Result<u64, Why> {
        let Some(wallet) = self.wallet.clone() else { return why("no_own_wallet") };
        let link = Link { account: self.account.clone(), wallet, at: now };
        Ok(self.start(Job::Link { is_asked, link }, now))
    }
    /// Links this device's wallet to the account, in the place of another where there is one.
    pub fn link(&mut self, now: i64) -> Result<u64, Why> {
        self.start_link(true, now)
    }

    // What the person asks.

    /// Spends `count`, the price that was shown.
    pub fn spend(&mut self, what: What, count: i64, now: i64) -> Result<u64, Why> {
        let Some(wallet) = self.wallet.clone() else { return why("no_own_wallet") };
        let is_linked = self.is_linked_here();
        if !is_linked && self.said.as_ref().is_some_and(|said| said.wallet.is_some()) {
            return why("other_wallet");
        }
        let may_link = !is_linked && self.may_link(now);
        let link = Link { account: self.account.clone(), wallet, at: now };
        Ok(self.start(Job::Spend(Box::new(Spend { what, count, link, is_linked, may_link, said: self.said.clone() })), now))
    }
    /// Takes Stardust out of the app where the relay counts it: for a voucher, which the wallet then claims.
    pub fn withdraw(&mut self, count: i64, now: i64) -> Result<u64, Why> {
        let Some(wallet) = self.wallet.clone() else { return why("no_own_wallet") };
        Ok(self.start(Job::Withdraw { count, id: hex(&random::<16>()), wallet }, now))
    }
    /// Claims a voucher made before.
    pub fn claim(&mut self, voucher: Voucher, now: i64) -> Result<u64, Why> {
        let Some(wallet) = self.wallet.clone() else { return why("no_own_wallet") };
        Ok(self.start(Job::Claim(Box::new(voucher), wallet), now))
    }
    /// Puts Stardust from the wallet back into the app.
    pub fn deposit(&mut self, count: i64, now: i64) -> u64 {
        self.start(Job::Deposit(count), now)
    }
    /// Asks the relay for something that only it answers.
    pub fn read(&mut self, request: Request, now: i64) -> u64 {
        self.start(Job::Read(request), now)
    }

    // What is heard.

    /// The answer to one of [`Do::Ask`], as [`Request::read_answer`] reads it.
    pub fn hear(&mut self, run: u64, ask: usize, answer: Result<Json, Fault>, now: i64) {
        self.runs.hear(run, ask, answer, now);
        self.step(run, now);
    }
    /// The relay said by itself what became of a spend (`stardust-spent`).
    pub fn hear_spent(&mut self, said: &Json, now: i64) {
        let is_done = match said.get_str("state") {
            Some("done") => true,
            Some("failed") => false,
            _ => return,
        };
        let Some(id) = said.get_str("ask") else { return };
        self.heard.push_back((id.into(), is_done, said.get_str("tx").map(Into::into)));
        self.heard.drain(..self.heard.len().saturating_sub(HEARD));
        for number in self.runs.numbers() {
            self.step(number, now);
        }
    }

    fn start(&mut self, job: Job, now: i64) -> u64 {
        let number = self.runs.begin(job);
        self.step(number, now);
        number
    }
    fn step(&mut self, number: u64, now: i64) {
        let Some((job, mut told)) = self.runs.take(number) else { return };
        let is_done = self.work(number, &job, &mut told, now).is_some();
        for (ask, mut what) in self.runs.leave(number, job, told, is_done) {
            if let Ask::Relay(request) = &mut what {
                self.last = now.max(self.last.saturating_add(1));
                request.time = self.last;
            }
            self.out.push(Do::Ask(number, ask, what));
        }
    }
    /// Goes on with a job as far as it can. None while it waits.
    fn work(&mut self, number: u64, job: &Job, told: &mut Told, now: i64) -> Option<()> {
        match job {
            Job::Link { is_asked, link } => {
                let linked = told.run(now, |told| {
                    // Asked for by the person, it is also linked where the relay counts Stardust itself.
                    if !is_asked {
                        contracts(told)?;
                    }
                    self::link(told, link)
                })?;
                if linked.is_ok() {
                    self.out.push(Do::Changed);
                }
                if *is_asked || linked.is_ok() {
                    self.out.push(Do::Linked(number, linked));
                }
            }
            Job::Spend(it) => {
                let spent = told.run(now, |told| spend(told, it, &self.heard))?;
                if matches!(spent, Ok(Spent::Done(_) | Spent::Owned)) || spent == why("failed") {
                    self.out.push(Do::Changed);
                }
                if let (What::Tip { to, of, id }, Ok(Spent::Done(_))) = (&it.what, &spent) {
                    let (from, to, of) = (it.link.account.clone(), to.clone(), Some(of.clone()));
                    self.tips.made(tips::Paid { id: id.clone(), from, to, count: it.count, of });
                }
                self.out.push(Do::Spent(number, spent));
            }
            Job::Withdraw { count, id, wallet } => {
                let order = told.run(now, |told| {
                    let read = |said: &Json| Voucher::read(said.get("voucher")?);
                    let voucher = told.relay(|| Request::withdraw(*count, id), read)??;
                    if Some(voucher.amount) != whole(*count) {
                        return Err(bad_voucher().into());
                    }
                    claim(told, &voucher, wallet)
                })?;
                self.out.push(Do::Pay(number, order));
            }
            Job::Claim(voucher, wallet) => {
                let order = told.run(now, |told| claim(told, voucher, wallet))?;
                self.out.push(Do::Pay(number, order));
            }
            Job::Deposit(count) => {
                let order = told.run(now, |told| {
                    let code = told.relay(Request::deposit, relay::read_code)??;
                    let data = deposit(code, *count).ok_or(Why::NoAmount)?;
                    Ok(Order::call(STARDUST_TOKEN, data).ok_or(Why::NoAmount)?)
                })?;
                self.out.push(Do::Pay(number, order));
            }
            Job::Tips(ids) => {
                let said = told.run(now, |told| Ok(told.relay(|| Request::tips(ids), |said| Some(said.clone()))??))?;
                if let Ok(said) = said {
                    self.tips.hear(ids, &said);
                }
            }
            Job::Read(request) => {
                let said = told.run(now, |told| Ok(told.relay(|| request.clone(), |said| Some(said.clone()))??))?;
                self.out.push(Do::Answer(number, said));
            }
        }
        Some(())
    }
}

// What each job asks, in its order.

/// The contracts that the relay names, where the chain alone says who has what.
fn contracts(told: &mut Told) -> Result<Contracts, Halt> {
    let info = told.relay(Request::info, Info::read)??;
    info.chain.ok_or(Why::Stardust("off".into()).into())
}

fn link(told: &mut Told, it: &Link) -> Result<Linked, Halt> {
    let words = link_words(&it.wallet, &it.account, it.at);
    let signature = hexed(&told.sign(text_hash(&words), &it.wallet)?);
    let number = |said: &Json, key| said.get(key).and_then(Json::int);
    let read = |said: &Json| Some(Linked { ready: number(said, "ready").unwrap_or(it.at), moved: number(said, "moved").unwrap_or(0).max(0) });
    Ok(told.relay(|| Request::link(&it.wallet, it.at, &signature), read)??)
}

fn spend(told: &mut Told, it: &Spend, heard: &VecDeque<Heard>) -> Result<Spent, Halt> {
    let named = contracts(told)?;
    if !it.is_linked {
        let linked = if it.may_link { link(told, &it.link) } else { Err(Why::Silent.into()) };
        match linked {
            Err(Halt::Waiting) => return Err(Halt::Waiting),
            Err(_) => return Ok(why("no_wallet")?),
            Ok(_) => {}
        }
    }
    let same = |chain: i64, token: &str| chain == OWN.id && same_address(token, STARDUST_TOKEN);
    if !same(named.chain, &named.token) || !it.said.as_ref().is_none_or(|said| same(said.chain, &said.token)) {
        return Ok(why("bad_ask")?);
    }
    // A tip and a first message are paid into the relay's hold, and nowhere else.
    let is_held = matches!(it.what, What::Tip { .. } | What::FirstMessage { .. });
    let to = match &it.what {
        What::Gift { wallet, .. } => wallet.clone(),
        _ if is_held => Some(named.hold.ok_or(Why::Stardust("off".into()))?.wallet),
        _ => None,
    };
    let chosen = Chosen {
        wallet: &it.link.wallet,
        count: it.count,
        name: &it.what.name(),
        is_sent: is_held || matches!(it.what, What::Gift { .. }),
        to: to.as_deref(),
    };
    let ask = || Request::spend(&it.what.to_json(it.count));
    let mut is_again = false;
    loop {
        let asked = match told.relay(ask, |said| Some(Asked::read(said)))? {
            Err(Why::Stardust(word)) if word == "owned" => return Ok(Spent::Owned),
            asked => asked?.filter(|asked| asked.count == it.count).ok_or(Why::Stardust("bad_ask".into()))?,
        };
        match asked.typed.wrong(&chosen, told.heard()) {
            Some("to") if !is_held => return Ok(why("friend_wallet")?),
            Some(_) => return Ok(why("bad_ask")?),
            None => {}
        }
        let signature = hexed(&told.sign(asked.typed.hash_to_sign(), &it.link.wallet)?);
        let transaction = |said: &Json| Some(said.get_str("tx").map(str::to_owned));
        match told.relay(|| Request::sign(&asked.id, &signature), transaction)? {
            // Another spend was in before it: once more, after that one.
            Err(Why::Stardust(word)) if word == "stale" && !is_again => is_again = true,
            sent => return follow(told, &asked.id, sent?, heard),
        }
    }
}

/// Follows a spend until it is final: by the relay's own word, or asking it now and then.
fn follow(told: &mut Told, id: &str, mut transaction: Option<String>, heard: &VecDeque<Heard>) -> Result<Spent, Halt> {
    if let Some((_, is_done, by)) = heard.iter().find(|it| it.0 == id) {
        return if *is_done { Ok(Spent::Done(by.clone().or(transaction))) } else { Ok(why("failed")?) };
    }
    for _ in 0..LOOKS {
        told.rest_until(told.heard().saturating_add(LOOK))?;
        let read = |said: &Json| Some((said.get_str("state").map(str::to_owned), said.get_str("tx").map(str::to_owned)));
        let Ok((state, by)) = told.relay(|| Request::spent(id), read)? else { continue };
        transaction = by.or(transaction);
        match state.as_deref() {
            Some("done") => return Ok(Spent::Done(transaction)),
            Some("failed") => return Ok(why("failed")?),
            _ => {}
        }
    }
    Ok(Spent::Sent(transaction))
}

fn bad_voucher() -> Why {
    Why::Stardust("bad_voucher".into())
}

/// The call that claims a voucher for `wallet`, once every line of it holds.
fn claim(told: &mut Told, voucher: &Voucher, wallet: &str) -> Result<Order, Halt> {
    let info = told.relay(Request::info, Info::read)??;
    let signer = info.signer.filter(|_| info.is_on).ok_or(Why::Stardust(if info.is_paused { "paused" } else { "off" }.into()))?;
    if voucher.wrong(&signer, wallet, told.heard()).is_some() {
        return Err(bad_voucher().into());
    }
    Ok(Order::call(BRIDGE, voucher.claim()).ok_or_else(bad_voucher)?)
}
