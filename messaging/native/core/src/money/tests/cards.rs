use super::super::amount::{Amount, coins, coins_about, parse_coins};
use super::super::book::Book;
use super::super::cards::{Address, Card, Money, Payment, Request, tidy_note};
use super::super::chain::{Asset, MON, STARDUST, USDC, Way, quantity, read_payee, read_reply};
use super::super::payments::{claim_of, read_amount, read_target};
use super::super::told::Why;
use super::*;
use crate::text::units;

const ID: &str = "0123456789abcdef";

fn money(asset: &'static Asset, value: u64) -> Money {
    Money { asset, value: value.into(), to: MAYA.into(), note: String::new() }
}
fn paid(asset: &'static Asset, value: u64) -> Payment {
    Payment { money: money(asset, value), hash: HASH.into(), request: Some(ID.into()) }
}

#[test]
fn no_sum_runs_over() {
    let most = Amount::from_hex(&format!("0x{}", "f".repeat(64))).unwrap();
    assert_eq!(most.digits(), "115792089237316195423570985008687907853269984665640564039457584007913129639935");
    assert_eq!((most.plus(1.into()), most.times(2.into()), most.int()), (None, None, None));
    assert_eq!(Amount::read(&most.digits()), Some(most));
    // One more than that, and far more.
    assert_eq!(Amount::read("115792089237316195423570985008687907853269984665640564039457584007913129639936"), None);
    assert_eq!(Amount::read(&"9".repeat(5000)), None);
    assert_eq!(coins(most, 18).len(), 79);
}

#[test]
fn a_number_of_a_chains_is_plain_hex_or_none() {
    for odd in ["0x", "ff", "0x-1", "0x+1", "0x 1", "0x1 ", "0X1", "0xg", "0x٣"] {
        assert_eq!(quantity(&odd.into()), None, "{odd}");
    }
}

#[test]
fn what_is_cut_off_an_amount_never_makes_it_more() {
    let it = parse_coins("1.99999", 18).unwrap();
    assert_eq!((coins_about(it, 18, 4), coins_about(it, 18, 0), coins(it, 18)), ("1.9999".into(), "1".into(), "1.99999".into()));
    assert_eq!(coins_about(parse_coins("0.00001", 18).unwrap(), 18, 4), "0");
}

#[test]
fn a_form_takes_what_can_be_sent() {
    let held = Some(5_000_000.into());
    assert_eq!(read_amount(&USDC, " 2,5 ", held), Ok(2_500_000.into()));
    for (typed, why) in [
        ("", Why::NoAmount),
        ("0.0", Why::NoAmount),
        ("5.000001", Why::TooMuch(5_000_000.into())),
        ("1.0000001", Why::NotAnAmount),
        ("1e3", Why::NotAnAmount),
    ] {
        assert_eq!(read_amount(&USDC, typed, held), Err(why), "{typed}");
    }
    // What is held may not be known, and then the wallet has the word.
    assert_eq!(read_amount(&USDC, "900", None), Ok(900_000_000.into()));

    assert_eq!(read_target(&USDC, &format!(" {} ", MAYA.to_lowercase()), OWN).as_deref(), Ok(MAYA));
    let token = USDC.token.unwrap();
    let nowhere = "0x0000000000000000000000000000000000000000";
    for (typed, why) in [("maya", Why::NotAnAddress), (nowhere, Why::NotAnAddress), (OWN, Why::OwnAddress), (token, Why::TheContract)] {
        assert_eq!(read_target(&USDC, typed, OWN), Err(why), "{typed}");
    }
    assert_eq!(read_payee(&MAYA.replace('A', "a")), None);
}

#[test]
fn a_card_whose_lines_differ_is_words() {
    let good = Card::Payment(paid(&MON, 1_500_000_000_000_000_000)).write();
    assert!(good.starts_with("I sent you 1.5 MON on Monad.\nWallet payment: {"));
    assert!(Card::read(&good).is_some());
    for (one, other) in [
        ("1.5", "2.5"),
        ("MON", "USDC"),
        ("Monad.", "Monad testnet."),
        ("on Monad.", "on Monad"),
        ("\"c\":143", "\"c\":10143"),
        ("\"v\"", "\"x\":1,\"v\""),
        ("\"v\":\"1", "\"v\":\"01"),
    ] {
        assert_eq!(Card::read(&good.replacen(one, other, 1)), None, "{other}");
    }
    // Neither the coin nor the chain is one that only the card knows.
    for other in ["0x754705Bc", "0x754704bC"] {
        assert_eq!(Card::read(&Card::Payment(paid(&USDC, 5)).write().replace("0x754704Bc", other)), None);
    }
    // What was written with more zeros than it needs says the same.
    assert!(Card::read(&good.replacen("1.5", "1.50", 1)).is_some());
}

#[test]
fn a_request_is_paid_by_what_it_asked_for_and_no_other() {
    let request = Request { money: money(&USDC, 5), id: ID.into() };
    let good = paid(&USDC, 5);
    assert!(request.is_paid_by(&good));
    let mut other = [good.clone(), good.clone(), good.clone(), paid(&USDC, 6), paid(&STARDUST, 5)];
    other[0].request = None;
    other[1].request = Some("0".repeat(16));
    other[2].money.to = OWN.into();
    assert!(!other.iter().any(|one| request.is_paid_by(one)));
    // What it says beside that is not part of it.
    let told = Payment { money: Money { note: "Thanks".into(), to: MAYA.to_lowercase(), ..good.money.clone() }, ..good.clone() };
    assert!(request.is_paid_by(&told));
    assert_eq!(claim_of(&told), claim_of(&good));
}

#[test]
fn a_note_is_one_line_of_eighty_letters() {
    assert_eq!(tidy_note(" a \n\t b\u{a0}c "), "a b c");
    assert_eq!(units::length(&tidy_note(&"é ".repeat(100))), 79);
    let mut long = paid(&MON, 1);
    long.money.note = "x".repeat(100);
    let Some(Card::Payment(read)) = Card::read(&Card::Payment(long).write()) else { panic!() };
    assert_eq!(read.money.note, "x".repeat(80));
}

#[test]
fn the_newest_address_of_a_friend_counts() {
    let card = |address: &str| Address { address: address.into(), chains: vec![143] };
    let mut book = Book::default();
    assert!(book.learn("maya", card(MAYA), 5));
    assert!(!book.learn("maya", card(OWN), 4) && !book.learn("maya", card(MAYA), 5) && !book.learn("", card(MAYA), 9));
    assert_eq!(book.of("maya"), Some((&card(MAYA), 5)));
    assert!(book.learn("maya", card(OWN), 6));
    assert!(book.share(MAYA) && !book.share(&MAYA.to_lowercase()));

    let again = Book::kept(&book.friends_to_keep(), &book.mine_to_keep());
    assert_eq!(again.of("maya"), Some((&card(OWN), 6)));
    assert!(again.is_mine(MAYA) && !again.is_mine(OWN));
    assert_eq!(Book::kept("{\"a\":{\"a\":\"0x12\",\"c\":[143],\"at\":1},\"b\":5}", "nothing").friends_to_keep(), "{}");
    for friend in 0..600 {
        book.learn(&friend.to_string(), card(MAYA), 7);
    }
    assert!(book.of("maya").is_none() && book.of("99").is_none() && book.of("100").is_some());
}

#[test]
fn a_relay_that_did_not_ask_is_not_the_chain() {
    let body = b"{\"result\":\"0x1\"}";
    assert_eq!(read_reply(Way::Relay, 200, Some("chain"), body), Ok("0x1".into()));
    for passed in [None, Some("relay")] {
        assert_eq!(read_reply(Way::Relay, 200, passed, body), Err(Fault::Silent));
    }
    let long = |most: usize| format!("{{\"result\":\"{}\"}}", "x".repeat(most - 13));
    for (way, most) in [(Way::Relay, 256 * 1024), (Way::Straight, 512 * 1024)] {
        let read = |most| read_reply(way, 200, Some("chain"), long(most).as_bytes());
        assert!(read(most).is_ok() && read(most + 1) == Err(Fault::Silent));
    }
}
