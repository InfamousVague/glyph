//! What a wallet pays. The account's own wallet asks a chain what a transfer costs, shows that to the person, and signs
//! what was shown and nothing else; a wallet that is connected ([`super::connect`]) is asked to do all that itself.
//!
//! A payment is kept before anything of it leaves the device, and goes by one id until it is known what came of it: that
//! it is in a block and deep enough, that it failed there, or that another took its place. So an app that was closed on
//! the way goes on where it was, and nothing is paid twice for want of an answer. A payment card is not believed either:
//! what the chain says of it is what is shown.
use super::amount::{Amount, parse_coins};
use super::cards::{Money, Payment as PaidCard, is_request_id, tidy_note};
use super::chain::*;
use super::connect::{self, Connect, SEND, SIGN, Session, Setup, sign_params};
use super::shown::Shown;
use super::told::{Ask, Halt, Runs, Told, Why};
use super::tx::{Tx, Word, hexed, keccak, read_signature, text_hash};
use crate::crypto::random;
use crate::files::{hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::names;
use crate::signed::read_wallet;
use crate::text::units;
use crate::time::{DAY, MINUTE};
use std::collections::BTreeMap;

/// How long a connected wallet's yes may still come: it is asked for five minutes.
const ASKED: i64 = 15 * MINUTE;
/// How long the chain has to say whether an address is a contract's, before the connected wallet is left to find the gas.
const LOOK: i64 = 5_000;
/// How long a transfer that the chain doesn't have is still thought to be on its way.
const GIVE_UP: i64 = 10 * MINUTE;
/// The cards found true that are kept, and the ones that are looked up at a time.
const PAID: usize = 400;
const LOOKS: usize = 500;

/// A payment as the person asked for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    pub money: Money,
    /// The conversation that its card goes in; empty for none.
    pub chat: String,
    /// The id of the request that it pays.
    pub request: Option<String>,
    /// The contract that is called in place of a transfer. The amount and the address are then what the person is shown.
    pub call: Option<Call>,
}

impl Order {
    /// A call to a contract, from the account's own wallet. None for one that this app doesn't make.
    pub fn call(contract: &str, data: String) -> Option<Self> {
        let contract = read_wallet(contract)?;
        let Shown { asset, to, value, what } = Shown::call(OWN.id, &contract, &data)?;
        let money = Money { asset, value, to, note: String::new() };
        Some(Self { money, chat: String::new(), request: None, call: Some(Call { contract, data, what: what.into() }) })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub contract: String,
    pub data: String,
    /// What it does, by the app's name for that.
    pub what: String,
}

/// What the person is shown before the account's own wallet signs, and what is then signed.
#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    /// By whose number they are asked.
    pub id: i64,
    /// What `bytes` say, which are signed.
    pub shown: Shown,
    pub bytes: Vec<u8>,
    pub tx: Tx,
    /// What the fee comes to as things are now. It can be more, up to [`Tx::most_fee`].
    pub fee: Amount,
    /// What the wallet holds of the chain's own coin.
    pub held: Amount,
}

/// Where a payment is.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// The connected wallet is asked.
    Asked,
    /// It may have gone, and is looked for until that is known.
    Unsure,
    /// It went, by this hash.
    Sent(String),
    /// What the chain says of it since.
    Stands(PaymentStands),
    /// Nothing went.
    Over(Why),
}

names! {
    /// What a chain says of a payment.
    pub enum PaymentStands {
        Unknown,
        /// Not there yet, as far as the chain says.
        Awaited,
        /// There, and not deep enough yet.
        There,
        Confirmed,
        /// It is in a block, and moved nothing.
        Failed,
        /// It is there, and shows no such coins going to that address, as with a false card.
        Unmatched,
        /// It still isn't there after some time.
        Missing,
        /// Another transaction of the wallet's took its place: it can never go.
        Replaced,
    }
}

impl PaymentStands {
    fn is_settled(self) -> bool {
        matches!(self, Self::Confirmed | Self::Failed | Self::Unmatched | Self::Replaced)
    }
}

/// A signature over a text: by which address, on which chain.
#[derive(Clone, Debug, PartialEq)]
pub struct Signed {
    pub chain: i64,
    pub address: String,
    pub signature: String,
}

/// What whoever runs this is to do, in this order.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// To be written to the device's store of secrets, as `wallet`, before anything after it is done.
    Keep(String),
    /// To be kept as `wallet_paid`.
    KeepPaid(String),
    /// Its answer goes to [`Payments::hear`] with both numbers.
    Ask(u64, usize, Ask),
    Payment(i64, State),
    /// The card of a payment that went by this hash, to be written into a chat.
    Write {
        id: i64,
        hash: String,
        chat: String,
        card: String,
    },
    Signed(i64, Result<Signed, Why>),
    /// What the wallet holds of a coin, by the number it was asked for under.
    Holds(u32, Result<Amount, Why>),
    /// How a card stands now, by [`claim_of`].
    Card(String, PaymentStands),
    Line(connect::Do),
}

struct Payment {
    id: i64,
    order: Order,
    /// The wallet's address.
    from: String,
    at: i64,
    /// The connected wallet was asked.
    asked: bool,
    sent: Option<Sent>,
}

/// What was signed here, or what the connected wallet says that it sent.
#[derive(Clone)]
struct Sent {
    hash: String,
    /// The transaction's number among the own wallet's, which no other of them can have as well.
    nonce: Option<Amount>,
    /// The chain has it, or the connected wallet says so; and its card is written.
    taken: bool,
}

/// What is asked of the chain about a transaction.
#[derive(Clone)]
struct Look {
    chain: &'static Chain,
    hash: String,
    /// The coins it must have moved. A call to a contract need only have gone through.
    moved: Option<Money>,
    /// The own wallet's address and the transaction's number, where it is this account's.
    own: Option<(String, Amount)>,
    first: i64,
    /// When it was asked about last, if it was.
    last: Option<i64>,
    asking: bool,
    stands: PaymentStands,
}

/// What a run of asking and being told is for.
enum Job {
    /// The own wallet's payment, up to its signature.
    Sign(i64),
    /// What was signed, on its way to the chain.
    Give(i64, String),
    /// The connected wallet's payment, before it is asked.
    Gas(i64),
    Text(i64, Word, Signed),
    Holds(u32, &'static Asset, String),
    Look(String),
}

pub struct Payments {
    /// What is kept under `wallet`, with what a later version put there.
    kept: Map,
    /// The same, as it was last written.
    written: String,
    pub connect: Connect,
    /// The account's own wallet, by its address; and whether it is used though another is connected.
    own: Option<String>,
    prefers_own: bool,
    payments: Vec<Payment>,
    /// Texts that the connected wallet is asked to sign, by the request's id.
    texts: Vec<(i64, Signed)>,
    /// The cards found true, the oldest first, by [`claim_of`].
    paid: Vec<String>,
    looks: BTreeMap<String, Look>,
    /// The cards on a screen, and on how many places of it.
    shown: BTreeMap<String, (PaidCard, usize)>,
    runs: Runs<Job>,
    out: Vec<Do>,
}

/// What a payment's card says, in one line: by it a card is found true once.
pub fn claim_of(card: &PaidCard) -> String {
    let Money { asset, value, to, .. } = &card.money;
    let token = asset.token.unwrap_or_default().to_lowercase();
    format!("{}:{token}:{}:{}:{}", asset.chain.id, card.hash, to.to_lowercase(), value.digits())
}

impl Look {
    fn new(chain: &'static Chain, hash: &str, moved: Option<Money>, own: Option<(String, Amount)>, now: i64) -> Self {
        Self { chain, hash: hash.into(), moved, own, first: now, last: None, asking: false, stands: PaymentStands::Unknown }
    }
    /// When the chain may be asked again: soon at first, and seldom once it was asked for long.
    fn due(&self) -> i64 {
        let Some(last) = self.last else { return self.first };
        last.saturating_add(match last.saturating_sub(self.first) {
            ..MINUTE => 4_000,
            MINUTE..GIVE_UP => MINUTE / 2,
            _ => 5 * MINUTE,
        })
    }
}

/// An address that `asset` can be sent to from `from`, with its checksum.
pub fn read_target(asset: &Asset, typed: &str, from: &str) -> Result<String, Why> {
    let to = read_payee(typed).ok_or(Why::NotAnAddress)?;
    if same_address(&to, from) {
        return Err(Why::OwnAddress);
    }
    if asset.token.is_some_and(|token| same_address(token, &to)) { Err(Why::TheContract) } else { Ok(to) }
}

/// What a person typed as an amount of `asset`. `held`: what the wallet holds, where that is known.
pub fn read_amount(asset: &Asset, typed: &str, held: Option<Amount>) -> Result<Amount, Why> {
    if units::trim(typed).is_empty() {
        return Err(Why::NoAmount);
    }
    let amount = parse_coins(typed, asset.places).ok_or(Why::NotAnAmount)?;
    match held {
        _ if amount.is_zero() => Err(Why::NoAmount),
        Some(held) if amount > held => Err(Why::TooMuch(held)),
        _ => Ok(amount),
    }
}

impl Payments {
    /// From what is kept under `wallet` and `wallet_paid`.
    pub fn new(kept: Option<&str>, paid: &str, setup: Setup, now: i64) -> Self {
        let kept = kept.and_then(Json::read).unwrap_or(Json::Null);
        let seed = kept.get_str("seed").and_then(unhex).and_then(|it| it.try_into().ok());
        let session = kept.get("session").and_then(Session::read).filter(|it| !it.is_over(now));
        let waiting = kept.get("pending").and_then(Json::list).unwrap_or_default();
        // A connected wallet's answer comes under its session, and one asked for longer ago won't come any more.
        let stays = |it: &Payment| it.sent.is_some() || (session.is_some() && now.saturating_sub(it.at) < ASKED);
        let payments: Vec<_> = waiting.iter().filter_map(Payment::read).filter(stays).collect();
        let changed = seed.is_none() || payments.len() != waiting.len();
        let texts = |all: &str| Json::read(all).map(|all| all.list().unwrap_or_default().iter().filter_map(|it| Some(it.str()?.into())).collect());
        let mut it = Self {
            prefers_own: kept.get("own").and_then(Json::bool) == Some(true),
            kept: kept.into_map(),
            written: String::new(),
            connect: Connect::new(setup, seed.unwrap_or_else(random), session),
            own: None,
            payments,
            texts: Vec::new(),
            paid: texts(paid).unwrap_or_default(),
            looks: BTreeMap::new(),
            shown: BTreeMap::new(),
            runs: Runs::default(),
            out: Vec::new(),
        };
        if changed {
            it.keep();
        }
        if it.payments.iter().any(|it| it.asked && it.sent.is_none()) {
            it.line(now, |connect| connect.wake(now));
        }
        it.follow(now);
        it
    }

    fn keep(&mut self) {
        let waiting: Vec<_> = self.payments.iter().filter(|it| it.asked || it.sent.is_some()).map(Payment::write).collect();
        self.kept.set("seed", hex(self.connect.seed()));
        let rest = [
            ("session", self.connect.session().map(Session::write)),
            ("pending", (!waiting.is_empty()).then(|| waiting.into())),
            ("own", self.prefers_own.then(|| true.into())),
        ];
        for (key, one) in rest {
            match one {
                Some(one) => self.kept.set(key, one),
                None => drop(self.kept.remove(key)),
            }
        }
        let text = Json::Map(self.kept.clone()).to_string();
        if self.written != text {
            self.out.push(Do::Keep(text.clone()));
            self.written = text;
        }
    }

    pub fn take(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }
    /// When [`Self::tick`] is due.
    pub fn next(&self) -> Option<i64> {
        let claims = self.payments.iter().filter_map(Payment::claim).chain(self.shown.keys().cloned());
        let looks = claims.filter_map(|it| self.looks.get(&it)).filter(|it| !it.asking && !it.stands.is_settled()).map(Look::due);
        self.connect.next().into_iter().chain(self.runs.wake()).chain(looks).min()
    }
    pub fn tick(&mut self, now: i64) {
        self.line(now, |connect| connect.tick(now));
        for number in self.runs.numbers() {
            self.step(number, now);
        }
        self.follow(now);
    }

    // Which wallet it is.

    /// The account's own wallet, once its key is at hand; none once the account was left.
    pub fn set_own(&mut self, address: Option<String>) {
        self.own = address;
    }
    /// Whether the own wallet pays, and not a connected one.
    pub fn uses_own(&self) -> bool {
        self.own.is_some() && (self.connect.session().is_none() || self.prefers_own)
    }
    pub fn prefer_own(&mut self, yes: bool) {
        if self.prefers_own != yes {
            self.prefers_own = yes;
            self.keep();
        }
    }
    /// The chain that the wallet is on, and its address there.
    pub fn place(&self) -> Option<(&'static Chain, String)> {
        if self.uses_own() {
            return Some((OWN, self.own.clone()?));
        }
        Some((&MONAD, read_wallet(self.connect.session()?.address_on(MONAD.id)?)?))
    }
    /// What it sends.
    pub fn assets(&self) -> &'static [&'static Asset] {
        if self.uses_own() { &BUILT_IN } else { &CONNECTED }
    }

    /// Whether the own wallet is sending something, up to the chain's answer.
    pub fn is_sending(&self) -> bool {
        self.runs.jobs().any(|job| matches!(job, Job::Sign(_) | Job::Give(..)))
    }

    // What the person asks.

    /// Pays. What comes of it is told by the id that is given back.
    pub fn send(&mut self, mut order: Order, now: i64) -> Result<i64, Why> {
        let money = &mut order.money;
        // Contracts are called from the own wallet alone, though another may be connected.
        let is_own = order.call.is_some() || self.uses_own();
        let from = if is_own {
            self.own.clone().ok_or(Why::NoWallet)?
        } else {
            self.connect.session().ok_or(Why::NoWallet)?;
            self.place().ok_or(Why::NoAccount)?.1
        };
        if order.call.is_none() {
            if !self.assets().contains(&money.asset) {
                return Err(Why::NotItsCoin);
            }
            money.to = read_target(money.asset, &money.to, &from)?;
            if money.value.is_zero() {
                return Err(Why::NoAmount);
            }
        }
        if is_own && self.is_sending() {
            return Err(Why::Busy);
        }
        money.note = tidy_note(&money.note);
        self.payments.retain(|it| it.sent.is_some() || !it.asked || now.saturating_sub(it.at) < ASKED);
        let id = self.connect.next_id(now);
        self.payments.push(Payment { id, order, from, at: now, asked: false, sent: None });
        self.start(if is_own { Job::Sign(id) } else { Job::Gas(id) }, now);
        Ok(id)
    }
    /// Has a text signed. The signature comes as [`Do::Signed`], under the id that is given back.
    pub fn sign_text(&mut self, text: &str, now: i64) -> Result<i64, Why> {
        let session = self.connect.session().filter(|_| !self.uses_own());
        let (chain, address) = self.place().ok_or(if session.is_some() { Why::NoAccount } else { Why::NoWallet })?;
        if session.is_some_and(|it| !it.allows(SIGN)) {
            return Err(Why::Reconnect);
        }
        let (is_own, params) = (session.is_none(), sign_params(text, &address));
        let id = self.connect.next_id(now);
        let signed = Signed { chain: chain.id, address, signature: String::new() };
        if is_own {
            self.start(Job::Text(id, text_hash(text), signed), now);
        } else {
            self.texts.push((id, signed));
            self.line(now, |connect| connect.request(id, &chain.named(), SIGN, params, now));
        }
        Ok(id)
    }
    /// Learns what the wallet holds of a coin.
    pub fn ask_held(&mut self, number: u32, asset: &'static Asset, now: i64) {
        match self.place().filter(|it| it.0 == asset.chain) {
            Some((_, address)) => self.start(Job::Holds(number, asset, address), now),
            None => self.out.push(Do::Holds(number, Err(Why::NoAccount))),
        }
    }

    /// Does something with the connection to a wallet, and hears what comes of it for the payments.
    pub fn line(&mut self, now: i64, act: impl FnOnce(&mut Connect)) {
        let had = self.connect.session().map(|it| it.topic.clone());
        act(&mut self.connect);
        for it in self.connect.take() {
            match it {
                connect::Do::Answer(id, result) => self.answered(id, result, now),
                connect::Do::Changed => {
                    match self.connect.session() {
                        None => {
                            // What the wallet said nothing to yet will never be known from it.
                            let left = |it: &&Payment| it.asked && it.sent.is_none();
                            for id in self.payments.iter().filter(left).map(|it| it.id).collect::<Vec<_>>() {
                                self.over(id, Why::Unsure);
                            }
                        }
                        // A wallet connected just now is the one that is wanted.
                        Some(session) => self.prefers_own &= had.as_ref() == Some(&session.topic),
                    }
                    self.keep();
                    self.out.push(Do::Line(it));
                }
                _ => self.out.push(Do::Line(it)),
            }
        }
    }

    // How a card stands.

    pub fn stands(&self, claim: &str) -> PaymentStands {
        if self.paid.iter().any(|one| one == claim) {
            PaymentStands::Confirmed
        } else {
            self.looks.get(claim).map_or(PaymentStands::Unknown, |it| it.stands)
        }
    }
    /// What is known of each card.
    pub fn cards(&self) -> impl Iterator<Item = (&str, PaymentStands)> {
        let paid = self.paid.iter().map(|it| (it.as_str(), PaymentStands::Confirmed));
        paid.chain(self.looks.iter().filter(|it| it.1.stands != PaymentStands::Confirmed).map(|(claim, it)| (claim.as_str(), it.stands)))
    }
    /// A card came on a screen, or left it: while it is there, the chain is asked about it again until all is known.
    pub fn show(&mut self, card: PaidCard, on: bool, now: i64) {
        let claim = claim_of(&card);
        let shown = self.shown.get(&claim).map_or(0, |it| it.1);
        if on {
            self.check(&card, now);
            self.shown.insert(claim, (card, shown + 1));
        } else if shown > 1 {
            self.shown.insert(claim, (card, shown - 1));
        } else {
            self.shown.remove(&claim);
        }
    }
    /// Asks the chain about a card, where there is more to learn and it wasn't asked just now.
    pub fn check(&mut self, card: &PaidCard, now: i64) {
        self.look(claim_of(card), Look::new(card.money.asset.chain, &card.hash, Some(card.money.clone()), None, now), now);
    }
    fn look(&mut self, claim: String, new: Look, now: i64) {
        if self.stands(&claim).is_settled() {
            return;
        }
        if self.looks.len() >= LOOKS && !self.looks.contains_key(&claim) {
            let oldest = self.looks.iter().filter(|it| !it.1.asking).min_by_key(|it| it.1.last).map(|it| it.0.clone());
            oldest.and_then(|oldest| self.looks.remove(&oldest));
        }
        let own = new.own.clone();
        let it = self.looks.entry(claim.clone()).or_insert(new);
        it.own = it.own.take().or(own);
        if !it.asking && it.due() <= now {
            (it.asking, it.last) = (true, Some(now));
            self.start(Job::Look(claim), now);
        }
    }
    /// Looks after what went and what is shown, until it is known what came of it.
    fn follow(&mut self, now: i64) {
        let old = |it: &Payment| it.sent.is_some() && now.saturating_sub(it.at) >= DAY;
        if self.payments.iter().any(old) {
            self.payments.retain(|it| !old(it));
            self.keep();
        }
        for card in self.shown.values().map(|it| it.0.clone()).collect::<Vec<_>>() {
            self.check(&card, now);
        }
        let on_its_way = |id| self.runs.jobs().any(|job| matches!(job, Job::Give(one, _) if *one == id));
        let went: Vec<_> = self.payments.iter().filter(|it| !on_its_way(it.id)).filter_map(|it| Some((it.claim()?, it.look(now)?))).collect();
        for (claim, look) in went {
            self.look(claim.clone(), look, now);
            self.stood(&claim);
        }
    }
    /// Ends every payment of that claim that is settled.
    fn stood(&mut self, claim: &str) {
        let stands = self.stands(claim);
        let mine: Vec<_> = self.payments.iter().filter(|it| it.claim().as_deref() == Some(claim)).map(|it| it.id).collect();
        for id in mine {
            if matches!(stands, PaymentStands::There | PaymentStands::Confirmed | PaymentStands::Failed | PaymentStands::Unmatched) {
                self.taken(id);
            }
            if stands.is_settled() {
                self.payments.retain(|it| it.id != id);
                self.keep();
                self.out.push(Do::Payment(id, State::Stands(stands)));
            }
        }
    }

    // What comes of it.

    /// The hash that a payment went by, or may have.
    pub fn hash(&self, id: i64) -> Option<String> {
        Some(self.payments.iter().find(|it| it.id == id)?.sent.as_ref()?.hash.clone())
    }
    fn payment(&mut self, id: i64) -> Option<&mut Payment> {
        self.payments.iter_mut().find(|it| it.id == id)
    }
    /// A payment went. Its card is written once.
    fn taken(&mut self, id: i64) {
        let Some(it) = self.payment(id) else { return };
        let Some(sent) = it.sent.as_mut().filter(|sent| !sent.taken) else { return };
        sent.taken = true;
        let hash = sent.hash.clone();
        let card = PaidCard { money: it.order.money.clone(), hash: hash.clone(), request: it.order.request.clone() };
        let chat = it.order.chat.clone();
        self.out.push(Do::Payment(id, State::Sent(hash.clone())));
        if !chat.is_empty() {
            self.out.push(Do::Write { id, hash, chat, card: card.write() });
        }
        self.keep();
    }
    /// Nothing went, or that isn't known.
    fn over(&mut self, id: i64, why: Why) {
        self.payments.retain(|it| it.id != id);
        self.keep();
        self.out.push(Do::Payment(id, State::Over(why)));
    }

    /// The connected wallet's word on a request, which may come long after it was asked and in another run of the app.
    fn answered(&mut self, id: i64, result: Result<Json, Why>, now: i64) {
        if let Some(at) = self.texts.iter().position(|it| it.0 == id) {
            let signed = self.texts.remove(at).1;
            let read = |said: Json| Some(said.str().filter(|it| read_signature(it).is_some())?.to_lowercase());
            let result = result.and_then(|said| Ok(Signed { signature: read(said).ok_or(Why::Refused(String::new()))?, ..signed }));
            return self.out.push(Do::Signed(id, result));
        }
        let Some(it) = self.payment(id).filter(|it| it.asked && it.sent.is_none()) else { return };
        match result {
            Ok(said) => match said.str().and_then(read_hash) {
                Some(hash) => {
                    it.sent = Some(Sent { hash, nonce: None, taken: false });
                    self.taken(id);
                    self.follow(now);
                }
                None => self.over(id, Why::Unsure),
            },
            Err(Why::NoAnswer) => self.out.push(Do::Payment(id, State::Unsure)),
            Err(why) => self.over(id, why),
        }
    }

    /// The answer to one of [`Do::Ask`].
    pub fn hear(&mut self, run: u64, ask: usize, answer: Result<Json, Fault>, now: i64) {
        self.runs.hear(run, ask, answer, now);
        self.step(run, now);
    }
    fn start(&mut self, job: Job, now: i64) {
        let number = self.runs.begin(job);
        self.step(number, now);
    }
    fn step(&mut self, number: u64, now: i64) {
        let Some((job, mut told)) = self.runs.take(number) else { return };
        let is_done = self.work(&job, &mut told, now).is_some();
        let asks = self.runs.leave(number, job, told, is_done);
        self.out.extend(asks.into_iter().map(|(ask, what)| Do::Ask(number, ask, what)));
    }
    /// Goes on with a job as far as it can. None while it waits.
    fn work(&mut self, job: &Job, told: &mut Told, now: i64) -> Option<()> {
        match job {
            Job::Sign(id) => {
                let it = self.payments.iter_mut().find(|it| it.id == *id)?;
                match told.run(now, |told| sign(told, *id, &it.from, &it.order))? {
                    Ok((raw, sent)) => {
                        it.sent = Some(sent);
                        self.keep();
                        self.start(Job::Give(*id, raw), now);
                    }
                    Err(why) => self.over(*id, why),
                }
            }
            Job::Give(id, raw) => {
                let it = self.payments.iter().find(|it| it.id == *id)?;
                let hash = &it.sent.as_ref()?.hash;
                match told.run(now, |told| give(told, it.order.money.asset.chain, raw, hash))? {
                    Ok(()) => self.taken(*id),
                    Err(Why::Unsure) => self.out.push(Do::Payment(*id, State::Unsure)),
                    Err(why) => self.over(*id, why),
                }
                self.follow(now);
            }
            Job::Gas(id) => {
                let it = self.payments.iter_mut().find(|it| it.id == *id)?;
                let is_plain = told.run(now, |told| is_plain(told, &it.order.money, it.at))? == Ok(true);
                let (chain, params) = (it.order.money.asset.chain.named(), it.request(is_plain));
                it.asked = true;
                self.keep();
                self.out.push(Do::Payment(*id, State::Asked));
                self.line(now, |connect| connect.request(*id, &chain, SEND, params, now));
            }
            Job::Text(id, hash, signed) => {
                let result = told.run(now, |told| told.sign(*hash, &signed.address))?;
                let result = result.map(|signature| Signed { signature: hexed(&signature), ..signed.clone() });
                self.out.push(Do::Signed(*id, result));
            }
            Job::Holds(number, asset, address) => {
                let held = told.run(now, |told| Ok(told.chain(held(asset, address), quantity)??))?;
                self.out.push(Do::Holds(*number, held));
            }
            Job::Look(claim) => {
                let it = self.looks.get_mut(claim)?;
                let stands = told.run(now, |told| look(told, it))?.unwrap_or(it.stands);
                it.asking = false;
                if it.stands != stands {
                    it.stands = stands;
                    if stands == PaymentStands::Confirmed && it.moved.is_some() {
                        self.paid.push(claim.clone());
                        self.paid.drain(..self.paid.len().saturating_sub(PAID));
                        self.out.push(Do::KeepPaid(Json::from(self.paid.clone()).to_string()));
                    }
                    self.out.push(Do::Card(claim.clone(), stands));
                }
                self.stood(claim);
            }
        }
        Some(())
    }
}

impl Payment {
    /// By what its card is known, or a call to a contract by its hash.
    fn claim(&self) -> Option<String> {
        let hash = self.sent.as_ref()?.hash.clone();
        let Order { money, request, call, .. } = &self.order;
        Some(match call {
            Some(_) => format!("{}::{hash}", money.asset.chain.id),
            None => claim_of(&PaidCard { money: money.clone(), hash, request: request.clone() }),
        })
    }
    fn look(&self, now: i64) -> Option<Look> {
        let sent = self.sent.as_ref()?;
        let Order { money, call, .. } = &self.order;
        let own = sent.nonce.map(|nonce| (self.from.clone(), nonce));
        Some(Look::new(money.asset.chain, &sent.hash, call.is_none().then(|| money.clone()), own, now))
    }
    /// What the connected wallet is asked. A coin of the chain's own goes to the address, and a token is moved by a call
    /// to its contract.
    fn request(&self, is_plain: bool) -> Json {
        let Money { asset, value, to, .. } = &self.order.money;
        let mut all = match asset.token {
            None => json!({"from": self.from.as_str(), "to": to.as_str(), "value": value.hex(), "data": "0x"}),
            Some(token) => json!({"from": self.from.as_str(), "to": token, "value": "0x0", "data": transfer_call(to, *value)}),
        }
        .into_map();
        if is_plain {
            all.set("gas", Amount::from(PLAIN_GAS).hex());
        }
        json!([all])
    }

    fn read(kept: &Json) -> Option<Self> {
        let number = |key| kept.get(key).and_then(Json::int);
        let amount = |key| kept.get_str(key).and_then(Amount::read);
        let chain = number("c")?;
        let asset = kept.get_str("k").map_or_else(|| Asset::on(chain, None), Asset::of).filter(|asset| asset.chain.id == chain)?;
        let call = kept.get_str("x").map(|what| Call { contract: String::new(), data: String::new(), what: what.into() });
        let value = amount("v").filter(|value| call.is_some() || !value.is_zero())?;
        let to = kept.get_str("to").and_then(|to| if call.is_some() { Some(to.into()) } else { read_wallet(to) })?;
        let sent = kept.get_str("h").and_then(read_hash).map(|hash| Sent { hash, nonce: amount("o"), taken: kept.get("w").is_some() });
        let request = kept.get_str("r").filter(|id| is_request_id(id)).map(Into::into);
        let money = Money { asset, value, to, note: kept.get_str("n").unwrap_or_default().into() };
        Some(Self {
            id: number("i")?,
            order: Order { money, chat: kept.get_str("a")?.into(), request, call },
            from: kept.get_str("f").unwrap_or_default().into(),
            at: number("at")?,
            asked: true,
            sent,
        })
    }
    fn write(&self) -> Json {
        let Order { money, chat, request, call } = &self.order;
        let sent = self.sent.as_ref();
        let all: [(&str, Option<Json>); 14] = [
            ("i", Some(self.id.into())),
            ("c", Some(money.asset.chain.id.into())),
            ("k", money.asset.token.map(|_| money.asset.id().into())),
            ("r", request.as_deref().map(Into::into)),
            ("to", Some(money.to.as_str().into())),
            ("v", Some(money.value.digits().into())),
            ("a", Some(chat.as_str().into())),
            ("n", Some(money.note.as_str().into())),
            ("at", Some(self.at.into())),
            ("x", call.as_ref().map(|call| call.what.as_str().into())),
            ("h", sent.map(|sent| sent.hash.as_str().into())),
            ("f", sent.and_then(|sent| sent.nonce).map(|_| self.from.as_str().into())),
            ("o", sent.and_then(|sent| sent.nonce).map(|nonce| nonce.digits().into())),
            ("w", sent.filter(|sent| sent.taken).map(|_| true.into())),
        ];
        Json::Map(Map(all.into_iter().filter_map(|(key, one)| Some((key.into(), one?))).collect()))
    }
}

// What each job asks, in its order.

fn question(chain: &'static Chain, method: &'static str, params: Json) -> Question {
    Question { way: Way::Relay, chain, method, params }
}

fn held(asset: &Asset, address: &str) -> Question {
    match asset.token {
        None => question(asset.chain, "eth_getBalance", json!([address, "latest"])),
        Some(token) => question(asset.chain, "eth_call", json!([json!({"to": token, "data": balance_call(address)}), "latest"])),
    }
}

/// Whether an address is a contract's, which may want more gas than a plain transfer.
fn has_code(told: &mut Told, chain: &'static Chain, address: &str) -> Result<Result<bool, Fault>, Halt> {
    told.chain(question(chain, "eth_getCode", json!([address, "latest"])), |code| Some(!matches!(code.str(), None | Some("" | "0x"))))
}
fn is_plain(told: &mut Told, money: &Money, since: i64) -> Result<bool, Halt> {
    told.until(Some(since.saturating_add(LOOK)));
    Ok(money.asset.token.is_none() && !has_code(told, money.asset.chain, &money.to)??)
}

/// What a payment costs as things are now, where the wallet holds that much.
fn quote(told: &mut Told, id: i64, from: &str, order: &Order) -> Result<Quote, Halt> {
    let Money { asset, value, to, .. } = &order.money;
    let chain = asset.chain;
    let nonce = told.chain(question(chain, "eth_getTransactionCount", json!([from, "pending"])), quantity);
    let base = told.chain(question(chain, "eth_getBlockByNumber", json!(["latest", false])), |block| quantity(block.get("baseFeePerGas")?));
    let tip = told.chain(question(chain, "eth_maxPriorityFeePerGas", json!([])), quantity);
    let own = told.chain(question(chain, "eth_getBalance", json!([from, "latest"])), quantity);
    let (nonce, base, tip, own) = (nonce??, base??, tip??, own??);

    let none = Amount::default();
    let (to, paid, data) = match (&order.call, asset.token) {
        (Some(call), _) => (&*call.contract, none, call.data.clone()),
        (None, Some(token)) => (token, none, transfer_call(to, *value)),
        (None, None) => (&**to, *value, "0x".into()),
    };
    let is_plain = order.call.is_none() && asset.token.is_none() && !has_code(told, chain, to)??;
    let gas = if is_plain {
        PLAIN_GAS.into()
    } else {
        let what = json!([json!({"from": from, "to": to, "value": paid.hex(), "data": data.as_str()})]);
        let guess = told.chain(question(chain, "eth_estimateGas", what), quantity)??;
        // A tenth more, as things can move before it is in a block.
        guess.plus(guess.over(10)).ok_or(Why::Silent)?
    };
    // Twice what is asked for now, so that it still goes through where that goes up.
    let sums = || Some((gas.times(base.plus(tip)?)?, base.plus(base)?.plus(tip)?));
    let (fee, most) = sums().ok_or(Why::Silent)?;
    let tx = Tx { chain: chain.id, nonce, tip, most, gas, to: to.into(), value: paid, data };
    let most_fee = tx.most_fee().ok_or(Why::Silent)?;
    if paid.plus(most_fee).is_none_or(|all| own < all) {
        return Err(if paid.is_zero() { Why::NoFee(most_fee) } else { Why::TooMuch(own) }.into());
    }
    if order.call.is_none() && asset.token.is_some() {
        let held = told.chain(held(asset, from), quantity)??;
        if held < *value {
            return Err(Why::TooMuch(held).into());
        }
    }
    // What is shown is read out of what will be signed, and is what was asked for.
    let bytes = tx.unsigned();
    let is_meant =
        |it: &Shown| it.asset == *asset && it.to == order.money.to && it.value == *value && order.call.as_ref().map_or("", |it| &it.what) == it.what;
    let shown = Shown::read(&bytes).filter(is_meant).ok_or(Why::Silent)?;
    Ok(Quote { id, shown, bytes, tx, fee, held: own })
}

/// Has the person agree to what a payment costs, and the own wallet sign just that.
fn sign(told: &mut Told, id: i64, from: &str, order: &Order) -> Result<(String, Sent), Halt> {
    let quote = quote(told, id, from, order)?;
    let (tx, bytes) = (quote.tx.clone(), quote.bytes.clone());
    if told.ask(|| Ask::Agree(Box::new(quote)), Json::bool)? != Ok(true) {
        return Err(Why::Declined.into());
    }
    let signature = told.sign(keccak(&bytes), from)?;
    let (raw, hash) = tx.signed(&signature);
    Ok((raw, Sent { hash, nonce: Some(tx.nonce), taken: false }))
}

// A node may have seen this transfer before its lookup catches up.
fn may_be_pending(reason: &str) -> bool {
    let reason = reason.to_ascii_lowercase();
    reason.contains("already known") || reason.contains("nonce too low")
}

/// Hands what was signed to the chain. Where that isn't heard to have worked, the chain is asked whether it has it.
fn give(told: &mut Told, chain: &'static Chain, raw: &str, hash: &str) -> Result<(), Halt> {
    let Err(fault) = told.chain(question(chain, "eth_sendRawTransaction", json!([raw])), |said| read_hash(said.str()?))? else { return Ok(()) };
    match (told.chain(question(chain, "eth_getTransactionByHash", json!([hash])), |said| Some(Transaction::read(said).is_some()))?, fault) {
        (Ok(true), _) => Ok(()),
        (Ok(false), Fault::Refused(words)) if !may_be_pending(&words) => Err(Why::Refused(words).into()),
        _ => Err(Why::Unsure.into()),
    }
}

/// What the chain says of a transaction now.
fn look(told: &mut Told, it: &Look) -> Result<PaymentStands, Halt> {
    let by_hash = |method| question(it.chain, method, json!([it.hash.as_str()]));
    let Some(sent) = told.chain(by_hash("eth_getTransactionByHash"), |said| Some(Transaction::read(said)))?? else {
        if let Some((from, nonce)) = &it.own {
            let used = told.chain(question(it.chain, "eth_getTransactionCount", json!([from.as_str(), "latest"])), quantity)??;
            // It may have come in only since it was looked for.
            if used > *nonce && !told.chain(by_hash("eth_getTransactionByHash"), |said| Some(Transaction::read(said).is_some()))?? {
                return Ok(PaymentStands::Replaced);
            }
        }
        return Ok(if told.now().saturating_sub(it.first) >= GIVE_UP { PaymentStands::Missing } else { PaymentStands::Awaited });
    };
    let Some(receipt) = told.chain(by_hash("eth_getTransactionReceipt"), |said| Some(Receipt::read(said)))?? else { return Ok(PaymentStands::There) };
    if !receipt.went_through {
        return Ok(PaymentStands::Failed);
    }
    if let Some(Money { asset, value, to, .. }) = &it.moved {
        let moved = match asset.token {
            Some(token) => receipt.moved(token, to, *value),
            None if sent.value == *value && sent.to.is_some_and(|it| same_address(&it, to)) => true,
            // Coins of a wallet that is itself a contract move in the calls inside. Not every server tells of those.
            None => {
                let trace = json!([it.hash.as_str(), json!({"tracer": "callTracer"})]);
                match told.chain(question(it.chain, "debug_traceTransaction", trace), |said| Some(moved_inside(said, to, *value)))? {
                    Err(Fault::Refused(_)) => false,
                    moved => moved?,
                }
            }
        };
        if !moved {
            return Ok(PaymentStands::Unmatched);
        }
    }
    let newest = told.chain(question(it.chain, "eth_blockNumber", json!([])), count)??;
    Ok(if newest >= receipt.block.saturating_add(DEEP) { PaymentStands::Confirmed } else { PaymentStands::There })
}
