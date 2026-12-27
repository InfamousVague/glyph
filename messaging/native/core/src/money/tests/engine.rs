//! The money of a whole core: what it asks of whoever runs it, in which order, and what it has them know.
use super::super::cards::Card;
use super::super::chain::{Asset, MON, STARDUST, STARDUST_TOKEN, TEST_MON};
use super::super::connect;
use super::super::holders::{NameStands, name_ask_holding, name_compare};
use super::super::outside::{MoneyRelay, WebHeader, WebSaid};
use super::super::spending::*;
use super::super::tx::{hexed, keccak};
use super::super::wallet::*;
use super::connect::{Back, Phone};
use super::*;
use crate::circles::record_tests::who;
use crate::circles::{circles_begin, circles_sign_in};
use crate::json;
use crate::running::tests::Device;
use crate::running::{Core, QUESTIONS, signed_in};
use crate::time::{DAY, MINUTE, SECOND};
use crate::wire::{In, Out, Put, Take};
use std::collections::{BTreeMap, HashMap};

const ME: &str = "u1234";

/// Whoever runs the core: a chain, the relay, a store of secrets, a person, and a wallet on a phone.
pub struct Host {
    pub device: Device,
    /// What the chain says to each question, and to a call of a contract by how its data begins.
    pub chain: BTreeMap<String, Json>,
    /// What the relay says under each path.
    pub relay: BTreeMap<String, Json>,
    pub hub: String,
    phone: Phone,
    pub store: Option<String>,
    /// The questions that aren't answered now.
    pub slow: Vec<&'static str>,
    agrees: Option<bool>,
    writes: bool,
    pub shown: Vec<PaymentAsked>,
    pub cards: Vec<(String, String)>,
    /// All that was asked and told, in its order, by name; a question to the chain by its method, and to the relay by path.
    pub log: Vec<String>,
    /// What came of what was asked for, by its number.
    pub did: HashMap<u32, (Option<MoneyNo>, String)>,
    /// Everything else that was told, with what was given.
    pub told: Vec<(String, Vec<u8>)>,
    pub requests: Vec<(String, Vec<WebHeader>, Option<String>)>,
    pub signed: Vec<Vec<u8>>,
    /// The circles of a member, as they are kept, where there are any.
    circles: String,
}

impl Host {
    pub fn new() -> Self {
        let chain = [
            ("eth_getTransactionCount", "0x7"),
            ("eth_maxPriorityFeePerGas", "0x2"),
            ("eth_getBalance", "0xde0b6b3a7640000"),
            ("eth_getCode", "0x"),
            ("eth_estimateGas", "0xc350"),
            ("0x70a08231", "0x00000000000000000000000000000000000000000000021e19e0c9bab2400000"),
            ("eth_blockNumber", "0x64"),
            ("eth_sendRawTransaction", HASH),
        ];
        let mut chain: BTreeMap<_, Json> = chain.into_iter().map(|(method, said)| (method.to_owned(), said.into())).collect();
        chain.insert("eth_getBlockByNumber".into(), json!({"baseFeePerGas": "0x64"}));
        chain.insert("eth_getTransactionByHash".into(), Json::Null);
        let mut device = Device::new([]);
        device.now = NOW;
        let mut it = Self {
            device,
            chain,
            relay: BTreeMap::new(),
            hub: "wss://satellite.im/hub".into(),
            phone: Phone::new(),
            store: Some(String::new()),
            slow: vec![],
            agrees: Some(true),
            writes: true,
            shown: vec![],
            cards: vec![],
            log: vec![],
            did: HashMap::new(),
            told: vec![],
            requests: vec![],
            signed: vec![],
            circles: String::new(),
        };
        it.begin();
        it.log.clear();
        it
    }
    /// One of someone who is in a circle that costs something.
    pub fn in_a_circle(kept: &str) -> Self {
        let mut it = Self::new();
        it.circles = kept.into();
        it.begin();
        it.log.clear();
        it
    }
    /// The app opens: with what was kept, and nothing else.
    pub fn begin(&mut self) {
        self.device.open_again();
        let (store, setup) = (self.store.clone(), setup());
        self.device.turn(|core| signed_in(core, ME));
        if !self.circles.is_empty() {
            self.device.know("circles", &self.circles);
            self.device.open_again();
            self.device.turn(|core| circles_begin(core, Some(""), "phone", true));
            self.device.turn(|core| circles_sign_in(core, Some(&who("member").1), "Me"));
        }
        self.turn(|core| wallet_begin(core, store.as_deref(), &setup.project, &setup.agent, "", ""));
        self.turn(|core| wallet_own(core, Some(OWN)));
    }
    pub fn turn<T>(&mut self, what: impl FnOnce(&mut Core) -> T) -> T {
        let said = self.device.turn(what);
        self.look();
        said
    }
    fn look(&mut self) {
        while let Some(at) = self.device.asked.iter().position(|it| !self.slow.contains(&QUESTIONS[it.question as usize].name)) {
            let asked = self.device.asked.remove(at);
            self.hear(QUESTIONS[asked.question as usize].name, asked.ticket, &asked.given);
        }
    }
    pub fn wait(&mut self, ms: i64) {
        let until = self.device.now + ms;
        let mut again = 0;
        while let Some(at) = self.device.wake.filter(|at| *at <= until) {
            again = if at > self.device.now { 0 } else { again + 1 };
            assert!(again < 5, "it wakes again and again: {:?}", self.log);
            self.device.now = self.device.now.max(at);
            self.turn(|_| ());
        }
        self.device.now = until;
    }
    fn answer(&mut self, ticket: u32, said: &impl Put) {
        self.device.answer(ticket, Some(&written(said)));
    }
    fn hear(&mut self, name: &str, ticket: u32, given: &[u8]) {
        let from = &mut In::new(given);
        match name {
            "chain_ask" => {
                let (server, straight, body) = (text_of(from), bool::take(from).unwrap(), Json::read(&text_of(from)).unwrap());
                assert!(server.starts_with("https://"));
                let method = body.get_str("method").unwrap();
                let data = at(&body, "params").list().unwrap().first().and_then(|it| it.get_str("data"));
                let key = data.filter(|_| method == "eth_call").map_or(method, |data| &data[..10]).to_owned();
                self.log.push(if straight { format!("straight {key}") } else { key.clone() });
                let said = self.chain.get(&key).map(|said| json!({"result": said.clone()}));
                let body = said.unwrap_or_else(|| json!({"error": json!({"message": "Not here."})})).to_string().into_bytes();
                self.answer(ticket, &WebSaid { status: 200, body, passed: Some("chain".into()) });
            }
            "money_relay" => self.answer(ticket, &MoneyRelay { hub: self.hub.clone(), id: ME.into(), key: [&[2][..], &[0; 32]].concat() }),
            "sign" => {
                text_of(from);
                self.signed.push(Vec::take(from).unwrap());
                self.answer(ticket, &vec![0u8; 64]);
            }
            "web_ask" => {
                let (url, headers) = (text_of(from), Vec::take(from).unwrap());
                let body = maybe(from);
                let path = url.split_once("/stardust").unwrap().1.split('?').next().unwrap().to_owned();
                self.log.push(format!("relay {path}"));
                self.requests.push((url, headers, body));
                match self.relay.get(&path).map(|said| said.to_string().into_bytes()) {
                    Some(body) => self.answer(ticket, &WebSaid { status: 200, body, passed: None }),
                    None => self.device.answer(ticket, None),
                }
            }
            "wallet_sign" => {
                let by = text_of(from);
                self.log.push("sign".into());
                let hash = Vec::<u8>::take(from).unwrap().try_into().unwrap();
                let signature = (by == OWN).then(|| unhex(&text(&signed(&hash))[2..]).unwrap());
                self.device.answer(ticket, signature.map(|it| written(&it)).as_deref());
            }
            "keep_secret" => {
                assert_eq!(text_of(from), "wallet");
                self.log.push("keep".into());
                self.store = Some(text_of(from));
                self.answer(ticket, &true);
            }
            "wallet_agree" => {
                let number = u32::take(from).unwrap();
                self.log.push("agree".into());
                self.shown.push(PaymentAsked::take(from).unwrap());
                if let Some(yes) = self.agrees {
                    self.device.turn(|core| wallet_agreed(core, number, yes));
                }
            }
            "wallet_write" => {
                self.log.push("write".into());
                self.cards.push((text_of(from), text_of(from)));
                let writes = self.writes;
                self.answer(ticket, &writes);
            }
            "money_did" => {
                let number = u32::take(from).unwrap();
                let did = (maybe(from), text_of(from));
                assert!(self.did.insert(number, did).is_none(), "told once");
            }
            "wallet_dial" => {
                let line = u32::take(from).unwrap();
                let url = text_of(from);
                self.line(line, &connect::Do::Dial(url));
            }
            "wallet_say" => {
                let line = u32::take(from).unwrap();
                let words = text_of(from);
                self.log.push("say".into());
                self.line(line, &connect::Do::Say(words));
            }
            _ => self.told.push((name.into(), given.to_vec())),
        }
        assert!(name != "money_did" || from.finished());
    }
    fn line(&mut self, line: u32, what: &connect::Do) {
        for back in self.phone.hear(what) {
            self.device.turn(|core| match back {
                Back::Opened => wallet_opened(core, line),
                Back::NotOpened => wallet_closed(core, line, None, false),
                Back::Heard(words) => wallet_heard(core, line, &words),
            });
        }
    }

    fn pay(&mut self, number: u32, coin: &Asset, amount: &str, chat: &str) {
        let coin = coin.id();
        self.turn(|core| wallet_pay(core, number, PaymentOrder { coin: &coin, to: MAYA, amount, chat, note: "lunch", request: None }));
    }
    pub fn did(&mut self, number: u32) -> Option<(Option<MoneyNo>, String)> {
        self.did.remove(&number)
    }
    pub fn now(&self) -> WalletNow {
        wallet(&self.device.core)
    }
    pub fn told(&self, name: &str) -> Vec<&[u8]> {
        self.told.iter().filter(|it| it.0 == name).map(|it| &*it.1).collect()
    }
    fn at(&self, what: &str) -> usize {
        self.log.iter().position(|it| it == what).unwrap_or_else(|| panic!("no {what} in {:?}", self.log))
    }
}

/// Something that may not be there.
pub fn maybe<'a, T: Take<'a>>(from: &mut In<'a>) -> Option<T> {
    <Option<T> as Take>::take(from).unwrap()
}
fn written(said: &impl Put) -> Vec<u8> {
    let mut out = Out::default();
    said.put(&mut out);
    out.0
}
fn text_of(from: &mut In) -> String {
    String::take(from).unwrap()
}

#[test]
fn a_payment_is_on_the_store_before_the_chain_hears_of_it() {
    let mut host = Host::new();
    host.slow = vec!["keep_secret"];
    host.pay(1, &TEST_MON, "1000", "@maya");
    assert_eq!((host.at("agree") < host.at("sign"), host.log.last().unwrap().as_str()), (true, "sign"));
    // However much happens meanwhile, it waits for the store.
    host.turn(|core| wallet_use_own(core, true));
    host.wait(59 * SECOND);
    assert!(!host.log.iter().any(|it| it == "eth_sendRawTransaction") && host.did.is_empty() && host.cards.is_empty());
    host.slow.clear();
    host.turn(|_| ());
    assert!(host.at("keep") < host.at("eth_sendRawTransaction") && host.at("eth_sendRawTransaction") < host.at("write"));
    let hash = host.did(1).unwrap();
    assert_eq!(hash.0, None);
    let Some(Card::Payment(card)) = Card::read(&host.cards[0].1) else { panic!() };
    assert_eq!((host.cards[0].0.as_str(), &card.hash, card.money.to.as_str(), card.money.value), ("@maya", &hash.1, MAYA, 1000.into()));

    // A store that says nothing for a minute holds nothing up for good.
    let mut host = Host::new();
    host.slow = vec!["keep_secret"];
    host.pay(1, &TEST_MON, "1000", "");
    host.wait(2 * MINUTE);
    assert_eq!(host.did(1).unwrap().0, None);
}

#[test]
fn a_person_is_shown_what_is_signed_and_can_take_their_time() {
    let mut host = Host::new();
    host.agrees = None;
    host.pay(1, &STARDUST, "5000000000000000000", "");
    let shown = host.shown.pop().unwrap();
    assert_eq!((shown.coin, shown.to, shown.amount, shown.what), (STARDUST.id(), MAYA.into(), "5000000000000000000".into(), String::new()));
    assert_eq!((shown.fee, shown.most_fee, shown.held), ("5610000".into(), "11110000".into(), "1000000000000000000".into()));
    assert!(host.now().sending);
    host.pay(2, &TEST_MON, "1", "");
    assert_eq!(host.did(2), Some((Some(MoneyNo::Busy), String::new())));
    host.wait(10 * MINUTE);
    host.turn(|core| wallet_agreed(core, 2, true));
    assert!(host.did.is_empty() && !host.log.iter().any(|it| it == "sign"));
    host.turn(|core| wallet_agreed(core, 1, false));
    assert_eq!(host.did(1), Some((Some(MoneyNo::Declined), String::new())));
    assert!(!host.log.iter().any(|it| it == "sign" || it == "keep"));
    // Nor does a yes to what was over long ago sign anything.
    host.turn(|core| wallet_agreed(core, 1, true));
    assert!(!host.now().sending && !host.log.iter().any(|it| it == "sign"));

    host.chain.insert("0x70a08231".into(), "0x4".into());
    host.pay(3, &STARDUST, "5", "");
    assert_eq!(host.did(3), Some((Some(MoneyNo::TooMuch), "4".into())));
    host.chain.remove("eth_getTransactionCount");
    host.pay(4, &TEST_MON, "5", "");
    assert_eq!(host.did(4), Some((Some(MoneyNo::Refused), "Not here.".into())));
}

#[test]
fn an_app_that_closed_on_the_way_goes_on_and_pays_nothing_twice() {
    let mut host = Host::new();
    host.chain.remove("eth_sendRawTransaction");
    host.chain.remove("eth_getTransactionByHash");
    host.pay(1, &TEST_MON, "1000", "@maya");
    let (no, hash) = host.did(1).unwrap();
    assert_eq!((no, host.cards.len()), (Some(MoneyNo::Unsure), 0));
    // Its card is written once the chain has it, in whichever run of the app that is, and once.
    host.log.clear();
    host.begin();
    host.wait(MINUTE);
    host.chain.insert("eth_getTransactionByHash".into(), json!({"from": OWN, "to": MAYA, "value": "0x3e8"}));
    host.chain.insert("eth_getTransactionReceipt".into(), json!({"status": "0x1", "blockNumber": "0x1", "logs": json!([])}));
    host.wait(MINUTE);
    assert!(host.cards.len() == 1 && host.cards[0].1.contains(&hash));
    host.begin();
    host.wait(DAY);
    assert_eq!((host.cards.len(), host.did.len(), host.device.wake), (1, 0, None));
    assert!(!host.log.iter().any(|it| ["sign", "agree", "eth_sendRawTransaction"].contains(&&**it)));
}

#[test]
fn a_store_that_could_not_be_read_is_not_written_over() {
    let mut host = Host::new();
    let kept = host.store.replace("what it had".into()).unwrap();
    assert!(kept.contains("seed"), "{kept}");
    host.store = None;
    host.log.clear();
    host.begin();
    host.pay(1, &TEST_MON, "1000", "");
    host.turn(|core| wallet_use_own(core, true));
    assert_eq!((host.did(1).unwrap().0, host.store.is_none()), (None, true));
}

#[test]
fn a_wallet_connects_and_is_asked_and_its_line_rests_when_nobody_looks() {
    let mut host = Host::new();
    host.turn(|core| wallet_shown(core, true));
    host.device.turn(wallet_connect);
    host.phone.scan(&host.now().link.unwrap());
    host.look();
    let now = host.now();
    assert_eq!((now.peer.map(|it| (it.name, it.opens)), now.link, now.uses_own), (Some(("Test Wallet".into(), true)), None, false));
    assert_eq!((now.chain, now.address.as_deref()), (Some(143), Some(super::connect::WALLET)));

    host.phone.says = Some(("result", HASH.into()));
    host.writes = false;
    host.pay(1, &MON, "5", "@maya");
    assert_eq!(host.did(1), Some((Some(MoneyNo::Unwritten), HASH.into())));
    host.phone.says = None;
    host.pay(2, &MON, "5", "@maya");
    assert!(host.now().asking.is_some() && host.now().opens.unwrap().contains("requestId="));
    host.turn(wallet_stop_waiting);
    assert_eq!((host.did(2), host.now().asking), (Some((Some(MoneyNo::NoAnswer), String::new())), None));
    host.phone.says = Some(("error", json!({"code": 5000, "message": "User rejected."})));
    host.turn(|core| wallet_sign_text(core, 3, "words"));
    assert_eq!(host.did(3), Some((Some(MoneyNo::Declined), String::new())));

    host.wait(MINUTE);
    assert_eq!(host.told("wallet_hang_up").len(), 0);
    host.turn(|core| wallet_shown(core, false));
    host.wait(MINUTE);
    assert_eq!(host.told("wallet_hang_up").len(), 1);
    // The same wallet is there when the app opens again, and what is no news of an old line is let be.
    host.begin();
    assert!(host.now().peer.is_some());
    host.turn(|core| wallet_heard(core, 0, "{}"));
    host.turn(wallet_disconnect);
    assert!(host.now().peer.is_none() && host.now().uses_own);
}

#[test]
fn stardust_is_linked_spent_and_told_once() {
    let mut host = Host::new();
    let hold = json!({"wallet": MAYA, "feeBps": 500, "refundDays": 7, "tip": json!([1, 1000]), "dm": json!([5, 1000])});
    let info = json!({"on": true, "signer": MAYA, "v2": json!({"chain": 10143, "token": STARDUST_TOKEN, "hold": hold})});
    host.relay.insert(String::new(), info);
    host.relay.insert("/wallet".into(), json!({"ok": true, "ready": 9, "moved": 4}));
    let said = |wallet: Json| json!({"chain": 10143, "token": STARDUST_TOKEN, "wallet": wallet, "balance": 100}).to_string();
    // With no wallet yet, this device's becomes the account's by itself, and the account is asked for again.
    host.turn(|core| stardust_said(core, &said(Json::Null)));
    assert_eq!((host.told("stardust_due").len(), host.told("stardust_linked").len()), (1, 1));
    host.turn(|core| stardust_said(core, &said(OWN.into())));
    assert!(stardust(&host.device.core).linked_here);

    let amount = "25000000000000000000";
    let message = json!({"from": OWN, "amount": amount, "nonce": "1", "deadline": NOW / 1000 + 600, "to": MAYA});
    let domain = json!({"name": "Stardust", "version": "2", "chainId": 10143, "verifyingContract": STARDUST_TOKEN});
    let typed = json!({"domain": domain, "primaryType": "Transfer", "message": message});
    host.relay.insert("/spend".into(), json!({"ok": true, "ask": "1".repeat(32), "n": 25, "typed": typed}));
    host.relay.insert("/sign".into(), json!({"ok": true, "tx": HASH}));
    let tip = StardustFor { on: StardustOn::Tip, id: &"e".repeat(32), to: "maya", wallet: None, of: &"f".repeat(64), gigabytes: 0 };
    host.turn(|core| stardust_spend(core, 7, tip, 25));
    assert!(host.did.is_empty());
    host.turn(|core| stardust_spent(core, &json!({"ask": "1".repeat(32), "state": "done", "tx": HASH}).to_string()));
    assert_eq!(host.did(7), Some((None, HASH.into())));
    let paid = |host: &Host| tips_paid(&host.device.core, true).unwrap();
    assert_eq!(paid(&host).iter().map(|it| (it.from.as_str(), it.count)).collect::<Vec<_>>(), [(ME, 25)]);

    // Where the relay counts it, that says which wallet is the account's.
    host.relay.insert("/list".into(), json!({"ok": true, "wallet": OWN.to_lowercase(), "free": 5}));
    host.turn(|core| stardust_said(core, ""));
    assert!(!stardust(&host.device.core).linked_here);
    host.turn(|core| stardust_standing(core, 9));
    assert!(stardust(&host.device.core).linked_here && !stardust(&host.device.core).linked_elsewhere);

    // Another account: what was asked for the first is over, and none of it is the other's.
    host.slow = vec!["web_ask"];
    let data = StardustFor { on: StardustOn::Data, id: &"d".repeat(32), to: "", wallet: None, of: "", gigabytes: 2 };
    host.turn(|core| stardust_spend(core, 8, data, 25));
    host.turn(|core| signed_in(core, "u9"));
    host.slow.clear();
    host.turn(|core| stardust_said(core, ""));
    assert_eq!(host.did(8), Some((Some(MoneyNo::Stardust), "unreachable".into())));
    let now = stardust(&host.device.core);
    assert!(!now.linked_here && !now.linking && now.hold.is_none() && paid(&host).is_empty());
}

#[test]
fn what_someone_says_they_paid_is_looked_up_once() {
    let mut host = Host::new();
    let held = |to: &str| json!({"ok": true, "id": "p1", "from": "sam", "to": to, "n": 5, "state": "held", "until": 9});
    host.relay.insert("/dm".into(), held(ME));
    host.turn(|core| first_message_look(core, 0, "sam", "p1"));
    let paid =
        |host: &Host| stardust(&host.device.core).paid.iter().map(|it| (it.asker.clone(), it.paid.as_ref().map(|it| it.count))).collect::<Vec<_>>();
    assert_eq!(paid(&host), [("sam".into(), Some(5))]);
    // What stands behind nothing is remembered as that.
    host.turn(|core| first_message_look(core, 0, "eve", "p1"));
    assert_eq!(paid(&host), [("sam".into(), Some(5)), ("eve".into(), None)]);
    // A relay that wasn't reached said nothing.
    host.relay.remove("/dm");
    host.turn(|core| first_message_look(core, 0, "ann", "p1"));
    assert_eq!(paid(&host).len(), 2);
    host.relay.insert("/dm".into(), json!({"ok": true, "id": "p1", "from": "sam", "to": ME, "n": 5, "state": "refunded", "until": 9}));
    host.turn(|core| stardust_said(core, ""));
    host.turn(|core| answered_asker(core, "sam", "p1", false));
    assert_eq!(paid(&host), [("eve".into(), None), ("sam".into(), None)]);
}

#[test]
fn the_relay_is_asked_as_it_was() {
    for case in all("relay_requests") {
        let mut host = Host::new();
        host.hub = text(at(case, "hub")).into();
        if let Some(url) = case.get_str("price_of") {
            host.turn(|core| first_message_price(core, 1, "u1234"));
            assert_eq!(host.requests[0].0, url);
        } else if let Some(url) = case.get_str("tips") {
            host.turn(|core| tips_shown(core, vec![&"a".repeat(32), &"b".repeat(32)]));
            host.wait(SECOND);
            assert_eq!(host.requests[0].0, url);
        } else {
            let body = Json::read(text(at(case, "body"))).unwrap();
            let words = text(&list(at(case, "words"))[0]);
            host.device.now = words.split('\n').nth(3).unwrap().parse().unwrap();
            host.turn(|core| first_message_set_price(core, 1, number(at(&body, "n"))));
            let (url, headers, said) = &host.requests[0];
            assert_eq!((url.as_str(), said.as_deref(), &*host.signed[0]), (text(at(case, "url")), case.get_str("body"), words.as_bytes()));
            let headers = headers.iter().map(|it| (it.name.clone(), it.value.as_str().into())).collect();
            assert_eq!(Json::Map(json::Map(headers)), *at(case, "headers"));
        }
    }
}

#[test]
fn a_name_is_held_to_the_chain_and_not_to_the_relay() {
    let mut host = Host::new();
    let name = hex(&keccak(b"a name"));
    host.chain.insert("0xcf1d369e".into(), hexed(&[7; 32]).into());
    host.chain.insert("0xfdf545a4".into(), format!("0x{:064x}", 3).into());
    host.turn(|core| name_ask_holding(core, 1, ME));
    let from = &mut In::new(host.told("name_holding_said")[0]);
    assert_eq!((u32::take(from), maybe::<String>(from), i64::take(from)), (Some(1), Some("07".repeat(32)), Some(3)));
    host.chain.insert("0xfe6a9a8c".into(), format!("0x{:064x}{:0192x}", 96, 0).into());
    host.turn(|core| name_compare(core, 2, &name, ME, &[], None));
    let from = &mut In::new(host.told("name_compared")[0]);
    assert_eq!((u32::take(from), NameStands::take(from)), (Some(2), Some(NameStands::NotThere)));
    assert!(host.log.iter().all(|it| it == "relay " || it.starts_with("straight ")), "{:?}", host.log);
    host.chain.clear();
    host.turn(|core| name_ask_holding(core, 3, ME));
    assert_eq!(host.did(3).unwrap().0, Some(MoneyNo::Refused));
}
