use super::super::amount::Amount;
use super::super::chain::{MONAD, STARDUST_TOKEN};
use super::super::payments::{Do as Pays, Payments};
use super::super::stardust::relay::{FirstMessage, Hold, OnChain, Standing, read_price};
use super::super::stardust::signed::{BRIDGE, Voucher, whole};
use super::super::stardust::tips::Paid;
use super::super::stardust::{Do, Linked, Request, Spent, Stardust, What};
use super::super::told::{Ask, Why};
use super::super::tx::{hexed, keccak};
use super::*;
use crate::json;
use crate::time::MINUTE;
use std::collections::HashMap;

const HOLD: &str = "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359";

fn id(one: char) -> String {
    one.to_string().repeat(32)
}

/// The relay that an account's Stardust is at, and the wallet's key.
struct Relay {
    it: Stardust,
    now: i64,
    /// What it answers under each path; with none left but one, that one again. Nothing for a path that isn't here.
    says: HashMap<&'static str, Vec<Result<Json, &'static str>>>,
    asked: Vec<Request>,
    signs: usize,
    done: Vec<Do>,
}

impl Relay {
    fn new() -> Self {
        let hold = json!({"wallet": HOLD, "feeBps": 500, "refundDays": 7, "tip": json!([1, 1000]), "dm": json!([5, 1000])});
        let info = json!({"on": true, "signer": MAYA, "v2": json!({"chain": 10143, "token": STARDUST_TOKEN, "hold": hold})});
        let done = json!({"ok": true, "state": "done", "tx": HASH});
        let says = [("", info), ("/sign", json!({"ok": true})), ("/spent", done), ("/wallet", json!({"ok": true, "ready": 9, "moved": 4}))];
        let says = says.into_iter().map(|(path, said)| (path, vec![Ok(said)])).collect();
        Self { it: Stardust::default(), now: NOW, says, asked: Vec::new(), signs: 0, done: Vec::new() }
    }
    /// One where the own wallet is the account's.
    fn linked() -> Self {
        let mut it = Self::new();
        it.it.set_account("me", Some(OWN.into()), NOW);
        it.it.set_on_chain(on_chain(Some(OWN)), NOW);
        it.go();
        it
    }
    fn go(&mut self) {
        loop {
            let all = self.it.take();
            if all.is_empty() {
                return;
            }
            for what in all {
                match what {
                    Do::Ask(run, ask, Ask::Sign(hash)) => {
                        self.signs += 1;
                        self.it.hear(run, ask, Ok(signed(&hash)), self.now);
                    }
                    Do::Ask(run, ask, Ask::Relay(request)) => {
                        let path = request.path.split('?').next().unwrap().to_owned();
                        let said = self.says.get_mut(&*path).map(|all| if all.len() > 1 { all.remove(0) } else { all[0].clone() });
                        self.asked.push(request);
                        let answer = said.map_or(Err(Fault::Silent), |said| said.map_err(|word| Fault::Refused(word.into())));
                        self.it.hear(run, ask, answer, self.now);
                    }
                    what => self.done.push(what),
                }
            }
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
    fn spend(&mut self, what: What) -> Result<Spent, Why> {
        self.it.spend(what, 25, self.now)?;
        self.go();
        self.wait(self.now + 2_000);
        let how = self.done.iter().rev().find_map(|it| if let Do::Spent(_, how) = it { Some(how.clone()) } else { None });
        self.done.clear();
        how.unwrap()
    }
    fn paths(&self) -> Vec<&str> {
        self.asked.iter().map(|it| it.path.split('?').next().unwrap()).collect()
    }
}

fn on_chain(wallet: Option<&str>) -> Option<OnChain> {
    OnChain::read(&json!({"chain": 10143, "token": STARDUST_TOKEN, "wallet": wallet, "balance": 100}))
}

/// What the relay asks to be signed for 25 that go to `to`, or on what `name` says.
fn asks(name: &str, to: Option<&str>) -> Json {
    let mut message = json!({"from": OWN, "amount": whole(25).unwrap().digits(), "nonce": "1", "deadline": NOW / 1000 + 600}).into_map();
    match to {
        Some(to) => message.set("to", to),
        None => message.set("what", hexed(&keccak(name.as_bytes()))),
    }
    let domain = json!({"name": "Stardust", "version": "2", "chainId": 10143, "verifyingContract": STARDUST_TOKEN});
    let typed = json!({"domain": domain, "primaryType": if to.is_some() { "Transfer" } else { "Spend" }, "message": message});
    json!({"ok": true, "ask": id('1'), "n": 25, "typed": typed})
}
/// The same with one line of it otherwise.
fn with(from: &Json, path: &[&str], one: impl Into<Json>) -> Json {
    let mut all = from.clone().into_map();
    let inside = if path.len() > 1 { with(at(from, path[0]), &path[1..], one) } else { one.into() };
    all.set(path[0], inside);
    Json::Map(all)
}

fn piece() -> What {
    What::Piece("frame:galaxy".into())
}
fn gift(wallet: Option<&str>) -> What {
    What::Gift { to: "maya".into(), wallet: wallet.map(Into::into), id: id('d') }
}
fn tip() -> What {
    What::Tip { to: "maya".into(), of: "f".repeat(64), id: id('e') }
}

#[test]
fn what_was_chosen_is_signed_and_nothing_else() {
    let good = asks("shop:frame:galaxy", None);
    let mut relay = Relay::linked();
    relay.says.insert("/spend", vec![Ok(good.clone())]);
    assert_eq!(relay.spend(piece()), Ok(Spent::Done(Some(HASH.into()))));
    assert_eq!((relay.signs, relay.paths()), (1, vec!["", "/spend", "/sign", "/spent"]));
    // Another amount, thing, holder, token, chain or time: not one of them is signed.
    let domain = |key, one: Json| with(&good, &["typed", "domain", key], one);
    let message = |key, one: Json| with(&good, &["typed", "message", key], one);
    for bad in [
        with(&good, &["n"], 26),
        with(&good, &["n"], "25"),
        with(&good, &["ask"], "1"),
        domain("name", "Stardust Bridge".into()),
        domain("version", "1".into()),
        domain("chainId", MONAD.id.into()),
        domain("verifyingContract", MAYA.into()),
        message("from", MAYA.into()),
        message("amount", whole(26).unwrap().digits().into()),
        message("amount", "25".into()),
        message("what", HASH.into()),
        message("deadline", (NOW / 1000 - 1).into()),
        asks("", Some(MAYA)),
    ] {
        let mut relay = Relay::linked();
        relay.says.insert("/spend", vec![Ok(bad.clone())]);
        let how = relay.spend(piece());
        if bad == asks("", Some(MAYA)) {
            assert_eq!(how, Err(Why::Stardust("bad_ask".into())), "a purchase that goes to a person");
        }
        assert!(how.is_err() && relay.signs == 0, "{bad}");
    }
}

#[test]
fn a_gift_goes_to_the_wallet_that_the_friend_said_is_theirs() {
    let how = |wallet: Option<&str>, to: &str| {
        let mut relay = Relay::linked();
        relay.says.insert("/spend", vec![Ok(asks("", Some(to)))]);
        (relay.spend(gift(wallet)), relay.signs)
    };
    assert_eq!(how(Some(MAYA), &MAYA.to_lowercase()), (Ok(Spent::Done(Some(HASH.into()))), 1));
    assert_eq!(how(Some(MAYA), HOLD), (Err(Why::Stardust("friend_wallet".into())), 0));
    assert_eq!(how(None, MAYA).1, 1);
}

#[test]
fn a_tip_goes_into_the_relays_hold_and_nowhere_else() {
    let mut relay = Relay::linked();
    relay.says.insert("/spend", vec![Ok(asks("", Some(HOLD)))]);
    assert_eq!((relay.spend(tip()), relay.signs), (Ok(Spent::Done(Some(HASH.into()))), 1));
    relay.says.insert("/spend", vec![Ok(asks("", Some(MAYA)))]);
    assert_eq!((relay.spend(tip()), relay.signs), (Err(Why::Stardust("bad_ask".into())), 1));
    // Not where its name would be signed for as something bought.
    relay.says.insert("/spend", vec![Ok(asks(&format!("tip:{}", id('e')), None))]);
    assert_eq!((relay.spend(tip()), relay.signs), (Err(Why::Stardust("bad_ask".into())), 1));
    let off = with(&relay.says[""][0].clone().unwrap(), &["v2", "hold", "off"], true);
    relay.says.insert("", vec![Ok(off)]);
    assert_eq!(relay.spend(What::FirstMessage { to: "maya".into(), id: id('a') }), Err(Why::Stardust("off".into())));
}

#[test]
fn a_spend_is_asked_again_once_under_the_same_name() {
    let mut relay = Relay::linked();
    relay.says.insert("/spend", vec![Ok(asks(&format!("vpn:{}", id('c')), None))]);
    relay.says.insert("/sign", vec![Err("stale"), Ok(json!({"ok": true}))]);
    let data = || What::Data { gigabytes: 2, id: id('c') };
    assert_eq!(relay.spend(data()), Ok(Spent::Done(Some(HASH.into()))));
    let bodies: Vec<_> = relay.asked.iter().filter(|it| it.path == "/spend").map(|it| it.body.clone().unwrap()).collect();
    assert_eq!(bodies, [&*format!("{{\"kind\":\"vpn\",\"gb\":2,\"id\":\"{}\"}}", id('c')); 2]);
    // Each is signed for its own time.
    assert!(relay.asked.windows(2).all(|two| two[0].time < two[1].time));
    relay.says.insert("/sign", vec![Err("stale")]);
    assert_eq!(relay.spend(data()), Err(Why::Stardust("stale".into())));
}

#[test]
fn a_spend_is_followed_until_it_is_final() {
    let state = |state: &str| Ok(json!({"ok": true, "state": state}));
    let mut relay = Relay::linked();
    relay.says.insert("/spend", vec![Ok(asks("shop:frame:galaxy", None))]);
    relay.says.insert("/spent", vec![state("sent")]);
    // The relay says it by itself, for this one and not another.
    relay.it.spend(piece(), 25, NOW).unwrap();
    relay.go();
    relay.it.hear_spent(&json!({"ask": id('2'), "state": "done"}), NOW);
    relay.it.hear_spent(&json!({"ask": id('1'), "state": "sent"}), NOW);
    relay.go();
    assert_eq!(relay.done, []);
    relay.it.hear_spent(&json!({"ask": id('1'), "state": "done", "tx": HASH}), NOW);
    relay.go();
    assert_eq!(relay.done[..], [Do::Changed, Do::Spent(1, Ok(Spent::Done(Some(HASH.into()))))]);

    let mut relay = Relay::linked();
    relay.says.insert("/spend", vec![Ok(asks("shop:frame:galaxy", None))]);
    relay.says.insert("/spent", vec![state("sent"), state("failed")]);
    relay.it.spend(piece(), 25, NOW).unwrap();
    relay.go();
    relay.wait(NOW + 4_000);
    assert_eq!(relay.done[..], [Do::Changed, Do::Spent(1, Err(Why::Stardust("failed".into())))]);
    // After a minute it is left to show up by itself, and that isn't the same as failed.
    let mut relay = Relay::linked();
    relay.says.insert("/spend", vec![Ok(asks("shop:frame:galaxy", None))]);
    relay.says.remove("/spent");
    relay.it.spend(piece(), 25, NOW).unwrap();
    relay.go();
    relay.wait(NOW + 59_999);
    assert_eq!(relay.done, []);
    relay.wait(NOW + 60_000);
    assert_eq!((&relay.done[..], relay.it.next()), (&[Do::Spent(1, Ok(Spent::Sent(None)))][..], None));
}

#[test]
fn a_wallet_is_linked_by_itself_only_where_none_is() {
    let mut relay = Relay::new();
    relay.it.set_account("me", Some(OWN.into()), NOW);
    relay.it.set_on_chain(on_chain(None), NOW);
    relay.go();
    assert_eq!(relay.done[..], [Do::Changed, Do::Linked(1, Ok(Linked { ready: 9, moved: 4 }))]);
    let body = Json::read(relay.asked[1].body.as_deref().unwrap()).unwrap();
    assert_eq!((relay.paths(), body.get_str("address"), body.get("at")), (vec!["", "/wallet"], Some(OWN), Some(&Json::Int(NOW))));
    // Not again for ten minutes, though the relay still says that there is none.
    relay.it.set_on_chain(on_chain(None), NOW + 10 * MINUTE - 1);
    relay.go();
    assert_eq!(relay.asked.len(), 2);
    relay.it.set_on_chain(on_chain(None), NOW + 10 * MINUTE);
    relay.go();
    assert_eq!(relay.asked.len(), 4);

    // Another wallet stays until the person has it otherwise, and nothing is spent from here until then.
    let mut relay = Relay::new();
    relay.it.set_account("me", Some(OWN.into()), NOW);
    relay.it.set_on_chain(on_chain(Some(MAYA)), NOW);
    relay.go();
    assert_eq!((relay.asked.len(), relay.it.is_linked_here()), (0, false));
    assert_eq!(relay.it.spend(piece(), 25, NOW), Err(Why::Stardust("other_wallet".into())));
    relay.it.link(NOW).unwrap();
    relay.go();
    assert_eq!(relay.paths(), ["/wallet"]);
    // One that the relay doesn't take by itself is no news to anyone.
    let mut relay = Relay::new();
    relay.says.insert("/wallet", vec![Err("bad_wallet")]);
    relay.it.set_account("me", Some(OWN.into()), NOW);
    relay.it.set_on_chain(on_chain(None), NOW);
    relay.go();
    assert_eq!(relay.done, []);
    relay.it.link(NOW).unwrap();
    relay.go();
    assert_eq!(relay.done, [Do::Linked(2, Err(Why::Stardust("bad_wallet".into())))]);
    // With no wallet of its own there is nothing to link or to spend from.
    let mut it = Stardust::default();
    let none = || Err(Why::Stardust("no_own_wallet".into()));
    assert_eq!((it.link(NOW), it.spend(piece(), 25, NOW), it.withdraw(5, NOW)), (none(), none(), none()));
}

/// A voucher that the bridge's signer made for the own wallet.
fn voucher(count: i64, by: &str) -> Json {
    let blank = json!({
        "to": OWN, "amount": whole(count).unwrap().digits(), "id": HASH, "deadline": NOW / 1000 + 600, "chain": 10143, "bridge": BRIDGE,
        "sig": format!("0x{}", "1".repeat(130)),
    });
    let hash = Voucher::read(&blank).unwrap().hash_to_sign().unwrap();
    with(&blank, &["sig"], signed_by(by, &hash))
}

#[test]
fn stardust_leaves_the_app_by_a_voucher_that_holds() {
    let signer = "4646464646464646464646464646464646464646464646464646464646464646";
    let mut relay = Relay::linked();
    // The one who signs vouchers here is the one of that key.
    let by = "0x9d8A62f656a8d1615C1294fd71e9CFb3E4855A4F";
    let info = with(&relay.says[""][0].clone().unwrap(), &["signer"], by);
    relay.says.insert("", vec![Ok(info.clone())]);
    let mut take = |said: Json, info: Json| {
        relay.says.insert("", vec![Ok(info)]);
        relay.says.insert("/withdraw", vec![Ok(json!({"ok": true, "voucher": said}))]);
        relay.done.clear();
        relay.it.withdraw(5, NOW).unwrap();
        relay.go();
        let [Do::Pay(_, order)] = &relay.done[..] else { panic!() };
        order.clone()
    };
    let order = take(voucher(5, signer), info.clone()).unwrap();
    let call = order.call.clone().unwrap();
    assert_eq!(
        (call.contract.as_str(), call.what.as_str(), order.money.value, order.money.to.as_str()),
        (BRIDGE, "withdraw", whole(5).unwrap(), OWN)
    );
    // It asks the own wallet as any payment does.
    let mut pays = Payments::new(None, "", setup(), NOW);
    pays.set_own(Some(OWN.into()));
    pays.send(order, NOW).unwrap();
    assert!(matches!(pays.take()[..], [Pays::Keep(_), Pays::Ask(_, _, Ask::Chain(..)), ..]));

    let bad = || Err(Why::Stardust("bad_voucher".into()));
    assert_eq!(take(voucher(6, signer), info.clone()), bad(), "more than was asked for");
    assert_eq!(take(voucher(5, OWN_KEY), info.clone()), bad(), "signed by someone else");
    assert_eq!(take(with(&voucher(5, signer), &["to"], MAYA), info.clone()), bad(), "for someone else");
    assert_eq!(take(voucher(5, signer), with(&info, &["on"], false)), Err(Why::Stardust("off".into())));
    assert_eq!(take(voucher(5, signer), with(&with(&info, &["on"], false), &["paused"], true)), Err(Why::Stardust("paused".into())));
    // It is taken in its last second, and not after.
    let it = Voucher::read(&voucher(5, signer)).unwrap();
    assert_eq!((it.wrong(by, OWN, NOW + 600_999), it.wrong(by, OWN, NOW + 601_000)), (None, Some("expired")));
}

#[test]
fn stardust_comes_back_under_the_accounts_code() {
    let mut relay = Relay::linked();
    relay.says.insert("/code", vec![Ok(json!({"ok": true, "code": HASH}))]);
    relay.it.deposit(5, NOW);
    relay.go();
    let [Do::Pay(_, Ok(order))] = &relay.done[..] else { panic!() };
    let call = order.call.clone().unwrap();
    assert_eq!((call.contract.as_str(), call.what.as_str()), (STARDUST_TOKEN, "deposit"));
    assert_eq!(call.data[10..], format!("{}{:064x}", &HASH[2..], 5_000_000_000_000_000_000u64));
    relay.done.clear();
    relay.it.deposit(0, NOW);
    relay.says.insert("/code", vec![Ok(json!({"ok": true, "code": "0x12"}))]);
    relay.it.deposit(5, NOW);
    relay.go();
    assert_eq!(relay.done, [Do::Pay(3, Err(Why::Silent)), Do::Pay(2, Err(Why::Silent))].map(|it| it).into_iter().rev().collect::<Vec<_>>());
}

#[test]
fn a_tip_is_known_once_the_relay_says_who_paid_whom_for_what() {
    let mut relay = Relay::linked();
    let paid = Paid { id: id('1'), from: "maya".into(), to: "sam".into(), count: 25, of: Some("hash".into()) };
    let by_id = Json::Map(json::Map(vec![(id('1'), json!({"from": "maya", "to": "sam", "n": 25, "m": "hash"})), (id('2'), json!({"from": "maya"}))]));
    relay.says.insert("/tips", vec![Ok(json!({"ok": true, "byId": by_id}))]);
    let want = |relay: &mut Relay, now| [id('1'), id('2'), id('1'), "no id".into()].iter().for_each(|id| relay.it.tips.want(id, now));
    want(&mut relay, NOW);
    relay.wait(NOW + 400);
    assert_eq!((relay.it.tips.paid(false), relay.it.tips.paid(true)), (vec![paid.clone()], vec![paid.clone()]));
    relay.it.tips.seen();
    assert_eq!((relay.it.tips.paid(false), relay.it.tips.paid(true)), (vec![], vec![paid]));
    // The one that it doesn't know is asked about again, each time after longer, and in the end no more.
    for minute in 1..500 {
        want(&mut relay, NOW + 400 + minute * MINUTE);
        relay.wait(NOW + 400 + minute * MINUTE);
    }
    assert_eq!(relay.paths(), ["/tips"; 8]);
    assert_eq!(relay.asked[1].path, format!("/tips?id={}", id('2')));
    assert_eq!(relay.it.next(), None);
}

#[test]
fn a_tip_that_was_made_here_is_known_without_asking() {
    let mut relay = Relay::linked();
    relay.says.insert("/spend", vec![Ok(asks("", Some(HOLD)))]);
    assert_eq!(relay.spend(tip()), Ok(Spent::Done(Some(HASH.into()))));
    let paid = Paid { id: id('e'), from: "me".into(), to: "maya".into(), count: 25, of: Some("f".repeat(64)) };
    assert_eq!(relay.it.tips.paid(false), [paid]);
    relay.it.tips.want(&id('e'), NOW);
    assert_eq!(relay.it.next(), None);
}

#[test]
fn many_tips_are_asked_about_a_few_at_a_time() {
    let mut relay = Relay::linked();
    let all: Vec<_> = (0..120).map(|one| format!("{one:032x}")).collect();
    all.iter().for_each(|id| relay.it.tips.want(id, NOW));
    relay.wait(NOW + 400);
    let counts: Vec<_> = relay.asked.iter().map(|it| it.path.matches("%2C").count() + 1).collect();
    assert_eq!(counts, [50, 50, 20]);
    // A relay that wasn't reached said nothing of them: they are asked about when they are next shown.
    relay.it.tips.want(&all[0], NOW + 500);
    assert!(relay.it.next().is_some());
}

#[test]
fn what_the_relay_only_says_is_read_with_care() {
    // No answer to what a stranger asks for is not that they ask for nothing.
    assert_eq!((read_price(&json!({"n": 0})), read_price(&json!({"ok": true})), read_price(&json!({"n": "0"}))), (Some(0), None, None));
    let paid = FirstMessage::read(&json!({"id": "1", "from": "sam", "to": "me", "n": 5, "state": "held", "until": 9})).unwrap();
    assert!(paid.pays_for("1", "sam", "me"));
    assert!(!paid.pays_for("1", "eve", "me") && !paid.pays_for("1", "sam", "eve") && !paid.pays_for("2", "sam", "me"));
    assert!(!FirstMessage { state: "refunded".into(), ..paid }.pays_for("1", "sam", "me"));
    let hold = Hold { wallet: HOLD.into(), fee: 500, days: 7, least_tip: 1, most_tip: 1000, least_price: 5, most_price: 1000 };
    assert_eq!([1, 19, 20, 1000, i64::MAX].map(|count| hold.after_fee(count)), [1, 19, 19, 950, i64::MAX - i64::MAX / 20]);

    let one = |state: &str, count: i64| with(&with(&voucher(count, OWN_KEY), &["state"], state), &["n"], count);
    let standing = Standing::read(&json!({"wallet": OWN, "free": 7, "vouchers": json!([one("open", 5), one("claimed", 6), 5])})).unwrap();
    assert_eq!((standing.free, standing.wallet.as_deref(), standing.vouchers.len()), (7, Some(&*OWN.to_lowercase()), 2));
    assert_eq!(standing.open(NOW).map(|it| (it.0.amount, it.1)).collect::<Vec<_>>(), [(whole(5).unwrap(), 5)]);
    assert_eq!(standing.open(NOW + 601_000).count(), 0);
    assert_eq!((whole(-1), whole(i64::MAX).map(Amount::digits)), (None, Some(format!("{}{}", i64::MAX, "0".repeat(18)))));
}

#[test]
fn what_is_read_is_told_and_what_is_not_there_is_said() {
    let mut relay = Relay::linked();
    relay.says.insert("/dm-price/u%2F1", vec![Ok(json!({"ok": true, "n": 5}))]);
    relay.it.read(Request::price_of("u/1"), NOW);
    relay.it.read(Request::standing(), NOW);
    relay.says.insert("/dm", vec![Err("settled")]);
    relay.it.read(Request::first_message("answer", "1"), NOW);
    relay.go();
    let said = json!({"ok": true, "n": 5});
    assert_eq!(relay.done, [Do::Answer(1, Ok(said)), Do::Answer(2, Err(Why::Silent)), Do::Answer(3, Err(Why::Stardust("settled".into())))]);
    assert_eq!(relay.asked[2].body.as_deref(), Some("{\"op\":\"answer\",\"id\":\"1\"}"));
}
