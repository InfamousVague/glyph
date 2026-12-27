//! Stardust, as the running core has it: what the relay said of it, what the person asks for, and which tips are known to
//! be paid.
use super::chain::OWN;
use super::outside::ask;
use super::run;
use super::stardust::relay::{FirstMessage, Hold, Info, OnChain, Standing, read_price};
use super::stardust::tips::{self, Paid};
use super::stardust::{Do, Linked, Request, Spent, Stardust, What};
use super::told::{Ask, Why};
use super::wallet::{MoneyNo, pay, to_app};
use crate::crypto::{random, sha256};
use crate::files::{hex, is_hex};
use crate::json::{Json, Map};
use crate::people::profile::say_wallet;
use crate::running::{Core, stardust_due, stardust_linked};
use crate::{calls, json, names, wire};
use std::collections::HashMap;

names! {
    /// What Stardust goes on.
    pub enum StardustOn {
        /// A piece of the shop's.
        Piece,
        /// More data over the VPN.
        Data,
        Gift,
        Tip,
        /// For a first message to reach a stranger.
        FirstMessage,
    }
}
wire! {
    pub struct SpendReference {
        pub scope: String,
        pub id: String,
    }
    /// Something that Stardust is to be spent on. Each kind has what it needs of this, and the rest empty.
    pub struct StardustFor<'a> {
        pub on: StardustOn,
        /// The piece, such as `frame:galaxy`; for the others 32 hex digits made up for it, under which it is paid once.
        pub id: &'a str,
        /// The account it goes to, and the wallet that they said is theirs, where they did.
        pub to: &'a str,
        pub wallet: Option<&'a str>,
        /// The hash of the message that is tipped.
        pub of: &'a str,
        pub gigabytes: i64,
    }
    pub struct VoucherSeen {
        pub id: String,
        pub count: i64,
        /// In seconds.
        pub until: i64,
    }
    /// How the account stands where the relay itself counts its Stardust.
    pub struct StandingSeen {
        pub wallet: Option<String>,
        /// What may leave the app now.
        pub free: i64,
        /// What left it and wasn't claimed yet.
        pub open: Vec<VoucherSeen>,
    }
    /// What the relay said of the payment that someone who asks to be a friend named.
    pub struct AskerPaid {
        pub asker: String,
        pub id: String,
        /// None where it isn't theirs, isn't for this account, or isn't held any more.
        pub paid: Option<FirstMessage>,
    }
    pub struct FirstMessageCheck {
        pub paid: Option<FirstMessage>,
        pub ask: bool,
    }
    pub struct StardustAnnouncement {
        pub said: String,
        pub load_wallet: bool,
    }
    pub struct StardustReceipt {
        pub done: bool,
        pub owned: bool,
        pub tx: String,
        pub error: Option<String>,
        pub changed: bool,
    }
    pub struct StardustNow {
        /// The wallet of this device is the account's, so that Stardust can be spent here; or the account has another.
        pub linked_here: bool,
        pub linked_elsewhere: bool,
        pub linking: bool,
        /// On what terms the relay takes tips and paid first messages; none until it said so, and where it takes none.
        pub hold: Option<Hold>,
        pub standing: Option<StandingSeen>,
        /// What this account asks for a first message; none until that is known.
        pub price: Option<i64>,
        pub paid: Vec<AskerPaid>,
    }
}

const ORDERS: &str = "stardust_orders";

fn orders(core: &Core) -> Map {
    Json::read(core.kept(ORDERS)).map(Json::into_map).unwrap_or_default()
}

/// Keep only an opaque description of the terms and the order's reference.
/// The same choice on another account or for another recipient is separate.
pub(super) fn reserve(core: &mut Core, kind: &str, destination: &str, units: i64, price: i64, proposed: &str) -> SpendReference {
    let terms = json!([core.me.as_str(), kind, destination, units, price]);
    let scope = hex(&sha256(terms.to_string().as_bytes()));
    let mut pending = orders(core);
    if let Some(id) = pending.get(&scope).and_then(Json::str).filter(|id| is_hex(id, 32)) {
        return SpendReference { scope, id: id.into() };
    }
    let id = if is_hex(proposed, 32) { proposed.into() } else { hex(&random::<16>()) };
    pending.set(&scope, id.as_str());
    core.keep(ORDERS, Json::Map(pending).to_string());
    SpendReference { scope, id }
}

/// Only a final answer settles an order. All other replies can precede a lookup.
pub(super) fn final_answer(code: &str) -> bool {
    matches!(code, "failed" | "id_used")
}

pub(super) fn finish_order(core: &mut Core, scope: &str, id: &str, problem: Option<&str>) {
    if problem.is_some_and(|code| !final_answer(code)) {
        return;
    }
    let mut pending = orders(core);
    if pending.get(scope).and_then(Json::str) == Some(id) {
        pending.remove(scope);
        core.keep(ORDERS, Json::Map(pending).to_string());
    }
}

calls! {
    now {
        /// The balance remains visible on iOS, where buying and sending are unavailable.
        pub fn stardust_spends_here(ios: bool) -> bool {
            !ios
        }
        pub fn stardust_account_changed(account: &str, previous: &str) -> bool {
            !account.is_empty() && account != previous
        }
        /// Replay the snapshot after a restart. Only an account on chain without a wallet tries to link automatically.
        pub fn stardust_announcement(chain: Option<OnChain>, previous: Option<&str>, again: bool) -> Option<StardustAnnouncement> {
            let load_wallet = chain.as_ref().is_some_and(|it| it.wallet.is_none());
            let said = chain.map(stardust_kept).unwrap_or_default();
            (again || previous != Some(said.as_str())).then_some(StardustAnnouncement { said, load_wallet })
        }
        /// A transaction which has been sent but is not final still has a hash. Never invite a second spend for it.
        pub fn stardust_receipt(shop: bool, fault: Option<MoneyNo>, said: &str) -> StardustReceipt {
            let changed = shop && fault == Some(MoneyNo::Changed);
            let error = match fault {
                None | Some(MoneyNo::Owned | MoneyNo::Underway) => None,
                Some(MoneyNo::Stardust) if shop && said == "chain" => Some("moving"),
                Some(MoneyNo::Stardust) => Some(said),
                _ if changed => Some("changed"),
                _ => Some("unreachable"),
            };
            StardustReceipt {
                done: matches!(fault, None | Some(MoneyNo::Owned)), owned: fault == Some(MoneyNo::Owned),
                tx: if matches!(fault, None | Some(MoneyNo::Underway)) { said.into() } else { String::new() },
                error: error.map(String::from), changed,
            }
        }
        /// A negative answer from the relay also counts as an answer. Only a new payment warrants another look.
        pub fn first_message_check(store: bool, state: &str, asker: &str, payment: &str, known: Vec<AskerPaid>) -> FirstMessageCheck {
            if store || state != "invited" || payment.is_empty() {
                return FirstMessageCheck { paid: None, ask: false };
            }
            let found = known.into_iter().find(|it| it.asker == asker && it.id == payment);
            FirstMessageCheck { ask: found.is_none(), paid: found.and_then(|it| it.paid) }
        }
        /// What the relay says of an account's Stardust on the chain; none where it counts that itself.
        pub fn stardust_on_chain(said: &str) -> Option<OnChain> {
            OnChain::read(&Json::read(said)?)
        }
        pub fn stardust_kept(it: OnChain) -> String {
            it.write().to_string()
        }
        /// What reaches the one that so much Stardust is for.
        pub fn stardust_after_fee(hold: Hold, count: i64) -> i64 {
            hold.after_fee(count)
        }
        /// What a tip on a message in a space is kept under at the relay.
        pub fn tip_in_space(room: &str, message: &str) -> String {
            tips::hash_in_space(room, message)
        }
        /// The same for a chat of two, whichever of them asks.
        pub fn tip_in_chat(one: &str, other: &str, tip: &str) -> String {
            tips::hash_in_chat(one, other, tip)
        }
    }
    turn {
        /// The friend request and its payment must use the same reference.
        pub fn first_message_order(core: &mut Core, to: &str, price: i64, proposed: &str) -> SpendReference {
            reserve(core, "dm", to, 1, price, proposed)
        }
        /// A used receipt can go on the request. The host reports success only after keeping the request.
        pub fn first_message_result(core: &mut Core, order: SpendReference, problem: Option<&str>) -> bool {
            if problem == Some("id_used") {
                return orders(core).get(&order.scope).and_then(Json::str) == Some(order.id.as_str());
            }
            finish_order(core, &order.scope, &order.id, problem);
            false
        }
        /// What the relay says of the account's Stardust, as JSON; empty where it counts that itself.
        pub fn stardust_said(core: &mut Core, said: &str) {
            let said = Json::read(said).and_then(|it| OnChain::read(&it));
            with(core, |it, now| it.set_on_chain(said, now));
            core.money.spending.is_followed = true;
        }
        /// The relay said by itself what became of a spend.
        pub fn stardust_spent(core: &mut Core, said: &str) {
            if let Some(said) = Json::read(said) {
                with(core, |it, now| it.hear_spent(&said, now));
            }
        }
        /// Makes this device's wallet the account's: `stardust_linked` says when it is, and `money_did` why it isn't.
        pub fn stardust_link(core: &mut Core, number: u32) {
            begin(core, number, Wants::Done, Stardust::link);
        }
        /// Spends so much, the price that was shown. `money_did` has the hash.
        pub fn stardust_spend(core: &mut Core, number: u32, what: StardustFor, count: i64) {
            let (id, to) = (what.id.to_owned(), what.to.to_owned());
            let what = match what.on {
                StardustOn::Piece => What::Piece(id),
                StardustOn::Data => What::Data { gigabytes: what.gigabytes, id },
                StardustOn::Gift => What::Gift { to, wallet: what.wallet.map(Into::into), id },
                StardustOn::Tip => What::Tip { to, of: what.of.into(), id },
                StardustOn::FirstMessage => What::FirstMessage { to, id },
            };
            begin(core, number, Wants::Done, |it, now| it.spend(what, count, now));
        }
        /// Takes Stardust out of the app where the relay counts it. The wallet claims it, once the person agreed.
        pub fn stardust_withdraw(core: &mut Core, number: u32, count: i64) {
            begin(core, number, Wants::Done, |it, now| it.withdraw(count, now));
        }
        /// Claims what left the app before.
        pub fn stardust_claim(core: &mut Core, number: u32, voucher: &str) {
            let standing = core.money.spending.standing.clone();
            let voucher = standing.and_then(|it| it.vouchers.into_iter().find(|it| hex(&it.0.id) == voucher)).map(|it| it.0);
            begin(core, number, Wants::Done, |it, now| it.claim(voucher.ok_or(Why::Stardust("bad_voucher".into()))?, now));
        }
        /// Puts Stardust from the wallet back into the app, once the person agreed.
        pub fn stardust_deposit(core: &mut Core, number: u32, count: i64) {
            begin(core, number, Wants::Done, |it, now| Ok(it.deposit(count, now)));
        }
        /// Asks the relay on what terms it takes tips and paid first messages, unless it said so before.
        pub fn stardust_hold(core: &mut Core, number: u32) {
            if core.money.spending.hold.is_some() {
                return to_app(number)(core, Ok(String::new()));
            }
            read(core, number, Wants::Hold, Request::info());
        }
        pub fn stardust_standing(core: &mut Core, number: u32) {
            read(core, number, Wants::Standing, Request::standing());
        }
        /// All that the relay says of the account's Stardust and its pieces: `money_did` has it, as JSON.
        pub fn stardust_account(core: &mut Core, number: u32) {
            read(core, number, Wants::All, Request::account());
        }
        /// What someone asks for a first message: `money_did` has it in digits.
        pub fn first_message_price(core: &mut Core, number: u32, of: &str) {
            read(core, number, Wants::Price, Request::price_of(of));
        }
        /// Asks the relay what this account asks for one.
        pub fn first_message_own_price(core: &mut Core, number: u32) {
            let request = Request::price_of(&core.me);
            read(core, number, Wants::OwnPrice, request);
        }
        /// Asks so much for one from now on; 0 for nothing.
        pub fn first_message_set_price(core: &mut Core, number: u32, count: i64) {
            read(core, number, Wants::OwnPrice, Request::set_price(count));
        }
        /// Looks whether what someone who asks says that they paid is held for this account.
        pub fn first_message_look(core: &mut Core, number: u32, asker: &str, payment: &str) {
            enter(core);
            let pending = core.money.spending.wants.values().any(|(_, w)| matches!(w, Wants::Paid(_, id) if id == payment));
            if pending {
                return to_app(number)(core, Ok(String::new()));
            }
            read(core, number, Wants::Paid(asker.into(), payment.into()), Request::first_message("look", payment));
        }
        /// A chat shows these tips, and it isn't known yet whether they were paid.
        pub fn tips_shown(core: &mut Core, ids: Vec<&str>) {
            with(core, |it, now| ids.iter().for_each(|id| it.tips.want(id, now)));
        }
    }
    watch {
        pub fn stardust(core: &Core) -> StardustNow {
            let it = &core.money.spending;
            let linked = it.standing.as_ref().and_then(|all| all.wallet.as_deref());
            let open = |all: &Standing| all.open(core.now).map(|(it, count)| VoucherSeen { id: hex(&it.id), count, until: it.deadline }).collect();
            StardustNow {
                linked_here: it.stardust.is_linked_here() || linked.is_some_and(|wallet| it.stardust.is_linked_by_relay(wallet)),
                linked_elsewhere: it.stardust.is_linked_elsewhere(),
                linking: it.stardust.is_linking(),
                hold: it.hold.clone(),
                standing: it.standing.as_ref().map(|all| StandingSeen { wallet: all.wallet.clone(), free: all.free, open: open(all) }),
                price: it.price,
                paid: it.paid.clone(),
            }
        }
    }
    feed {
        /// The tips that are known to be paid: all of them first, and then the new ones.
        pub fn tips_paid(core: &Core, first: bool) -> Option<Vec<Paid>> {
            Some(core.money.spending.stardust.tips.paid(first)).filter(|it| first || !it.is_empty())
        }
    }
}

/// What an answer is wanted for.
enum Wants {
    /// For whoever asked to know what came of it.
    Done,
    Spent(super::wallet::Then),
    /// Everything that it says.
    All,
    Hold,
    Standing,
    Price,
    OwnPrice,
    /// What this one paid, by that name.
    Paid(String, String),
}

#[derive(Default)]
pub struct Spending {
    stardust: Stardust,
    /// The app's number for each piece of work, and what its answer is for.
    wants: HashMap<u64, (u32, Wants)>,
    hold: Option<Hold>,
    standing: Option<Standing>,
    price: Option<i64>,
    paid: Vec<AskerPaid>,
    /// Stardust is a part of this app: it was told of the account's.
    is_followed: bool,
    /// Whose account it is.
    me: String,
}

impl Spending {
    pub fn next(&self) -> Option<i64> {
        self.stardust.next()
    }
    pub fn settle(&mut self) {
        self.stardust.tips.seen();
    }
}

/// Why something came to nothing at the relay, in its own words where it gave any.
fn no(why: Why) -> (MoneyNo, String) {
    let word = match why {
        Why::Silent => "unreachable",
        Why::NoWallet => "no_own_wallet",
        why => return super::no(why),
    };
    (MoneyNo::Stardust, word.into())
}

/// Forgets what was another account's.
fn enter(core: &mut Core) {
    if core.money.spending.me != core.me {
        let had = std::mem::replace(&mut core.money.spending, Spending { me: core.me.clone(), ..Spending::default() });
        for (number, _) in had.wants.into_values() {
            to_app(number)(core, Err(no(Why::Silent)));
        }
        own_changed(core);
    }
}
/// Does something with the account's Stardust, and then what that wants done.
fn with(core: &mut Core, act: impl FnOnce(&mut Stardust, i64)) {
    enter(core);
    let now = core.now;
    act(&mut core.money.spending.stardust, now);
    run(core);
    tell_friends(core);
}
/// Friends are told which wallet is this account's, once that is this device's own, so that what they send there can't be
/// sent elsewhere by the relay.
pub fn tell_friends(core: &mut Core) {
    let is_so = core.people.is_of(&core.me) && core.money.spending.stardust.is_linked_here();
    if let Some(own) = core.money.wallet.own.clone().filter(|_| is_so) {
        say_wallet(core, OWN.id, &own);
    }
}
/// Someone who paid to ask was answered, which gives it back to them; or `keep`, was blocked.
pub fn answered_asker(core: &mut Core, asker: &str, payment: &str, keep: bool) {
    if core.money.spending.is_followed {
        let request = Request::first_message(if keep { "keep" } else { "answer" }, payment);
        read(core, 0, Wants::Paid(asker.into(), payment.into()), request);
    }
}
/// Does `then` with whether a stranger's first message to `whom` costs nothing; with none where the relay doesn't say.
pub fn is_reached_free(core: &mut Core, whom: &str, then: impl FnOnce(&mut Core, Option<bool>) + Send + 'static) {
    let price = Ask::Relay(Request::price_of(whom));
    ask(core, price, None, Box::new(|core, said| then(core, said.ok().and_then(|it| read_price(&it)).map(|it| it == 0))));
}
/// The wallet of this device is another, or its key is at hand now.
pub fn own_changed(core: &mut Core) {
    let (me, own, now) = (core.me.clone(), core.money.wallet.own.clone(), core.now);
    core.money.spending.stardust.set_account(&me, own, now);
    tell_friends(core);
}
pub fn tick(core: &mut Core) {
    with(core, Stardust::tick);
}

fn begin(core: &mut Core, number: u32, wants: Wants, act: impl FnOnce(&mut Stardust, i64) -> Result<u64, Why>) {
    enter(core);
    let now = core.now;
    match act(&mut core.money.spending.stardust, now) {
        Ok(step) => drop(core.money.spending.wants.insert(step, (number, wants))),
        Err(why) => completed(core, number, wants, Err(no(why))),
    }
    run(core);
}
pub(super) fn spend(core: &mut Core, number: u32, what: What, count: i64, then: super::wallet::Then) {
    begin(core, number, Wants::Spent(then), |it, now| it.spend(what, count, now));
}

fn completed(core: &mut Core, number: u32, wants: Wants, did: super::wallet::Did) {
    match wants {
        Wants::Spent(then) => then(core, did),
        _ => to_app(number)(core, did),
    }
}

fn read(core: &mut Core, number: u32, wants: Wants, request: Request) {
    begin(core, number, wants, |it, now| Ok(it.read(request, now)));
}

/// Does what is to be done.
pub fn work(core: &mut Core) {
    for one in core.money.spending.stardust.take() {
        match one {
            Do::Ask(step, at, what) => {
                let own = core.money.wallet.own.clone();
                ask(core, what, own.as_deref(), Box::new(move |core, said| with(core, |it, now| it.hear(step, at, said, now))));
            }
            Do::Linked(step, linked) => {
                let number = asked(core, step).0;
                match linked {
                    Ok(Linked { ready, moved }) => stardust_linked(core, number, ready, moved),
                    Err(why) => to_app(number)(core, Err(no(why))),
                }
            }
            Do::Spent(step, spent) => {
                let did = match spent {
                    Ok(Spent::Done(hash)) => Ok(hash.unwrap_or_default()),
                    Ok(Spent::Sent(hash)) => Err((MoneyNo::Underway, hash.unwrap_or_default())),
                    Ok(Spent::Owned) => Err((MoneyNo::Owned, String::new())),
                    Err(why) => Err(no(why)),
                };
                let (number, wants) = asked(core, step);
                completed(core, number, wants, did);
            }
            Do::Pay(step, order) => {
                let number = asked(core, step).0;
                match order {
                    Ok(order) => pay(core, number, Ok(order), to_app(number)),
                    Err(why) => to_app(number)(core, Err(no(why))),
                }
            }
            Do::Answer(step, said) => answered(core, step, said),
            Do::Changed => stardust_due(core),
        }
    }
}

/// Who waits for a piece of work. A wallet that was linked with nobody asking has no number.
fn asked(core: &mut Core, step: u64) -> (u32, Wants) {
    core.money.spending.wants.remove(&step).unwrap_or((0, Wants::Done))
}

fn answered(core: &mut Core, step: u64, said: Result<Json, Why>) {
    let (number, wants) = asked(core, step);
    let did = said.and_then(|said| core.money.spending.heard(wants, &said));
    to_app(number)(core, did.map_err(no));
}

impl Spending {
    /// Takes in what the relay said. What there is to say of it.
    fn heard(&mut self, wants: Wants, said: &Json) -> Result<String, Why> {
        match wants {
            Wants::Done | Wants::Spent(_) => {}
            Wants::All => return Ok(said.to_string()),
            Wants::Hold => self.hold = Info::read(said).and_then(|it| it.chain?.hold),
            Wants::Standing => self.standing = Standing::read(said),
            Wants::Price => return Ok(read_price(said).ok_or(Why::Silent)?.to_string()),
            Wants::OwnPrice => {
                self.price = Some(read_price(said).ok_or(Why::Silent)?);
            }
            Wants::Paid(asker, id) => {
                let paid = FirstMessage::read(said).filter(|paid| paid.pays_for(&id, &asker, &self.me));
                self.paid.retain(|one| one.asker != asker);
                self.paid.push(AskerPaid { asker, id, paid });
            }
        }
        Ok(String::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_first_message_reference_is_local_to_its_order_and_survives_a_restart() {
        use crate::running::{signed_in, tests::Device};
        let mut host = Device::new([]);
        let start = |host: &mut Device, to, amount, next: &str| host.turn(|core| first_message_order(core, to, amount, &next.repeat(32)));
        host.turn(|core| signed_in(core, "one"));
        let first = start(&mut host, "maya", 25, "a");
        assert_eq!(first.id, "a".repeat(32));
        host.turn(|core| first_message_result(core, first.clone(), Some("unreachable")));
        assert!(!host.kept(ORDERS).contains("maya"));
        host.open_again();
        host.turn(|core| signed_in(core, "two"));
        assert_eq!(start(&mut host, "maya", 25, "b").id, "b".repeat(32));
        host.turn(|core| signed_in(core, "one"));
        assert_eq!(start(&mut host, "sam", 25, "c").id, "c".repeat(32));
        assert_eq!(start(&mut host, "maya", 26, "d").id, "d".repeat(32));
        assert_eq!(start(&mut host, "maya", 25, "e"), first);
        host.turn(|core| first_message_result(core, first.clone(), None));
        let next = start(&mut host, "maya", 25, "f");
        assert_eq!(next.id, "f".repeat(32));
        host.turn(|core| first_message_result(core, first, None));
        assert_eq!(start(&mut host, "maya", 25, "e"), next);
        host.turn(|core| first_message_result(core, next.clone(), Some("not_enough")));
        assert_eq!(start(&mut host, "maya", 25, "e"), next);
        assert!(host.turn(|core| first_message_result(core, next.clone(), Some("id_used"))));
        assert_eq!(start(&mut host, "maya", 25, "e"), next);
        host.turn(|core| first_message_result(core, next.clone(), None));
        assert!(!host.turn(|core| first_message_result(core, next, Some("id_used"))));
        assert_eq!(start(&mut host, "maya", 25, "e").id, "e".repeat(32));
    }

    #[test]
    fn order_references_follow_the_final_answer() {
        use crate::running::tests::Device;
        for terms in ["dm", "vpn"] {
            for code in ["paused", "rate_limited", "off", "no_wallet", "not_enough", "not_here", "unreachable"] {
                let mut d = Device::new([]);
                let start = |d: &mut Device| d.turn(|core| reserve(core, terms, "here", 1, 7, ""));
                let first = start(&mut d);
                for reason in ["unreachable", code] {
                    d.turn(|core| finish_order(core, &first.scope, &first.id, Some(reason)));
                    d.open_again();
                    assert_eq!(start(&mut d), first, "{terms} {reason}");
                }
                d.turn(|core| finish_order(core, &first.scope, &first.id, Some("failed")));
                assert_ne!(start(&mut d), first);
            }
        }
    }

    #[test]
    fn spend_and_shop_faults_replay_the_host_receipts() {
        let trace = Json::read(include_str!("../../vectors/host_gates_v1.json")).unwrap();
        for case in trace.get("phones").unwrap().list().unwrap() {
            let [ios, spends] = case.list().unwrap() else { panic!() };
            assert_eq!(Some(stardust_spends_here(ios.bool().unwrap())), spends.bool());
        }
        for case in trace.get("receipts").unwrap().list().unwrap() {
            let [shop, fault, said, done, owned, tx, error, changed] = case.list().unwrap() else { panic!() };
            let no = MoneyNo::named(fault.str().unwrap()).unwrap();
            let actual = stardust_receipt(shop.bool().unwrap(), Some(no), said.str().unwrap());
            assert_eq!(Some(actual.done), done.bool(), "{case}");
            assert_eq!(Some(actual.owned), owned.bool(), "{case}");
            assert_eq!(Some(actual.tx.as_str()), tx.str(), "{case}");
            assert_eq!(actual.error.as_deref(), error.str(), "{case}");
            assert_eq!(Some(actual.changed), changed.bool(), "{case}");
        }
        let sent = stardust_receipt(true, None, "hash");
        assert!(sent.done && !sent.owned && sent.error.is_none());
        assert_eq!(sent.tx, "hash");
    }

    #[test]
    fn wallet_load_and_account_notifications_follow_the_host_order() {
        let trace = Json::read(include_str!("../../vectors/host_gates_v1.json")).unwrap();
        for case in trace.get("announcements").unwrap().list().unwrap() {
            let [on, wallet, previous, who, again, expected] = case.list().unwrap() else { panic!() };
            let account = who.str().unwrap();
            let chain = on.bool().unwrap().then(|| OnChain {
                chain: 10143,
                token: "token".into(),
                wallet: wallet.str().map(String::from),
                balance: 0,
                coming: 0,
                spending: 0,
                locked: 0,
                held: vec![],
                held_n: 0,
                first_mint: None,
            });
            // The recording uses a marker in place of the wire encoder. Use the real encoding in both snapshots.
            let marker = if chain.is_some() { wallet.str().unwrap_or("empty") } else { "" };
            let encoded = chain.as_ref().map(|it| it.write().to_string()).unwrap_or_default();
            let previous = previous.str().map(|value| if value == marker { encoded.as_str() } else { value });
            let mut log = vec![];
            if let Some(next) = stardust_announcement(chain, previous, again.bool().unwrap()) {
                assert_eq!(next.said, encoded);
                if stardust_account_changed(account, "old") {
                    log.push(format!("in:{account}"));
                    log.push(format!("shop:{account}"));
                }
                log.push(format!("say:{marker}"));
                if next.load_wallet {
                    log.push("load".into());
                }
                log.push("notify".into());
            }
            assert_eq!(&Json::from(log), expected, "{case}");
        }
    }

    #[test]
    fn only_look_up_an_unanswered_invitation_once_per_payment() {
        let known = || vec![AskerPaid { asker: "jo".into(), id: "one".into(), paid: None }];
        for (store, state, who, id, ask) in [
            (true, "invited", "jo", "two", false),
            (false, "yes", "jo", "two", false),
            (false, "invited", "jo", "", false),
            (false, "invited", "jo", "one", false),
            (false, "invited", "jo", "two", true),
            (false, "invited", "sam", "one", true),
        ] {
            assert_eq!(first_message_check(store, state, who, id, known()), FirstMessageCheck { ask, paid: None });
        }
    }
}
