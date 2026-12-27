//! The wallet, as the running core has it. What [`Payments`] and the connection to a wallet want done is done here, in its
//! order; and what is to be on the device's store of secrets is there before anything after it is done.
use super::amount::{Amount, coins, coins_about, parse_coins};
use super::book::Book;
use super::cards::{Address, Card, Money, Payment, Request, is_like_card, is_request_id, preview, tidy_note};
use super::catalog::WalletCardState;
use super::chain::{Asset, BUILT_IN, CONNECTED, Chain, MONAD, TESTNET, read_hash, read_payee};
use super::connect::{self, Setup};
use super::names;
use super::outside::ask;
use super::payments::{Do, Order, Payments, Quote, State, claim_of, read_amount, read_target};
use super::stardust::signed::BRIDGE;
use super::told::{Ask, Why};
use super::{no, run};
use crate::circles::pay::CONTRACT as PASSES;
use crate::json::Json;
use crate::running::{Core, keep_secret, money_did, wallet_agree, wallet_dial, wallet_hang_up, wallet_say, wallet_write};
use crate::{calls, names, wire};
use std::collections::{HashMap, VecDeque};

/// What the friends' addresses, this account's own and the payments found true are kept under.
const FRIENDS: &str = "wallet_book";
const MINE: &str = "wallet_mine";
const PAID: &str = "wallet_paid";

names! {
    /// Why something about money didn't happen, or not as it was to. `said` beside it is empty where nothing else is told.
    pub enum WalletOperation { Own, Peer, Sign }
    pub enum MoneyNo {
        /// A chain or a relay wasn't reached, or said nothing that can be read.
        Silent,
        /// The chain, or the connected wallet, said no in the words of `said`.
        Refused,
        /// Why no Stardust moved, by the relay's word for it or the app's own.
        Stardust,
        /// The person said no, here or in their wallet.
        Declined,
        /// It may have gone, by the hash `said` where that is known: look before sending again.
        Unsure,
        /// More than is held, which is `said`.
        TooMuch,
        /// The fee takes up to `said` of the chain's own coin.
        NoFee,
        NoAmount,
        NotAnAmount,
        NotAnAddress,
        OwnAddress,
        /// The address is the coin's own contract.
        TheContract,
        NotItsCoin,
        /// The built-in wallet is sending something else.
        Busy,
        NoWallet,
        /// The connected wallet shares no account on the chain.
        NoAccount,
        /// The wallet must be connected again to do this.
        Reconnect,
        NoAnswer,
        Ended,
        /// No wallet can be connected by this build of the app.
        TurnedAway,
        /// It went by the hash `said`, but its card couldn't be put in the chat.
        Unwritten,
        /// It was signed and handed on, by the hash `said`, and isn't final yet as far as is known.
        Underway,
        /// The piece was the account's already, and nothing was spent.
        Owned,
        /// What it was for isn't as it was shown any more.
        Changed,
    }
    pub enum CardKind {
        /// Someone asks for an address.
        Ask,
        Address,
        Payment,
        Request,
    }
}
wire! {
    pub struct ChainSeen {
        pub id: i64,
        pub name: String,
        /// The site that shows what is on it.
        pub explorer: String,
        pub explorer_name: String,
        pub native_coin: String,
        pub symbol: String,
    }
    pub struct CoinSeen {
        pub id: String,
        pub chain: i64,
        pub symbol: String,
        pub name: String,
        pub places: u32,
        /// The contract that keeps it; none for the chain's own coin.
        pub token: Option<String>,
        /// The built-in wallet has it; the others are a connected wallet's.
        pub own: bool,
    }
    /// Uplink's own contracts, on the chain of the built-in wallet.
    pub struct Contracts {
        /// Mints Stardust that leaves the app.
        pub bridge: String,
        pub passes: String,
        pub names: String,
    }
    /// A message that is a card. Each kind has what it needs of this, and the rest empty.
    pub struct CardSeen {
        pub kind: CardKind,
        /// Whose it is, or where the coins go.
        pub address: String,
        /// The chains that an address is good on.
        pub chains: Vec<i64>,
        pub coin: String,
        /// In the coin's smallest unit, as digits.
        pub amount: String,
        pub note: String,
        /// What it was paid by.
        pub hash: String,
        /// The request itself, or the one that is paid.
        pub request: String,
        /// By what a payment is known in [`WalletNews`].
        pub claim: String,
    }
    /// What was typed as an amount or an address: read, or why it is none.
    pub struct Typed {
        pub it: Option<String>,
        pub no: Option<MoneyNo>,
        pub said: String,
    }
    /// What the person is asked before the built-in wallet signs, read out of the very bytes that it signs.
    pub struct PaymentAsked {
        pub coin: String,
        pub to: String,
        pub amount: String,
        /// As things are now, and at most.
        pub fee: String,
        pub most_fee: String,
        /// What the wallet has of the chain's own coin.
        pub held: String,
        /// What a call to a contract does; empty for a plain transfer.
        pub what: String,
    }
    pub struct WalletSetup {
        pub project: String, pub agent: String, pub kind: String, pub app: String, pub phone: bool,
    }
    pub struct WalletAccess {
        pub own: bool, pub ready: bool, pub opens: Option<String>,
    }
    pub struct WalletFailure {
        pub unsure: bool, pub reconnect: bool,
    }
    pub struct WalletHolds {
        pub count: u32, pub show: Option<bool>,
    }
    pub struct WalletReceipt {
        pub hash: String, pub written: bool,
    }
    pub struct WalletPeer {
        pub topic: String,
        pub name: String,
        pub url: String,
        pub about: String,
        pub icon: String,
        /// Its app can be opened from here by a link.
        pub opens: bool,
    }
    pub struct WalletNow {
        pub begun: bool,
        /// The app's own number at WalletConnect is there, without which no wallet is connected.
        pub set_up: bool,
        /// The built-in wallet pays, and not the connected one.
        pub uses_own: bool,
        pub peer: Option<WalletPeer>,
        /// The chain that the wallet in use is on, and its address there.
        pub chain: Option<i64>,
        pub address: Option<String>,
        /// The link that a wallet connects by, while one is awaited.
        pub link: Option<String>,
        /// Why the last try to connect one came to nothing, and the wallet's words for it.
        pub problem: Option<MoneyNo>,
        pub problem_said: String,
        /// The number of what the connected wallet is asked.
        pub asking: Option<i64>,
        /// The link that brings the connected wallet's app to the front, with that.
        pub opens: Option<String>,
        /// The built-in wallet is sending something.
        pub sending: bool,
    }
    pub struct CardStands {
        pub claim: String,
        pub stands: WalletCardState,
    }
    pub struct FriendAddress {
        pub id: String,
        pub address: String,
        pub chains: Vec<i64>,
        /// When they wrote it.
        pub at: i64,
    }
    /// How payment cards stand, and which address each friend shared.
    pub struct WalletNews {
        pub cards: Vec<CardStands>,
        pub friends: Vec<FriendAddress>,
    }
    /// A payment as the person asks for it.
    pub struct PaymentOrder<'a> {
        pub coin: &'a str,
        pub to: &'a str,
        pub amount: &'a str,
        /// The chat that its card goes in; empty for none.
        pub chat: &'a str,
        pub note: &'a str,
        /// The request that it pays.
        pub request: Option<&'a str>,
    }
}

calls! {
    now {
        pub fn wallet_setup(os: &str, project: &str) -> WalletSetup {
            let kind = match os { "android" => "packageName", "ios" => "bundleId", _ => "" };
            let phone = !kind.is_empty();
            WalletSetup {
                project: if os == "web" { String::new() } else { project.into() },
                agent: if os == "web" { String::new() } else { format!("wc-2/uplink-dart-1.0.0/{os}/{os}") },
                kind: kind.into(),
                app: if phone { "com.infamousvague.ghostmessaging".into() } else { String::new() },
                phone,
            }
        }
        pub fn wallet_preferences() -> Vec<String> {
            vec![PAID.into(), FRIENDS.into(), MINE.into()]
        }
        pub fn wallet_access(key: bool, selected: bool, connected: bool, phone: bool, opens: Option<&str>) -> WalletAccess {
            let own = key && selected;
            WalletAccess { own, ready: key || connected, opens: opens.filter(|_| phone && !own).map(String::from) }
        }
        pub fn wallet_assets(own: bool, chain: i64) -> Vec<String> {
            let assets = if own { BUILT_IN } else { CONNECTED };
            assets.into_iter().filter(|asset| asset.chain.id == chain).map(Asset::id).collect()
        }
        pub fn wallet_address_on(selected: Option<i64>, address: Option<&str>, chain: i64) -> Option<String> {
            address.filter(|_| selected == Some(chain)).map(String::from)
        }
        pub fn wallet_can_connect(project: &str, web: bool) -> bool {
            !web && connect::valid_project(project)
        }
        pub fn wallet_dial_refused(problem: &str) -> bool {
            problem.contains("not upgraded")
        }
        pub fn wallet_reload(account: Option<&str>, before: Option<&str>) -> bool {
            account != before
        }
        pub fn wallet_accept_key(read: u32, latest: u32, made: Option<&str>, kept: Option<&str>) -> bool {
            read == latest && made != kept
        }
        pub fn wallet_holds(count: u32, on: bool, begun: bool) -> WalletHolds {
            let next = if on { count.saturating_add(1) } else { count.saturating_sub(1) };
            WalletHolds { count: next, show: (begun && next != count).then_some(on) }
        }
        pub fn wallet_balance_coin(selected: Option<i64>, address: Option<&str>, chain: i64, coin: Option<&str>) -> Option<String> {
            wallet_address_on(selected, address, chain)?;
            if let Some(coin) = coin { return Some(coin.into()); }
            Asset::on(chain, None).map(Asset::id)
        }
        pub fn wallet_relay_fault(no: MoneyNo) -> bool {
            no == MoneyNo::Stardust
        }
        pub fn wallet_can_pay(own: bool, approves: bool) -> bool {
            !own || approves
        }
        pub fn wallet_receipt(hash: &str, chat: &str, fault: Option<MoneyNo>) -> Option<WalletReceipt> {
            match fault {
                None => Some(WalletReceipt { hash: hash.into(), written: !chat.is_empty() }),
                Some(MoneyNo::Unwritten) => Some(WalletReceipt { hash: hash.into(), written: false }),
                _ => None,
            }
        }
        /// Whether the person must check before trying again. A wallet that goes silent after being asked to
        /// transfer can still approve it later. A request to sign, on its own, can never move coins.
        pub fn wallet_failure(operation: WalletOperation, no: MoneyNo) -> WalletFailure {
            use MoneyNo::*;
            let unsure = match operation {
                WalletOperation::Own => no == Unsure,
                WalletOperation::Peer => !matches!(no, Silent | Refused | Declined | NotItsCoin | NoWallet | NoAccount | Reconnect | TurnedAway),
                WalletOperation::Sign => false,
            };
            WalletFailure { unsure, reconnect: operation == WalletOperation::Sign && no == Reconnect }
        }
        pub fn wallet_project(project: &str) -> bool {
            connect::valid_project(project)
        }
        pub fn wallet_request_id() -> String {
            crate::files::hex(&crate::crypto::random::<8>())
        }
        pub fn wallet_note_limit() -> u32 {
            super::cards::NOTE as u32
        }
        pub fn wallet_same_address(one: &str, other: &str) -> bool {
            super::chain::same_address(one, other)
        }
        pub fn wallet_pair_link(universal: &str, uri: &str) -> String {
            format!("{universal}/wc?uri={}", crate::relays::address::component(uri))
        }
        pub fn money_chains() -> Vec<ChainSeen> {
            let seen = |it: &Chain| {
                let native = Asset::on(it.id, None).expect("a chain has a native coin");
                ChainSeen { id: it.id, name: it.name.into(), explorer: it.explorer.into(), explorer_name: "Monadscan".into(),
                    native_coin: native.id(), symbol: native.symbol.into() }
            };
            [&MONAD, &TESTNET].map(seen).into()
        }
        pub fn money_coins() -> Vec<CoinSeen> {
            let seen = |it: &Asset, own| CoinSeen {
                id: it.id(),
                chain: it.chain.id,
                symbol: it.symbol.into(),
                name: it.name.into(),
                places: it.places as u32,
                token: it.token.map(Into::into),
                own,
            };
            CONNECTED.map(|it| seen(it, false)).into_iter().chain(BUILT_IN.map(|it| seen(it, true))).collect()
        }
        pub fn money_contracts() -> Contracts {
            Contracts { bridge: BRIDGE.into(), passes: PASSES.into(), names: names::CONTRACT.into() }
        }
        /// An amount in a coin's smallest unit, written out in full.
        pub fn coins_said(units: &str, places: u32) -> String {
            coins(Amount::read(units).unwrap_or_default(), places as usize)
        }
        /// The same with at most `most` places, cut and never rounded up.
        pub fn coins_said_about(units: &str, places: u32, most: u32) -> String {
            coins_about(Amount::read(units).unwrap_or_default(), places as usize, most as usize)
        }
        pub fn coins_typed(typed: &str, places: u32) -> Option<String> {
            parse_coins(typed, places as usize).map(Amount::digits)
        }
        /// What was typed as an amount of a coin. `held`: what the wallet has of it, where that is known.
        pub fn payment_amount(coin: &str, typed: &str, held: Option<&str>) -> Typed {
            let read = Asset::of(coin).ok_or(Why::NotItsCoin).and_then(|it| read_amount(it, typed, held.and_then(Amount::read)));
            read_typed(read.map(Amount::digits))
        }
        /// What was typed as whom to pay. `from`: the address that pays.
        pub fn payment_target(coin: &str, typed: &str, from: &str) -> Typed {
            read_typed(Asset::of(coin).ok_or(Why::NotItsCoin).and_then(|it| read_target(it, typed, from)))
        }
        /// An address that can be paid, with its checksum.
        pub fn wallet_address(typed: &str) -> Option<String> {
            read_payee(typed)
        }
        /// Whether a message may be a card, by how it begins.
        pub fn like_card(words: &str) -> bool {
            is_like_card(words)
        }
        /// A card as one line of a list shows it.
        pub fn card_line(words: &str) -> String {
            preview(words).into()
        }
        pub fn card_note(note: &str) -> String {
            tidy_note(note)
        }
        pub fn read_card(words: &str) -> Option<CardSeen> {
            Card::read(words).map(|it| CardSeen::of(&it))
        }
        /// The message that a card is sent as; none where something of it is no good.
        pub fn write_card(card: CardSeen) -> Option<String> {
            card.card().map(|it| it.write())
        }
        /// Whether a payment is for a request: by its id, and just what was asked for.
        pub fn pays_request(request: &str, payment: &str) -> bool {
            Request::read(request).zip(Payment::read(payment)).is_some_and(|(request, payment)| request.is_paid_by(&payment))
        }
    }
    turn {
        /// Begins the wallet of this device. `kept`: what the store of secrets has under `wallet`, empty where it has
        /// nothing; none where it can't be read, and then nothing is written over it. `project` and `agent`: what
        /// WalletConnect knows the app by, with the kind of its name on a phone and that name.
        pub fn wallet_begin(core: &mut Core, kept: Option<&str>, project: &str, agent: &str, app_kind: &str, app: &str) {
            let app = Some((app_kind.to_owned(), app.to_owned())).filter(|it| !it.0.is_empty());
            let setup = Setup { project: project.into(), agent: agent.into(), app };
            let payments = Payments::new(kept, core.kept(PAID), setup, core.now);
            let book = Book::kept(core.kept(FRIENDS), core.kept(MINE));
            core.money.wallet = Wallet { payments: Some(payments), book, may_keep: kept.is_some(), ..Wallet::default() };
            run(core);
        }
        /// Reattach local handles after a running core starts over.
        pub fn wallet_restore_view(core: &mut Core, address: Option<&str>, holds: u32) {
            if address.is_some() { wallet_own(core, address); }
            for _ in 0..holds { wallet_shown(core, true); }
        }
        /// The address of the account's own wallet, whose key is at hand; none once the account was left.
        pub fn wallet_own(core: &mut Core, address: Option<&str>) {
            core.money.wallet.own = address.map(Into::into);
            with(core, |it, _| it.set_own(address.map(Into::into)));
            super::spending::own_changed(core);
            run(core);
        }
        /// Chooses the built-in wallet over the connected one, or that one again.
        pub fn wallet_use_own(core: &mut Core, yes: bool) {
            with(core, |it, _| it.prefer_own(yes));
        }
        /// Waits for a wallet to connect. The link for it is in [`wallet`].
        pub fn wallet_connect(core: &mut Core) {
            core.money.wallet.problem = None;
            with(core, |it, now| it.line(now, |line| line.start(vec![MONAD.named()], now)));
        }
        pub fn wallet_stop_connecting(core: &mut Core) {
            with(core, |it, now| it.line(now, |line| line.cancel(now)));
        }
        pub fn wallet_disconnect(core: &mut Core) {
            with(core, |it, now| it.line(now, |line| line.disconnect(now)));
        }
        /// A page that shows the wallet opened, or closed: the line to it stays while one is open.
        pub fn wallet_shown(core: &mut Core, on: bool) {
            with(core, |it, now| it.line(now, |line| if on { line.hold() } else { line.release(now) }));
        }
        /// The app is in front again: what the wallet said meanwhile is asked for.
        pub fn wallet_wake(core: &mut Core) {
            with(core, |it, now| it.line(now, |line| line.wake(now)));
        }
        /// Nobody waits any more for what the connected wallet is asked. A yes to it still counts.
        pub fn wallet_stop_waiting(core: &mut Core) {
            with(core, |it, now| {
                if let Some(id) = it.connect.asking() {
                    it.line(now, |line| line.stop_waiting(id));
                }
            });
        }

        /// Pays, once the person agreed: in the connected wallet, or to what `wallet_agree` shows them. `money_did` says
        /// what came of it.
        pub fn wallet_pay(core: &mut Core, number: u32, order: PaymentOrder) {
            let read = Asset::of(order.coin).zip(Amount::read(order.amount));
            let order = read.map(|(asset, value)| Order {
                money: Money { asset, value, to: order.to.into(), note: order.note.into() },
                chat: order.chat.into(),
                request: order.request.filter(|it| is_request_id(it)).map(Into::into),
                call: None,
            });
            pay(core, number, order.ok_or(Why::NotAnAmount), to_app(number));
            run(core);
        }
        /// What the person said to `wallet_agree`.
        pub fn wallet_agreed(core: &mut Core, number: u32, yes: bool) {
            if let Some((_, step, at)) = core.money.wallet.agreeing.take_if(|it| it.0 == number) {
                with(core, |it, now| it.hear(step, at, Ok(Json::Bool(yes)), now));
            }
        }
        /// Has a text signed by the wallet in use. `wallet_message_result` has the reply, `money_did` any error.
        pub fn wallet_sign_text(core: &mut Core, number: u32, text: &str) {
            let now = core.now;
            match core.money.wallet.payments.as_mut().ok_or(Why::NoWallet).and_then(|it| it.sign_text(text, now)) {
                Ok(id) => drop(core.money.wallet.asked.insert(id, (number, to_app(number)))),
                Err(why) => to_app(number)(core, Err(no(why))),
            }
            run(core);
        }
        /// Asks what the wallet in use has of a coin: `money_did` has it, in digits.
        pub fn wallet_ask_held(core: &mut Core, number: u32, coin: &str) {
            if let Some(coin) = Asset::of(coin) {
                with(core, |it, now| it.ask_held(number, coin, now));
            }
        }

        /// A payment card came on a screen, or left it. While it is there it is held to the chain.
        pub fn card_shown(core: &mut Core, words: &str, on: bool) {
            if let Some(card) = Payment::read(words) {
                with(core, |it, now| it.show(card, on, now));
            }
        }
        /// A friend shared an address in a message written at `at`.
        pub fn friend_address(core: &mut Core, id: &str, words: &str, at: i64) {
            let Some(card) = Address::read(words) else { return };
            let wallet = &mut core.money.wallet;
            if wallet.book.learn(id, card, at) {
                wallet.new_friends.push(id.into());
                let kept = wallet.book.friends_to_keep();
                core.keep(FRIENDS, kept);
            }
        }
        /// This account shared an address as its own.
        pub fn own_address_shared(core: &mut Core, address: &str) {
            if core.money.wallet.book.share(address) {
                let kept = core.money.wallet.book.mine_to_keep();
                core.keep(MINE, kept);
            }
        }

        /// The line that `wallet_dial` asked for is open.
        pub fn wallet_opened(core: &mut Core, line: u32) {
            on_line(core, line, |it, now| it.line(now, |line| line.opened(now)));
            core.money.wallet.is_open |= line == core.money.wallet.line;
        }
        /// It is closed, or never opened; with `turned_away` the other end wouldn't have it.
        pub fn wallet_closed(core: &mut Core, line: u32, code: Option<u32>, turned_away: bool) {
            let was_open = core.money.wallet.is_open && line == core.money.wallet.line;
            on_line(core, line, |it, now| {
                it.line(now, |line| match was_open {
                    true => line.closed(code.and_then(|it| it.try_into().ok()), now),
                    false => line.not_opened(turned_away, now),
                });
            });
        }
        pub fn wallet_heard(core: &mut Core, line: u32, words: &str) {
            on_line(core, line, |it, now| it.line(now, |line| line.heard(words, now)));
        }
    }
    watch {
        pub fn wallet(core: &Core) -> WalletNow {
            core.money.wallet.shown()
        }
    }
    feed {
        /// All of it first, and then what changed.
        pub fn wallet_news(core: &Core, first: bool) -> Option<WalletNews> {
            let it = &core.money.wallet;
            let payments = it.payments.as_ref()?;
            let friend = |(id, card, at): (&str, &Address, i64)| FriendAddress {
                id: id.into(),
                address: card.address.clone(),
                chains: card.chains.clone(),
                at,
            };
            let is_new = |id: &str| first || it.new_friends.iter().any(|one| one == id);
            let friends: Vec<_> = it.book.all().filter(|one| is_new(one.0)).map(friend).collect();
            let is_new = |claim: &str| first || it.new_cards.iter().any(|one| one == claim);
            let cards = payments.cards().filter(|one| is_new(one.0)).map(|(claim, stands)| CardStands { claim: claim.into(), stands: stands.into() });
            let cards: Vec<_> = cards.collect();
            (first || !cards.is_empty() || !friends.is_empty()).then_some(WalletNews { cards, friends })
        }
    }
}

fn read_typed(it: Result<String, Why>) -> Typed {
    match it {
        Ok(it) => Typed { it: Some(it), no: None, said: String::new() },
        Err(why) => {
            let (no, said) = no(why);
            Typed { it: None, no: Some(no), said }
        }
    }
}

impl CardSeen {
    fn of(card: &Card) -> Self {
        let mut it = Self {
            kind: CardKind::Ask,
            address: String::new(),
            chains: Vec::new(),
            coin: String::new(),
            amount: String::new(),
            note: String::new(),
            hash: String::new(),
            request: String::new(),
            claim: String::new(),
        };
        let mut money = |of: &Money| {
            (it.address, it.coin, it.amount, it.note) = (of.to.clone(), of.asset.id(), of.value.digits(), of.note.clone());
        };
        match card {
            Card::Ask => {}
            Card::Address(card) => (it.kind, it.address, it.chains) = (CardKind::Address, card.address.clone(), card.chains.clone()),
            Card::Payment(card) => {
                money(&card.money);
                (it.kind, it.hash, it.claim) = (CardKind::Payment, card.hash.clone(), claim_of(card));
                it.request = card.request.clone().unwrap_or_default();
            }
            Card::Request(card) => {
                money(&card.money);
                (it.kind, it.request) = (CardKind::Request, card.id.clone());
            }
        }
        it
    }
    fn card(self) -> Option<Card> {
        if self.kind == CardKind::Ask {
            return Some(Card::Ask);
        }
        let to = read_payee(&self.address)?;
        if self.kind == CardKind::Address {
            return Some(Card::Address(Address { address: to, chains: self.chains }));
        }
        let value = Amount::read(&self.amount).filter(|it| !it.is_zero())?;
        let money = Money { asset: Asset::of(&self.coin)?, value, to, note: tidy_note(&self.note) };
        let request = Some(self.request).filter(|it| is_request_id(it));
        Some(match self.kind {
            CardKind::Payment => Card::Payment(Payment { money, hash: read_hash(&self.hash)?, request }),
            _ => Card::Request(Request { money, id: request? }),
        })
    }
}

#[derive(Default)]
pub struct Wallet {
    /// None until it begins.
    payments: Option<Payments>,
    pub own: Option<String>,
    book: Book,
    /// The device's store of secrets could be read, and so may be written.
    may_keep: bool,
    /// What is still to be done, in its order: nothing while the store writes.
    todo: VecDeque<Do>,
    is_keeping: bool,
    /// Who waits for each payment and signature, and the app's number for it.
    asked: HashMap<i64, (u32, Then)>,
    /// What the person is asked: by the app's number, and where the answer goes.
    agreeing: Option<(u32, u64, usize)>,
    /// The number of the line dialled last, and whether it is open.
    line: u32,
    is_open: bool,
    problem: Option<Why>,
    new_cards: Vec<String>,
    new_friends: Vec<String>,
}

impl Wallet {
    pub fn next(&self) -> Option<i64> {
        self.payments.as_ref()?.next()
    }
    pub fn settle(&mut self) {
        self.new_cards.clear();
        self.new_friends.clear();
    }
    fn shown(&self) -> WalletNow {
        let session = self.payments.as_ref().and_then(|it| it.connect.session());
        let peer = session.map(|it| WalletPeer {
            topic: it.topic.clone(),
            name: it.peer.name.clone(),
            url: it.peer.url.clone(),
            about: it.peer.about.clone(),
            icon: it.peer.icon.clone(),
            opens: !it.peer.link.is_empty(),
        });
        let place = self.payments.as_ref().and_then(Payments::place);
        let line = self.payments.as_ref().map(|it| &it.connect);
        let asking = line.and_then(connect::Connect::asking);
        let (problem, problem_said) = self.problem.clone().map(no).unzip();
        WalletNow {
            begun: self.payments.is_some(),
            set_up: line.is_some_and(connect::Connect::is_set_up),
            uses_own: self.payments.as_ref().is_some_and(Payments::uses_own),
            peer,
            chain: place.as_ref().map(|it| it.0.id),
            address: place.map(|it| it.1),
            link: line.and_then(connect::Connect::link),
            problem,
            problem_said: problem_said.unwrap_or_default(),
            asking,
            opens: line.and_then(|it| it.wallet_link(asking)),
            sending: self.payments.as_ref().is_some_and(Payments::is_sending),
        }
    }
}

/// Does something with the payments, once the wallet has begun, and then what they want done.
fn with(core: &mut Core, act: impl FnOnce(&mut Payments, i64)) {
    let now = core.now;
    if let Some(it) = &mut core.money.wallet.payments {
        act(it, now);
    }
    run(core);
}
/// The same for what comes of a line, where that is still the one.
fn on_line(core: &mut Core, line: u32, act: impl FnOnce(&mut Payments, i64)) {
    if line == core.money.wallet.line {
        with(core, act);
    }
}

pub fn tick(core: &mut Core) {
    with(core, Payments::tick);
}

/// What came of something: what there is to say of it, or why it didn't happen, or not as it was to.
pub type Did = Result<String, (MoneyNo, String)>;
pub type Then = Box<dyn FnOnce(&mut Core, Did) + Send>;

/// Tells the app what came of what it asked for under this number; under 0 it asked for nothing.
pub fn to_app(number: u32) -> Then {
    Box::new(move |core, did| match did {
        _ if number == 0 => {}
        Ok(said) => money_did(core, number, None, &said),
        Err((no, said)) => money_did(core, number, Some(no), &said),
    })
}

/// Has a payment made. `number`: by which the app knows it, and shows what will be signed.
pub fn pay(core: &mut Core, number: u32, order: Result<Order, Why>, then: Then) {
    let now = core.now;
    let paid = order.and_then(|order| core.money.wallet.payments.as_mut().ok_or(Why::NoWallet)?.send(order, now));
    match paid {
        Ok(id) => drop(core.money.wallet.asked.insert(id, (number, then))),
        Err(why) => then(core, Err(no(why))),
    }
}

/// Tells whoever waits for it, once.
fn done(core: &mut Core, id: i64, did: Did) {
    if let Some((_, then)) = core.money.wallet.asked.remove(&id) {
        then(core, did);
    }
}

/// Does what is to be done, one after another, until the store has to write first.
pub fn work(core: &mut Core) {
    loop {
        let wallet = &mut core.money.wallet;
        if let Some(it) = &mut wallet.payments {
            wallet.todo.extend(it.take());
        }
        if wallet.is_keeping {
            return;
        }
        let Some(one) = wallet.todo.pop_front() else { return };
        act(core, one);
    }
}

fn act(core: &mut Core, what: Do) {
    match what {
        Do::Keep(text) => {
            if core.money.wallet.may_keep {
                core.money.wallet.is_keeping = true;
                // A store that takes nothing holds nothing up: the wallet is then this run's alone.
                keep_secret(core, "wallet", &text, |core, _| {
                    core.money.wallet.is_keeping = false;
                    run(core);
                });
            }
        }
        Do::KeepPaid(text) => core.keep(PAID, text),
        Do::Ask(step, at, Ask::Agree(quote)) => agree(core, step, at, &quote),
        Do::Ask(step, at, what) => {
            let own = core.money.wallet.own.clone();
            ask(core, what, own.as_deref(), Box::new(move |core, said| with(core, |it, now| it.hear(step, at, said, now))));
        }
        Do::Payment(id, State::Sent(hash)) => {
            let is_written = matches!(core.money.wallet.todo.front(), Some(Do::Write { id: next, .. }) if *next == id);
            if !is_written {
                done(core, id, Ok(hash));
            }
        }
        Do::Write { id, hash, chat, card } => wallet_write(core, &chat, &card, move |core, went| {
            done(core, id, if went == Some(true) { Ok(hash) } else { Err((MoneyNo::Unwritten, hash)) });
            run(core);
        }),
        Do::Payment(id, State::Unsure) => {
            // A connected wallet that says yes later still pays. Its hash is known only then.
            let hash = core.money.wallet.payments.as_ref().and_then(|it| it.hash(id));
            done(core, id, Err(hash.map_or_else(|| no(Why::NoAnswer), |hash| (MoneyNo::Unsure, hash))));
        }
        Do::Payment(id, State::Over(why)) => done(core, id, Err(no(why))),
        Do::Payment(_, State::Asked | State::Stands(_)) => {}
        Do::Signed(id, signed) => match signed {
            Ok(it) => {
                if let Some((number, _)) = core.money.wallet.asked.remove(&id)
                    && number != 0
                {
                    crate::running::wallet_message_result(core, number, it.chain, &it.address, &it.signature);
                }
            }
            Err(why) => done(core, id, Err(no(why))),
        },
        Do::Holds(number, held) => to_app(number)(core, held.map(Amount::digits).map_err(no)),
        Do::Card(claim, _) => core.money.wallet.new_cards.push(claim),
        Do::Line(what) => line(core, what),
    }
}

/// Shows the person what will be signed. With nobody to ask, the answer is no.
fn agree(core: &mut Core, step: u64, at: usize, quote: &Quote) {
    let Some(number) = core.money.wallet.asked.get(&quote.id).map(|it| it.0) else {
        return with(core, |it, now| it.hear(step, at, Ok(Json::Bool(false)), now));
    };
    core.money.wallet.agreeing = Some((number, step, at));
    let shown = &quote.shown;
    let asked = PaymentAsked {
        coin: shown.asset.id(),
        to: shown.to.clone(),
        amount: shown.value.digits(),
        fee: quote.fee.digits(),
        most_fee: quote.tx.most_fee().unwrap_or_default().digits(),
        held: quote.held.digits(),
        what: shown.what.into(),
    };
    wallet_agree(core, number, asked);
}

fn line(core: &mut Core, what: connect::Do) {
    let wallet = &mut core.money.wallet;
    match what {
        connect::Do::Dial(url) => {
            wallet.line += 1;
            wallet.is_open = false;
            let line = wallet.line;
            wallet_dial(core, line, &url);
        }
        connect::Do::Say(words) => {
            let line = wallet.line;
            wallet_say(core, line, &words);
        }
        connect::Do::HangUp => {
            let line = wallet.line;
            wallet_hang_up(core, line);
        }
        connect::Do::NotConnected(why) => wallet.problem = Some(why),
        connect::Do::Changed | connect::Do::Answer(..) => {}
    }
}

#[cfg(test)]
mod device_tests {
    use super::*;

    #[test]
    fn original_wallet_in_delayed_response() {
        use crate::money::payments::Signed;
        use crate::running::{QUESTIONS, tests::Device};
        use crate::wire::{In, Take};

        // Replay an inert completion. No wallet or signing operation is involved.
        let mut host = Device::new([]);
        let reply = Signed { chain: MONAD.id, address: "original".into(), signature: "placeholder".into() };
        host.turn(|core| {
            core.money.wallet.asked.insert(42, (7, to_app(7)));
            core.money.wallet.own = Some("new selection".into());
            act(core, Do::Signed(42, Ok(reply.clone())));
            act(core, Do::Signed(42, Ok(reply)));
        });
        let events: Vec<_> = host.asked.iter().filter(|it| QUESTIONS[it.question as usize].name == "wallet_message_result").collect();
        assert_eq!(events.len(), 1);
        let data = &mut In::new(&events[0].given);
        assert_eq!(u32::take(data), Some(7));
        assert_eq!(i64::take(data), Some(MONAD.id));
        assert_eq!(String::take(data).as_deref(), Some("original"));
        assert_eq!(String::take(data).as_deref(), Some("placeholder"));
    }

    #[test]
    fn setup_and_failure_flags_match_the_old_wallet() {
        let trace = Json::read(include_str!("../../vectors/wallet_host_v1.json")).unwrap();
        for row in trace.list().unwrap() {
            match row.list().unwrap() {
                [os, project, agent, kind, app] => {
                    let setup = wallet_setup(os.str().unwrap(), "project");
                    assert_eq!(Some(setup.project.as_str()), project.str());
                    assert_eq!(Some(setup.agent.as_str()), agent.str());
                    assert_eq!(Some(setup.kind.as_str()), kind.str());
                    assert_eq!(Some(setup.app.as_str()), app.str());
                    assert_eq!(setup.phone, !setup.kind.is_empty());
                }
                [operation, no, unsure, reconnect] => {
                    let result =
                        wallet_failure(WalletOperation::named(operation.str().unwrap()).unwrap(), MoneyNo::named(no.str().unwrap()).unwrap());
                    // A transfer can still complete after the session ends.
                    if operation.str() == Some("peer") && no.str() == Some("ended") {
                        assert_eq!(unsure.bool(), Some(false));
                        assert!(result.unsure);
                    } else {
                        assert_eq!(Some(result.unsure), unsure.bool(), "{row}");
                    }
                    assert_eq!(Some(result.reconnect), reconnect.bool(), "{row}");
                }
                _ => panic!(),
            }
        }
    }

    #[test]
    fn keys_follow_the_latest_account_and_holds_follow_the_pages() {
        assert!(!wallet_accept_key(2, 3, Some("other"), Some("mine")));
        assert!(!wallet_accept_key(3, 3, Some("mine"), Some("mine")));
        assert!(wallet_accept_key(3, 3, None, Some("mine")));
        assert_eq!(wallet_holds(0, false, true).show, None);
        assert_eq!(wallet_holds(0, true, false).count, 1);
        assert_eq!(wallet_holds(1, false, true).show, Some(false));
        assert_eq!(wallet_access(true, true, true, true, Some("link")).opens, None);
        assert_eq!(wallet_balance_coin(Some(143), Some("mine"), 143, None), Some("143".into()));
        assert_eq!(wallet_balance_coin(Some(143), Some("mine"), 143, Some("143:usdc")), Some("143:usdc".into()));
        assert_eq!(wallet_balance_coin(Some(143), None, 143, None), None);
        assert_eq!(wallet_balance_coin(Some(143), Some("mine"), 10143, None), None);
        assert!(wallet_relay_fault(MoneyNo::Stardust));
        assert!(!wallet_relay_fault(MoneyNo::NoAnswer));
        assert!(!wallet_can_pay(true, false));
        assert!(wallet_receipt("hash", "chat", None).unwrap().written);
        assert!(!wallet_receipt("hash", "chat", Some(MoneyNo::Unwritten)).unwrap().written);
        assert_eq!(wallet_receipt("hash", "chat", Some(MoneyNo::Unsure)), None);
    }
}
