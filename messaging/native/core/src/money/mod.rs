//! Money: what a wallet holds and pays, and the cards that say so in a chat. A person sees what a payment costs before
//! anything is signed, and what is signed is what they saw. A card, a relay, a chain's server and a connected wallet are
//! all outside: an amount, a coin or an address of theirs counts only once it was held to what the app knows itself.
//!
//! No key of a wallet comes in here. What is to be signed is asked for by its hash.
pub mod amount;
pub mod book;
pub mod cards;
pub mod catalog;
pub mod chain;
pub mod connect;
pub mod drawer;
pub mod gifts;
pub mod holders;
pub mod names;
pub mod outside;
pub mod pages;
pub mod pass_page;
pub mod passes;
pub mod payments;
pub mod shop;
pub mod shown;
pub mod spending;
pub mod stardust;
pub mod told;
pub mod tx;
pub mod vpn;
pub mod wallet;

#[cfg(test)]
mod tests;

use crate::running::{Core, Engine};
use holders::Holders;
use passes::Passes;
use spending::Spending;
use told::Why;
use wallet::{MoneyNo, Wallet};

/// Dart's UTF-8 decoder consumes one leading byte order mark. Size limits
/// still apply to all the bytes received.
fn reply_bytes(body: &[u8]) -> &[u8] {
    body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body)
}

#[derive(Default)]
pub struct Money {
    pub wallet: Wallet,
    pub gifts: gifts::Gifts,
    pub shop: shop::Shop,
    pub spending: Spending,
    pub passes: Passes,
    pub holders: Holders,
}

impl Engine for Money {
    fn settle(&mut self) {
        self.wallet.settle();
        self.spending.settle();
        self.passes.settle();
    }
}

/// Does what is to be done after something happened, and sees to being woken.
fn run(core: &mut Core) {
    wallet::work(core);
    spending::work(core);
    // What Stardust has the wallet pay.
    wallet::work(core);
    holders::work(core);
    let it = &core.money;
    match [it.wallet.next(), it.spending.next(), it.passes.next(), it.holders.next()].into_iter().flatten().min() {
        Some(at) => core.later("money", at - core.now, wake),
        None => core.not_later("money"),
    }
}
fn wake(core: &mut Core) {
    wallet::tick(core);
    spending::tick(core);
    passes::tick(core);
    holders::tick(core);
    run(core);
}

/// Why something didn't happen, and what there is to say beside that.
fn no(why: Why) -> (MoneyNo, String) {
    let said = match &why {
        Why::Refused(words) | Why::Stardust(words) => words.clone(),
        Why::TooMuch(amount) | Why::NoFee(amount) => amount.digits(),
        _ => String::new(),
    };
    let no = match why {
        Why::Silent => MoneyNo::Silent,
        Why::Refused(_) => MoneyNo::Refused,
        Why::Stardust(_) => MoneyNo::Stardust,
        Why::Declined => MoneyNo::Declined,
        Why::Unsure => MoneyNo::Unsure,
        Why::TooMuch(_) => MoneyNo::TooMuch,
        Why::NoFee(_) => MoneyNo::NoFee,
        Why::NoAmount => MoneyNo::NoAmount,
        Why::NotAnAmount => MoneyNo::NotAnAmount,
        Why::NotAnAddress => MoneyNo::NotAnAddress,
        Why::OwnAddress => MoneyNo::OwnAddress,
        Why::TheContract => MoneyNo::TheContract,
        Why::NotItsCoin => MoneyNo::NotItsCoin,
        Why::Busy => MoneyNo::Busy,
        Why::NoWallet => MoneyNo::NoWallet,
        Why::NoAccount => MoneyNo::NoAccount,
        Why::Reconnect => MoneyNo::Reconnect,
        Why::NoAnswer => MoneyNo::NoAnswer,
        Why::Ended => MoneyNo::Ended,
        Why::TurnedAway => MoneyNo::TurnedAway,
    };
    (no, said)
}
