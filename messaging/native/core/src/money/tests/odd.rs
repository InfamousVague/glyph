//! What someone wrote to do harm: nothing of it may stop the app, make it wait without end or have it sign.
use super::super::amount::{Amount, coins, parse_coins};
use super::super::book::Book;
use super::super::cards::{Card, Money, preview, tidy_note};
use super::super::chain::{MON, Receipt, TEST_MON, Transaction, USDC, moved_inside, quantity, read_reply};
use super::super::connect::{self, open, seal};
use super::super::names::{self, Names, read_holder};
use super::super::payments::{Do, Order, Payments, State};
use super::super::stardust::relay::{Asked, Info, OnChain, Standing};
use super::super::stardust::signed::{Typed, Voucher};
use super::super::stardust::{self, Stardust, What};
use super::super::told::Ask;
use super::super::tx::{keccak, text_hash};
use super::connect::{Back, Phone};
use super::*;
use crate::json;
use crate::time::MINUTE;

/// Made from the number before, the same each time.
struct Dice(u64);

impl Dice {
    fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
        (self.0 >> 33) as usize % most
    }
    fn one<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
    /// The text cut short, or with letters of it lost or others in their place.
    fn spoil(&mut self, text: &str) -> String {
        let mut all: Vec<_> = text.chars().collect();
        for _ in 0..=self.below(3) {
            let at = self.below(all.len().max(1));
            match self.below(5) {
                0 => all.truncate(at.max(all.len() / 2)),
                1 if !all.is_empty() => drop(all.remove(at)),
                2 if !all.is_empty() => all[at] = *self.one(&['"', '}', '-', '9', 'f', '\u{1f375}', '\n', '“']),
                3 => all.insert(at, *self.one(&['0', '9', ',', '[', 'x', '\u{202e}', '.'])),
                _ => {}
            }
        }
        all.into_iter().collect()
    }
    /// Any value, or one of the right kind that is far too great.
    fn value(&mut self) -> Json {
        match self.below(12) {
            0 => Json::Null,
            1 => i64::MAX.into(),
            2 => i64::MIN.into(),
            3 => json!([Json::Null, 5, "x"]),
            4 => json!({"message": "no", "code": 4001}),
            5 => format!("0x{}", "f".repeat(64)).into(),
            6 => "0x".into(),
            7 => format!("0x{}", "f".repeat(self.below(400))).into(),
            8 => true.into(),
            9 => HASH.into(),
            10 => "0x1".into(),
            _ => 1e300.into(),
        }
    }
    /// A map with some of its values otherwise, however deep.
    fn change(&mut self, from: &Json) -> Json {
        if self.below(9) == 0 {
            return self.value();
        }
        match from {
            Json::List(all) => all.iter().map(|one| self.change(one)).collect::<Vec<_>>().into(),
            Json::Map(all) => Json::Map(json::Map(all.0.iter().map(|(key, one)| (key.clone(), self.change(one))).collect())),
            _ => from.clone(),
        }
    }
    fn answer(&mut self, good: Json) -> Result<Json, Fault> {
        match self.below(24) {
            0 => Err(Fault::Silent),
            1 => Err(Fault::Refused("no".into())),
            2 => Ok(self.value()),
            3 => Ok(self.change(&good)),
            _ => Ok(good),
        }
    }
}

#[test]
fn any_text_is_a_card_or_words() {
    let mut dice = Dice(1);
    let good: Vec<_> = all("cards").iter().flat_map(|it| ["payment", "ask", "address"].map(|key| it.get_text(key).unwrap())).collect();
    for _ in 0..6_000 {
        let text = dice.one(&good).clone();
        let text = dice.spoil(&text);
        assert!(text.starts_with(preview(&text)));
        // What is read is what would be written, but for the zeros and gaps that say nothing.
        if let Some(card) = Card::read(&text) {
            assert_eq!(Card::read(&card.write()), Some(card));
        }
        tidy_note(&text);
        Book::kept(&text, &text);
        read_reply(super::super::chain::Way::Straight, 200, None, text.as_bytes()).unwrap_err();
    }
}

#[test]
fn an_amount_is_read_back_as_it_was_written() {
    let mut dice = Dice(2);
    for _ in 0..4_000 {
        let digits: String = (0..=dice.below(48)).map(|_| char::from(b'0' + dice.below(10) as u8)).collect();
        let places = dice.below(19);
        let it = Amount::read(&digits).unwrap();
        assert_eq!(it.digits(), Some(digits.trim_start_matches('0')).filter(|it| !it.is_empty()).unwrap_or("0"));
        assert_eq!((Amount::from_hex(&it.hex()), Amount::from_word(&it.word())), (Some(it), it));
        let written = coins(it, places);
        assert_eq!(parse_coins(&written, places), Some(it).filter(|_| written.split('.').next().unwrap().len() <= 30), "{written}");
        parse_coins(&dice.spoil(&written), places);
    }
}

#[test]
fn whatever_the_servers_say_is_read_or_not() {
    let mut dice = Dice(3);
    let checks: Vec<_> = all("checks").iter().map(|it| at(it, "answers")).collect();
    for _ in 0..4_000 {
        let from = *dice.one(&checks);
        let it = dice.change(from);
        Transaction::read(at(&it, "eth_getTransactionByHash"));
        Receipt::read(at(&it, "eth_getTransactionReceipt"));
        moved_inside(at(&it, "debug_traceTransaction"), MAYA, 5.into());
        quantity(at(&it, "eth_blockNumber"));
        for case in ["typed_data", "infos", "on_chain", "holders"] {
            let said = at(dice.one(all(case)), "said");
            let said = if said.is_null() { &list(dice.one(all("infos")))[0] } else { said };
            let it = dice.change(said);
            if let Some(it) = Typed::read(&it) {
                it.hash_to_sign();
            }
            Asked::read(&json!({"ask": "a".repeat(32), "n": 5, "typed": it.clone()}));
            Info::read(&json!({"v2": it.clone()}));
            OnChain::read(&it).map(|it| OnChain::read(&it.write()).unwrap());
            Standing::read(&json!({"vouchers": json!([it])}));
        }
        let voucher = dice.one(list(at(at(&FILE, "vouchers"), "all")));
        let voucher = dice.change(at(voucher, "said"));
        if let Some(it) = Voucher::read(&voucher) {
            it.wrong(OWN, OWN, NOW);
            it.claim();
        }
        let holder = list(dice.one(all("holders")))[0].text().unwrap();
        read_holder(&dice.spoil(&holder));
    }
    // One with calls in calls without end, and one with too many of them.
    let deep = (0..10_000).fold(json!({}), |inside, _| json!({"type": "CALL", "calls": json!([inside])}));
    assert!(!moved_inside(&deep, MAYA, 5.into()));
    std::mem::forget(deep);
}

#[test]
fn any_letter_is_opened_or_not() {
    let mut dice = Dice(4);
    let key = [5; 32];
    for _ in 0..2_000 {
        let letter = seal(&key, "hello");
        let spoiled = dice.spoil(&letter);
        assert!(open(&spoiled, Some(&key), Some(&key)).is_none_or(|it| it == "hello"));
        open(&crate::text::base64::encode(&[&[dice.below(3) as u8][..], &vec![7; dice.below(80)]].concat()), Some(&key), Some(&key));
    }
}

/// Everything at once, in any order: payments of both wallets, a wallet and a relay that say what they like, a line that
/// drops, and an app that is closed on the way.
#[test]
fn whatever_happens_the_payments_go_on() {
    let (mut agreed, mut went) = (Vec::new(), 0);
    for seed in 0..60 {
        let mut dice = Dice(1_000 + seed);
        let (mut now, mut kept, mut paid) = (NOW, None::<String>, String::new());
        let mut it = Payments::new(None, "", setup(), now);
        it.set_own(Some(OWN.into()));
        let mut phone = Phone::new();
        phone.says = Some(("result", HASH.into()));
        for _ in 0..300 {
            match dice.below(14) {
                0 => {
                    let to = dice.one(&[MAYA, MAYA, MAYA, OWN, "x"]).to_string();
                    let asset = [&MON, &USDC, &TEST_MON][dice.below(3)];
                    let money = Money { asset, value: (dice.below(9) as u64).into(), to, note: String::new() };
                    let _ = it.send(Order { money, chat: "@maya".into(), request: None, call: None }, now);
                }
                1 => it.line(now, |line| line.start(vec!["eip155:143".into()], now)),
                2 => {
                    if let Some(link) = it.connect.link() {
                        phone.scan(&link);
                    }
                }
                3 if dice.below(5) == 0 => it.line(now, |line| line.disconnect(now)),
                4 => it.line(now, |line| line.closed(None, now)),
                5 => {
                    let _ = it.sign_text("hello", now);
                }
                6 if phone.key.is_some() => {
                    let method = *dice.one(&["wc_sessionUpdate", "wc_sessionEvent", "wc_sessionDelete", "wc_sessionSettle", "x"]);
                    let params =
                        dice.change(&json!({"namespaces": phone.shares(), "event": json!({"name": "accountsChanged", "data": json!([OWN])})}));
                    let word = phone.tell(method, params);
                    it.line(now, |line| word.tell(line, now));
                }
                7 if dice.below(4) == 0 => {
                    let left = kept.as_deref().map(|it| if dice.below(3) == 0 { dice.spoil(it) } else { it.into() });
                    it = Payments::new(left.as_deref(), &paid, setup(), now);
                    it.set_own(Some(OWN.into()));
                }
                8 => phone.is_up = dice.below(3) > 0,
                9 => phone.is_dead = dice.below(4) == 0,
                10 => {
                    let frame = json!({"id": dice.value(), "result": dice.value(), "method": dice.value(), "params": dice.value()});
                    it.line(now, |line| line.heard(&frame.to_string(), now));
                }
                _ => {
                    now = it.next().unwrap_or(now).max(now) + dice.below(3) as i64 * MINUTE;
                    it.tick(now);
                }
            }
            for _ in 0..200 {
                let all = it.take();
                if all.is_empty() {
                    break;
                }
                for what in all {
                    match what {
                        Do::Keep(it) => kept = Some(it),
                        Do::KeepPaid(it) => paid = it,
                        Do::Ask(run, ask, Ask::Chain(question, _)) => {
                            let good = match question.method {
                                "eth_getBlockByNumber" => json!({"baseFeePerGas": "0x5"}),
                                "eth_getBalance" => "0xffffffffffffffff".into(),
                                "eth_getCode" => "0x".into(),
                                "eth_getTransactionByHash" => json!({"from": OWN, "to": MAYA, "value": "0x1"}),
                                "eth_getTransactionReceipt" => json!({"status": "0x1", "blockNumber": "0x1", "logs": json!([])}),
                                _ => "0x5".into(),
                            };
                            it.hear(run, ask, dice.answer(good), now);
                        }
                        Do::Ask(run, ask, Ask::Agree(quote)) => {
                            agreed.push(keccak(&quote.bytes));
                            it.hear(run, ask, dice.answer(true.into()), now);
                        }
                        Do::Ask(run, ask, Ask::Sign(hash)) => {
                            assert!(agreed.contains(&hash) || hash == text_hash("hello"), "nobody was shown this");
                            it.hear(run, ask, dice.answer(signed(&hash)), now);
                        }
                        Do::Payment(_, State::Sent(_)) => went += 1,
                        Do::Line(what) => {
                            for back in phone.hear(&what) {
                                let back = match back {
                                    Back::Heard(text) if dice.below(12) == 0 => Back::Heard(dice.spoil(&text)),
                                    back => back,
                                };
                                it.line(now, |line| back.tell(line, now));
                            }
                            assert!(!matches!(what, connect::Do::Say(words) if Json::read(&words).is_none()));
                        }
                        _ => {}
                    }
                }
            }
            assert_eq!(it.take(), [], "it never comes to rest");
        }
    }
    assert!(agreed.len() > 100 && went > 50, "{} {went}", agreed.len());
}

#[test]
fn whatever_the_relay_and_the_chain_say_ends() {
    for seed in 0..300 {
        let mut dice = Dice(5_000 + seed);
        let mut now = NOW;
        let mut it = Stardust::default();
        it.set_account("me", Some(OWN.into()), now);
        let mut names = Names::default();
        for _ in 0..6 {
            let case = *dice.one(&all("spends").iter().filter(|it| !list(at(it, "answers")).is_empty()).collect::<Vec<_>>());
            it.set_on_chain(OnChain::read(&dice.change(at(case, "said"))), now);
            let _ = it.spend(What::Piece("frame:galaxy".into()), 25, now);
            let _ = it.withdraw(5, now);
            it.deposit(5, now);
            it.hear_spent(&dice.change(&json!({"ask": "1".repeat(32), "state": "done"})), now);
            let proof = dice.one(all("proofs"));
            names.prove(text(at(proof, "name")), now);
            names.compare(text(at(proof, "name")), "x", &[2; 33], dice.value(), now);
            for _ in 0..400 {
                let (relay, chain) = (it.take(), names.take());
                if relay.is_empty() && chain.is_empty() {
                    now = it.next().into_iter().chain(names.next()).min().unwrap_or(now);
                    it.tick(now);
                    names.tick(now);
                }
                for what in relay {
                    match what {
                        stardust::Do::Ask(run, ask, Ask::Relay(_)) => {
                            let good = list(dice.one(list(at(case, "answers"))))[1].clone();
                            it.hear(run, ask, dice.answer(good), now);
                        }
                        stardust::Do::Ask(run, ask, Ask::Sign(hash)) => it.hear(run, ask, dice.answer(signed(&hash)), now),
                        _ => {}
                    }
                }
                for what in chain {
                    let names::Do::Ask(run, ask, Ask::Chain(question, _)) = what else { continue };
                    let good = match question.method {
                        "eth_call" => at(proof, "holder").clone(),
                        "eth_getTransactionReceipt" => at(proof, "receipt").clone(),
                        _ => {
                            json!({"number": "0x3e8", "timestamp": format!("0x{:x}", 1_764_000_000 + dice.below(9)), "transactions": json!([at(proof, "claim").clone()])})
                        }
                    };
                    names.hear(run, ask, dice.answer(good), now);
                }
            }
        }
        while let Some(at) = it.next().into_iter().chain(names.next()).min() {
            it.tick(at);
            names.tick(at);
            // Nobody answers any more: each ends by itself or is waited for with nothing due.
            it.take();
            names.take();
        }
    }
}
