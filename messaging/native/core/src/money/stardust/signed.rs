//! What is signed to move Stardust: by its holder, for the relay to hand to the chain; and by the relay's bridge, for a
//! holder to take what leaves the app. Each is only data until every line of it holds.
use crate::json::Json;
use crate::money::amount::{Amount, coins};
use crate::money::chain::{NOWHERE, OWN, STARDUST, STARDUST_TOKEN, same_address};
use crate::money::tx::{Domain, Signature, Word, call, keccak, read_signature, read_word, signer, word};
use crate::signed::read_wallet;

const SPEND: &str = "Spend(address from,uint256 amount,bytes32 what,uint256 nonce,uint64 deadline)";
const TRANSFER: &str = "Transfer(address from,address to,uint256 amount,uint256 nonce,uint64 deadline)";
const VOUCHER: &str = "Voucher(address to,uint256 amount,bytes32 id,uint64 deadline)";

/// The bridge that takes vouchers now, and those before it, each with the version that its vouchers are signed under.
pub const BRIDGE: &str = "0x792F43eF83F90c3577ee06D5C96921568E7e948D";
const BRIDGES: [(&str, &str); 4] = [
    (BRIDGE, "2"),
    ("0x930E25719b31b4FF3f3F6169518409bfd3Fe2693", "1"),
    ("0x0D6ed01CE3eDCbc19c52be58CEBCdae12C8c255d", "1"),
    ("0x76210Ae6b7b7527da46ec1211ef656bB95590203", "1"),
];

/// So many whole Stardust in the token's units.
pub fn whole(count: i64) -> Option<Amount> {
    Amount::from(u64::try_from(count).ok()?).times(Amount::from(10u64.pow(STARDUST.places as u32)))
}
/// Units as whole Stardust, where they are a whole number of them.
pub fn count_of(units: Amount) -> Option<i64> {
    coins(units, STARDUST.places).parse().ok()
}

fn time(at: i64) -> Word {
    Amount::from(at.unsigned_abs()).word()
}

/// What the relay asks a holder to sign: that so much is spent on something, or goes to another wallet.
#[derive(Clone, Debug, PartialEq)]
pub struct Typed {
    name: String,
    version: String,
    chain: i64,
    token: String,
    pub from: String,
    pub amount: Amount,
    nonce: Amount,
    /// In seconds.
    deadline: i64,
    act: Act,
}

#[derive(Clone, Debug, PartialEq)]
enum Act {
    /// By the hash of the name of what it is spent on.
    Spend(Word),
    To(String),
}

/// What the person chose, which is all that may be signed.
#[derive(Clone, Debug, Default)]
pub struct Chosen<'a> {
    pub wallet: &'a str,
    pub count: i64,
    /// The name of what it is spent on, such as `shop:frame-galaxy`.
    pub name: &'a str,
    /// It goes to someone; and to this wallet, where theirs is known.
    pub is_sent: bool,
    pub to: Option<&'a str>,
}

impl Typed {
    /// None where a line of it is not what the contract takes.
    pub fn read(said: &Json) -> Option<Self> {
        let (domain, message) = (said.get("domain")?, said.get("message")?);
        let address = |from: &Json, key| read_wallet(from.get_str(key)?);
        let number = |key| match message.get(key)? {
            Json::Int(it) => Amount::read(&it.to_string()),
            it => Amount::read(it.str()?),
        };
        Some(Self {
            name: domain.get_str("name")?.into(),
            version: domain.get_str("version")?.into(),
            chain: domain.get("chainId")?.int().filter(|it| *it > 0)?,
            token: address(domain, "verifyingContract")?,
            from: address(message, "from")?,
            amount: number("amount")?,
            nonce: number("nonce")?,
            deadline: message.get("deadline")?.int().filter(|it| *it >= 0)?,
            act: match said.get_str("primaryType")? {
                "Spend" => Act::Spend(read_word(message.get_str("what")?)?),
                "Transfer" => Act::To(address(message, "to")?),
                _ => return None,
            },
        })
    }
    pub fn hash_to_sign(&self) -> Word {
        let domain = Domain { name: &self.name, version: &self.version, chain: self.chain, contract: &self.token };
        let (from, amount, nonce, deadline) = (word(&self.from), self.amount.word(), self.nonce.word(), time(self.deadline));
        match &self.act {
            Act::Spend(what) => domain.hash_to_sign(SPEND, &[from, amount, *what, nonce, deadline]),
            Act::To(to) => domain.hash_to_sign(TRANSFER, &[from, word(to), amount, nonce, deadline]),
        }
    }
    /// What in it is not as the person chose, looked at before the wallet's key is.
    pub fn wrong(&self, chosen: &Chosen, now: i64) -> Option<&'static str> {
        let known = self.name == "Stardust" && self.version == "2" && self.chain == OWN.id && same_address(&self.token, STARDUST_TOKEN);
        let holds = [
            ("domain", known),
            ("from", same_address(&self.from, chosen.wallet)),
            ("amount", chosen.count > 0 && whole(chosen.count) == Some(self.amount)),
            ("kind", chosen.is_sent || matches!(self.act, Act::Spend(_))),
            ("what", !matches!(self.act, Act::Spend(what) if what != keccak(chosen.name.as_bytes()))),
            (
                "to",
                match (&self.act, chosen.to.filter(|_| chosen.is_sent)) {
                    (_, None) => true,
                    (Act::To(to), Some(theirs)) => same_address(to, theirs),
                    (Act::Spend(_), Some(_)) => false,
                },
            ),
            ("expired", now / 1000 <= self.deadline),
        ];
        holds.into_iter().find(|it| !it.1).map(|it| it.0)
    }
}

/// Stardust that leaves the app for a wallet, once: signed by the bridge's signer.
#[derive(Clone, Debug, PartialEq)]
pub struct Voucher {
    pub to: String,
    pub amount: Amount,
    pub id: Word,
    /// The last second in which it is taken.
    pub deadline: i64,
    signature: Signature,
    chain: i64,
    bridge: String,
}

impl Voucher {
    pub fn read(said: &Json) -> Option<Self> {
        Some(Self {
            to: read_wallet(said.get_str("to")?).filter(|to| to != NOWHERE)?,
            amount: said.get_str("amount").and_then(Amount::read).filter(|it| !it.is_zero())?,
            id: read_word(said.get_str("id")?)?,
            deadline: said.get("deadline")?.int().filter(|it| *it >= 0)?,
            signature: read_signature(said.get_str("sig")?)?,
            chain: said.get("chain")?.int().filter(|it| *it > 0)?,
            bridge: read_wallet(said.get_str("bridge")?)?,
        })
    }
    /// None for one of a bridge that this version doesn't know.
    pub fn hash_to_sign(&self) -> Option<Word> {
        let version = BRIDGES.iter().find(|it| self.chain == OWN.id && it.0 == self.bridge)?.1;
        let domain = Domain { name: "Stardust Bridge", version, chain: self.chain, contract: &self.bridge };
        Some(domain.hash_to_sign(VOUCHER, &[word(&self.to), self.amount.word(), self.id, time(self.deadline)]))
    }
    pub fn signer(&self) -> Option<String> {
        signer(&self.hash_to_sign()?, &self.signature)
    }
    /// What would make it a mistake to claim it for `wallet`. `by`: whom the bridge takes vouchers from.
    pub fn wrong(&self, by: &str, wallet: &str, now: i64) -> Option<&'static str> {
        let holds = [
            ("chain", self.chain == OWN.id && self.bridge == BRIDGE),
            ("signer", self.signer().is_some_and(|it| same_address(&it, by))),
            ("wallet", same_address(&self.to, wallet)),
            ("part", count_of(self.amount).is_some()),
            ("expired", !self.is_over(now)),
        ];
        holds.into_iter().find(|it| !it.1).map(|it| it.0)
    }
    pub fn is_over(&self, now: i64) -> bool {
        now / 1000 > self.deadline
    }
    /// The data of the call that takes it, for [`BRIDGE`].
    pub fn claim(&self) -> String {
        // Where the signature stands and how long it is, and then it, to the end of a word.
        let [mut first, mut second, mut last] = [Word::default(); 3];
        first.copy_from_slice(&self.signature[..32]);
        second.copy_from_slice(&self.signature[32..64]);
        last[0] = 27 + self.signature[64] % 27;
        let number = |it: u64| Amount::from(it).word();
        let given = [word(&self.to), self.amount.word(), self.id, time(self.deadline), number(5 * 32), number(65), first, second, last];
        call("claim((address,uint256,bytes32,uint64),bytes)", &given)
    }
}

/// The data of the call that takes whole Stardust from a wallet back into the app, under a code by which the relay knows
/// whose it is.
pub fn deposit(code: Word, count: i64) -> Option<String> {
    let amount = whole(count).filter(|it| !it.is_zero())?;
    Some(call("sendToApp(bytes32,uint256)", &[code, amount.word()]))
}

/// What a wallet signs to be the account's.
pub fn link_words(address: &str, account: &str, at: i64) -> String {
    format!("Uplink Stardust: link {} to {account} at {at}", address.to_lowercase())
}
