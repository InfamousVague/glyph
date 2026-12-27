use super::super::amount::Amount;
use super::super::cards::{Card, Money, Payment};
use super::super::chain::{Asset, MON, STARDUST, STARDUST_TOKEN, TEST_MON, USDC, Way, moved_inside};
use super::super::connect::{self, Connect, SIGN};
use super::super::payments::{Do, Order, PaymentStands, Payments, Quote, Signed, State, claim_of};
use super::super::shown::Shown;
use super::super::stardust::signed::{deposit, whole};
use super::super::told::{Ask, Why};
use super::connect::{Phone, WALLET};
use super::*;
use crate::json;
use crate::time::{DAY, MINUTE};
use std::collections::BTreeMap;

/// Whoever runs the payments: a chain, a person, the own wallet's key, a wallet that is connected, and what is kept.
struct Host {
    it: Payments,
    now: i64,
    phone: Phone,
    /// What the chain says to each question; nothing for one that isn't here.
    chain: BTreeMap<&'static str, Json>,
    refuses: BTreeMap<&'static str, &'static str>,
    agrees: bool,
    key: &'static str,
    kept: Option<String>,
    paid: String,
    /// All that happened, in its order, each in a word.
    log: Vec<String>,
    quotes: Vec<Quote>,
    done: Vec<Do>,
}

impl Host {
    fn new() -> Self {
        let chain = [
            ("eth_getTransactionCount", "0x7"),
            ("eth_maxPriorityFeePerGas", "0x2"),
            ("eth_getBalance", "0xde0b6b3a7640000"),
            ("eth_getCode", "0x"),
            ("eth_estimateGas", "0xc350"),
            ("eth_call", "0x00000000000000000000000000000000000000000000021e19e0c9bab2400000"),
            ("eth_blockNumber", "0x64"),
        ];
        let mut chain: BTreeMap<_, Json> = chain.into_iter().map(|(method, said)| (method, said.into())).collect();
        chain.insert("eth_getBlockByNumber", json!({"baseFeePerGas": "0x64"}));
        chain.insert("eth_getTransactionByHash", Json::Null);
        chain.insert("eth_getTransactionReceipt", Json::Null);
        let mut it = Self {
            it: Payments::new(None, "", setup(), NOW),
            now: NOW,
            phone: Phone::new(),
            chain,
            refuses: BTreeMap::new(),
            agrees: true,
            key: OWN_KEY,
            kept: None,
            paid: String::new(),
            log: Vec::new(),
            quotes: Vec::new(),
            done: Vec::new(),
        };
        it.it.set_own(Some(OWN.into()));
        it.go();
        it
    }
    /// One whose person connected a wallet.
    fn connected() -> Self {
        let mut it = Self::new();
        it.pair();
        it.done.clear();
        it.log.clear();
        it
    }
    fn pair(&mut self) {
        self.line(|it, now| it.start(vec!["eip155:143".into()], now));
        self.phone.scan(&self.it.connect.link().unwrap());
        self.go();
    }
    fn line(&mut self, act: impl FnOnce(&mut Connect, i64)) {
        let now = self.now;
        self.it.line(now, |it| act(it, now));
    }
    fn go(&mut self) {
        loop {
            let all = self.it.take();
            if all.is_empty() {
                return;
            }
            all.into_iter().for_each(|what| self.does(what));
        }
    }
    fn does(&mut self, what: Do) {
        match what {
            Do::Keep(it) => {
                self.log.push("keep".into());
                self.kept = Some(it);
            }
            Do::KeepPaid(it) => self.paid = it,
            Do::Ask(run, number, Ask::Chain(question, _)) => {
                assert_eq!(question.way, Way::Relay, "nobody else learns whose wallet it is");
                self.log.push(question.method.into());
                let answer = match self.refuses.get(question.method) {
                    Some(words) => Err(Fault::Refused((*words).into())),
                    None => self.chain.get(question.method).cloned().ok_or(Fault::Silent),
                };
                self.it.hear(run, number, answer, self.now);
            }
            Do::Ask(run, number, Ask::Agree(quote)) => {
                self.log.push("agree".into());
                self.quotes.push(*quote);
                self.it.hear(run, number, Ok(self.agrees.into()), self.now);
            }
            Do::Ask(run, number, Ask::Sign(hash)) => {
                self.log.push("sign".into());
                self.it.hear(run, number, Ok(signed_by(self.key, &hash)), self.now);
            }
            Do::Line(what) => {
                if let connect::Do::Say(frame) = &what {
                    self.log.extend(Json::read(frame).unwrap().get_str("method").map(Into::into));
                }
                for back in self.phone.hear(&what) {
                    self.line(|it, now| back.tell(it, now));
                }
            }
            what => self.done.push(what),
        }
    }
    fn wait(&mut self, until: i64) {
        while let Some(at) = self.it.next().filter(|at| *at <= until) {
            self.now = at;
            self.it.tick(at);
            self.go();
            assert!(self.it.next().is_none_or(|next| next > at), "it wakes again and again");
        }
        self.now = until;
    }
    /// The app is closed and opened again.
    fn restart(&mut self) {
        self.it = Payments::new(self.kept.as_deref(), &self.paid, setup(), self.now);
        self.it.set_own(Some(OWN.into()));
        self.go();
    }
    fn send(&mut self, asset: &'static Asset, value: u64) -> i64 {
        let id = self.it.send(order(asset, value), self.now).unwrap();
        self.go();
        id
    }
    fn done(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.done)
    }
    fn waits(&self) -> usize {
        Json::read(self.kept.as_deref().unwrap()).unwrap().get("pending").map_or(0, |it| list(it).len())
    }
    /// The chain has the transaction, some blocks deep.
    fn takes(&mut self, to: &str, value: u64, deep: i64) {
        self.chain.insert("eth_getTransactionByHash", json!({"from": OWN, "to": to, "value": Amount::from(value).hex()}));
        self.chain.insert("eth_getTransactionReceipt", json!({"status": "0x1", "blockNumber": format!("0x{:x}", 100 - deep), "logs": json!([])}));
    }
}

fn order(asset: &'static Asset, value: u64) -> Order {
    let money = Money { asset, value: value.into(), to: MAYA.into(), note: " For  lunch ".into() };
    Order { money, chat: "@maya".into(), request: None, call: None }
}
fn card(order: &Order, hash: &str) -> Payment {
    let money = Money { note: "For lunch".into(), ..order.money.clone() };
    Payment { money, hash: hash.into(), request: order.request.clone() }
}
fn over(id: i64, why: Why) -> Do {
    Do::Payment(id, State::Over(why))
}
/// The hash of what the person agreed to, once it is signed.
fn hash_of(quote: &Quote) -> String {
    let signature = super::super::tx::read_signature(text(&signed(&super::super::tx::keccak(&quote.bytes)))).unwrap();
    quote.tx.signed(&signature).1
}

#[test]
fn the_person_sees_what_it_costs_before_anything_is_signed() {
    let mut host = Host::new();
    host.agrees = false;
    let id = host.send(&TEST_MON, 1000);
    assert_eq!(host.done(), [over(id, Why::Declined)]);
    assert!(host.log.contains(&"agree".into()) && !host.log.iter().any(|it| it == "sign" || it == "eth_sendRawTransaction"));
    let Quote { tx, fee, held, shown, bytes, .. } = host.quotes.pop().unwrap();
    // Twice what gas costs now, and what is given on top.
    assert_eq!((tx.gas, tx.most, tx.nonce), (21_000.into(), 202.into(), 7.into()));
    assert_eq!((fee, tx.most_fee(), held.digits()), ((21_000 * 102).into(), Some((21_000 * 202).into()), "1000000000000000000".into()));
    assert_eq!((tx.to.as_str(), tx.value, &bytes), (MAYA, 1000.into(), &tx.unsigned()));
    assert_eq!(shown, Shown { asset: &TEST_MON, to: MAYA.into(), value: 1000.into(), what: "" });
    assert_eq!(host.waits(), 0);
}

#[test]
fn a_payment_is_kept_before_it_leaves_the_device() {
    let mut host = Host::new();
    host.chain.insert("eth_sendRawTransaction", HASH.into());
    let id = host.send(&TEST_MON, 1000);
    let at = |what: &str| host.log.iter().position(|it| it == what).unwrap();
    assert!(at("agree") < at("sign"));
    assert_eq!(host.log[at("sign") + 1..at("eth_sendRawTransaction")], ["keep"]);
    // It goes by the hash made here, whatever the server answers.
    let hash = hash_of(&host.quotes[0]);
    let card = card(&order(&TEST_MON, 1000), &hash);
    let written = Do::Write { id, hash: hash.clone(), chat: "@maya".into(), card: Card::Payment(card.clone()).write() };
    assert_eq!(host.done(), [Do::Payment(id, State::Sent(hash)), written, Do::Card(claim_of(&card), PaymentStands::Awaited)]);

    // It is followed over a restart until it is deep enough, and its card isn't written again.
    host.restart();
    assert_eq!((host.done().len(), host.waits()), (1, 1));
    host.takes(MAYA, 1000, 2);
    host.wait(NOW + 10_000);
    assert_eq!(host.done(), [Do::Card(claim_of(&card), PaymentStands::There)]);
    host.takes(MAYA, 1000, 3);
    host.wait(NOW + 20_000);
    assert_eq!(host.done(), [Do::Card(claim_of(&card), PaymentStands::Confirmed), Do::Payment(id, State::Stands(PaymentStands::Confirmed))]);
    assert_eq!((host.waits(), host.it.next()), (0, None));
    // And a card that was found true stays so without asking.
    host.restart();
    host.it.check(&card, host.now + DAY);
    assert_eq!((host.it.stands(&claim_of(&card)), host.it.take()), (PaymentStands::Confirmed, vec![]));
}

#[test]
fn a_payment_that_nobody_answered_for_is_not_sent_again_but_looked_for() {
    let mut host = Host::new();
    host.chain.remove("eth_sendRawTransaction");
    let id = host.send(&TEST_MON, 1000);
    assert_eq!(
        host.done(),
        [Do::Payment(id, State::Unsure), Do::Card(claim_of(&card(&order(&TEST_MON, 1000), &hash_of(&host.quotes[0]))), PaymentStands::Awaited)]
    );
    host.restart();
    host.done();
    host.takes(MAYA, 1000, 1);
    host.wait(NOW + MINUTE);
    let hash = hash_of(&host.quotes[0]);
    let done = host.done();
    assert!(done.contains(&Do::Payment(id, State::Sent(hash))) && done.iter().any(|it| matches!(it, Do::Write { .. })));
    assert_eq!(host.log.iter().filter(|it| *it == "eth_sendRawTransaction").count(), 1);
}

#[test]
fn a_payment_that_the_chain_refused_is_over() {
    let mut host = Host::new();
    host.refuses.insert("eth_sendRawTransaction", "insufficient balance");
    let id = host.send(&TEST_MON, 1000);
    assert_eq!((host.done(), host.waits()), (vec![over(id, Why::Refused("insufficient balance".into()))], 0));
    // One that it refused as it has it already went.
    host.refuses.insert("eth_sendRawTransaction", "already known");
    host.takes(MAYA, 1000, 0);
    let id = host.send(&TEST_MON, 1000);
    assert!(matches!(&host.done()[0], Do::Payment(one, State::Sent(_)) if *one == id));
}

#[test]
fn a_recent_transfer_waits_for_its_receipt() {
    for message in ["already known", "Nonce too low", "transaction already known: pending"] {
        let mut host = Host::new();
        host.refuses.insert("eth_sendRawTransaction", message);
        let id = host.send(&TEST_MON, 1000);
        assert_eq!(host.done().first(), Some(&Do::Payment(id, State::Unsure)));
        assert_eq!(host.waits(), 1);
        host.restart();
        host.done();
        host.takes(MAYA, 1000, 1);
        host.wait(NOW + MINUTE);
        let hash = hash_of(&host.quotes[0]);
        assert!(host.done().contains(&Do::Payment(id, State::Sent(hash))));
        assert_eq!(host.log.iter().filter(|it| *it == "eth_sendRawTransaction").count(), 1);
    }
}

#[test]
fn a_refusal_counts_only_where_the_chain_can_say_that_it_has_none() {
    let mut host = Host::new();
    host.refuses.insert("eth_sendRawTransaction", "already known");
    host.chain.remove("eth_getTransactionByHash");
    let id = host.send(&TEST_MON, 1000);
    assert_eq!((host.done(), host.waits()), (vec![Do::Payment(id, State::Unsure)], 1));
}

#[test]
fn a_payment_whose_place_another_took_is_replaced() {
    let mut host = Host::new();
    host.chain.insert("eth_sendRawTransaction", HASH.into());
    let id = host.send(&TEST_MON, 1000);
    host.done();
    host.wait(NOW + MINUTE);
    assert_eq!(host.done(), []);
    host.chain.insert("eth_getTransactionCount", "0x8".into());
    host.wait(NOW + 2 * MINUTE);
    assert_eq!(host.done().pop(), Some(Do::Payment(id, State::Stands(PaymentStands::Replaced))));
    assert_eq!((host.waits(), host.it.next()), (0, None));
}

#[test]
fn a_payment_that_came_in_between_two_questions_is_not_replaced() {
    let mut host = Host::new();
    host.chain.insert("eth_sendRawTransaction", HASH.into());
    let id = host.send(&TEST_MON, 1000);
    host.done();
    host.now = NOW + MINUTE;
    host.it.tick(host.now);
    let mut answer = |method: &str, said: Json| {
        let [Do::Ask(run, ask, Ask::Chain(question, _))] = &host.it.take()[..] else { panic!() };
        assert_eq!(question.method, method);
        host.it.hear(*run, *ask, Ok(said), NOW + MINUTE);
    };
    answer("eth_getTransactionByHash", Json::Null);
    answer("eth_getTransactionCount", "0x8".into());
    answer("eth_getTransactionByHash", json!({"from": OWN, "to": MAYA, "value": "0x3e8"}));
    host.go();
    assert_eq!((host.done(), host.waits()), (vec![], 1));
    host.takes(MAYA, 1000, 3);
    host.wait(NOW + 2 * MINUTE);
    assert_eq!(host.done().pop(), Some(Do::Payment(id, State::Stands(PaymentStands::Confirmed))));
}

#[test]
fn a_payment_that_never_shows_up_is_missing_and_followed_for_a_day() {
    let mut host = Host::new();
    host.chain.insert("eth_sendRawTransaction", HASH.into());
    host.send(&TEST_MON, 1000);
    host.wait(NOW + 9 * MINUTE);
    host.done();
    host.wait(NOW + 11 * MINUTE);
    assert!(matches!(host.done()[..], [Do::Card(_, PaymentStands::Missing)]));
    host.log.clear();
    host.wait(NOW + DAY);
    // Seldom by then.
    assert!((280..300).contains(&host.log.iter().filter(|it| *it == "eth_getTransactionByHash").count()));
    assert_eq!((host.waits(), host.it.next()), (0, None));
}

#[test]
fn a_payment_that_failed_in_its_block_moved_nothing() {
    let mut host = Host::new();
    host.chain.insert("eth_sendRawTransaction", HASH.into());
    let id = host.send(&TEST_MON, 1000);
    host.done();
    host.takes(MAYA, 1000, 5);
    host.chain.insert("eth_getTransactionReceipt", json!({"status": "0x0", "blockNumber": "0x5", "logs": json!([])}));
    host.wait(NOW + MINUTE);
    assert_eq!(host.done().pop(), Some(Do::Payment(id, State::Stands(PaymentStands::Failed))));
}

#[test]
fn only_the_own_wallets_key_signs_for_it() {
    let mut host = Host::new();
    host.key = "4646464646464646464646464646464646464646464646464646464646464646";
    let id = host.send(&TEST_MON, 1000);
    assert_eq!(host.done(), [over(id, Why::NoWallet)]);
    assert!(!host.log.contains(&"eth_sendRawTransaction".into()));
}

#[test]
fn what_cannot_be_sent_is_said_at_once() {
    let mut host = Host::new();
    let to = |asset, to: &str| Order { money: Money { to: to.into(), ..order(asset, 5).money }, ..order(asset, 5) };
    for (order, why) in [
        (order(&MON, 5), Why::NotItsCoin),
        (order(&TEST_MON, 0), Why::NoAmount),
        (to(&TEST_MON, "maya"), Why::NotAnAddress),
        (to(&TEST_MON, &OWN.to_lowercase()), Why::OwnAddress),
        (to(&STARDUST, STARDUST_TOKEN), Why::TheContract),
    ] {
        assert_eq!(host.it.send(order, NOW), Err(why));
    }
    // One at a time: the next would take the same number.
    host.it.send(order(&TEST_MON, 5), NOW).unwrap();
    assert_eq!(host.it.send(order(&TEST_MON, 5), NOW), Err(Why::Busy));
    let mut host = Host::new();
    host.it.set_own(None);
    assert_eq!((host.it.send(order(&TEST_MON, 5), NOW), host.it.sign_text("a", NOW)), (Err(Why::NoWallet), Err(Why::NoWallet)));
    assert_eq!(host.log, ["keep"]);
}

#[test]
fn a_wallet_that_holds_too_little_is_not_asked_to_sign() {
    let mut host = Host::new();
    let id = host.send(&TEST_MON, 1_000_000_000_000_000_000);
    assert_eq!(host.done(), [over(id, Why::TooMuch(1_000_000_000_000_000_000.into()))]);
    host.chain.insert("eth_getBalance", "0x5".into());
    let id = host.send(&STARDUST, 5);
    assert_eq!(host.done(), [over(id, Why::NoFee((55_000 * 202).into()))]);
    host.chain.insert("eth_getBalance", "0xffffffffff".into());
    host.chain.insert("eth_call", "0x4".into());
    let id = host.send(&STARDUST, 5);
    assert_eq!(host.done(), [over(id, Why::TooMuch(4.into()))]);
    // What costs more than there are numbers for is no quote.
    host.chain.insert("eth_getBlockByNumber", json!({"baseFeePerGas": format!("0x{}", "f".repeat(64))}));
    let id = host.send(&TEST_MON, 5);
    assert_eq!(host.done(), [over(id, Why::Silent)]);
    assert!(!host.log.contains(&"agree".into()));
}

#[test]
fn a_contract_is_called_as_was_shown_from_the_own_wallet_alone() {
    let mut host = Host::connected();
    host.chain.insert("eth_sendRawTransaction", HASH.into());
    let data = deposit([7; 32], 5).unwrap();
    let id = host.it.send(Order::call(STARDUST_TOKEN, data.clone()).unwrap(), NOW).unwrap();
    host.go();
    let quote = &host.quotes[0];
    assert_eq!((quote.tx.to.as_str(), quote.tx.data.as_str(), quote.tx.value, quote.tx.chain), (STARDUST_TOKEN, &*data, 0.into(), 10143));
    assert_eq!(quote.shown, Shown { asset: &STARDUST, to: STARDUST_TOKEN.into(), value: whole(5).unwrap(), what: "deposit" });
    // No card is written of it. It is kept, and in once it went through, whatever moved.
    assert_eq!(host.done()[0], Do::Payment(id, State::Sent(hash_of(&host.quotes[0]))));
    host.takes(STARDUST_TOKEN, 0, 9);
    host.restart();
    assert_eq!(host.done().pop(), Some(Do::Payment(id, State::Stands(PaymentStands::Confirmed))));
}

#[test]
fn what_is_not_what_was_asked_for_is_never_shown() {
    let mut host = Host::new();
    let mut other = Order::call(STARDUST_TOKEN, deposit([7; 32], 5).unwrap()).unwrap();
    other.money.value = whole(4).unwrap();
    let id = host.it.send(other, NOW).unwrap();
    host.go();
    assert_eq!((host.done(), host.quotes.len()), (vec![over(id, Why::Silent)], 0));
    assert!(!host.log.contains(&"sign".into()));
}

#[test]
fn a_wallet_connected_just_now_is_the_one_that_pays() {
    let mut host = Host::new();
    assert_eq!(host.it.place().unwrap().1, OWN);
    host.it.prefer_own(true);
    host.pair();
    assert!(!host.it.uses_own());
    assert_eq!((host.it.place().unwrap().0.id, host.it.place().unwrap().1), (143, WALLET.to_owned()));
    assert_eq!(host.it.assets(), [&MON, &USDC]);
    host.it.prefer_own(true);
    host.go();
    host.restart();
    assert!(host.it.uses_own());
    // What the wallet says of its session is no reason to turn to it again.
    let more = host.phone.tell("wc_sessionExtend", json!({}));
    host.line(|it, now| it.wake(now));
    host.go();
    host.line(|it, now| more.tell(it, now));
    host.go();
    assert!(host.it.uses_own());
    host.line(|it, now| it.disconnect(now));
    host.go();
    assert!(host.it.uses_own());
}

#[test]
fn a_connected_wallet_is_asked_once_it_is_kept_what_for() {
    let mut host = Host::connected();
    host.phone.says = Some(("result", HASH.to_uppercase().replace("0X", "0x").into()));
    let id = host.send(&MON, 5);
    assert_eq!(host.log[..3], ["eth_getCode", "keep", "irn_publish"]);
    let card = Card::Payment(card(&order(&MON, 5), HASH)).write();
    let done = host.done();
    assert_eq!(
        done[..3],
        [Do::Payment(id, State::Asked), Do::Payment(id, State::Sent(HASH.into())), Do::Write { id, hash: HASH.into(), chat: "@maya".into(), card }]
    );
    // It says what it will: only the chain's word ends it.
    assert_eq!(host.waits(), 1);
    host.takes(OWN, 5, 9);
    host.chain.insert("debug_traceTransaction", json!({"type": "CALL", "to": OWN, "value": "0x5"}));
    host.wait(NOW + MINUTE);
    assert_eq!(host.done().pop(), Some(Do::Payment(id, State::Stands(PaymentStands::Unmatched))));
}

#[test]
fn coins_that_move_inside_a_call_count_where_the_call_went_well() {
    let one = |to: &str, value: &str| json!({"type": "CALL", "to": to, "value": value});
    let within = |inside: Json, key: &str| {
        let mut all = json!({"type": "CALL", "to": OWN, "value": "0x0", "calls": json!([one(OWN, "0x5"), inside])}).into_map();
        all.set(key, "out of gas");
        Json::Map(all)
    };
    let moved = |trace: Json| moved_inside(&trace, MAYA, 5.into());
    assert!(moved(one(MAYA, "0x5")) && moved(within(one(&MAYA.to_lowercase(), "0x5"), "output")));
    assert!(!moved(within(one(MAYA, "0x5"), "error")));
    assert!(!moved(one(MAYA, "0x6")) && !moved(one(OWN, "0x5")) && !moved(json!({"type": "DELEGATECALL", "to": MAYA, "value": "0x5"})));
    assert!(!moved_inside(&one(MAYA, "0x0"), MAYA, 0.into()));
}

#[test]
fn a_connected_wallet_finds_the_gas_where_the_chain_does_not_say() {
    let asked = |host: &Host| {
        let words = Json::read(text(at(host.phone.letters.last().unwrap(), "words"))).unwrap();
        list(at(at(at(&words, "params"), "request"), "params"))[0].clone()
    };
    let mut host = Host::connected();
    host.send(&MON, 5);
    assert_eq!(asked(&host).get_str("gas"), Some("0x5208"));
    host.chain.insert("eth_getCode", "0x6080".into());
    host.send(&MON, 5);
    assert_eq!((asked(&host).get("gas"), asked(&host).get_str("value")), (None, Some("0x5")));
    // Its answer is waited for for five seconds, and no longer.
    host.it.send(order(&MON, 5), NOW).unwrap();
    assert!(matches!(host.it.take()[..], [Do::Ask(_, _, Ask::Chain(..))]));
    host.wait(NOW + 5_000);
    assert_eq!((asked(&host).get("gas"), host.waits()), (None, 3));
}

#[test]
fn what_a_connected_wallet_says_no_to_is_over() {
    for (code, why) in [(4001, Why::Declined), (5101, Why::Reconnect), (-32000, Why::Refused("no gas".into()))] {
        let mut host = Host::connected();
        host.phone.says = Some(("error", json!({"code": code, "message": "no\u{202e} gas"})));
        let id = host.send(&USDC, 5);
        assert_eq!((host.done(), host.waits()), (vec![Do::Payment(id, State::Asked), over(id, why)], 0));
    }
    // A yes that names no transaction is no yes to rely on.
    let mut host = Host::connected();
    host.phone.says = Some(("result", "sent!".into()));
    let id = host.send(&USDC, 5);
    assert_eq!(host.done().pop(), Some(over(id, Why::Unsure)));
}

#[test]
fn a_late_yes_still_writes_its_card() {
    let mut host = Host::connected();
    let id = host.send(&USDC, 5);
    host.wait(NOW + 6 * MINUTE);
    assert_eq!(host.done(), [Do::Payment(id, State::Asked), Do::Payment(id, State::Unsure)]);
    // Also in another run of the app, which asks the relay by itself for what was said.
    let yes = host.phone.answer(id.into(), "result", HASH.into());
    let super::connect::Back::Heard(yes) = yes else { panic!() };
    let frame = Json::read(&yes.replace("9999999999999999901", "1")).unwrap();
    host.phone.held.push(at(at(&frame, "params"), "data").clone());
    host.restart();
    let card = Card::Payment(card(&order(&USDC, 5), HASH)).write();
    assert_eq!(host.done()[..2], [Do::Payment(id, State::Sent(HASH.into())), Do::Write { id, hash: HASH.into(), chat: "@maya".into(), card }]);
    // Asked for longer ago than fifteen minutes, it isn't waited for.
    let mut host = Host::connected();
    host.send(&USDC, 5);
    host.now += 15 * MINUTE;
    host.restart();
    assert_eq!(host.waits(), 0);
}

#[test]
fn a_wallet_that_leaves_ends_what_it_was_asked() {
    let mut host = Host::connected();
    let first = host.send(&USDC, 5);
    host.wait(NOW + 6 * MINUTE);
    let second = host.send(&USDC, 6);
    host.done();
    host.line(|it, now| it.disconnect(now));
    host.go();
    assert_eq!(host.done(), [over(second, Why::Ended), over(first, Why::Unsure)]);
    assert_eq!(host.waits(), 0);
}

#[test]
fn a_text_is_signed_by_the_wallet_in_use() {
    let mut host = Host::new();
    let id = host.it.sign_text("hello", NOW).unwrap();
    host.go();
    let signature = text(&list(&all("texts")[1])[1]).to_owned();
    assert_eq!(host.done(), [Do::Signed(id, Ok(Signed { chain: 10143, address: OWN.into(), signature }))]);

    let mut host = Host::connected();
    host.phone.says = Some(("result", format!("0x{}", "AB".repeat(65)).into()));
    let id = host.it.sign_text("hello", NOW).unwrap();
    host.go();
    assert_eq!(host.done(), [Do::Signed(id, Ok(Signed { chain: 143, address: WALLET.into(), signature: format!("0x{}", "ab".repeat(65)) }))]);
    host.phone.says = Some(("result", "0xab".into()));
    let id = host.it.sign_text("hello", NOW).unwrap();
    host.go();
    assert_eq!(host.done(), [Do::Signed(id, Err(Why::Refused(String::new())))]);

    // One connected before it was asked to sign must be connected again.
    let mut host = Host::new();
    host.phone.methods = vec!["eth_sendTransaction"];
    host.pair();
    assert_eq!(host.it.sign_text("hello", NOW), Err(Why::Reconnect));
}

#[test]
fn what_a_wallet_holds_is_asked_where_it_is() {
    let mut host = Host::new();
    host.it.ask_held(1, &TEST_MON, NOW);
    host.it.ask_held(2, &MON, NOW);
    host.go();
    let done = host.done();
    assert!(done.contains(&Do::Holds(1, Ok(1_000_000_000_000_000_000.into()))) && done.contains(&Do::Holds(2, Err(Why::NoAccount))));
}

#[test]
fn another_server_is_asked_where_one_says_nothing() {
    let mut it = Payments::new(None, "", setup(), NOW);
    it.check(&card(&order(&MON, 5), HASH), NOW);
    let mut servers = Vec::new();
    for _ in 0..3 {
        let asks = it
            .take()
            .into_iter()
            .filter_map(|it| if let Do::Ask(run, number, Ask::Chain(_, server)) = it { Some((run, number, server)) } else { None });
        for (run, number, server) in asks {
            servers.push(server);
            it.hear(run, number, Err(Fault::Silent), NOW);
        }
    }
    assert_eq!(servers, MON.chain.servers);
    // It isn't known then, and asked again in a while, and not before.
    assert_eq!(it.stands(&claim_of(&card(&order(&MON, 5), HASH))), PaymentStands::Unknown);
    it.check(&card(&order(&MON, 5), HASH), NOW + 3_999);
    assert_eq!(it.take(), []);
    it.check(&card(&order(&MON, 5), HASH), NOW + 4_000);
    assert_eq!(it.take().len(), 1);
}

#[test]
fn what_one_server_said_is_more_than_that_another_was_silent() {
    let card = card(&order(&MON, 5), HASH);
    let stands = |refused: Option<&str>| {
        let mut it = Payments::new(None, "", setup(), NOW);
        it.check(&card, NOW);
        let mut tracers = 0;
        while let Some(Do::Ask(run, number, Ask::Chain(question, _))) = it.take().pop() {
            let answer = match question.method {
                "eth_getTransactionByHash" => Ok(json!({"from": OWN, "to": OWN, "value": "0x5"})),
                "eth_getTransactionReceipt" => Ok(json!({"status": "0x1", "blockNumber": "0x1"})),
                _ => {
                    tracers += 1;
                    Err(refused.filter(|_| tracers == 1).map_or(Fault::Silent, |words| Fault::Refused(words.into())))
                }
            };
            it.hear(run, number, answer, NOW);
        }
        assert_eq!(tracers, 3);
        it.stands(&claim_of(&card))
    };
    // A chain that tells of no calls inside leaves the card unproved. One that wasn't reached leaves it as it was.
    assert_eq!((stands(Some("no such method")), stands(None)), (PaymentStands::Unmatched, PaymentStands::Unknown));
}

#[test]
fn only_so_many_cards_are_looked_up_at_a_time() {
    let mut it = Payments::new(None, "", setup(), NOW);
    let cards: Vec<_> = (1..=501).map(|value| card(&order(&TEST_MON, value), HASH)).collect();
    for (at, card) in (NOW..).zip(&cards) {
        it.check(card, at);
        let Some(Do::Ask(run, number, _)) = it.take().pop() else { panic!() };
        it.hear(run, number, Ok(Json::Null), at);
        it.take();
    }
    let stands = [0, 1, 500].map(|at: usize| it.stands(&claim_of(&cards[at])));
    assert_eq!(stands, [PaymentStands::Unknown, PaymentStands::Awaited, PaymentStands::Awaited]);
}

/// The shape of what is said: what is random or of its time stands as one mark.
fn shape(from: &Json) -> Json {
    match from {
        Json::Int(it) if *it > 1_000_000_000 => 0.into(),
        Json::Text(it) if it.len() == 64 && unhex(it).is_some() => "key".into(),
        Json::Text(it) if it.starts_with("sub-") => "sub".into(),
        Json::List(all) => all.iter().map(shape).collect::<Vec<_>>().into(),
        Json::Map(all) => {
            let one = |(name, one): &(String, Json)| (name.clone(), if name == "message" { "".into() } else { shape(one) });
            Json::Map(json::Map(all.0.iter().map(one).collect()))
        }
        _ => from.clone(),
    }
}

/// A whole connection as the app's Dart had it: every letter to the wallet, every kind of word to the relay, and what was
/// kept of it, each in the same letters but for its keys and times.
#[test]
fn a_connection_goes_as_it_did() {
    let was = at(&FILE, "connection");
    let mut host = Host::new();
    host.it = Payments::new(None, "", Setup { app: Some(("origin".into(), "test".into())), ..setup() }, NOW);
    host.go();
    host.line(|it, now| it.start(vec!["eip155:143".into()], now));
    let link = host.it.connect.link().unwrap();
    let marks =
        |text: &str| text.split(['@', '=', '&', ':', '?']).map(|it| shape(&it.parse::<i64>().map_or(it.into(), Json::Int))).collect::<Vec<_>>();
    assert_eq!(marks(&link), marks(text(at(was, "uri"))));
    host.phone.scan(&link);
    host.go();
    let dialled = host.phone.dialled[0].split_once("auth=").map(|(start, rest)| format!("{start}auth=&{}", rest.split_once('&').unwrap().1));
    assert_eq!(dialled.as_deref(), at(was, "dialled").str());
    assert_eq!(host.it.connect.wallet_link(None).as_deref(), at(was, "link").str());

    host.phone.says = Some(("result", HASH.into()));
    let plain = |asset, value| Order { money: Money { note: String::new(), ..order(asset, value).money }, ..order(asset, value) };
    for order in [plain(&MON, 5), plain(&USDC, 5_000_000)] {
        host.it.send(order, host.now).unwrap();
        host.go();
        // Each is found in its block before the next.
        let transfer = |value: u64| {
            let topics = json!([
                "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef",
                format!("0x{:0>64}", "1"),
                format!("0x{:0>64}", &MAYA[2..])
            ]);
            json!([json!({"address": USDC.token.unwrap(), "data": Amount::from(value).hex(), "topics": topics})])
        };
        host.takes(MAYA, 5, 9);
        host.chain.insert("eth_getTransactionReceipt", json!({"status": "0x1", "blockNumber": "0x1", "logs": transfer(5_000_000)}));
        host.wait(host.now + MINUTE);
        assert_eq!(host.waits(), 0);
    }
    host.phone.says = Some(("result", format!("0x{}", "ab".repeat(65)).into()));
    host.it.sign_text("hello", host.now).unwrap();
    host.go();
    let event = json!({"event": json!({"name": "x", "data": 1}), "chainId": "eip155:143"});
    let update = json!({"namespaces": host.phone.shares()});
    for (method, params) in [("wc_sessionPing", json!({})), ("wc_sessionEvent", event), ("wc_sessionUpdate", update), ("wc_sessionExtend", json!({}))]
    {
        let word = host.phone.tell(method, params);
        host.line(|it, now| word.tell(it, now));
        host.go();
    }
    let kept = |host: &Host| shape(&Json::read(host.kept.as_deref().unwrap()).unwrap());
    assert_eq!(kept(&host), shape(at(was, "kept")));
    host.phone.says = None;
    let money = Money { value: 1_234_567.into(), note: "Two  words".into(), ..order(&USDC, 1).money };
    host.it.send(Order { money, request: Some("ab".repeat(8)), ..order(&USDC, 1) }, host.now).unwrap();
    host.go();
    assert_eq!(kept(&host), shape(at(was, "asked")));
    host.line(|it, now| it.disconnect(now));
    host.go();

    let words = |it: &Json| {
        shape(
            &json!({"tag": at(it, "tag").clone(), "ttl": at(it, "ttl").clone(), "prompt": at(it, "prompt").clone(), "words": shape(&Json::read(text(at(it, "words"))).unwrap())}),
        )
    };
    let said: Vec<_> = host.phone.letters.iter().map(words).collect();
    assert_eq!(said, list(at(was, "letters")).iter().map(words).collect::<Vec<_>>());
    let frames: Vec<_> = host.phone.frames.iter().map(shape).collect();
    for frame in list(at(was, "frames")) {
        let frame = shape(&Json::read(text(frame)).unwrap());
        // One topic is asked for as several are.
        assert!(frame.get_str("method") == Some("irn_subscribe") || frames.contains(&frame), "{frame}");
    }
}

/// What the app's Dart kept while a wallet was asked is gone on with, and what a later version put beside it stays.
#[test]
fn what_was_kept_before_is_read_and_nothing_of_it_lost() {
    let mut kept = at(at(&FILE, "connection"), "asked").clone().into_map();
    kept.set("later", json!({"b": 1, "a": 2}));
    let it = Json::Map(kept);
    let one = &list(at(&it, "pending"))[0];
    let mut host = Host::new();
    host.now = number(at(one, "at")) + 1000;
    host.kept = Some(it.to_string());
    host.restart();
    assert!(host.it.connect.session().unwrap().allows(SIGN));
    host.it.prefer_own(true);
    host.it.prefer_own(false);
    host.go();
    assert_eq!(Json::read(host.kept.as_deref().unwrap()).unwrap().sorted(), it.sorted());
    // What can't be read is as nothing kept, and the seed is made new.
    host.kept = Some("{\"seed\":5,\"session\":[],\"pending\":[{},5,{\"i\":1}]}".into());
    host.restart();
    assert_eq!((host.waits(), host.it.connect.session()), (0, None));
}
