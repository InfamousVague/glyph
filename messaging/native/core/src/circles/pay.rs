//! What a circle asks to be in it and to post in it, as its owner signed it, and what is said of that to the contract on
//! the chain that holds the payments. Nothing here sends anything there: calls are written, and answers read.
use super::record::signed;
use crate::crypto::{checksummed, sha256};
use crate::files::{hex, is_hex, unhex};
use crate::json;
use crate::json::Json;
use crate::money::tx::{Domain, Word, call, hexed, keccak, signer, word as bytes};
use crate::text::units;
use std::collections::BTreeMap;

/// The chain this version can pay on, and the contract there.
const CHAIN: i64 = 10143;
pub const CONTRACT: &str = "0x0756914Af1A02F5bfaC391eAEDeCE4d1C57EFF05";
/// Earlier ones, whose receipts name no post.
const WITHOUT_POSTS: [&str; 2] = ["0xa42dd249d9744c80c6354b27045bbae2b0662cb5", "0x0756914af1a02f5bfac391eaedece4d1c57eff05"];

/// The most anything may cost, and the longest a time that is bought may be, in days.
const MOST: u128 = 10u128.pow(30);
const LONGEST: i64 = 3650;

/// What a circle asks (`pay`). The owner alone names it: an admin may sign the record, but not say where payments go.
#[derive(Clone, Debug, PartialEq)]
pub struct Terms {
    /// The owner's address on the chain, and the name of the circle there, both in hex after `0x`.
    pub owner: String,
    pub tag: String,
    pub chain: i64,
    pub contract: String,
    /// For a time of so many days, or for good with none.
    pub price: u128,
    pub days: i64,
    pub post_price: u128,
    /// The circle's owner's.
    pub signature: Option<String>,
}

impl Terms {
    pub fn read(j: &Json) -> Option<Self> {
        let price = |key| number(j.get_str(key)?).filter(|price| *price <= MOST);
        Some(Self {
            owner: address(j.get_str("o")?)?,
            tag: j.get_str("t").filter(|tag| is_word(tag))?.to_lowercase(),
            chain: j.get("c")?.int()?,
            contract: address(j.get_str("a")?)?,
            price: price("p")?,
            days: j.get("d")?.int().filter(|days| (0..=LONGEST).contains(days))?,
            post_price: price("pp")?,
            signature: j.get_str("g").filter(|it| (2..=200).contains(&it.len()) && is_hex(it, it.len())).map(Into::into),
        })
    }
    pub fn write(&self) -> Json {
        let mut all = self.asked();
        if let (Json::Map(all), Some(signature)) = (&mut all, &self.signature) {
            all.set("g", signature.as_str());
        }
        all
    }
    /// In this order, which is part of what is signed.
    fn asked(&self) -> Json {
        json!({
            "o": self.owner.as_str(), "t": self.tag.as_str(), "c": self.chain, "a": self.contract.as_str(),
            "p": self.price.to_string(), "d": self.days, "pp": self.post_price.to_string(),
        })
    }
    pub fn words(&self) -> String {
        format!("Uplink circle pay {}", self.asked())
    }
    pub fn is_signed_by(&self, owner: &str) -> bool {
        self.signature.as_ref().is_some_and(|signature| signed(owner, &self.words(), signature))
    }
    /// Whether this version can pay there.
    pub fn is_here(&self) -> bool {
        is_pass(self.chain, &self.contract)
    }
    pub fn sells_access(&self) -> bool {
        self.price > 0
    }
    pub fn bills_posts(&self) -> bool {
        self.post_price > 0
    }
    /// Its receipts name the post they pay for.
    pub fn names_posts(&self) -> bool {
        WITHOUT_POSTS.iter().all(|one| !self.contract.eq_ignore_ascii_case(one))
    }

    // What is said to the contract, as a call's data in hex.

    /// The circle, and one of its people as the contract knows them: by a hash, so the chain names nobody.
    fn who(&self, id: &str) -> [Word; 3] {
        let tag = bytes(&self.tag);
        [bytes(&self.owner), tag, keccak(&[&tag[..], id.as_bytes()].concat())]
    }
    pub fn set_terms_call(&self, payee: &str) -> String {
        let what = [bytes(&self.tag), bytes(payee), word(self.price), word(self.days as u128), word(self.post_price)];
        call("setTerms(bytes32,address,uint256,uint32,uint256)", &what)
    }
    /// `most`: what is paid at the most, should the price have gone up on the way.
    pub fn buy_call(&self, id: &str, times: u32, most: u128) -> String {
        let what = [&self.who(id)[..], &[word(times.into()), word(self.days as u128), word(most)]].concat();
        call("buy(address,bytes32,bytes32,uint256,uint32,uint256)", &what)
    }
    pub fn access_until_call(&self, id: &str) -> String {
        call("accessUntil(address,bytes32,bytes32)", &self.who(id))
    }
    pub fn terms_of_call(&self) -> String {
        call("termsOf(address,bytes32)", &[bytes(&self.owner), bytes(&self.tag)])
    }
    pub fn deposit_call(&self, id: &str, amount: u128) -> String {
        call("deposit(address,bytes32,bytes32,uint256)", &[&self.who(id)[..], &[word(amount)]].concat())
    }
    pub fn account_of_call(&self, id: &str, wallet: &str) -> String {
        call("accountOf(address,bytes32,bytes32,address)", &[&self.who(id)[..], &[bytes(wallet)]].concat())
    }
    pub fn leave_call(&self, id: &str) -> String {
        call("leave(address,bytes32,bytes32)", &self.who(id))
    }
    pub fn withdraw_call(&self, id: &str) -> String {
        call("withdraw(address,bytes32,bytes32)", &self.who(id))
    }
    pub fn collect_call(&self, id: &str, receipt: &Receipt) -> String {
        let mut what = [&self.who(id)[..], &[bytes(&receipt.wallet), word(receipt.total)]].concat();
        what.extend(receipt.post);
        // Where the signature stands, how long it is, and itself in whole words.
        what.extend([word(32 * (what.len() as u128 + 1)), word(65)]);
        what.extend(receipt.signature.chunks(32).map(|part| {
            let mut one = Word::default();
            one[..part.len()].copy_from_slice(part);
            one
        }));
        let post = if receipt.post.is_some() { "bytes32," } else { "" };
        call(&format!("collect(address,bytes32,bytes32,address,uint256,{post}bytes)"), &what)
    }

    // What came of it.

    /// The hash a wallet signs for what one member has spent in all.
    fn receipt_hash(&self, id: &str, epoch: i64, total: u128, post: Option<Word>) -> Word {
        let version = if post.is_some() { "2" } else { "1" };
        let domain = Domain { name: "Uplink Circle Pass", version, chain: self.chain, contract: &self.contract };
        let named = if post.is_some() { ",bytes32 post" } else { "" };
        let kind = format!("Spend(address circleOwner,bytes32 tag,bytes32 member,uint32 epoch,uint256 total{named})");
        let mut said = [&self.who(id)[..], &[word(epoch as u128), word(total)]].concat();
        said.extend(post);
        domain.hash_to_sign(&kind, &said)
    }
    /// What a wallet signs to pay for one post: that with it `total` was spent in all.
    pub fn next_receipt(&self, id: &str, post: &str, epoch: i64, total: u128) -> (Word, Option<Word>) {
        let post = self.names_posts().then(|| post_hash(post));
        (self.receipt_hash(id, epoch, total, post), post)
    }

    /// Whether a receipt pays for a post: the wallet's word for this very post, in the time its account is in now, within
    /// what lies there, and for a stretch of it that no other post was paid with.
    pub fn is_paid(&self, account: &Account, id: &str, post: &str, receipt: &Receipt, seen: &Seen) -> bool {
        account.is_open()
            && receipt.epoch == account.epoch
            && receipt.total <= account.deposited
            && receipt.is_for(self, id, post)
            && own_stretch(seen, receipt.total, &short(post), self.post_price)
    }
}

/// What the contract holds a circle to.
#[derive(Clone, Debug, PartialEq)]
pub struct ChainTerms {
    pub payee: String,
    pub price: u128,
    pub days: i64,
    pub post_price: u128,
}

impl ChainTerms {
    pub fn read(answer: &[u8]) -> Option<Self> {
        let payee = checksummed(&hex(answer.get(12..32)?));
        Some(Self { payee, price: amount(answer, 1)?, days: count(answer, 2)?, post_price: amount(answer, 3)? })
    }
}

/// When someone's time runs out, in seconds; none where it never does.
pub fn access_until(answer: &[u8]) -> Option<i64> {
    let until = amount(answer, 0).unwrap_or(0);
    (until < u64::MAX.into()).then(|| i64::try_from(until).unwrap_or(i64::MAX))
}

/// What someone put in to post with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Account {
    pub deposited: u128,
    pub collected: u128,
    /// When what is left may be taken back, in seconds; 0 until it was asked for.
    pub leaving_at: i64,
    /// Goes up each time it is taken back.
    pub epoch: i64,
}

/// What of a deposit can be had back, and when.
#[derive(Clone, Debug, PartialEq)]
pub enum TakeBack {
    Open(u128),
    /// In so many days.
    Waiting(u128, i64),
    Ready(u128),
}

impl Account {
    pub fn read(answer: &[u8]) -> Option<Self> {
        Some(Self { deposited: amount(answer, 0)?, collected: amount(answer, 1)?, leaving_at: count(answer, 2)?, epoch: count(answer, 3)? })
    }
    pub fn is_open(&self) -> bool {
        self.deposited > 0 && self.leaving_at == 0
    }
    pub fn take_back(&self, now: i64) -> Option<TakeBack> {
        let rest = self.deposited.checked_sub(self.collected).filter(|rest| *rest > 0)?;
        Some(match self.leaving_at {
            0 => TakeBack::Open(rest),
            at if at > now => TakeBack::Waiting(rest, at.saturating_sub(now).saturating_add(86_399) / 86_400),
            _ => TakeBack::Ready(rest),
        })
    }
    /// What is left to post with. `spent`: the highest total this wallet signed for in this time of the account.
    pub fn left(&self, spent: u128) -> u128 {
        if self.is_open() { self.deposited.saturating_sub(spent.max(self.collected)) } else { 0 }
    }
}

/// The totals one wallet was seen to pay up to, each with the short name of the post and what a post cost then.
pub type Seen = BTreeMap<u128, (String, u128)>;

/// The short name a post is kept under there.
pub fn short(post: &str) -> String {
    hex(&sha256(post.as_bytes())[..8])
}

/// Each post takes the stretch of what was put in that ends at its total and is as long as a post cost then, and no two
/// share any of it. So the order they come in is no matter, nor a price that changed between them.
fn own_stretch(seen: &Seen, total: u128, post: &str, price: u128) -> bool {
    let clear = |(other, (_, cost)): (&u128, &(String, u128))| if *other < total { total - other >= price } else { other - total >= *cost };
    total >= price && seen.get(&total).map_or_else(|| seen.iter().all(clear), |(had, _)| had == post)
}

/// A wallet's word on a post: with it, so much was spent in this circle in all.
#[derive(Clone, Debug, PartialEq)]
pub struct Receipt {
    pub wallet: String,
    pub epoch: i64,
    pub total: u128,
    pub signature: [u8; 65],
    pub post: Option<Word>,
}

impl Receipt {
    pub fn read(j: &Json) -> Option<Self> {
        let signature = unhex(j.get_str("s")?.strip_prefix("0x")?)?.try_into().ok().filter(|it: &[u8; 65]| matches!(it[64], 27 | 28))?;
        let post = match j.get("p") {
            None | Some(Json::Null) => None,
            Some(post) => Some(bytes(post.str().filter(|post| is_word(post))?)),
        };
        Some(Self {
            wallet: address(j.get_str("w")?)?,
            epoch: j.get("e")?.int().filter(|epoch| *epoch >= 0)?,
            total: number(j.get_str("n")?).filter(|total| *total > 0)?,
            signature,
            post,
        })
    }
    pub fn write(&self) -> Json {
        let signature = hexed(&self.signature);
        let mut all = json!({"n": self.total.to_string(), "e": self.epoch, "w": self.wallet.as_str(), "s": signature});
        if let (Json::Map(all), Some(post)) = (&mut all, &self.post) {
            all.set("p", hexed(post));
        }
        all
    }

    /// Whether the wallet it names signed it for this post of this member.
    pub fn is_for(&self, terms: &Terms, id: &str, post: &str) -> bool {
        let (hash, named) = terms.next_receipt(id, post, self.epoch, self.total);
        self.post == named && signer(&hash, &self.signature).is_some_and(|wallet| wallet.eq_ignore_ascii_case(&self.wallet))
    }
}

/// Whether that is the contract that paid circles are paid through.
pub fn is_pass(chain: i64, contract: &str) -> bool {
    chain == CHAIN && contract.eq_ignore_ascii_case(CONTRACT)
}

/// The hash a receipt names its post by.
fn post_hash(post: &str) -> Word {
    keccak(format!("uplink-post v1\n{post}").as_bytes())
}

/// A call that lets `spender` take so much of a wallet's Stardust.
pub fn approve_call(spender: &str, amount: u128) -> String {
    call("approve(address,uint256)", &[bytes(spender), word(amount)])
}

fn word(number: u128) -> Word {
    let mut it = Word::default();
    it[16..].copy_from_slice(&number.to_be_bytes());
    it
}
fn is_word(text: &str) -> bool {
    text.strip_prefix("0x").is_some_and(|it| it.len() == 64 && it.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// An address with its checksum, however it was written.
fn address(text: &str) -> Option<String> {
    let it = text.strip_prefix("0x").filter(|it| it.len() == 40 && it.bytes().all(|c| c.is_ascii_hexdigit()))?;
    Some(checksummed(&it.to_lowercase()))
}

/// A whole number that is not under 0, in tens or after `0x` in sixteens, as Dart reads one.
fn number(text: &str) -> Option<u128> {
    let text = units::trim(text);
    let (minus, digits) = text.strip_prefix('-').map_or((false, text.strip_prefix('+').unwrap_or(text)), |rest| (true, rest));
    let hexed = digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X"));
    let (digits, base) = hexed.map_or((digits, 10), |rest| (rest, 16));
    let it = digits.bytes().all(|c| c.is_ascii_alphanumeric()).then(|| u128::from_str_radix(digits, base).ok())??;
    (!minus || it == 0).then_some(it)
}

/// The `at`th word of an answer from the chain; what no one could have is the most there is.
fn amount(answer: &[u8], at: usize) -> Option<u128> {
    let (high, low) = answer.get(at * 32..at * 32 + 32)?.split_at(16);
    Some(if high.iter().any(|b| *b != 0) { u128::MAX } else { u128::from_be_bytes(low.try_into().ok()?) })
}
fn count(answer: &[u8], at: usize) -> Option<i64> {
    amount(answer, at).map(|it| i64::try_from(it).unwrap_or(i64::MAX))
}
