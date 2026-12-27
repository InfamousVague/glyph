//! What a transaction does, read out of the bytes that are signed for it. The person is shown this and nothing else: a
//! transfer, or one of the calls that the app itself makes. Whatever else bytes may say is never signed.
use super::amount::Amount;
use super::chain::{Asset, OWN, STARDUST, STARDUST_TOKEN, same_address};
use super::stardust::signed::BRIDGE;
use super::tx::{Tx, Word, call, hexed};
use crate::circles::pay;
use crate::crypto::checksummed;
use crate::files::{hex, unhex};

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub asset: &'static Asset,
    /// The address that it goes to, or the contract that is called.
    pub to: String,
    /// What it moves, or lets be moved, at the most.
    pub value: Amount,
    /// What a call does, by the app's name for that; empty for a transfer.
    pub what: &'static str,
}

/// Which contract a call is for.
#[derive(Clone, Copy, PartialEq)]
enum Of {
    /// Any coin's own.
    Coin,
    Stardust,
    Bridge,
    Pass,
}

/// A call that the app makes: what it does, whose it is, how many words it is given, and which of them are the address
/// that it is for and the amount.
struct Known(&'static str, &'static str, Of, usize, Option<usize>, Option<usize>);

const KNOWN: [Known; 11] = [
    Known("", "transfer(address,uint256)", Of::Coin, 2, Some(0), Some(1)),
    Known("allow", "approve(address,uint256)", Of::Stardust, 2, Some(0), Some(1)),
    Known("deposit", "sendToApp(bytes32,uint256)", Of::Stardust, 2, None, Some(1)),
    Known("withdraw", "claim((address,uint256,bytes32,uint64),bytes)", Of::Bridge, 9, Some(0), Some(1)),
    Known("terms", "setTerms(bytes32,address,uint256,uint32,uint256)", Of::Pass, 5, None, None),
    Known("pay", "buy(address,bytes32,bytes32,uint256,uint32,uint256)", Of::Pass, 6, None, Some(5)),
    Known("pay", "deposit(address,bytes32,bytes32,uint256)", Of::Pass, 4, None, Some(3)),
    Known("leave", "leave(address,bytes32,bytes32)", Of::Pass, 3, None, None),
    Known("takeback", "withdraw(address,bytes32,bytes32)", Of::Pass, 3, None, None),
    Known("collect", "collect(address,bytes32,bytes32,address,uint256,bytes)", Of::Pass, 10, None, None),
    Known("collect", "collect(address,bytes32,bytes32,address,uint256,bytes32,bytes)", Of::Pass, 11, None, None),
];

impl Shown {
    pub fn read(unsigned: &[u8]) -> Option<Self> {
        let it = Tx::read(unsigned)?;
        if it.data == "0x" {
            return Some(Self { asset: Asset::on(it.chain, None)?, to: it.to, value: it.value, what: "" });
        }
        Self::call(it.chain, &it.to, &it.data).filter(|_| it.value.is_zero())
    }

    /// What it does to call `contract` with that.
    pub fn call(chain: i64, contract: &str, data: &str) -> Option<Self> {
        let data = unhex(data.strip_prefix("0x")?)?;
        let (selector, given) = data.split_first_chunk::<4>()?;
        let given: Vec<&Word> = given.as_chunks().0.iter().collect();
        let coin = Asset::on(chain, Some(contract));
        let is_of = |of| match of {
            Of::Coin => coin.is_some(),
            Of::Stardust => chain == OWN.id && same_address(contract, STARDUST_TOKEN),
            Of::Bridge => chain == OWN.id && same_address(contract, BRIDGE),
            Of::Pass => pay::is_pass(chain, contract),
        };
        let Known(what, _, _, words, to, value) = KNOWN.iter().find(|it| is_of(it.2) && call(it.1, &[]) == hexed(selector))?;
        // Not a byte more or less than it is given.
        (data.len() == 4 + 32 * words).then_some(())?;
        let address = |word: &Word| word.starts_with(&[0; 12]).then(|| checksummed(&hex(&word[12..])));
        let to = to.map_or(Some(contract.into()), |at| address(given[at]))?;
        // Nobody but a circle's pass is let take anything.
        (*what != "allow" || pay::is_pass(chain, &to)).then_some(())?;
        Some(Self { asset: coin.unwrap_or(&STARDUST), to, value: value.map_or_else(Amount::default, |at| Amount::from_word(given[at])), what })
    }
}
