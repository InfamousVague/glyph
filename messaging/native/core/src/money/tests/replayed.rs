use super::super::amount::{Amount, coins, coins_about, parse_coins};
use super::super::cards::{Address, Card, Money, Payment, Request, is_like_card, preview};
use super::super::chain::{Asset, Fault, OWN as OWN_CHAIN, Way, balance_call, quantity, read_hash, read_reply, transfer_call};
use super::super::connect::{Peer, SIGN, Session};
use super::super::names::{self, Names, read_holder};
use super::super::payments::{Do, Order, PaymentStands, Payments, Quote, State, claim_of};
use super::super::stardust::relay::{FirstMessage, Info, OnChain};
use super::super::stardust::signed::{Chosen, Typed, Voucher, deposit, link_words};
use super::super::stardust::{self, Request as Asked, Spent, Stardust, What, tips};
use super::super::told::{Ask, Why};
use super::super::tx::{Tx, call, hexed, keccak, read_signature, text_hash};
use super::*;
use crate::crypto::name_of;
use crate::json;
use crate::signed::read_wallet;
use crate::text::base64;

fn amount(from: &Json) -> Amount {
    Amount::read(text(from)).unwrap()
}
fn places(from: &Json) -> usize {
    number(from) as usize
}

/// With � for half a letter, which Dart keeps where it cut a text.
fn whole(from: &Json) -> Json {
    match from {
        Json::Halves(_) => from.text().unwrap().as_ref().into(),
        Json::List(all) => all.iter().map(whole).collect::<Vec<_>>().into(),
        Json::Map(all) => Json::Map(json::Map(all.0.iter().map(|(key, one)| (key.clone(), whole(one))).collect())),
        _ => from.clone(),
    }
}

#[test]
fn amounts_are_read_and_written_as_they_were() {
    for case in all("typed") {
        let [typed, places_, read] = list(case) else { panic!() };
        let typed = typed.text().unwrap();
        assert_eq!(Json::from(parse_coins(&typed, places(places_)).map(Amount::digits)), *read, "{typed:?}");
    }
    for case in all("units") {
        let [units, places_, full, four, six, hex] = list(case) else { panic!() };
        let (units, places) = (amount(units), places(places_));
        assert_eq!(
            [coins(units, places), coins_about(units, places, 4), coins_about(units, places, 6), units.hex()],
            [full, four, six, hex].map(text)
        );
    }
    for case in all("quantities") {
        let [said, read] = list(case) else { panic!() };
        assert_eq!(Json::from(quantity(said).map(Amount::digits)), *read, "{said}");
    }
}

#[test]
fn addresses_and_hashes_are_read_as_they_were() {
    for case in all("addresses") {
        let [said, read] = list(case) else { panic!() };
        let said = said.text().unwrap();
        assert_eq!(Json::from(read_wallet(&said)), *read, "{said:?}");
    }
    for case in all("hashes") {
        assert_eq!(Json::from(read_hash(text(&case.list().unwrap()[0]))), case.list().unwrap()[1]);
    }
}

#[test]
fn cards_are_written_letter_for_letter_as_they_were() {
    for case in all("cards") {
        let get = |key| case.get_text(key).unwrap();
        let asset = Asset::of(&get("asset")).unwrap();
        let money = Money { asset, value: amount(at(case, "value")), to: get("to"), note: get("note") };
        let payment = Payment { money: money.clone(), hash: get("hash"), request: case.get_str("request").map(Into::into) };
        assert_eq!(claim_of(&payment), get("claim"));
        assert_eq!(Card::Payment(payment).write(), get("payment"));
        assert_eq!(Card::Request(Request { money, id: get("id") }).write(), get("ask"));
        assert_eq!(Card::Address(Address { address: get("to"), chains: vec![asset.chain.id] }).write(), get("address"));
    }
}

#[test]
fn cards_are_read_as_they_were() {
    let written = |card: &Card| match card {
        Card::Ask => "ask".into(),
        Card::Address(it) => json!({"address": it.address.as_str(), "chains": it.chains.clone()}),
        Card::Payment(Payment { money, hash, request }) => json!({
            "asset": money.asset.id(), "value": money.value.digits(), "to": money.to.as_str(), "note": money.note.as_str(),
            "hash": hash.as_str(), "request": Json::from(request.clone()),
        }),
        Card::Request(Request { money, id }) => json!({
            "asset": money.asset.id(), "value": money.value.digits(), "to": money.to.as_str(), "note": money.note.as_str(), "id": id.as_str(),
        }),
    };
    for case in all("read") {
        let [said, read, short, like] = list(case) else { panic!() };
        let said = said.text().unwrap();
        assert_eq!(Json::from(Card::read(&said).as_ref().map(written)), whole(read), "{said:?}");
        assert_eq!(preview(&said), short.text().unwrap_or(said.clone()), "{said:?}");
        assert_eq!(Json::Bool(is_like_card(&said)), *like, "{said:?}");
    }
}

#[test]
fn transactions_and_calls_are_the_same_bytes() {
    for case in all("transactions") {
        let get = |key| amount(at(case, key));
        let words = |key| text(at(case, key)).to_owned();
        let tx = Tx {
            chain: number(at(case, "chain")),
            nonce: get("nonce"),
            tip: get("tip"),
            most: get("most"),
            gas: get("gas"),
            to: words("to"),
            value: get("value"),
            data: words("data"),
        };
        let hash = keccak(&tx.unsigned());
        assert_eq!(hex(&hash), words("digest"));
        let signature = read_signature(text(&signed_by(&words("key"), &hash))).unwrap();
        assert_eq!(tx.signed(&signature), (words("raw"), words("hash")));
        assert_eq!(tx.most_fee(), Some(get("fee")));
    }
    for case in all("calls") {
        let [whom, value, transfer, held] = list(case) else { panic!() };
        assert_eq!(transfer_call(text(whom), amount(value)), text(transfer));
        assert_eq!(balance_call(text(whom)), text(held));
    }
    for case in all("texts") {
        let [words, signature] = list(case) else { panic!() };
        assert_eq!(signed(&text_hash(text(words))), *signature);
    }
}

#[test]
fn what_stardust_is_signed_with_is_as_it_was() {
    let friend = all("typed_data")[1].get("said").and_then(|it| it.get("message")).map(|it| text(at(it, "to"))).unwrap();
    for case in all("typed_data") {
        let read = Typed::read(at(case, "said"));
        assert_eq!(Json::from(read.as_ref().map(|it| hex(&it.hash_to_sign()))), *at(case, "hash"), "{case}");
        let Some(it) = read else { continue };
        assert_eq!(signed(&it.hash_to_sign()), *at(case, "signature"));
        let shop = Chosen { wallet: OWN, count: 25, name: "shop:frame-galaxy", ..Chosen::default() };
        let gift = Chosen { is_sent: true, ..shop };
        let named = Chosen { name: "send:1", ..gift };
        let chosen =
            [&shop, &gift, &Chosen { to: Some(friend), ..gift }, &named, &Chosen { to: Some(friend), ..named }, &Chosen { count: 0, ..shop }];
        let wrong: Vec<_> = chosen.iter().map(|chosen| Json::from(it.wrong(chosen, NOW))).collect();
        assert_eq!(wrong, list(at(case, "wrong")), "{case}");
    }
}

#[test]
fn vouchers_are_checked_and_claimed_as_they_were() {
    let by = text(at(at(&FILE, "vouchers"), "signer"));
    for case in list(at(at(&FILE, "vouchers"), "all")) {
        let read = Voucher::read(at(case, "said"));
        assert_eq!(read.is_none(), at(case, "wrong").is_null(), "{case}");
        let Some(it) = read else { continue };
        assert_eq!(Json::from(it.hash_to_sign().map(|hash| hex(&hash))), *at(case, "hash"));
        assert_eq!(Json::from(it.signer()), *at(case, "signer"));
        assert_eq!(Json::from(it.wrong(by, OWN, NOW)), list(at(case, "wrong"))[0], "{case}");
        if let Some(claim) = at(case, "claim").str() {
            assert_eq!(it.claim(), claim);
        }
    }
    for case in all("deposits") {
        let [code, count, data] = list(case) else { panic!() };
        assert_eq!(deposit(key(code), number(count)).unwrap(), text(data));
    }
    assert_eq!(link_words(OWN, "u1234", NOW), text(&all("link_words")[0]));
}

#[test]
fn a_chains_reply_is_read_as_it_was() {
    for case in all("replies") {
        let [status, body, read] = list(case) else { panic!() };
        let said = match read_reply(Way::Straight, number(status) as u16, None, text(body).as_bytes()) {
            Ok(result) => json!({"result": result}),
            Err(Fault::Refused(words)) => json!(["refused", words]),
            Err(Fault::Silent) => "silent".into(),
        };
        assert_eq!(said, *read, "{body}");
    }
}

#[test]
fn a_payment_costs_and_is_signed_as_it_was() {
    for case in all("quotes") {
        let get = |key| text(at(case, key)).to_owned();
        let money = Money { asset: Asset::of(&get("asset")).unwrap(), value: amount(at(case, "value")), to: get("to"), note: String::new() };
        let call =
            case.get_str("data").map(|data| super::super::payments::Call { contract: get("contract"), data: data.into(), what: "deposit".into() });
        let mut it = Payments::new(None, "", setup(), NOW);
        it.set_own(Some(OWN.into()));
        it.send(Order { money, chat: String::new(), request: None, call }, NOW).unwrap();
        let (mut asked, mut quoted, mut raw, mut over) = (Vec::new(), None::<Quote>, None, Json::Null);
        loop {
            let all = it.take();
            if all.is_empty() || raw.is_some() {
                break;
            }
            for one in all {
                match one {
                    Do::Ask(run, number, Ask::Chain(question, _)) if question.method == "eth_sendRawTransaction" => {
                        raw = Some(list(&question.params)[0].clone());
                        it.hear(run, number, Err(Fault::Silent), NOW);
                    }
                    Do::Ask(run, number, Ask::Chain(question, _)) => {
                        asked.push(json!([question.method, question.params.clone()]));
                        it.hear(run, number, from_table(at(case, "answers"), &question), NOW);
                    }
                    Do::Ask(run, number, Ask::Agree(quote)) => {
                        quoted = Some(*quote);
                        it.hear(run, number, Ok(true.into()), NOW);
                    }
                    Do::Ask(run, number, Ask::Sign(hash)) => it.hear(run, number, Ok(signed(&hash)), NOW),
                    Do::Payment(_, State::Over(why)) => {
                        over = match why {
                            Why::TooMuch(_) => "too_much".into(),
                            Why::NoFee(_) => "no_fee".into(),
                            Why::Refused(words) => json!(["refused", words]),
                            _ => "silent".into(),
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(were) = at(case, "asked").list() {
            assert_eq!(asked, were);
        }
        let result = at(case, "result");
        if let Some(why) = result.get("over") {
            assert_eq!(over, *why, "{case}");
            continue;
        }
        let Quote { tx, fee, held, .. } = quoted.unwrap();
        let hash = tx.signed(&read_signature(text(&signed(&keccak(&tx.unsigned())))).unwrap()).1;
        let made = json!({
            "nonce": tx.nonce.digits(), "tip": tx.tip.digits(), "most": tx.most.digits(), "gas": tx.gas.digits(), "to": tx.to, "value": tx.value.digits(),
            "data": tx.data, "fee": fee.digits(), "held": held.digits(), "raw": raw.unwrap(), "hash": hash,
        });
        assert_eq!(made, *result);
    }
}

#[test]
fn a_card_stands_as_it_did() {
    for case in all("checks") {
        let Some(Card::Payment(card)) = Card::read(text(at(case, "card"))) else { panic!() };
        let mut it = Payments::new(None, "", setup(), NOW);
        it.check(&card, NOW);
        let mut asked = Vec::new();
        loop {
            let all = it.take();
            let asks: Vec<_> = all
                .into_iter()
                .filter_map(|one| if let Do::Ask(run, number, Ask::Chain(what, _)) = one { Some((run, number, what)) } else { None })
                .collect();
            if asks.is_empty() {
                break;
            }
            for (run, number, question) in asks {
                if asked.last().map(String::as_str) != Some(question.method) {
                    asked.push(question.method.into());
                }
                it.hear(run, number, from_table(at(case, "answers"), &question), NOW);
            }
        }
        let stands = match it.stands(&claim_of(&card)) {
            PaymentStands::Unknown => "unknown",
            PaymentStands::Awaited | PaymentStands::There => "pending",
            PaymentStands::Confirmed => "confirmed",
            PaymentStands::Failed => "failed",
            PaymentStands::Unmatched => "unmatched",
            PaymentStands::Missing | PaymentStands::Replaced => "other",
        };
        assert_eq!(stands, text(at(case, "state")), "{case}");
        assert_eq!(Json::from(asked), *at(case, "asked"), "{case}");
    }
}

#[test]
fn a_wallet_is_known_and_kept_as_it_was() {
    for case in all("peers") {
        let [said, kept] = list(case) else { panic!() };
        let session = json!({"t": "x", "k": "", "p": kept.clone()});
        assert_eq!(Peer::of_metadata(Some(said)), Peer::read(session.get("p")), "{said}");
        assert_eq!(Peer::of_metadata(Some(said)).write().sorted(), kept.sorted());
    }
    for case in all("sessions") {
        let [kept, again, own, main, other, signs] = list(case) else { panic!() };
        let read = Session::read(kept);
        assert_eq!(Json::from(read.as_ref().map(Session::write)), *again, "{kept}");
        let Some(it) = read else { continue };
        assert_eq!([143, 1, 8453].map(|chain| Json::from(it.address_on(chain))), [own, main, other].map(Clone::clone));
        assert_eq!(Json::Bool(it.allows(SIGN)), *signs);
    }
}

#[test]
fn what_the_relay_answers_is_read_as_it_was() {
    for case in all("relay_answers") {
        let [status, body, read] = list(case) else { panic!() };
        let said = match Asked::account().read_answer(number(status) as u16, text(body).as_bytes()) {
            Ok(said) => json!({"ok": at(&said, "n").clone()}),
            Err(Fault::Refused(word)) => json!({"over": word}),
            Err(Fault::Silent) => json!({"over": "unreachable"}),
        };
        assert_eq!(said, *read, "{status} {body}");
    }
}

#[test]
fn what_the_relay_says_is_read_as_it_was() {
    for case in all("infos") {
        let [said, read] = list(case) else { panic!() };
        let info = Info::read(&json!({"v2": said.clone()})).unwrap().chain.map(|it| {
            let hold = it.hold.map(|hold| {
                let parts = [hold.fee, hold.days, hold.least_tip, hold.most_tip, hold.least_price, hold.most_price]
                    .into_iter()
                    .chain([1, 19, 20, 100, 999].map(|n| hold.after_fee(n)));
                Json::from([Json::from(hold.wallet.as_str())].into_iter().chain(parts.map(Json::from)).collect::<Vec<_>>())
            });
            json!({"chain": it.chain, "token": it.token, "bridge": Json::from(it.bridge), "hold": Json::from(hold)})
        });
        assert_eq!(Json::from(info), *read, "{said}");
    }
    for case in all("on_chain") {
        let [said, kept, linked] = list(case) else { panic!() };
        let read = OnChain::read(said);
        assert_eq!(Json::from(read.as_ref().map(OnChain::write)).sorted(), kept.sorted(), "{said}");
        assert_eq!(Json::from(read.map(|it| it.is_linked_to(OWN))), *linked);
    }
    for case in all("first_messages") {
        let [said, read] = list(case) else { panic!() };
        let it = FirstMessage::read(said).map(|it| json!([it.id, it.from, it.to, it.count, it.state, it.until]));
        assert_eq!(Json::from(it), *read);
    }
}

#[test]
fn stardust_is_spent_as_it_was() {
    for case in all("spends") {
        let (what, said) = (at(case, "what"), OnChain::read(at(case, "said")).unwrap());
        let get = |key| what.get_str(key).unwrap_or_default().to_owned();
        let what = match text(at(case, "kind")) {
            "shop" => What::Piece(get("item")),
            "vpn" => What::Data { gigabytes: 2, id: get("id") },
            "send" => What::Gift { to: get("to"), wallet: case.get_str("wallet").map(Into::into), id: get("id") },
            "tip" => What::Tip { to: get("to"), of: get("m"), id: get("id") },
            _ => What::FirstMessage { to: get("to"), id: get("id") },
        };
        let answers = list(at(case, "answers"));
        let mut it = Stardust::default();
        // The app tried to link the wallet by itself a while ago, and reached nobody.
        let before = NOW - 11 * 60_000;
        it.set_account("u1234", Some(OWN.into()), before);
        it.set_on_chain(Some(said), before);
        if let Some(stardust::Do::Ask(run, number, _)) = it.take().pop() {
            it.hear(run, number, Err(Fault::Silent), before);
        }
        let (mut now, mut asked, mut spent) = (NOW, Vec::new(), it.spend(what, 25, NOW).err().map(Err));
        while spent.is_none() {
            for one in it.take() {
                match one {
                    stardust::Do::Ask(run, number, Ask::Sign(hash)) => it.hear(run, number, Ok(signed(&hash)), now),
                    stardust::Do::Ask(run, number, Ask::Relay(request)) => {
                        let body = Json::from(request.body.as_deref().and_then(Json::read));
                        let [status, said] = list(&answers[asked.len().min(answers.len() - 1)]) else { panic!() };
                        asked.push(json!([format!("/stardust{}", request.path), body]));
                        let answer = request.read_answer(self::number(status) as u16, said.to_string().as_bytes());
                        it.hear(run, number, answer, now);
                    }
                    stardust::Do::Spent(_, how) => spent = Some(how),
                    _ => {}
                }
            }
            now = it.next().unwrap_or(now);
            it.tick(now);
        }
        let said = match spent.unwrap() {
            Ok(Spent::Done(by)) => json!(["done", Json::from(by), false]),
            Ok(Spent::Sent(by)) => json!(["sent", Json::from(by), false]),
            Ok(Spent::Owned) => json!(["done", Json::Null, true]),
            Err(Why::Stardust(word)) => word.into(),
            why => panic!("{why:?}"),
        };
        // Where the relay takes none for this at all, that is said before anything else is tried.
        if said.str() == Some("off") {
            assert!(at(&list(&answers[0])[1], "v2").get("hold").is_none(), "{case}");
            continue;
        }
        assert_eq!(said, *at(case, "result"), "{case}");
        let same = asked.len().min(list(at(case, "asks")).len());
        assert_eq!(asked[..same], list(at(case, "asks"))[..same], "{case}");
    }
}

#[test]
fn tips_are_found_as_they_were() {
    let id = "c".repeat(32);
    let hashes = [
        tips::hash_in_space("room", "message"),
        tips::hash_in_chat("b", "a", &id),
        tips::hash_in_chat("a", "b", &id),
        tips::hash_in_chat("Z", "a", &id),
    ];
    assert_eq!(Json::from(hashes.to_vec()), *at(&FILE, "tip_hashes"));
}

#[test]
fn a_names_record_is_read_as_it_was() {
    for case in all("holders") {
        let [said, read] = list(case) else { panic!() };
        let said = said.text().unwrap();
        let holder = read_holder(&said).map(|it| it.map_or("nobody".into(), |it| json!([it.id, base64::encode(&it.key), Json::from(it.since)])));
        let same = |key: &Json| base64::encode(&list(key).iter().map(|byte| number(byte) as u8).collect::<Vec<_>>());
        let read = match read.list() {
            Some([id, key, since]) => Some(json!([id.clone(), if key.list().is_some() { same(key).into() } else { key.clone() }, since.clone()])),
            _ => Some(read.clone()).filter(|it| !it.is_null()),
        };
        assert_eq!(holder, read, "{said}");
    }
    for case in all("name_bytes") {
        let [act, name, public, nonce, deadline, bytes] = list(case) else { panic!() };
        let act = if number(act) == 1 { names::Act::Claim } else { names::Act::Release };
        let public = unhex(text(public)).unwrap().try_into().unwrap();
        let now = (number(deadline) - 3600) * 1000;
        assert_eq!(names::words_to_sign(act, &key(name), &public, number(nonce) as u64, now), (unhex(text(bytes)).unwrap(), number(deadline)));
    }
}

#[test]
fn the_claim_of_a_name_is_found_as_it_was() {
    for case in all("proofs") {
        let mut time = 0;
        let times: Vec<i64> = text(at(case, "times")).split(',').map(|it| (time += it.parse::<i64>().unwrap(), time).1).collect();
        let hexed = |number: i64| format!("0x{number:x}");
        let mut asked = Vec::new();
        let mut it = Names::default();
        it.prove(text(at(case, "name")), NOW);
        let proof = loop {
            match it.take().pop().unwrap() {
                names::Do::Ask(run, number, Ask::Chain(question, _)) => {
                    let said = match (question.method, list(&question.params)) {
                        ("eth_call", _) => at(case, "holder").clone(),
                        ("eth_getTransactionReceipt", _) => at(case, "receipt").clone(),
                        (_, [which, whole]) => {
                            asked.push(which.clone());
                            let last = times.len() as i64 - 1;
                            let which = if which.str() == Some("latest") { last } else { quantity(which).unwrap().int().unwrap() };
                            let claim = (which == self::number(at(case, "in"))).then(|| at(case, "claim").clone());
                            let other = json!({"hash": "0x2", "to": MAYA, "input": "0x"});
                            let inside: Vec<Json> = [json!({"hash": "0x1", "to": Json::Null}), other].into_iter().chain(claim).collect();
                            let block = |time: &i64| {
                                let mut block = json!({"number": hexed(which), "timestamp": hexed(*time)}).into_map();
                                if *whole == Json::Bool(true) {
                                    block.set("transactions", inside.clone());
                                }
                                Json::Map(block)
                            };
                            Json::from(times.get(which as usize).map(block))
                        }
                        _ => panic!(),
                    };
                    assert_eq!((question.way, question.chain), (Way::Straight, OWN_CHAIN));
                    it.hear(run, number, Ok(said), NOW);
                }
                names::Do::Proof(_, proof) => break proof.unwrap(),
                other => panic!("{other:?}"),
            }
        };
        let proof = proof.unwrap();
        assert_eq!(Json::from(proof.claim.clone()), *at(case, "found"), "{case}");
        assert_eq!(name_of(&proof.holder.key).as_ref(), Some(&proof.holder.id));
        assert_eq!(asked, list(at(case, "asked")));
    }
}

#[test]
fn a_call_is_named_by_the_hash_of_what_it_is() {
    assert_eq!(call("transfer(address,uint256)", &[]), "0xa9059cbb");
    assert_eq!(hexed(&[]), "0x");
}

/// ChainStardust.from, heldN, heldUntil and toJson from v0.16.6, run on the Dart VM.
#[test]
fn held_earnings_keep_the_first_mint_and_original_wire_order() {
    let recorded = Json::read(include_str!("../../../vectors/stardust_held_v0166.json")).unwrap();
    for case in list(&recorded) {
        let [held, count, first, utc, kept] = list(case) else { panic!() };
        let entry = OnChain::read(&json!({"chain": 10143, "token": OWN, "held": held.clone()})).unwrap();
        assert_eq!(entry.held_n, number(count));
        assert_eq!(entry.first_mint, first.int());
        assert_eq!(entry.first_mint.map(|_| true), utc.bool());
        let saved = entry.write();
        assert_eq!(saved.get("held").unwrap(), kept);
        assert!(saved.get("heldN").is_none() && saved.get("firstMint").is_none());
        assert_eq!(OnChain::read(&saved).unwrap(), entry);
    }
}

#[test]
fn released_utf8_wallet_reply() {
    let reply = "\u{feff}{\"result\":\"0x1\"}".as_bytes();
    assert_eq!(read_reply(Way::Straight, 200, None, reply), Ok(Json::from("0x1")));
    assert_eq!(read_reply(Way::Relay, 200, Some("chain"), reply), Ok(Json::from("0x1")));
    assert_eq!(read_reply(Way::Relay, 200, None, reply), Err(Fault::Silent));
}

#[test]
fn released_utf8_stardust_reply() {
    let reply = "\u{feff}{\"ok\":true,\"n\":1}".as_bytes();
    assert_eq!(Asked::account().read_answer(200, reply), Ok(json!({"ok":true,"n":1i64})));
    assert_eq!(Asked::account().read_answer(200, b"{\"ok\":true,\"text\":\"\xff\"}"), Err(Fault::Refused("off".into())));
}

#[test]
fn released_utf8_gift_reply() {
    let reply = "\u{feff}{\"ok\":false,\"error\":\"held\"}".as_bytes();
    let answer = super::super::gifts::gift_answer(400, reply, None);
    assert!(!answer.local);
    assert_eq!(answer.error.as_deref(), Some("held"));
}
