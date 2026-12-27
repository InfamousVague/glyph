//! What a chat says of money: a wallet's address, a payment and a request for one. Each is a message that anyone can read,
//! and a last line that the app reads. Every app out there reads these texts, so they are the same letter for letter, and
//! one in which the two lines don't say the same is no card but words.
use super::amount::{Amount, parse_coins};
use super::chain::{Asset, Chain, read_hash, read_payee, same_address};
use crate::files::is_hex;
use crate::json;
use crate::json::Json;
use crate::signed::read_wallet;
use crate::text::{is_gap, units};

const ASK: &str = "What's your wallet address? I'd like to send you some coins.\nWallet ask: 1";
const ADDRESS: &str = "My wallet address is ";
const PAYMENT: &str = "I sent you ";
const REQUEST: &str = "I'm asking for ";

/// What the line for the app begins with.
const ADDRESS_MARK: &str = "Wallet address: ";
const PAYMENT_MARK: &str = "Wallet payment: ";
const REQUEST_MARK: &str = "Wallet request: ";

/// The longest a note on a payment is.
pub(super) const NOTE: usize = 80;
/// Largest decimal width of a card amount, in the smallest units.
pub(super) const CARD_DIGITS: usize = 41;
/// The chains one address card may name, and the greatest number one of them has.
const CHAINS: usize = 16;
const CHAIN_MOST: i64 = 999_999_999;

#[derive(Clone, Debug, PartialEq)]
pub enum Card {
    /// Someone asks which address to send to.
    Ask,
    Address(Address),
    Payment(Payment),
    Request(Request),
}

impl Card {
    pub fn read(body: &str) -> Option<Self> {
        if units::trim(body) == ASK {
            return Some(Self::Ask);
        }
        let address = || Address::read(body).map(Self::Address);
        let payment = || Payment::read(body).map(Self::Payment);
        address().or_else(payment).or_else(|| Request::read(body).map(Self::Request))
    }
    pub fn write(&self) -> String {
        match self {
            Self::Ask => ASK.into(),
            Self::Address(it) => it.write(),
            Self::Payment(it) => it.write(),
            Self::Request(it) => it.write(),
        }
    }
}

fn opens_as_card(text: &str) -> bool {
    let ask = ASK.split('\n').next().expect("a line");
    [PAYMENT, ADDRESS, ask, REQUEST].iter().any(|opening| text.starts_with(opening))
}

/// Whether a message may be a card, by how it begins.
pub fn is_like_card(body: &str) -> bool {
    opens_as_card(body.trim_start_matches(is_gap))
}

/// A card as one line of a list shows it: without the line for the app.
pub fn preview(text: &str) -> &str {
    let marks = [PAYMENT_MARK, ADDRESS_MARK, REQUEST_MARK, "Wallet ask: "];
    let is_last = |at: &usize| {
        let line = &text[at + 1..];
        marks.iter().any(|mark| line.starts_with(mark)) && line.split_once('\n').is_none_or(|(_, rest)| rest.chars().all(is_gap))
    };
    let mut ends = text.match_indices('\n').map(|(at, _)| at);
    let end = opens_as_card(text).then(|| ends.find(is_last)).flatten();
    &text[..end.unwrap_or(text.len())]
}

/// A wallet's address, and the chains it is good on.
#[derive(Clone, Debug, PartialEq)]
pub struct Address {
    pub address: String,
    pub chains: Vec<i64>,
}

impl Address {
    pub fn write(&self) -> String {
        format!("{ADDRESS}{}.\n{ADDRESS_MARK}{}", self.address, json!({"a": self.address.as_str(), "c": self.chains.clone()}))
    }
    /// Only the chains that this version sends on are kept of it; with none of those it is words.
    pub fn read(body: &str) -> Option<Self> {
        let (first, last) = units::trim(body).split_once('\n')?;
        let said = Json::read(last.strip_prefix(ADDRESS_MARK)?)?;
        let address = said.get_str("a").filter(|it| read_payee(it).as_deref() == Some(it))?;
        // Older versions had an address on Solana beside it.
        let other = match said.get("s") {
            None | Some(Json::Null) => String::new(),
            Some(other) => format!(", and {} on Solana", other.str().filter(|it| !it.is_empty())?),
        };
        let mut named: Vec<i64> = said.get("c")?.list()?.iter().map(Json::int).collect::<Option<_>>()?;
        let count = named.len();
        let fits = named.iter().all(|id| (1..=CHAIN_MOST).contains(id));
        named.sort_unstable();
        named.dedup();
        let whole = said.members().len() == 2 + usize::from(said.get("s").is_some()) && named.len() == count && count <= CHAINS && fits;
        let chains: Vec<_> = named.into_iter().filter(|id| Chain::of(*id).is_some()).collect();
        let good = whole && !chains.is_empty() && first == format!("{ADDRESS}{address}{other}.");
        good.then(|| Self { address: address.into(), chains })
    }
}

/// So much of a coin to an address, with a few words.
#[derive(Clone, Debug, PartialEq)]
pub struct Money {
    pub asset: &'static Asset,
    pub value: Amount,
    pub to: String,
    pub note: String,
}

/// A note on one line, with no gaps around it and no longer than a card takes.
pub fn tidy_note(note: &str) -> String {
    let words: Vec<_> = note.split(is_gap).filter(|word| !word.is_empty()).collect();
    units::trim(&units::start(&words.join(" "), NOTE)).into()
}

/// The id a request for money goes by, which the payment for it names.
pub fn is_request_id(id: &str) -> bool {
    is_hex(id, 16)
}

impl Money {
    fn write(&self, opening: &str, mark: &str, members: Vec<(&str, Option<Json>)>) -> String {
        let note = tidy_note(&self.note);
        let note = if note.is_empty() { note } else { note + "\n" };
        let said = Json::Map(json::Map(members.into_iter().filter_map(|(key, one)| Some((key.into(), one?))).collect()));
        format!("{opening}{}.\n{note}{mark}{said}", self.asset.says(self.value))
    }
    /// What a card says, and its line for the app, which holds `more` than a coin, a value and an address.
    fn read(body: &str, opening: &str, mark: &str, more: impl Fn(&Json) -> usize) -> Option<(Self, Json)> {
        let lines: Vec<_> = units::trim(body).split('\n').collect();
        let (first, note, last) = match lines[..] {
            [first, last] => (first, "", last),
            [first, note, last] if !note.is_empty() && note == tidy_note(note) => (first, note, last),
            _ => return None,
        };
        let said = Json::read(last.strip_prefix(mark)?)?;
        let token = match said.get("t") {
            None | Some(Json::Null) => None,
            Some(token) => Some(token.str()?),
        };
        let asset = Asset::on(said.get("c")?.int()?, token)?;
        let digits = said.get_str("v").filter(|it| it.len() <= CARD_DIGITS && !it.starts_with('0'))?;
        let value = Amount::read(digits)?;
        let to = said.get_str("to").filter(|it| read_wallet(it).as_deref() == Some(it))?;
        // The line a person reads must say the same coins on the same chain as the line for the app.
        let read = first.strip_prefix(opening)?.strip_suffix(&format!(" {} on {}.", asset.symbol, asset.chain.name))?;
        let (whole, part) = read.split_once('.').unwrap_or((read, "0"));
        let plain = [whole, part].iter().all(|it| !it.is_empty() && it.bytes().all(|c| c.is_ascii_digit()));
        let good = plain
            && parse_coins(read, asset.places) == Some(value)
            && token == asset.token
            && said.members().len() == 3 + usize::from(said.get("t").is_some()) + more(&said);
        let it = Self { asset, value, to: to.into(), note: note.into() };
        good.then_some((it, said))
    }
}

/// That coins were sent, by the hash of what sent them. Anyone can write so: what the chain says of it is what counts.
#[derive(Clone, Debug, PartialEq)]
pub struct Payment {
    pub money: Money,
    pub hash: String,
    /// The id of the request that it pays.
    pub request: Option<String>,
}

impl Payment {
    pub fn write(&self) -> String {
        let Money { asset, value, to, .. } = &self.money;
        self.money.write(
            PAYMENT,
            PAYMENT_MARK,
            vec![
                ("c", Some(asset.chain.id.into())),
                ("r", self.request.as_deref().map(Into::into)),
                ("t", asset.token.map(Into::into)),
                ("to", Some(to.as_str().into())),
                ("tx", Some(self.hash.as_str().into())),
                ("v", Some(value.digits().into())),
            ],
        )
    }
    pub fn read(body: &str) -> Option<Self> {
        let (money, said) = Money::read(body, PAYMENT, PAYMENT_MARK, |said| 1 + usize::from(said.get("r").is_some()))?;
        let hash = said.get_str("tx").filter(|it| read_hash(it).as_deref() == Some(it))?.into();
        let request = match said.get("r") {
            None => None,
            Some(id) => Some(id.str().filter(|id| is_request_id(id))?.into()),
        };
        Some(Self { money, hash, request })
    }
}

/// Someone asks for coins.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub money: Money,
    pub id: String,
}

impl Request {
    pub fn write(&self) -> String {
        let Money { asset, value, to, .. } = &self.money;
        self.money.write(
            REQUEST,
            REQUEST_MARK,
            vec![
                ("c", Some(asset.chain.id.into())),
                ("id", Some(self.id.as_str().into())),
                ("t", asset.token.map(Into::into)),
                ("to", Some(to.as_str().into())),
                ("v", Some(value.digits().into())),
            ],
        )
    }
    pub fn read(body: &str) -> Option<Self> {
        let (money, said) = Money::read(body, REQUEST, REQUEST_MARK, |_| 1)?;
        let id = said.get_str("id").filter(|id| is_request_id(id))?.into();
        read_payee(&money.to)?;
        Some(Self { money, id })
    }
    /// Whether a payment says that it is for this: by its id, and just what was asked for.
    pub fn is_paid_by(&self, payment: &Payment) -> bool {
        let (asked, paid) = (&self.money, &payment.money);
        payment.request.as_ref() == Some(&self.id) && paid.asset == asked.asset && paid.value == asked.value && same_address(&paid.to, &asked.to)
    }
}
