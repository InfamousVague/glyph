//! What circles cost, as the running core has it: who paid until when and what lies there for posts, by the chain's word;
//! the payments themselves; and the receipts of posts that are paid for one by one.
//!
//! What a circle asks is its owner's word, and is held to the chain's before a post is paid for: a price that was only
//! raised in the circle's record is never signed.
use super::chain::{Fault, NOWHERE, OWN, Question, STARDUST_TOKEN, Way};
use super::outside::ask;
use super::payments::Order;
use super::run;
use super::told::{Ask, Why};
use super::tx::{hexed, read_signature, signer};
use super::wallet::{Did, MoneyNo, pay, to_app};
use crate::circles::circle_ask_key;
use crate::circles::pay::{Account, ChainTerms, Receipt, Seen, TakeBack, Terms, access_until, approve_call, short};
use crate::circles::{my_id, terms_of};
use crate::files::unhex;
use crate::json;
use crate::json::{Json, Map};
use crate::running::{Core, pass_confirmed, pass_receipt, post_paid, wallet_sign};
use crate::time::{MINUTE, SECOND};
use crate::{calls, wire};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// How long the chain's word is good, and how often and how many times it is looked at after a payment.
const GOOD_FOR: i64 = 5 * MINUTE;
const LOOK: i64 = 2 * SECOND;
const LOOKS: u32 = 10;
/// The totals that are kept of each account someone posts from.
const SEEN: usize = 300;

/// How many of the chain's answers are held at the most, but for those that are good yet; and how many things it is asked
/// at a time.
const MOST: usize = 2000;
const AT_ONCE: usize = 4;

/// What was signed for, what others' receipts paid for, and the newest receipt of each, which their circle's payee may
/// collect.
const SPENT: &str = "circles_paid_spent";
const SEEN_AS: &str = "circles_paid_seen";
const RECEIPTS: &str = "circles_paid_receipts";

wire! {
    /// What a circle asks, as its owner signed it.
    pub struct PassTerms {
        /// By this it is known in [`PassNews`].
        pub pass: String,
        pub owner: String,
        pub tag: String,
        pub chain: i64,
        pub contract: String,
        /// For a time of so many days, or for good with none; as digits, `0` where being in it is free.
        pub price: String,
        pub days: i64,
        pub post_price: String,
        pub sells_access: bool,
        pub forever: bool,
        pub bills_posts: bool,
        /// This version can pay there.
        pub here: bool,
    }
    /// Until when someone has paid, in seconds: 0 where they never did, -1 where it is for good.
    pub struct PassUntil {
        pub pass: String,
        pub id: String,
        pub until: i64,
    }
    /// What someone put in to post with, from one wallet.
    pub struct PassAccount {
        pub pass: String,
        pub id: String,
        pub wallet: String,
        pub deposited: String,
        pub collected: String,
        /// When what is left may be taken back, in seconds; 0 until it was asked for.
        pub leaving_at: i64,
        pub epoch: i64,
        /// What is left to post with, by what this device knows was signed for.
        pub left: String,
    }
    /// The terms on the chain, by which payments go.
    pub struct PassOnChain {
        pub pass: String,
        pub payee: String,
        pub price: String,
        pub days: i64,
        pub post_price: String,
    }
    /// The newest receipt of someone who posts, which the circle's payee may collect.
    pub struct PassReceipt {
        pub id: String,
        pub wallet: String,
        pub total: String,
    }
    pub struct PassReceipts {
        pub tag: String,
        pub receipts: Vec<PassReceipt>,
    }
    pub struct PassNews {
        pub until: Vec<PassUntil>,
        pub accounts: Vec<PassAccount>,
        pub terms: Vec<PassOnChain>,
        /// Whole for each circle in it.
        pub receipts: Vec<PassReceipts>,
    }
    /// What of a deposit can be had back.
    pub struct PassBack {
        /// It wasn't asked for yet; or it is there now. Otherwise it comes in `days`.
        pub open: bool,
        pub ready: bool,
        pub rest: String,
        pub days: i64,
    }
}

calls! {
    now {
        /// What a circle asks, from `pay` in its record.
        pub fn pass_terms(pay: &str) -> Option<PassTerms> {
            let it = Terms::read(&Json::read(pay)?)?;
            Some(PassTerms {
                pass: name_of(&it),
                owner: it.owner.clone(),
                tag: it.tag.clone(),
                chain: it.chain,
                contract: it.contract.clone(),
                price: it.price.to_string(),
                days: it.days,
                post_price: it.post_price.to_string(),
                sells_access: it.sells_access(),
                forever: it.days == 0,
                bills_posts: it.bills_posts(),
                here: it.is_here(),
            })
        }
        pub fn pass_back(account: PassAccount, now: i64) -> Option<PassBack> {
            let number = |digits: &str| digits.parse().unwrap_or(0);
            let it = Account {
                deposited: number(&account.deposited),
                collected: number(&account.collected),
                leaving_at: account.leaving_at,
                epoch: account.epoch,
            };
            let (open, ready, rest, days) = match it.take_back(now / 1000)? {
                TakeBack::Open(rest) => (true, false, rest, 0),
                TakeBack::Waiting(rest, days) => (false, false, rest, days),
                TakeBack::Ready(rest) => (false, true, rest, 0),
            };
            Some(PassBack { open, ready, rest: rest.to_string(), days })
        }
    }
    turn {
        /// The device has attached the pass screen to this core, including after a restart.
        pub fn pass_views_begin(core: &mut Core) {
            core.money.passes.observed.clear();
        }
        /// Looks up how far someone paid for a circle, and with their `wallet` what they have there to post with and what the
        /// chain says that it asks, unless that is known already. `fresh`: whatever is known. `money_did` says when all of it
        /// is known, or that it can't be.
        pub fn pass_look(core: &mut Core, number: u32, pay: &str, id: &str, wallet: Option<&str>, fresh: bool) {
            let terms = Json::read(pay).and_then(|it| Terms::read(&it));
            let Some(terms) = terms else { return to_app(number)(core, Err((MoneyNo::Refused, String::new()))) };
            if number == 0 && !fresh && !core.money.passes.observe(core.now / SECOND, name_of(&terms), id, wallet) {
                return;
            }
            let until = terms.sells_access().then(|| Look::Until(id.into()));
            let price = (wallet.is_some() || terms.bills_posts()).then_some(Look::Terms);
            let account = wallet.filter(|_| terms.bills_posts()).map(|it| Look::Account(id.into(), it.to_lowercase()));
            let all: Vec<_> = [until, account, price].into_iter().flatten().collect();
            for one in all.clone() {
                look(core, &terms, one, fresh, |_, _| {});
            }
            say_when_known(core, number, terms, all);
            run(core);
        }
        /// Puts what a circle is to ask on the chain, paid to this wallet; or `free`, takes it away there, so that nothing
        /// more can be paid.
        pub fn pass_set_terms(core: &mut Core, number: u32, terms: &str, free: bool) {
            let payee = if free { Some(NOWHERE.into()) } else { core.money.wallet.own.clone() };
            let terms = Json::read(terms).and_then(|it| Terms::read(&it));
            let order = terms.zip(payee).and_then(|(terms, payee)| Order::call(&terms.contract, terms.set_terms_call(&payee)));
            pay(core, number, order.ok_or(Why::NotAnAddress), to_app(number));
            run(core);
        }
        /// Buys so many times the time that a circle sells. The person agrees twice: that the circle's contract may take the
        /// price, and to the payment. `money_did` says when that went, and `pass_confirmed` whether the chain has it.
        pub fn pass_buy(core: &mut Core, number: u32, seed: &str, times: u32, shown: Option<&str>, wallet: Option<&str>) {
            if let Some(it) = Paying::begin(core, number, seed) {
                if times == 0 || !it.reviewed(shown, wallet) {
                    return to_app(number)(core, Err((MoneyNo::Changed, String::new())));
                }
                let had = match core.money.passes.found(&it.terms, &Look::Until(it.me.clone())) {
                    Some(Found::Until(until)) => until.unwrap_or(i64::MAX),
                    _ => 0,
                };
                let Some(cost) = it.terms.price.checked_mul(times.into()).filter(|cost| *cost > 0) else {
                    return to_app(number)(core, Err((MoneyNo::Changed, String::new())));
                };
                let call = it.terms.buy_call(&it.me, times, cost);
                pay_twice(core, Paying { until: Until::Paid(had), ..it }, cost, call);
            }
            run(core);
        }
        /// Puts in for so many posts, in the same way.
        pub fn pass_deposit(core: &mut Core, number: u32, seed: &str, posts: u32, shown: Option<&str>, wallet: Option<&str>) {
            if let Some(it) = Paying::begin(core, number, seed) {
                if posts == 0 || !it.reviewed(shown, wallet) {
                    return to_app(number)(core, Err((MoneyNo::Changed, String::new())));
                }
                match it.account(core) {
                    Some(had) => {
                        let Some(cost) = it.terms.post_price.checked_mul(posts.into()).filter(|cost| *cost > 0) else {
                            return to_app(number)(core, Err((MoneyNo::Changed, String::new())));
                        };
                        let call = it.terms.deposit_call(&it.me, cost);
                        pay_twice(core, Paying { until: Until::PutIn(had.deposited.saturating_add(cost)), ..it }, cost, call);
                    }
                    None => to_app(number)(core, Err((MoneyNo::Silent, String::new()))),
                }
            }
            run(core);
        }
        /// Asks for what is left there; or `take`, once it may be had, takes it.
        pub fn pass_leave(core: &mut Core, number: u32, seed: &str, take: bool) {
            if let Some(it) = Paying::begin(core, number, seed) {
                let had = it.account(core).unwrap_or_default();
                let call = if take { it.terms.withdraw_call(&it.me) } else { it.terms.leave_call(&it.me) };
                pay_last(core, Paying { until: Until::Other(had), ..it }, call);
            }
            run(core);
        }
        /// Has the newest receipt of someone's posts paid out to this wallet, which the circle's payments go to.
        pub fn pass_collect(core: &mut Core, number: u32, seed: &str, id: &str, wallet: &str) {
            let who = format!("{id}:{}", wallet.to_lowercase());
            let found = terms_of(core, seed).and_then(|terms| Some((posts(core).newest.get(&terms.tag)?.get(&who)?.1.clone(), terms)));
            let Some((receipt, terms)) = found else { return to_app(number)(core, Err((MoneyNo::Changed, String::new()))) };
            let order = Order::call(&terms.contract, terms.collect_call(id, &receipt)).ok_or(Why::NotAnAddress);
            let then = move |core: &mut Core, did: Did| {
                // One that came while this was paid out is left for the next time.
                let all = posts(core).newest.entry(terms.tag.clone()).or_default();
                if did.is_ok() && all.get(&who).is_some_and(|it| it.1 == receipt) {
                    all.remove(&who);
                    keep_receipts(core, &terms.tag);
                }
                to_app(number)(core, did);
            };
            pay(core, number, order, Box::new(then));
            run(core);
        }

        /// Pays for this account's next post from its own wallet. `pass_receipt` has what goes with it, or nothing where it
        /// may not be posted.
        pub fn pass_stamp(core: &mut Core, number: u32, seed: &str, post: &str) {
            stamp(core, number, seed, post);
            run(core);
        }
        /// Whether what came with a post by someone pays for it: `post_paid` says so.
        pub fn pass_check(core: &mut Core, number: u32, seed: &str, from: &str, post: &str, receipt: Option<&str>) {
            let receipt = receipt.and_then(Json::read).and_then(|it| Receipt::read(&it));
            match terms_of(core, seed).zip(receipt).filter(|(terms, receipt)| receipt.total >= terms.post_price) {
                Some((terms, receipt)) => check(core, number, terms, from, post, receipt),
                None => post_paid(core, number, false),
            }
            run(core);
        }
    }
    feed {
        /// What the chain says of passes, and the receipts that may be collected: all of it first, and then what changed.
        pub fn passes(core: &Core, first: bool) -> Option<PassNews> {
            let (it, posts) = (&core.money.passes, posts_of(core));
            if !first && it.news.is_empty() && it.new_receipts.is_empty() {
                return None;
            }
            let mut news = PassNews { until: vec![], accounts: vec![], terms: vec![], receipts: vec![] };
            for ((pass, what), known) in it.known.iter().filter(|(key, _)| first || it.news.contains(key)) {
                let pass = pass.clone();
                match (what, &known.found) {
                    (Look::Until(id), Some(Found::Until(until))) => news.until.push(PassUntil { pass, id: id.clone(), until: until.unwrap_or(-1) }),
                    (Look::Account(id, wallet), Some(Found::Account(account))) => news.accounts.push(PassAccount {
                        left: account.left(posts.spent(&known.tag, wallet, account.epoch)).to_string(),
                        pass,
                        id: id.clone(),
                        wallet: wallet.clone(),
                        deposited: account.deposited.to_string(),
                        collected: account.collected.to_string(),
                        leaving_at: account.leaving_at,
                        epoch: account.epoch,
                    }),
                    (Look::Terms, Some(Found::Terms(terms))) => news.terms.push(PassOnChain {
                        pass,
                        payee: terms.payee.clone(),
                        price: terms.price.to_string(),
                        days: terms.days,
                        post_price: terms.post_price.to_string(),
                    }),
                    _ => {}
                }
            }
            for (tag, all) in posts.newest.iter().filter(|(tag, _)| first || it.new_receipts.contains(*tag)) {
                let receipt = |(id, it): &(String, Receipt)| PassReceipt { id: id.clone(), wallet: it.wallet.clone(), total: it.total.to_string() };
                news.receipts.push(PassReceipts { tag: tag.clone(), receipts: all.values().map(receipt).collect() });
            }
            Some(news)
        }
    }
}

/// What is asked of the chain about a pass: someone's time, what they put in from a wallet, or its terms.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Look {
    Until(String),
    Account(String, String),
    Terms,
}
#[derive(Clone, PartialEq)]
enum Found {
    /// None where it is for good.
    Until(Option<i64>),
    Account(Account),
    Terms(ChainTerms),
}
type Told = Box<dyn FnOnce(&mut Core, Option<Found>) + Send>;

struct Known {
    tag: String,
    found: Option<Found>,
    at: i64,
    /// Who waits for the chain's answer, while it is asked.
    asking: Option<Vec<Told>>,
}

type Key = (String, Look);

#[derive(Default)]
pub struct Passes {
    known: BTreeMap<Key, Known>,
    /// Last automatic view of each member, with wallet and read-only lookups kept separate.
    observed: BTreeMap<(String, String, Option<String>), i64>,
    /// What the chain is asked now, and what it is to be asked after that.
    asking: usize,
    to_ask: VecDeque<(Key, Question)>,
    /// Read from what is kept as it is first needed.
    posts: OnceCell<Posts>,
    /// What the chain is looked at for, after a payment, and when next.
    paying: Vec<(i64, Paying)>,
    /// When the totals that were seen are to be kept.
    keep_at: Option<i64>,
    news: BTreeSet<Key>,
    new_receipts: BTreeSet<String>,
}

impl Passes {
    fn observe(&mut self, now: i64, pass: String, id: &str, wallet: Option<&str>) -> bool {
        const INTERVAL: i64 = MINUTE / SECOND;
        let recent = |at: i64| now.saturating_sub(at) < INTERVAL;
        if self.observed.len() >= MOST {
            self.observed.retain(|_, at| recent(*at));
        }
        let key = (pass, id.to_owned(), wallet.map(str::to_ascii_lowercase));
        if self.observed.get(&key).is_some_and(|at| recent(*at)) {
            return false;
        }
        self.observed.insert(key, now);
        true
    }

    pub fn next(&self) -> Option<i64> {
        self.paying.iter().map(|it| it.0).chain(self.keep_at).min()
    }
    pub fn settle(&mut self) {
        self.news.clear();
        self.new_receipts.clear();
    }
    fn found(&self, terms: &Terms, what: &Look) -> Option<&Found> {
        self.known.get(&(name_of(terms), what.clone()))?.found.as_ref()
    }
}

fn name_of(terms: &Terms) -> String {
    format!("{}:{}:{}:{}", terms.chain, terms.contract, terms.owner, terms.tag)
}

/// Asks the chain, unless its last word is good yet. `then` has that word; the last one there was, where it can't be asked
/// now; and none where there is none.
fn look(core: &mut Core, terms: &Terms, what: Look, fresh: bool, then: impl FnOnce(&mut Core, Option<Found>) + Send + 'static) {
    let (now, key) = (core.now, (name_of(terms), what));
    if core.money.passes.known.len() >= MOST {
        core.money.passes.known.retain(|_, it| it.asking.is_some() || now - it.at < GOOD_FOR);
    }
    let new = || Known { tag: terms.tag.clone(), found: None, at: 0, asking: None };
    let it = core.money.passes.known.entry(key.clone()).or_insert_with(new);
    if let Some(waiting) = &mut it.asking {
        return waiting.push(Box::new(then));
    }
    if !fresh && it.found.is_some() && now - it.at < GOOD_FOR {
        let found = it.found.clone();
        return then(core, found);
    }
    let data = match &key.1 {
        Look::Until(id) => terms.access_until_call(id),
        Look::Account(id, wallet) => terms.account_of_call(id, wallet),
        Look::Terms => terms.terms_of_call(),
    };
    if terms.chain != OWN.id {
        return then(core, None);
    }
    it.asking = Some(vec![Box::new(then)]);
    let params = json!([json!({"to": terms.contract.as_str(), "data": data}), "latest"]);
    core.money.passes.to_ask.push_back((key, Question { way: Way::Relay, chain: OWN, method: "eth_call", params }));
    ask_next(core);
}
/// Waits for the answers one after another.
fn say_when_known(core: &mut Core, number: u32, terms: Terms, mut all: Vec<Look>) {
    let Some(one) = all.pop() else { return to_app(number)(core, Ok(String::new())) };
    look(core, &terms.clone(), one, false, move |core, found| match found {
        Some(_) => say_when_known(core, number, terms, all),
        None => to_app(number)(core, Err((MoneyNo::Silent, String::new()))),
    });
}
fn ask_next(core: &mut Core) {
    let passes = &mut core.money.passes;
    if passes.asking == AT_ONCE {
        return;
    }
    let Some((key, question)) = passes.to_ask.pop_front() else { return };
    passes.asking += 1;
    let then = move |core: &mut Core, said: Result<Json, Fault>| {
        core.money.passes.asking -= 1;
        let answer = said.ok().and_then(|it| unhex(it.str()?.strip_prefix("0x")?));
        heard(core, &key, answer.and_then(|it| read(&key.1, &it)));
        ask_next(core);
        run(core);
    };
    ask(core, Ask::Chain(question, OWN.servers[0]), None, Box::new(then));
}
fn read(what: &Look, answer: &[u8]) -> Option<Found> {
    Some(match what {
        Look::Until(_) => Found::Until(access_until(answer)),
        Look::Account(..) => Found::Account(Account::read(answer).unwrap_or_default()),
        Look::Terms => Found::Terms(ChainTerms::read(answer)?),
    })
}
fn heard(core: &mut Core, key: &Key, found: Option<Found>) {
    let now = core.now;
    let Some(it) = core.money.passes.known.get_mut(key) else { return };
    let waiting = it.asking.take().unwrap_or_default();
    let is_news = found.is_some() && it.found != found;
    if found.is_some() {
        (it.found, it.at) = (found, now);
    }
    let found = it.found.clone();
    if is_news {
        core.money.passes.news.insert(key.clone());
    }
    for then in waiting {
        then(core, found.clone());
    }
}

/// Until when someone has paid for a circle, for whoever hands out its keys: in seconds, and -1 where it is for good.
pub fn paid_until(core: &mut Core, terms: &Terms, id: &str, then: impl FnOnce(&mut Core, i64) + Send + 'static) {
    look(core, terms, Look::Until(id.into()), false, |core, found| {
        if let Some(Found::Until(until)) = found {
            then(core, until.unwrap_or(-1));
        }
    });
    run(core);
}

// Paying.

/// What shows that the chain has a payment.
enum Until {
    /// Time beyond this.
    Paid(i64),
    /// So much put in.
    PutIn(u128),
    /// Another account than this, once it is left or taken back.
    Other(Account),
}
struct Paying {
    number: u32,
    seed: String,
    terms: Terms,
    me: String,
    wallet: String,
    until: Until,
    looks: u32,
}

impl Paying {
    /// None where there is nothing to pay with or for, which the app is told.
    fn begin(core: &mut Core, number: u32, seed: &str) -> Option<Self> {
        let wallet = core.money.wallet.own.clone().ok_or(MoneyNo::NoWallet);
        let found = wallet.and_then(|wallet| Ok((wallet, terms_of(core, seed).ok_or(MoneyNo::Changed)?)));
        let (wallet, terms) = match found {
            Ok(it) => it,
            Err(no) => {
                to_app(number)(core, Err((no, String::new())));
                return None;
            }
        };
        let me = my_id(core);
        Some(Self { number, seed: seed.into(), terms, me, wallet, until: Until::Paid(0), looks: 0 })
    }
    fn reviewed(&self, shown: Option<&str>, wallet: Option<&str>) -> bool {
        wallet.is_some_and(|it| it.eq_ignore_ascii_case(&self.wallet))
            && shown.and_then(Json::read).and_then(|it| Terms::read(&it)).as_ref() == Some(&self.terms)
    }
    /// The circle asks what it asked when this began, of the same person with the same wallet.
    fn is_so(&self, core: &Core) -> bool {
        core.money.wallet.own.as_ref() == Some(&self.wallet) && terms_of(core, &self.seed).as_ref() == Some(&self.terms) && my_id(core) == self.me
    }
    fn look(&self) -> Look {
        if let Until::Paid(_) = self.until { Look::Until(self.me.clone()) } else { Look::Account(self.me.clone(), self.wallet.to_lowercase()) }
    }
    fn account(&self, core: &Core) -> Option<Account> {
        let what = Look::Account(self.me.clone(), self.wallet.to_lowercase());
        if let Some(Found::Account(it)) = core.money.passes.found(&self.terms, &what) { Some(it.clone()) } else { None }
    }
    fn is_there(&self, found: Option<&Found>, now: i64) -> bool {
        match (&self.until, found) {
            (Until::Paid(_), Some(Found::Until(None))) => true,
            (Until::Paid(had), Some(Found::Until(Some(until)))) => until > had && *until > now / 1000,
            (Until::PutIn(enough), Some(Found::Account(it))) => it.is_open() && it.deposited >= *enough,
            (Until::Other(had), Some(Found::Account(it))) => (it.leaving_at, it.epoch) != (had.leaving_at, had.epoch),
            _ => false,
        }
    }
}

/// Lets the contract take the cost, and then has it do so.
fn pay_twice(core: &mut Core, it: Paying, cost: u128, call: String) {
    let number = it.number;
    let allow = Order::call(STARDUST_TOKEN, approve_call(&it.terms.contract, cost)).ok_or(Why::NotAnAddress);
    let then = move |core: &mut Core, did: Did| match did {
        Ok(_) if it.is_so(core) => pay_last(core, it, call),
        did => to_app(number)(core, did.and(Err((MoneyNo::Changed, String::new())))),
    };
    pay(core, number, allow, Box::new(then));
}
fn pay_last(core: &mut Core, it: Paying, call: String) {
    let number = it.number;
    let order = Order::call(&it.terms.contract, call).ok_or(Why::NotAnAddress);
    let then = move |core: &mut Core, did: Did| {
        if did.is_ok() {
            let at = core.now + LOOK;
            core.money.passes.paying.push((at, it));
        }
        to_app(number)(core, did);
    };
    pay(core, number, order, Box::new(then));
}

pub fn tick(core: &mut Core) {
    let now = core.now;
    let all = std::mem::take(&mut core.money.passes.paying);
    let (due, rest): (Vec<_>, _) = all.into_iter().partition(|it| it.0 <= now);
    core.money.passes.paying = rest;
    for (_, it) in due {
        let terms = it.terms.clone();
        look(core, &terms, it.look(), true, |core, found| looked(core, it, found));
    }
    if core.money.passes.keep_at.is_some_and(|at| at <= now) {
        core.money.passes.keep_at = None;
        let kept = posts(core).seen_to_keep();
        core.keep(SEEN_AS, kept);
    }
}
fn looked(core: &mut Core, mut it: Paying, found: Option<Found>) {
    it.looks += 1;
    let is_there = it.is_there(found.as_ref(), core.now);
    if is_there || it.looks == LOOKS {
        pass_confirmed(core, it.number, is_there);
        if is_there {
            circle_ask_key(core, &it.seed, true);
        }
    } else {
        let at = core.now + LOOK;
        core.money.passes.paying.push((at, it));
    }
}

// Posts that are paid for one by one.

#[derive(Default)]
struct Posts {
    /// The highest total this account signed for, by [`account`].
    spent: Json,
    /// What each poster's receipts paid for, by their id and [`account`].
    seen: BTreeMap<String, Seen>,
    /// By the circle's tag, and the poster with their wallet: who they are and their newest receipt.
    newest: BTreeMap<String, BTreeMap<String, (String, Receipt)>>,
}

/// One time of a wallet's account in a circle.
fn account(tag: &str, wallet: &str, epoch: i64) -> String {
    format!("{tag}:{}:{epoch}", wallet.to_lowercase())
}

impl Posts {
    fn read(core: &Core) -> Self {
        let kept = |name| Json::read(core.kept(name)).unwrap_or_else(|| json!({}));
        let total = |(total, it): &(String, Json)| {
            let [post, price] = it.list()? else { return None };
            Some((total.parse().ok()?, (post.str()?.to_owned(), price.str()?.parse().ok()?)))
        };
        let receipt = |(who, it): &(String, Json)| Some((who.clone(), (it.get_str("i")?.to_owned(), Receipt::read(it.get("r")?)?)));
        Self {
            spent: kept(SPENT),
            seen: kept(SEEN_AS).members().iter().map(|(who, all)| (who.clone(), all.members().iter().filter_map(total).collect())).collect(),
            newest: kept(RECEIPTS).members().iter().map(|(tag, all)| (tag.clone(), all.members().iter().filter_map(receipt).collect())).collect(),
        }
    }
    fn spent(&self, tag: &str, wallet: &str, epoch: i64) -> u128 {
        self.spent.get_str(&account(tag, wallet, epoch)).and_then(|it| it.parse().ok()).unwrap_or(0)
    }
    fn seen_to_keep(&self) -> String {
        let one = |(total, (post, price)): (&u128, &(String, u128))| (total.to_string(), json!([post.as_str(), price.to_string()]));
        let all = |(who, seen): (&String, &Seen)| (who.clone(), Json::Map(Map(seen.iter().map(one).collect())));
        Json::Map(Map(self.seen.iter().map(all).collect())).to_string()
    }
}

fn posts_of(core: &Core) -> &Posts {
    core.money.passes.posts.get_or_init(|| Posts::read(core))
}
fn posts(core: &mut Core) -> &mut Posts {
    posts_of(core);
    core.money.passes.posts.get_mut().expect("read just now")
}
fn keep_receipts(core: &mut Core, tag: &str) {
    let one = |(who, (id, receipt)): (&String, &(String, Receipt))| (who.clone(), json!({"i": id.as_str(), "r": receipt.write()}));
    let all = posts(core).newest.iter().map(|(tag, all)| (tag.clone(), Json::Map(Map(all.iter().map(one).collect())))).collect();
    core.keep(RECEIPTS, Json::Map(Map(all)).to_string());
    core.money.passes.new_receipts.insert(tag.into());
}
/// Notes how far an account was signed for, which leaves less to post with.
fn spend(core: &mut Core, terms: &Terms, id: &str, wallet: &str, epoch: i64, total: u128) {
    if let Json::Map(all) = &mut posts(core).spent {
        all.set(&account(&terms.tag, wallet, epoch), total.to_string());
    }
    let kept = posts(core).spent.to_string();
    core.keep(SPENT, kept);
    core.money.passes.news.insert((name_of(terms), Look::Account(id.into(), wallet.to_lowercase())));
}

fn stamp(core: &mut Core, number: u32, seed: &str, post: &str) {
    let Some((terms, wallet)) = terms_of(core, seed).zip(core.money.wallet.own.clone()) else { return pass_receipt(core, number, None) };
    let me = my_id(core);
    let what = Look::Account(me.clone(), wallet.to_lowercase());
    let passes = &core.money.passes;
    let found = (passes.found(&terms, &Look::Terms).cloned(), passes.found(&terms, &what).cloned());
    for what in [Look::Terms, what] {
        look(core, &terms, what, false, |_, _| {});
    }
    let (Some(Found::Terms(on_chain)), Some(Found::Account(it))) = found else { return pass_receipt(core, number, None) };
    let had = posts(core).spent(&terms.tag, &wallet, it.epoch);
    if on_chain.post_price != terms.post_price || it.left(had) < terms.post_price {
        return pass_receipt(core, number, None);
    }
    let total = had.max(it.collected) + terms.post_price;
    let (hash, post) = terms.next_receipt(&me, post, it.epoch, total);
    spend(core, &terms, &me, &wallet, it.epoch, total);
    wallet_sign(core, &wallet.clone(), &hash, move |core, said| {
        let signature = said.and_then(|it| read_signature(&hexed(&it))).filter(|it| signer(&hash, it).as_ref() == Some(&wallet));
        // What wasn't signed is not spent, where nothing was signed after it.
        if signature.is_none() && posts(core).spent(&terms.tag, &wallet, it.epoch) == total {
            spend(core, &terms, &me, &wallet, it.epoch, had);
        }
        let receipt = signature.map(|signature| Receipt { wallet, epoch: it.epoch, total, signature, post }.write().to_string());
        pass_receipt(core, number, receipt.as_deref());
        run(core);
    });
}

fn check(core: &mut Core, number: u32, terms: Terms, from: &str, post: &str, receipt: Receipt) {
    let (from, post) = (from.to_owned(), post.to_owned());
    let what = Look::Account(from.clone(), receipt.wallet.to_lowercase());
    look(core, &terms.clone(), what, false, move |core, found| {
        let Some(Found::Account(it)) = found else { return post_paid(core, number, false) };
        let who = format!("{from}:{}", account(&terms.tag, &receipt.wallet, receipt.epoch));
        let nothing = Seen::new();
        let seen = posts(core).seen.get(&who).unwrap_or(&nothing);
        let is_paid = terms.is_paid(&it, &from, &post, &receipt, seen);
        if is_paid {
            let is_new = !seen.contains_key(&receipt.total);
            paid(core, &terms, from, who, &post, receipt, is_new);
        }
        post_paid(core, number, is_paid);
    });
}
/// Notes a receipt that paid for a post.
fn paid(core: &mut Core, terms: &Terms, from: String, who: String, post: &str, receipt: Receipt, is_new: bool) {
    if is_new {
        let seen = posts(core).seen.entry(who).or_default();
        seen.insert(receipt.total, (short(post), terms.post_price));
        if seen.len() > SEEN {
            seen.pop_first();
        }
        let at = core.now + SECOND;
        core.money.passes.keep_at.get_or_insert(at);
    }
    // Another device of this account's signed for it.
    if from == my_id(core) && receipt.total > posts(core).spent(&terms.tag, &receipt.wallet, receipt.epoch) {
        spend(core, terms, &from, &receipt.wallet, receipt.epoch, receipt.total);
    }
    let all = posts(core).newest.entry(terms.tag.clone()).or_default();
    let who = format!("{from}:{}", receipt.wallet.to_lowercase());
    if all.get(&who).is_none_or(|(_, had)| (had.epoch, had.total) < (receipt.epoch, receipt.total)) {
        all.insert(who, (from, receipt));
        keep_receipts(core, &terms.tag);
    }
}

#[cfg(test)]
mod pass_views {
    use super::*;

    #[test]
    fn automatic_readers_share_a_minute_only_for_the_same_member_pass_and_wallet() {
        // Captured from PaidAccess._ask with a recording port, in seconds.
        let mut state = Passes::default();
        let calls = [
            (0, "id", None),
            (0, "id", None),
            (1, "other", None),
            (1, "id", Some("wallet")),
            (59, "id", None),
            (60, "id", None),
            (60, "other", None),
            (61, "other", None),
            (61, "id", Some("wallet")),
            (120, "id", None),
        ];
        let asked = calls.map(|(now, id, wallet)| state.observe(now, "circle".into(), id, wallet));
        assert_eq!(asked, [true, false, true, true, false, true, false, true, true, true]);
        assert!(!state.observe(120, "circle".into(), "id", Some("WALLET")));
        assert!(state.observe(120, "elsewhere".into(), "id", Some("wallet")));
    }
}
