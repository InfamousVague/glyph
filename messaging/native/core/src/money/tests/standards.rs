use super::super::amount::Amount;
use super::super::chain::Asset;
use super::super::names::{Act, signed_bytes};
use super::super::stardust::signed::{Typed, Voucher, whole};
use super::super::tx::{Domain, Tx, call, keccak, read_signature, record_hash, rlp, rlp_list, signer, text_hash, word};
use super::*;
use crate::crypto::verify;
use crate::json;
use crate::signed::read_wallet;
use crate::text::base64;

/// The examples of the RLP specification.
#[test]
fn bytes_are_laid_out_as_the_standard_shows() {
    let number = |it: u64| rlp(&Amount::from(it).bytes());
    assert_eq!(rlp(b"dog"), b"\x83dog");
    assert_eq!(rlp_list(&[rlp(b"cat"), rlp(b"dog")].concat()), b"\xc8\x83cat\x83dog");
    assert_eq!((rlp(b""), rlp_list(&[]), number(0)), (vec![0x80], vec![0xc0], vec![0x80]));
    assert_eq!((rlp(&[0]), number(15), number(1024)), (vec![0], vec![0x0f], vec![0x82, 4, 0]));
    let long = b"Lorem ipsum dolor sit amet, consectetur adipisicing elit";
    assert_eq!(rlp(long), [&[0xb8, 0x38][..], long].concat());
    let nothing = rlp_list(&[]);
    let one = rlp_list(&nothing);
    assert_eq!(
        rlp_list(&[nothing.clone(), one.clone(), rlp_list(&[nothing, one].concat())].concat()),
        [0xc7, 0xc0, 0xc1, 0xc0, 0xc3, 0xc0, 0xc1, 0xc0]
    );
}

/// EIP-155's example.
#[test]
fn a_transaction_is_signed_as_the_standard_shows() {
    let number = |it: u64| rlp(&Amount::from(it).bytes());
    let to = rlp(&[0x35; 20]);
    let fields = [number(9), number(20_000_000_000), number(21_000), to, number(1_000_000_000_000_000_000), rlp(&[])].concat();
    let hash = keccak(&rlp_list(&[fields, number(1), number(0), number(0)].concat()));
    assert_eq!(hex(&hash), "daf5a779ae972f972197303d7b574746c7ef83eadac0f2791ad23db92e4c8e53");
    // It ends in 0 there: 35, twice the chain and which of the two it is come to 37.
    let made = [
        "0x28ef61340bd939bc2195fe537567866003e1a15d3c71ff63e1590620aa636276",
        "67cbe9d8997f761aecb703304b3800ccf555c9f3dc64214b297fb1966a3b6d83",
        "1b",
    ];
    assert_eq!(text(&signed_by(&"46".repeat(32), &hash)), made.concat());
}

/// What Foundry 1.10.1 (`cast mktx` and `cast wallet sign`) makes with the same key.
#[test]
fn what_is_signed_is_what_another_tool_signs() {
    let payee = "0x3535353535353535353535353535353535353535";
    let tx = |nonce: u64, gas: u64, to: &str, value: &str, data: String| Tx {
        chain: 143,
        nonce: nonce.into(),
        tip: 2_000_000_000.into(),
        most: 102_000_000_000.into(),
        gas: gas.into(),
        to: to.into(),
        value: Amount::read(value).unwrap(),
        data,
    };
    let coins = tx(7, 21_000, payee, "1234567890000000000", "0x".into());
    let tokens = call("transfer(address,uint256)", &[word(payee), Amount::read("25000000000000000000").unwrap().word()]);
    let tokens = tx(8, 60_000, "0xe91003a0DB71E25B705B2f97fDD03739B4C30ee6", "0", tokens);
    let made = [
        concat!(
            "02f874818f0784773594008517bfac7c0082520894353535353535353535353535353535353535353588112210f4768db40080c080a0ba62711b6446469ac8b1",
            "55d18fddc1cd90759cff9e206a37da00f3c8f703f506a06b52e959d7d5eab288b6484af3fd7429bf0bf87130c39ab8400ad3ac2fa79ec4"
        ),
        concat!(
            "02f8b1818f0884773594008517bfac7c0082ea6094e91003a0db71e25b705b2f97fdd03739b4c30ee680b844a9059cbb00000000000000000000000035353535",
            "353535353535353535353535353535350000000000000000000000000000000000000000000000015af1d78b58c40000c001a09e4e5405122fd6061160e182b5",
            "e7153edefc83c2a6df38e1e62957bc4b8d06dba0253940f86e391a45c7cd9c94285fcc3b556dcac914615c37921db7b16a1e3930"
        ),
    ];
    for (tx, made) in [coins, tokens].iter().zip(made) {
        let signature = read_signature(text(&signed(&keccak(&tx.unsigned())))).unwrap();
        assert_eq!(tx.signed(&signature).0, format!("0x{made}"));
    }
    let words =
        "0x2f096d93197ad01f4da6d132537b954ae950436be25aecf2be1b17fbd2aa828e5c6c4a180f19e306d458e7b68257a9393c7284357fcc7ba2aadc8bcf038cffbd1b";
    assert_eq!(text(&signed(&text_hash("hello uplink"))), words);
}

/// EIP-712's example, the letter from Cow to Bob.
#[test]
fn a_record_is_signed_as_the_standard_shows() {
    const PERSON: &str = "Person(string name,address wallet)";
    let person = |name: &str, wallet: &str| record_hash(PERSON, &[keccak(name.as_bytes()), word(wallet)]);
    let domain = Domain { name: "Ether Mail", version: "1", chain: 1, contract: "0xCcCCccccCCCCcCCCCCCcCcCccCcCCCcCcccccccC" };
    assert_eq!(hex(&domain.hash()), "f2cee375fa42b42143804025fc449deafd50cc031ca257e0b194a650a912090f");
    let fields = [
        person("Cow", "0xCD2a3d9F938E13CD947Ec05AbC7FE734Df8DD826"),
        person("Bob", "0xbBbBBBBbbBBBbbbBbbBbbbbBBbBbbbbBbBbbBBbB"),
        keccak(b"Hello, Bob!"),
    ];
    let hash = domain.hash_to_sign(&format!("Mail(Person from,Person to,string contents){PERSON}"), &fields);
    assert_eq!(hex(&hash), "be609aee343fb3c4b28e1df9e632fca64fcfaede20f02e86244efddf30957bd2");
    let signature = signed_by(&hex(&keccak(b"cow")), &hash);
    let made = [
        "0x4355c47d63924e8a72e509b65029052eb6c299d53a04e167c5775fd466751c9d",
        "07299936d304c153f6443dfa05f40ff007d72911b6f72307f996231605b91562",
        "1c",
    ];
    assert_eq!(text(&signature), made.concat());
    assert_eq!(signer(&hash, &read_signature(&made.concat()).unwrap()).unwrap(), "0xCD2a3d9F938E13CD947Ec05AbC7FE734Df8DD826");
}

/// What the tests of Stardust's contracts hold their own to, by the wallet of the key 1.
#[test]
fn stardust_is_signed_for_as_its_contracts_check_it() {
    let asks = |to: Option<&str>, count: u64, nonce: &str| {
        let what = format!("0x{}", hex(&keccak(b"shop:frame-galaxy")));
        let message = json!({
            "from": "0x7e5f4552091a69125d5dfcb7b8c2659029395bdf", "to": to, "what": what, "nonce": nonce,
            "amount": format!("{count}000000000000000000"), "deadline": 1_767_225_600,
        });
        let token = "0x5FbDB2315678afecb367f032d93F642f64180aa3";
        let domain = json!({"name": "Stardust", "version": "2", "chainId": 10143, "verifyingContract": token});
        let kind = if to.is_some() { "Transfer" } else { "Spend" };
        Typed::read(&json!({"domain": domain, "primaryType": kind, "message": message})).unwrap().hash_to_sign()
    };
    let one = format!("{:064}", 1);
    let spend = asks(None, 250, "0");
    assert_eq!(hex(&spend), "3865ab0cd6b6225d6debdf3a62b19e0bc7dc5da6fb8d45095f87f6677f095547");
    let made = [
        "0x6d18c1f0e538c0e3f42ed1377656d3b873a8b5eb4e3b6d3e283bc84c24d2574c",
        "4f33c444ce5ff671ad785f568e2857d82be472b899382499fe2e4b11d480c074",
        "1b",
    ];
    assert_eq!(text(&signed_by(&one, &spend)), made.concat());
    let sent = asks(Some("0x2B5AD5c4795c026514f8317c7a215E218DcCD6cF"), 100, "1");
    assert_eq!(hex(&sent), "e586be3a60cd8d497f4a8fb3beb8ee79098281b98519b86d07d206e72faa7219");

    // What each bridge says of itself on the chain, those that were replaced too.
    let to = "0x7E5F4552091A69125d5DfCb7b8C2659029395Bdf";
    let voucher = "Voucher(address to,uint256 amount,bytes32 id,uint64 deadline)";
    let number = |it: u64| Amount::from(it).word();
    let fields = record_hash(voucher, &[word(to), whole(1000).unwrap().word(), [1; 32], number(1_767_225_600)]);
    for (bridge, domain) in [
        ("0x792F43eF83F90c3577ee06D5C96921568E7e948D", "8abfd3af0d4d7b048a69dc2bef9bf026037e3b1048eb53233e198424c73fbb56"),
        ("0x930E25719b31b4FF3f3F6169518409bfd3Fe2693", "d557ca46187b75e61e0bc887b1e132b619cd727b83e55b57a0c5e1a073a2327b"),
        ("0x0D6ed01CE3eDCbc19c52be58CEBCdae12C8c255d", "8e943a83843c5decdfc554868de651851be2a46003d4c866d07574cf022f8917"),
        ("0x76210Ae6b7b7527da46ec1211ef656bB95590203", "a8a16c0008e11724a8bfc9a877f94e24104b49e968fd7ecda1ec735dfaf6aed8"),
    ] {
        let said = json!({
            "to": to, "amount": "1000000000000000000000", "id": format!("0x{}", "01".repeat(32)), "deadline": 1_767_225_600,
            "chain": 10143, "bridge": bridge, "sig": format!("0x{}", "1".repeat(130)),
        });
        let hash = keccak(&[&[0x19, 1][..], &unhex(domain).unwrap(), &fields].concat());
        assert_eq!(Voucher::read(&said).unwrap().hash_to_sign(), Some(hash), "{bridge}");
    }
}

/// EIP-55's examples.
#[test]
fn an_address_mistyped_is_told_by_its_capitals() {
    for address in [
        "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed",
        "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359",
        "0xdbF03B407c01E7cD3CBea99509d93f8DDDC8C6FB",
        "0xD1220A0cf47c7B9Be7A2E6BA89F429762e7b9aDb",
    ] {
        assert_eq!(read_wallet(&address.to_lowercase()).as_deref(), Some(address));
        assert_eq!(read_wallet(address).as_deref(), Some(address));
        assert_eq!(read_wallet(&address.replace('b', "B")), None, "{address}");
    }
}

/// A signature has two forms, and chains take the one with the lower s.
#[test]
fn a_signature_in_its_other_form_is_nobodys() {
    let hash = text_hash("hello");
    let good = read_signature(text(&signed(&hash))).unwrap();
    assert_eq!(signer(&hash, &good).as_deref(), Some(OWN));
    let mut other = good;
    // The curve's order less s, and the other way round.
    let order = unhex("fffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141").unwrap();
    let mut borrow = 0;
    for at in (0..32).rev() {
        let left = i16::from(order[at]) - i16::from(good[32 + at]) - borrow;
        borrow = i16::from(left < 0);
        other[32 + at] = left.rem_euclid(256) as u8;
    }
    other[64] = 55 - good[64];
    assert_eq!(signer(&hash, &other), None);
    let short = |way| signer(&hash, &[&good[..64], &[way]].concat().try_into().unwrap());
    assert_eq!((short(good[64] - 27).as_deref(), short(29), short(2)), (Some(OWN), None, None));
}

#[test]
fn a_name_is_claimed_and_let_go_in_the_contracts_own_bytes() {
    let file = Json::read(include_str!("../../../vectors/name_chain_v1.json")).unwrap();
    let words = |key: &str| unhex(&text(at(&file, key))[2..]).unwrap();
    let public = base64::decode(text(at(&file, "key"))).unwrap();
    let (name, public) = (words("nameKey").try_into().unwrap(), public.try_into().unwrap());
    for case in list(at(&file, "cases")) {
        let get = |key| number(at(case, key));
        let act = if get("op") == 1 { Act::Claim } else { Act::Release };
        let bytes = signed_bytes(get_chain(&file), text(at(&file, "contract")), act, &name, &public, get("nonce") as u64, get("deadline"));
        assert_eq!(hex(&bytes), text(at(case, "hex")));
        let signature = ["r", "s"].map(|key| unhex(&text(at(case, key))[2..]).unwrap()).concat();
        assert!(verify(&public, &bytes, &signature));
    }
}
fn get_chain(file: &Json) -> i64 {
    number(at(file, "chain"))
}

/// What the contracts' own calls begin with, as every chain's sites list them.
#[test]
fn calls_begin_as_they_are_known_to() {
    assert_eq!(call("transfer(address,uint256)", &[]), "0xa9059cbb");
    assert_eq!(call("balanceOf(address)", &[]), "0x70a08231");
    assert_eq!(Asset::all().map(Asset::id).collect::<Vec<_>>(), ["143", "143:usdc", "10143", "10143:sdust"]);
}
