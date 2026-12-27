//! What the relay that keeps an account's Stardust is asked, and what its answers say. They are read, and not yet
//! believed: what is signed after them is checked against what the person chose.
use super::signed::{Typed, Voucher};
use crate::files::is_hex;
use crate::json;
use crate::json::Json;
use crate::money::chain::{Fault, same_address};
use crate::money::tx::{Word, is_address, read_word};
use crate::relays::address::escaped;
use crate::signed::read_wallet;
use crate::wire;

/// Something asked of the relay.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    /// After `/stardust` at the relay.
    pub path: String,
    /// What is posted, signed by the account. With none it is only read, by anyone.
    pub body: Option<String>,
    /// When it is signed. No two are at one time, as the relay takes each once.
    pub time: i64,
}

impl Request {
    fn post(path: &str, body: &Json) -> Self {
        Self { path: path.into(), body: Some(body.to_string()), time: 0 }
    }
    fn get(path: String) -> Self {
        Self { path, ..Self::default() }
    }
    /// Its contracts, and what it takes for tips and first messages.
    pub fn info() -> Self {
        Self::get(String::new())
    }
    /// Which of these tips were paid; at most [`TIPS`] at once.
    pub fn tips(ids: &[String]) -> Self {
        Self::get(format!("/tips?id={}", ids.join("%2C")))
    }
    /// What an account asks of a stranger for a first message.
    pub fn price_of(account: &str) -> Self {
        Self::get(format!("/dm-price/{}", escaped(account)))
    }
    pub fn set_price(count: i64) -> Self {
        Self::post("/dm-price", &json!({"n": count}))
    }
    /// What it says of this account's Stardust, badges and pieces.
    pub fn account() -> Self {
        Self::post("/souls", &json!({}))
    }
    pub fn standing() -> Self {
        Self::post("/list", &json!({}))
    }
    pub fn link(wallet: &str, at: i64, signature: &str) -> Self {
        Self::post("/wallet", &json!({"address": wallet, "at": at, "sig": signature}))
    }
    pub fn withdraw(count: i64, id: &str) -> Self {
        Self::post("/withdraw", &json!({"n": count, "ask": id}))
    }
    pub fn deposit() -> Self {
        Self::post("/code", &json!({}))
    }
    pub fn spend(what: &Json) -> Self {
        Self::post("/spend", what)
    }
    pub fn sign(asked: &str, signature: &str) -> Self {
        Self::post("/sign", &json!({"ask": asked, "sig": signature}))
    }
    pub fn spent(asked: &str) -> Self {
        Self::post("/spent", &json!({"ask": asked}))
    }
    /// A paid first message: `look` at it, `answer` it, by which it goes back, or `keep` it.
    pub fn first_message(what: &str, id: &str) -> Self {
        Self::post("/dm", &json!({"op": what, "id": id}))
    }

    /// What its answer says, or the relay's word for why not.
    pub fn read_answer(&self, status: u16, body: &[u8]) -> Result<Json, Fault> {
        let gift = matches!(self.path.as_str(), "/send" | "/receipt");
        let most = if self.path.is_empty() || gift { 16 } else { 64 } * 1024;
        if gift && body.len() > most {
            return Err(Fault::Silent);
        }
        let said = std::str::from_utf8(crate::money::reply_bytes(body))
            .ok()
            .filter(|_| body.len() <= most)
            .and_then(Json::read)
            .filter(|it| it.map().is_some());
        // A relay that keeps no Stardust, or something before it that passes nothing on.
        let off = Err(if status >= 500 { Fault::Silent } else { Fault::Refused(if gift { "not_here" } else { "off" }.into()) });
        let Some(said) = said else { return off };
        if self.path.is_empty() {
            return Ok(said);
        }
        match said.get("ok").and_then(Json::bool) {
            None => off,
            Some(true) if status == 200 || self.body.is_none() => Ok(said),
            _ => Err(Fault::Refused(said.get_str("error").or(said.get_str("err")).unwrap_or("refused").into())),
        }
    }
}

/// How many tips may be asked about at once.
pub const TIPS: usize = 50;

fn count(said: &Json, key: &str) -> i64 {
    said.get(key).and_then(Json::int).filter(|it| *it > 0).unwrap_or(0)
}
fn address(said: &Json, key: &str) -> Option<String> {
    read_wallet(said.get_str(key)?)
}

/// What the relay says of itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    /// Stardust can leave the app here; not where it is off, or stopped for now.
    pub is_on: bool,
    pub is_paused: bool,
    /// Whose vouchers the bridge takes.
    pub signer: Option<String>,
    /// Where the chain alone says who has what.
    pub chain: Option<Contracts>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Contracts {
    pub chain: i64,
    pub token: String,
    pub bridge: Option<String>,
    pub hold: Option<Hold>,
}

wire! {
    /// The wallet in which tips and paid first messages wait, and on what terms.
    pub struct Hold {
        pub wallet: String,
        /// Uplink's share, in hundredths of a percent.
        pub fee: i64,
        /// How long a first message may go unanswered.
        pub days: i64,
        pub least_tip: i64,
        pub most_tip: i64,
        /// The bounds of a price for a first message.
        pub least_price: i64,
        pub most_price: i64,
    }
}

impl Info {
    pub fn read(said: &Json) -> Option<Self> {
        let is = |key| said.get(key).and_then(Json::bool) == Some(true);
        let chain = said.get("v2").and_then(|it| {
            let hold = it.get("hold").and_then(Hold::read);
            Some(Contracts { chain: it.get("chain")?.int()?, token: address(it, "token")?, bridge: address(it, "bridge"), hold })
        });
        let signer = said.get_str("signer").filter(|it| is_address(it)).map(Into::into);
        Some(Self { is_on: is("on"), is_paused: is("paused"), signer, chain })
    }
}

impl Hold {
    fn read(said: &Json) -> Option<Self> {
        let pair = |key| match said.get(key)?.list()? {
            [Json::Int(least), Json::Int(most)] if *least > 0 && least <= most => Some((*least, *most)),
            _ => None,
        };
        let is_on = said.get("off").and_then(Json::bool) != Some(true);
        Some(Self {
            wallet: address(said, "wallet").filter(|_| is_on)?,
            fee: said.get("feeBps")?.int().filter(|fee| (0..=1000).contains(fee))?,
            days: said.get("refundDays")?.int()?,
            least_tip: pair("tip")?.0,
            most_tip: pair("tip")?.1,
            least_price: pair("dm")?.0,
            most_price: pair("dm")?.1,
        })
    }
    /// What of a tip reaches the one it is for.
    pub fn after_fee(&self, count: i64) -> i64 {
        count - (i128::from(count) * i128::from(self.fee) / 10_000) as i64
    }
}

/// What the relay asks to be signed.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub id: String,
    pub count: i64,
    pub typed: Typed,
}

impl Asked {
    pub fn read(said: &Json) -> Option<Self> {
        let id = said.get_str("ask").filter(|it| is_hex(it, 32))?.into();
        Some(Self { id, count: said.get("n")?.int()?, typed: Typed::read(said.get("typed")?)? })
    }
}

/// How the account stands where the relay itself counts its Stardust.
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub wallet: Option<String>,
    /// What may leave the app now.
    pub free: i64,
    /// Each with its count and where it is: `open` until it was claimed.
    pub vouchers: Vec<(Voucher, i64, String)>,
}

impl Standing {
    pub fn read(said: &Json) -> Option<Self> {
        let voucher = |it: &Json| Some((Voucher::read(it)?, it.get("n")?.int()?, it.get_str("state").unwrap_or("open").into()));
        Some(Self {
            wallet: said.get_str("wallet").map(str::to_lowercase),
            free: count(said, "free"),
            vouchers: said.get("vouchers").and_then(Json::list).unwrap_or_default().iter().filter_map(voucher).collect(),
        })
    }
    /// What may still be claimed, with the count of each.
    pub fn open(&self, now: i64) -> impl Iterator<Item = (&Voucher, i64)> {
        self.vouchers.iter().filter(move |it| it.2 == "open" && !it.0.is_over(now)).map(|it| (&it.0, it.1))
    }
}

/// The code under which Stardust is sent back into the app.
pub fn read_code(said: &Json) -> Option<Word> {
    read_word(said.get_str("code")?)
}
/// What is asked for a first message. None is not nothing: nobody may write unpaid for want of an answer.
pub fn read_price(said: &Json) -> Option<i64> {
    said.get("n")?.int()
}

wire! {
    /// What the relay says of the account's Stardust on the chain, where the chain alone says who has what.
    pub struct OnChain {
        pub chain: i64,
        pub token: String,
        /// The account's wallet, in small letters.
        pub wallet: Option<String>,
        pub balance: i64,
        /// On its way to the wallet, and on its way out of it.
        pub coming: i64,
        pub spending: i64,
        /// Kept by the relay until there is a wallet.
        pub locked: i64,
        /// What was earned and comes later.
        pub held: Vec<Earned>,
        /// Derived from held entries for display. Neither value is part of the relay or saved record.
        pub held_n: i64,
        pub first_mint: Option<i64>,
    }
    pub struct Earned {
        pub count: i64,
        pub until: i64,
    }
    /// A first message to a stranger that was paid for.
    pub struct FirstMessage {
        pub id: String,
        pub from: String,
        pub to: String,
        pub count: i64,
        /// `held` until it is answered (`refunded`) or not wanted (`kept`).
        pub state: String,
        pub until: i64,
    }
}

impl OnChain {
    pub fn read(said: &Json) -> Option<Self> {
        let address = |key| said.get_str(key).filter(|it| is_address(it));
        let chain = said.get("chain")?.int()?;
        let token = address("token")?.into();
        let held: Vec<_> = said
            .get("held")
            .and_then(Json::list)
            .unwrap_or_default()
            .iter()
            .filter_map(|it| Some(Earned { count: it.get("n")?.int().filter(|n| *n > 0)?, until: it.get("until")?.int()? }))
            .collect();
        Some(Self {
            chain,
            token,
            wallet: address("wallet").map(str::to_lowercase),
            balance: count(said, "balance"),
            coming: count(said, "coming"),
            spending: count(said, "spending"),
            locked: count(said, "locked"),
            // Match the native Dart integer fold, including its signed 64-bit arithmetic.
            held_n: held.iter().fold(0i64, |sum, it| sum.wrapping_add(it.count)),
            first_mint: held.iter().map(|it| it.until).min(),
            held,
        })
    }
    /// As it is kept for the next start.
    pub fn write(&self) -> Json {
        let held: Vec<_> = self.held.iter().map(|it| json!({"n": it.count, "until": it.until})).collect();
        json!({
            "chain": self.chain, "token": self.token.as_str(), "wallet": self.wallet.clone(), "balance": self.balance,
            "coming": self.coming, "spending": self.spending, "locked": self.locked, "held": held,
        })
    }
    pub fn is_linked_to(&self, address: &str) -> bool {
        self.wallet.as_ref().is_some_and(|it| same_address(it, address))
    }
}

impl FirstMessage {
    pub fn read(said: &Json) -> Option<Self> {
        let text = |key| Some(said.get_str(key)?.to_owned());
        let number = |key| said.get(key)?.int();
        Some(Self { id: text("id")?, from: text("from")?, to: text("to")?, count: number("n")?, state: text("state")?, until: number("until")? })
    }
    /// Whether it stands behind the request that names it: from who asks, to this account, and still held. A request can't
    /// lean on what someone else paid.
    pub fn pays_for(&self, id: &str, asker: &str, account: &str) -> bool {
        self.id == id && self.from == asker && self.to == account && self.state == "held"
    }
}
