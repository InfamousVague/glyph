use super::super::chain::{MON, NOWHERE, STARDUST, STARDUST_TOKEN, TEST_MON, USDC, transfer_call};
use super::super::shown::Shown;
use super::super::stardust::signed::{BRIDGE, deposit, whole};
use super::super::tx::{Tx, hexed, rlp, rlp_list};
use super::*;
use crate::circles::pay::{Receipt, Terms, approve_call};

const PASS: &str = "0x0756914Af1A02F5bfaC391eAEDeCE4d1C57EFF05";

fn tx(to: &str, value: u64, data: &str) -> Tx {
    let (nonce, tip, most, gas) = (7.into(), 2.into(), 202.into(), 50_000.into());
    Tx { chain: 10143, nonce, tip, most, gas, to: to.into(), value: value.into(), data: data.into() }
}
fn shown(it: &Tx) -> Option<(&'static str, String, String)> {
    let read = Shown::read(&it.unsigned())?;
    assert_eq!(read.asset.chain.id, it.chain);
    Some((read.what, read.to, read.value.digits()))
}

#[test]
fn what_is_shown_is_read_from_the_bytes_that_are_signed() {
    let terms =
        Terms { owner: MAYA.into(), tag: HASH.into(), chain: 10143, contract: PASS.into(), price: 5, days: 30, post_price: 2, signature: None };
    let receipt = Receipt { wallet: MAYA.into(), epoch: 0, total: 4, signature: [1; 65], post: None };
    let named = Receipt { post: Some([9; 32]), ..receipt.clone() };
    let five = whole(5).unwrap().digits();
    let calls = [
        (STARDUST_TOKEN, transfer_call(MAYA, whole(5).unwrap()), ("", MAYA, &*five)),
        (STARDUST_TOKEN, approve_call(PASS, 60), ("allow", PASS, "60")),
        (STARDUST_TOKEN, deposit([7; 32], 5).unwrap(), ("deposit", STARDUST_TOKEN, &five)),
        (PASS, terms.set_terms_call(OWN), ("terms", PASS, "0")),
        (PASS, terms.buy_call("me", 12, 60), ("pay", PASS, "60")),
        (PASS, terms.deposit_call("me", 20), ("pay", PASS, "20")),
        (PASS, terms.leave_call("me"), ("leave", PASS, "0")),
        (PASS, terms.withdraw_call("me"), ("takeback", PASS, "0")),
        (PASS, terms.collect_call("me", &receipt), ("collect", PASS, "0")),
        (PASS, terms.collect_call("me", &named), ("collect", PASS, "0")),
    ];
    for (contract, data, (what, to, value)) in calls {
        let it = tx(contract, 0, &data);
        assert_eq!(shown(&it), Some((what, to.into(), value.into())));
        assert_eq!(Tx::read(&it.unsigned()), Some(it.clone()));
        // Not with coins beside it, on another chain, to another contract, nor with a byte more or less.
        assert_eq!(shown(&Tx { value: 1.into(), ..it.clone() }), None);
        assert_eq!(shown(&Tx { to: BRIDGE.into(), ..it.clone() }), None);
        assert_eq!(shown(&Tx { chain: 143, ..it.clone() }), None);
        assert_eq!(shown(&Tx { data: format!("{data}00"), ..it.clone() }), None);
        assert_eq!(shown(&Tx { data: data[..data.len() - 2].into(), ..it }), None);
    }
    assert_eq!(shown(&tx(MAYA, 5, "0x")), Some(("", MAYA.into(), "5".into())));
    assert_eq!(Shown::read(&tx(MAYA, 5, "0x").unsigned()).unwrap().asset, &TEST_MON);
    let main = |to: &str, value: u64, data: String| Shown::read(&Tx { chain: 143, ..tx(to, value, &data) }.unsigned()).map(|it| it.asset);
    assert_eq!(main(MAYA, 5, "0x".into()), Some(&MON));
    assert_eq!(main(USDC.token.unwrap(), 0, transfer_call(MAYA, 5.into())), Some(&USDC));

    // Nobody but a pass is let take anything, and no unknown call is made.
    assert_eq!(shown(&tx(STARDUST_TOKEN, 0, &approve_call(MAYA, 60))), None);
    assert_eq!(shown(&tx(STARDUST_TOKEN, 0, "0x12345678")), None);
    assert_eq!(shown(&tx(MAYA, 0, "0x12")), None);
    // An address of which more than the address is said.
    let long = transfer_call(MAYA, 5.into()).replacen("000000000000000000000000", "000000000000000000000001", 1);
    assert_eq!(shown(&tx(STARDUST_TOKEN, 0, &long)), None);
    assert_eq!(STARDUST.token, Some(STARDUST_TOKEN));
}

#[test]
fn bytes_that_are_no_transaction_are_not_read() {
    let good = tx(MAYA, 1000, "0x").unsigned();
    assert!(Tx::read(&good).is_some());
    for at in 0..good.len() {
        assert_eq!(Tx::read(&good[..at]), None);
        let mut other = good.clone();
        other[at] ^= 0x80;
        // Another number may be read, and then these are its very bytes.
        assert!(Tx::read(&other).is_none_or(|it| it.unsigned() == other));
    }
    let [no, one, to] = [rlp(&[]), rlp(&[1]), rlp(&[0x11; 20])];
    let list = |parts: &[&[u8]]| [&[2][..], &rlp_list(&parts.concat())].concat();
    let nothing = rlp_list(&[]);
    assert!(Tx::read(&list(&[&one, &no, &no, &no, &no, &to, &no, &no, &nothing])).is_some());
    // A zero before a number, addresses it says it will read, more after it, and lengths that run away.
    assert_eq!(Tx::read(&list(&[&one, &rlp(&[0]), &no, &no, &no, &to, &no, &no, &nothing])), None);
    assert_eq!(Tx::read(&list(&[&one, &no, &no, &no, &no, &to, &no, &no, &rlp_list(&one)])), None);
    assert_eq!(Tx::read(&list(&[&one, &no, &no, &no, &no, &to, &no, &no, &nothing, &one])), None);
    assert_eq!(Tx::read(&[2, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]), None);
    assert_eq!(Tx::read(&[2, 0xc1, 0xbf]), None);
    assert_eq!(hexed(&[]), "0x");
    assert_eq!(shown(&tx(NOWHERE, 1, "0x")).unwrap().1, NOWHERE);
}
