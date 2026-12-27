//! The chains and coins the app knows, what a chain's servers are asked, and what their answers say. An answer is
//! whatever a server cares to send: what can't be read as what was asked is no answer.
use super::amount::{Amount, coins};
use super::tx::{call, word};
use crate::json;
use crate::json::Json;
use crate::signed::read_wallet;
use crate::text::units;

/// The gas that a plain transfer takes. A chain here is paid for the whole limit, so none more is asked for.
pub const PLAIN_GAS: u64 = 21_000;
/// How many blocks must stand on a transfer before it counts.
pub const DEEP: i64 = 3;

pub const NOWHERE: &str = "0x0000000000000000000000000000000000000000";

#[derive(Debug, PartialEq)]
pub struct Chain {
    pub id: i64,
    pub name: &'static str,
    /// Asked one after another, until one answers.
    pub servers: &'static [&'static str],
    /// The site that shows what is on it.
    pub explorer: &'static str,
}

pub static MONAD: Chain = Chain {
    id: 143,
    name: "Monad",
    servers: &["https://rpc.monad.xyz", "https://rpc1.monad.xyz", "https://rpc3.monad.xyz"],
    explorer: "https://monadscan.com",
};
pub static TESTNET: Chain =
    Chain { id: 10143, name: "Monad testnet", servers: &["https://testnet-rpc.monad.xyz"], explorer: "https://testnet.monadscan.com" };
/// The chain of the built-in wallet, of Stardust and of usernames.
pub static OWN: &Chain = &TESTNET;

impl Chain {
    /// The chain of that number; none for one this version doesn't know.
    pub fn of(id: i64) -> Option<&'static Self> {
        [&MONAD, &TESTNET].into_iter().find(|chain| chain.id == id)
    }
    /// As wallets name it.
    pub fn named(&self) -> String {
        format!("eip155:{}", self.id)
    }
}

/// A coin on one chain. The same coin on another is another.
#[derive(Debug, PartialEq)]
pub struct Asset {
    pub chain: &'static Chain,
    pub symbol: &'static str,
    pub name: &'static str,
    pub places: usize,
    /// The contract that keeps it; none for the chain's own coin.
    pub token: Option<&'static str>,
}

pub static MON: Asset = Asset { chain: &MONAD, symbol: "MON", name: "Monad", places: 18, token: None };
pub static USDC: Asset =
    Asset { chain: &MONAD, symbol: "USDC", name: "USD Coin", places: 6, token: Some("0x754704Bc059F8C67012fEd69BC8A327a5aafb603") };
pub static TEST_MON: Asset = Asset { chain: &TESTNET, symbol: "MON", name: "Monad", places: 18, token: None };
pub static STARDUST: Asset = Asset { chain: &TESTNET, symbol: "SDUST", name: "Stardust", places: 18, token: Some(STARDUST_TOKEN) };
pub const STARDUST_TOKEN: &str = "0xaeeA20c8B730bE209a62D8D82375662ac8A1D7ab";

/// What is asked of a wallet that is connected, and what the built-in one sends.
pub static CONNECTED: [&Asset; 2] = [&MON, &USDC];
pub static BUILT_IN: [&Asset; 2] = [&TEST_MON, &STARDUST];

impl Asset {
    pub fn all() -> impl Iterator<Item = &'static Self> {
        CONNECTED.into_iter().chain(BUILT_IN)
    }
    /// The one kept under `id`.
    pub fn of(id: &str) -> Option<&'static Self> {
        Self::all().find(|asset| asset.id() == id)
    }
    /// A chain's own coin, or the one its contract `token` keeps.
    pub fn on(chain: i64, token: Option<&str>) -> Option<&'static Self> {
        let same = |asset: &&Self| match (asset.token, token) {
            (Some(one), Some(other)) => one.eq_ignore_ascii_case(other),
            (one, other) => one.is_none() && other.is_none(),
        };
        Self::all().filter(|asset| asset.chain.id == chain).find(same)
    }
    pub fn id(&self) -> String {
        let chain = self.chain.id;
        if self.token.is_some() { format!("{chain}:{}", self.symbol.to_lowercase()) } else { chain.to_string() }
    }
    /// An amount of it, as cards say it.
    pub fn says(&self, amount: Amount) -> String {
        format!("{} {} on {}", coins(amount, self.places), self.symbol, self.chain.name)
    }
}

pub fn same_address(one: &str, other: &str) -> bool {
    one.eq_ignore_ascii_case(other)
}

/// An address that coins can be sent to, with its checksum.
pub fn read_payee(typed: &str) -> Option<String> {
    read_wallet(typed).filter(|it| it != NOWHERE)
}

/// The hash a transaction goes by.
pub fn read_hash(text: &str) -> Option<String> {
    let hash = units::trim(text).to_lowercase();
    super::tx::read_word(&hash).map(|_| hash)
}

/// How a chain is asked. Whoever answers for a wallet's payments learns the wallet, so those go through the relay, which
/// a chain's servers see in the device's place. Names are read straight from the chain, as it is the relay's own word on
/// them that is checked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    Relay,
    Straight,
}

/// Something asked of a chain.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub way: Way,
    pub chain: &'static Chain,
    pub method: &'static str,
    pub params: Json,
}

impl Question {
    pub fn body(&self) -> String {
        json!({"jsonrpc": "2.0", "id": 1, "method": self.method, "params": self.params.clone()}).to_string()
    }
}

/// What came of asking one server.
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    /// The chain said no, in these words.
    Refused(String),
    /// Nothing was heard, or nothing that can be read.
    Silent,
}

/// What a server's reply says. `passed`: the header by which a relay says that it asked (`x-relay-pass`).
pub fn read_reply(way: Way, status: u16, passed: Option<&str>, body: &[u8]) -> Result<Json, Fault> {
    let (most, from_chain) = match way {
        Way::Relay => (256 * 1024, passed == Some("chain")),
        Way::Straight => (512 * 1024, true),
    };
    let said =
        (from_chain && body.len() <= most).then(|| Json::read(&String::from_utf8_lossy(super::reply_bytes(body)))).flatten().ok_or(Fault::Silent)?;
    let error = said.get("error").filter(|error| !error.is_null());
    match said.get("result").filter(|_| status == 200 && error.is_none()) {
        Some(result) => Ok(result.clone()),
        None => Err(match error.and_then(|error| error.get_text("message")).as_deref().map(units::trim) {
            Some(words) if !words.is_empty() => Fault::Refused(words.into()),
            _ => Fault::Silent,
        }),
    }
}

pub fn quantity(said: &Json) -> Option<Amount> {
    Amount::from_hex(said.str()?)
}
pub fn count(said: &Json) -> Option<i64> {
    quantity(said)?.int()
}

/// The data of a call that moves a token to an address, and of one that asks how much of it an address holds.
pub fn transfer_call(to: &str, amount: Amount) -> String {
    call("transfer(address,uint256)", &[word(to), amount.word()])
}
pub fn balance_call(owner: &str) -> String {
    call("balanceOf(address)", &[word(owner)])
}

/// A transaction that a chain has.
#[derive(Clone, Debug, PartialEq)]
pub struct Transaction {
    pub to: Option<String>,
    pub value: Amount,
}

impl Transaction {
    /// None where the chain has none of that hash, or says it so that it can't be read.
    pub fn read(said: &Json) -> Option<Self> {
        said.get_str("from")?;
        Some(Self { to: said.get_str("to").map(Into::into), value: quantity(said.get("value")?)? })
    }
}

/// What came of one, once it is in a block.
#[derive(Clone, Debug, PartialEq)]
pub struct Receipt {
    pub went_through: bool,
    pub block: i64,
    pub said: Vec<Event>,
}

/// What a contract said in it. All in small letters.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub contract: String,
    pub topics: Vec<String>,
    pub data: String,
}

/// The most of what is said in one that is looked at.
const EVENTS: usize = 500;
/// The calls inside one that are looked at.
const CALLS: usize = 5_000;
/// `Transfer(address,address,uint256)`, by which a token says that it moved.
const MOVED: &str = "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";

impl Receipt {
    pub fn read(said: &Json) -> Option<Self> {
        let status = quantity(said.get("status")?)?;
        let events = said.get("logs").and_then(Json::list).unwrap_or_default();
        let event = |it: &Json| {
            let topics = it.get("topics")?.list()?.iter().filter_map(|topic| Some(topic.str()?.to_lowercase())).collect();
            Some(Event { contract: it.get_str("address")?.to_lowercase(), topics, data: it.get_str("data")?.to_lowercase() })
        };
        Some(Self {
            went_through: status == Amount::from(1),
            block: count(said.get("blockNumber")?)?,
            said: events.iter().take(EVENTS).filter_map(event).collect(),
        })
    }
    /// Whether that much of the token went to that address in it, by the token's own word.
    pub fn moved(&self, token: &str, to: &str, value: Amount) -> bool {
        let to = super::tx::hexed(&word(to));
        self.said.iter().any(|it| {
            same_address(&it.contract, token)
                && matches!(&it.topics[..], [what, _, whom] if what == MOVED && *whom == to)
                && Amount::from_hex(&it.data) == Some(value)
        })
    }
}

/// Whether one of the calls inside a transaction carried that much of the chain's own coin to that address, by what the
/// chain says it did (`callTracer`).
pub fn moved_inside(trace: &Json, to: &str, value: Amount) -> bool {
    let mut left = vec![trace];
    for _ in 0..CALLS {
        let Some(one) = left.pop() else { return false };
        // What went wrong moved nothing, nor did anything in it.
        if one.map().is_none() || one.get("error").is_some_and(|error| !error.is_null()) {
            continue;
        }
        let there = one.get_str("type") == Some("CALL") && one.get_str("to").is_some_and(|it| same_address(it, to));
        if there && !value.is_zero() && one.get("value").and_then(quantity) == Some(value) {
            return true;
        }
        left.extend(one.get("calls").and_then(Json::list).unwrap_or_default().iter().rev());
    }
    false
}
