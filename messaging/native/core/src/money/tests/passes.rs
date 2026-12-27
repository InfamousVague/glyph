//! Circles that cost something: what the chain is asked, what is paid and in which order, and the receipts of posts.
use super::super::passes::*;
use super::super::wallet::*;
use super::engine::{Host, maybe};
use super::*;
use crate::circles::engine_tests::paid_circle;
use crate::circles::pay::{Receipt, Terms};
use crate::circles::record_tests::id;
use crate::circles::terms_of;
use crate::json::Json;
use crate::time::{MINUTE, SECOND};
use crate::wire::{In, Take};

/// Someone in a circle that costs something, and what the chain says of them.
struct Member {
    host: Host,
    seed: String,
    /// The circle, as this device keeps it.
    kept: String,
    terms: Terms,
}

const ONE: u128 = 10u128.pow(18);

impl Member {
    fn new() -> Self {
        let (seed, kept) = paid_circle();
        let host = Host::in_a_circle(&kept);
        let terms = terms_of(&host.device.core, &seed).unwrap();
        let mut it = Self { host, seed, kept, terms };
        it.has(5 * ONE, 0, 0);
        it.terms_there(ONE);
        it.until(0);
        it
    }
    fn says(&mut self, call: &str, words: &[u128]) {
        let said = words.iter().map(|it| format!("{it:064x}")).collect::<String>();
        self.host.chain.insert(call[..10].into(), format!("0x{said}").into());
    }
    /// What lies there for posts.
    fn has(&mut self, deposited: u128, collected: u128, epoch: u128) {
        self.says(&self.terms.account_of_call("", OWN), &[deposited, collected, 0, epoch]);
    }
    fn terms_there(&mut self, post_price: u128) {
        self.says(&self.terms.terms_of_call(), &[1, 5 * ONE, 30, post_price]);
    }
    fn until(&mut self, until: i64) {
        self.says(&self.terms.access_until_call(""), &[until as u128]);
    }
    fn look(&mut self) {
        let pay = self.terms.write().to_string();
        self.host.turn(|core| pass_look(core, 0, &pay, &id("member"), Some(OWN), false));
    }
    /// What goes with a post, or nothing where it may not go.
    fn stamp(&mut self, post: &str) -> Option<Receipt> {
        self.host.told.clear();
        let seed = self.seed.clone();
        self.host.turn(|core| pass_stamp(core, 1, &seed, post));
        let from = &mut In::new(self.host.told("pass_receipt")[0]);
        assert_eq!(u32::take(from), Some(1));
        maybe::<String>(from).map(|it| Receipt::read(&Json::read(&it).unwrap()).unwrap())
    }
    fn pays(&mut self, from: &str, post: &str, receipt: &Receipt) -> bool {
        self.host.told.clear();
        let (seed, receipt) = (self.seed.clone(), receipt.write().to_string());
        self.host.turn(|core| pass_check(core, 2, &seed, &id(from), post, Some(&receipt)));
        self.host.told("post_paid") == [[2, 0, 0, 0, 1]]
    }
    fn receipts(&self) -> Vec<(String, String)> {
        let all = passes(&self.host.device.core, true).unwrap().receipts;
        all.into_iter().flat_map(|it| it.receipts).map(|it| (it.id, it.total)).collect()
    }
    fn left(&self) -> String {
        passes(&self.host.device.core, true).unwrap().accounts[0].left.clone()
    }
}

#[test]
fn each_post_is_paid_with_the_next_piece_of_what_was_put_in() {
    let mut it = Member::new();
    assert_eq!(it.stamp("room/1"), None, "not before the chain said what is there");
    let first = it.stamp("room/1").unwrap();
    assert!(first.is_for(&it.terms, &id("member"), "room/1") && (first.total, first.epoch) == (ONE, 0));
    assert_eq!(it.left(), (4 * ONE).to_string());
    // It is kept before it is given, over a restart.
    let spent = Json::read(it.host.device.kept("circles_paid_spent")).unwrap();
    assert_eq!(spent.members()[0].1.str(), Some(&*ONE.to_string()));
    it.host.begin();
    it.look();
    assert_eq!(it.stamp("room/2").unwrap().total, 2 * ONE);

    // What the wallet doesn't sign is not spent.
    it.host.slow = vec!["wallet_sign"];
    let seed = it.seed.clone();
    it.host.turn(|core| pass_stamp(core, 9, &seed, "room/3"));
    assert_eq!(it.left(), (2 * ONE).to_string());
    it.host.wait(MINUTE);
    it.host.device.asked.clear();
    it.host.slow.clear();
    assert_eq!(it.left(), (3 * ONE).to_string());
    assert_eq!([3, 4, 5].map(|n| it.stamp(&format!("room/{n}")).unwrap().total), [3 * ONE, 4 * ONE, 5 * ONE]);
    assert_eq!(it.stamp("room/6"), None, "nothing is left");
}

#[test]
fn nothing_is_signed_at_a_price_that_the_chain_does_not_have() {
    let mut it = Member::new();
    it.terms_there(ONE / 2);
    it.look();
    assert_eq!(it.stamp("room/1"), None);
    assert!(!it.host.log.iter().any(|it| it == "sign") && it.host.device.kept("circles_paid_spent").is_empty());
}

#[test]
fn a_receipt_pays_for_one_post_and_is_collected_once() {
    let mut writer = Member::new();
    writer.look();
    let (one, two) = (writer.stamp("room/1").unwrap(), writer.stamp("room/2").unwrap());
    let mut it = Member { host: Host::in_a_circle(&writer.kept), ..writer };
    it.has(5 * ONE, 0, 0);
    assert!(it.pays("member", "room/2", &two));
    // This version's contract has receipts that name no post: each still pays for one.
    assert!(!it.pays("member", "room/3", &two) && it.pays("member", "room/2", &two) && it.pays("member", "room/1", &one));
    assert!(!it.pays("admin", "room/9", &one), "another's");
    assert_eq!(it.receipts(), [(id("member"), (2 * ONE).to_string())]);
    // This account's own, from another device: they are counted as spent here too.
    assert_eq!(it.left(), (3 * ONE).to_string());
    it.host.wait(2 * SECOND);
    it.host.begin();
    assert_eq!(it.receipts(), [(id("member"), (2 * ONE).to_string())], "to collect after a restart, before anything is heard");
    it.look();
    assert_eq!(it.left(), (3 * ONE).to_string());
    assert!(!it.pays("member", "room/3", &two) && it.pays("member", "room/2", &two));

    let seed = it.seed.clone();
    let collect = |it: &mut Member, number| it.host.turn(|core| pass_collect(core, number, &seed, &id("member"), OWN));
    it.host.slow = vec!["wallet_agree"];
    collect(&mut it, 5);
    let three = {
        let (hash, post) = it.terms.next_receipt(&id("member"), "room/4", 0, 3 * ONE);
        Receipt { total: 3 * ONE, signature: unhex(&text(&signed(&hash))[2..]).unwrap().try_into().unwrap(), post, ..two.clone() }
    };
    assert!(it.pays("member", "room/4", &three));
    it.host.slow.clear();
    it.host.turn(|_| ());
    assert_eq!((it.host.did(5).unwrap().0, it.receipts().len()), (None, 1), "one that came meanwhile is left for later");
    collect(&mut it, 6);
    assert_eq!((it.host.did(6).unwrap().0, it.receipts().len()), (None, 0));
    collect(&mut it, 7);
    assert_eq!(it.host.did(7).unwrap().0, Some(MoneyNo::Changed));
    assert_eq!(it.host.shown.last().map(|it| it.what.as_str()), Some("collect"));
}

#[test]
fn a_chain_that_is_not_heard_pays_for_nothing() {
    let mut it = Member::new();
    it.look();
    let receipt = it.stamp("room/1").unwrap();
    it.host.begin();
    it.host.chain.clear();
    assert!(!it.pays("member", "room/1", &receipt) && it.receipts().is_empty());
    let none: Option<&str> = None;
    let seed = it.seed.clone();
    it.host.told.clear();
    it.host.turn(|core| pass_check(core, 2, &seed, &id("member"), "room/1", none));
    assert_eq!(it.host.told("post_paid"), [[2, 0, 0, 0, 0]]);
}

#[test]
fn a_pass_is_bought_with_two_yeses_and_looked_for_until_the_chain_has_it() {
    let mut it = Member::new();
    it.look();
    let seed = it.seed.clone();
    it.host.turn(|core| pass_buy(core, 1, &seed, 3, Some(&it.terms.write().to_string()), Some(OWN)));
    let shown: Vec<_> = it.host.shown.iter().map(|it| (it.what.as_str(), it.to.clone(), it.amount.clone())).collect();
    let cost = (15 * ONE).to_string();
    assert_eq!(shown, [("allow", it.terms.contract.clone(), cost.clone()), ("pay", it.terms.contract.clone(), cost)]);
    assert_eq!(it.host.did(1).unwrap().0, None);
    it.host.wait(5 * SECOND);
    assert!(it.host.told("pass_confirmed").is_empty());
    it.until(NOW / 1000 + 90 * 86_400);
    it.host.wait(5 * SECOND);
    assert_eq!(it.host.told("pass_confirmed"), [[1, 0, 0, 0, 1]]);
    // Told that it isn't there, once it was looked for ten times.
    it.host.told.clear();
    it.host.turn(|core| pass_deposit(core, 2, &seed, 10, Some(&it.terms.write().to_string()), Some(OWN)));
    assert_eq!(it.host.did(2).unwrap().0, None);
    it.host.wait(MINUTE);
    assert_eq!(it.host.told("pass_confirmed"), [[2, 0, 0, 0, 0]]);

    // Nothing is paid once the wallet is another than the one that let the contract take it.
    let mut it = Member::new();
    it.look();
    let seed = it.seed.clone();
    it.host.slow = vec!["wallet_agree"];
    it.host.turn(|core| pass_buy(core, 1, &seed, 1, Some(&it.terms.write().to_string()), Some(OWN)));
    it.host.turn(|core| wallet_own(core, Some(MAYA)));
    it.host.slow.clear();
    it.host.turn(|_| ());
    assert_eq!((it.host.did(1).unwrap().0, it.host.shown.len()), (Some(MoneyNo::NoWallet), 1));
    // Nor is anything put in where it isn't known what lies there.
    let mut it = Member::new();
    let seed = it.seed.clone();
    it.host.turn(|core| pass_deposit(core, 1, &seed, 10, Some(&it.terms.write().to_string()), Some(OWN)));
    assert_eq!((it.host.did(1).unwrap().0, it.host.shown.len()), (Some(MoneyNo::Silent), 0));
}

#[test]
fn the_chain_is_asked_a_few_things_at_a_time_and_not_again_for_five_minutes() {
    let mut it = Member::new();
    it.host.slow = vec!["chain_ask"];
    let pay = it.terms.write().to_string();
    let ids: Vec<String> = (0..20).map(|n| format!("{n:032x}")).collect();
    it.host.turn(|core| ids.iter().for_each(|id| pass_look(core, 0, &pay, id, None, false)));
    let waiting = it.host.device.asked.len();
    assert!(waiting <= 4, "{waiting}");
    it.host.slow.clear();
    it.host.turn(|_| ());
    let asked = it.host.log.len();
    it.host.turn(|core| ids.iter().for_each(|id| pass_look(core, 0, &pay, id, None, false)));
    it.host.wait(4 * MINUTE);
    assert_eq!((asked, it.host.log.len()), (21, 21));
    it.host.wait(MINUTE);
    it.host.turn(|core| ids.iter().for_each(|id| pass_look(core, 0, &pay, id, None, false)));
    assert_eq!(it.host.log.len(), 42);
    assert_eq!(passes(&it.host.device.core, true).unwrap().until.len(), 20);
}
