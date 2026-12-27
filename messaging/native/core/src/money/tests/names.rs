use super::super::chain::Way;
use super::super::names::{CONTRACT, Do, Holder, Holding, Names, Verdict};
use super::super::told::{Ask, Why};
use super::*;
use crate::crypto::{name_of, public_key, sign};
use crate::json;
use crate::signed::Move;

const NAME: &str = "8447b2b98167f944b326bc5c66f58dd588f642cbd0ae02824c5b7f55d36bb9ee";

struct Person {
    own: [u8; 32],
    key: Vec<u8>,
    id: String,
}

fn person(one: u8) -> Person {
    let own = [one; 32];
    let key = public_key(&own).unwrap().to_vec();
    Person { own, id: name_of(&key).unwrap(), key }
}

/// What `holderOf` answers for someone.
fn record(of: &Person, since: i64) -> Json {
    format!("0x{:064x}{:0<64}{since:064x}{:064x}{:0<128}", 96, of.id, 33, hex(&of.key)).into()
}
fn nobody() -> Json {
    format!("0x{:064x}{}", 96, "0".repeat(192)).into()
}
fn holder(of: &Person) -> Holder {
    Holder { id: of.id.clone(), key: of.key.clone(), since: Some(5) }
}

/// What the chain says of a name, held to what the relay says.
fn compared(said: Json, relay: &Person, moved: Json) -> Verdict {
    let mut it = Names::default();
    let run = it.compare(NAME, &relay.id, &relay.key, moved, NOW);
    let [Do::Ask(one, ask, Ask::Chain(question, _))] = &it.take()[..] else { panic!() };
    assert_eq!((*one, question.way, question.chain.id, question.method), (run, Way::Straight, 10143, "eth_call"));
    let call = &list(&question.params)[0];
    assert_eq!((call.get_str("to"), call.get_str("data")), (Some(CONTRACT), Some(&*format!("0xfe6a9a8c{NAME}"))));
    it.hear(run, *ask, Ok(said), NOW);
    let [Do::Compared(_, verdict)] = &it.take()[..] else { panic!() };
    verdict.clone()
}

#[test]
fn the_chains_word_on_a_name_goes_before_the_relays() {
    let [maya, other] = [person(1), person(2)];
    assert_eq!(compared(record(&maya, 5), &maya, Json::Null), Verdict::Same(holder(&maya)));
    assert_eq!(compared(record(&other, 5), &maya, Json::Null), Verdict::Differs(holder(&other)));
    assert_eq!(compared(nobody(), &maya, Json::Null), Verdict::NotThere);
    assert_eq!(compared("0x12".into(), &maya, Json::Null), Verdict::Unknown);
}

#[test]
fn one_who_moved_by_their_own_word_is_still_who_they_were() {
    let [old, new, other] = [person(1), person(2), person(3)];
    let key = |of: &Person| of.key.clone().try_into().unwrap();
    let mut it = Move::unsigned(key(&old), key(&new), &"ab".repeat(16), NOW).unwrap();
    it.old_signature = sign(&old.own, &it.words_to_sign()).unwrap().try_into().unwrap();
    it.new_signature = sign(&new.own, &it.words_to_countersign()).unwrap().try_into().unwrap();
    assert_eq!(compared(record(&old, 5), &new, it.to_json()), Verdict::Moving(holder(&old)));
    // Not for someone else, nor from someone else.
    assert_eq!(compared(record(&old, 5), &other, it.to_json()), Verdict::Differs(holder(&old)));
    assert_eq!(compared(record(&other, 5), &new, it.to_json()), Verdict::Differs(holder(&other)));
    let named = Person { id: other.id.clone(), ..person(2) };
    assert_eq!(compared(record(&old, 5), &named, it.to_json()), Verdict::Differs(holder(&old)));
}

#[test]
fn a_chain_that_says_nothing_for_six_seconds_is_unknown() {
    let maya = person(1);
    let mut it = Names::default();
    let run = it.compare(NAME, &maya.id, &maya.key, Json::Null, NOW);
    let [Do::Ask(_, ask, _)] = it.take()[..] else { panic!() };
    assert_eq!(it.next(), Some(NOW + 6_000));
    it.tick(NOW + 5_999);
    assert_eq!(it.take(), []);
    it.tick(NOW + 6_000);
    assert_eq!(it.take(), [Do::Compared(run, Verdict::Unknown)]);
    // What comes after that counts for nothing.
    it.hear(run, ask, Ok(record(&maya, 5)), NOW + 6_001);
    assert_eq!((it.take(), it.next()), (vec![], None));
}

#[test]
fn what_an_identity_holds_is_known_before_it_signs() {
    let maya = person(1);
    let ask = |name: String, nonce: String| {
        let mut it = Names::default();
        let run = it.ask_holding(&maya.id, NOW);
        for said in [name, nonce] {
            let [Do::Ask(_, ask, Ask::Chain(question, _))] = &it.take()[..] else { panic!() };
            let data = text(at(&list(&question.params)[0], "data"));
            assert!(data[10..] == format!("{:0<64}", maya.id) && ["0xcf1d369e", "0xfdf545a4"].contains(&&data[..10]));
            it.hear(run, *ask, Ok(said.into()), NOW);
        }
        let [Do::Holding(_, held)] = &it.take()[..] else { panic!() };
        held.clone()
    };
    assert_eq!(ask(format!("0x{NAME}"), format!("0x{:064x}", 3)), Ok(Holding { name: Some(NAME.into()), nonce: 3 }));
    assert_eq!(ask(format!("0x{:064x}", 0), format!("0x{:064x}", 0)), Ok(Holding { name: None, nonce: 0 }));
    assert_eq!(ask(format!("0x{NAME}"), format!("0x{}", "f".repeat(64))), Err(Why::Silent));
}

/// The first and only block of the chain has one transaction, which says that a name was claimed.
#[test]
fn a_claim_is_one_that_went_through_and_the_contract_says_so() {
    let maya = person(1);
    let good = json!({"status": "0x1", "blockNumber": "0x0", "logs": json!([json!({
        "address": CONTRACT, "data": "0x",
        "topics": json!(["0xb1947c4d0ce8f7bb93560a42135d90d296d74a39e8f24a83ee77ec1cf5f995f1", format!("0x{NAME}"), format!("0x{:0<64}", maya.id)]),
    })])});
    let found = |receipt: &str, to: &str| {
        let mut it = Names::default();
        it.prove(NAME, NOW);
        loop {
            match it.take().pop().unwrap() {
                Do::Ask(run, ask, Ask::Chain(question, _)) => {
                    let one = json!({"hash": HASH, "to": to, "input": format!("0x12345678{NAME}")});
                    let said = match question.method {
                        "eth_call" => record(&maya, 5),
                        "eth_getTransactionReceipt" => Json::read(receipt).unwrap(),
                        _ => json!({"number": "0x0", "timestamp": "0x5", "transactions": json!([one])}),
                    };
                    it.hear(run, ask, Ok(said), NOW);
                }
                Do::Proof(_, Ok(Some(proof))) => return proof.claim,
                other => panic!("{other:?}"),
            }
        }
    };
    let good = good.to_string();
    assert_eq!(found(&good, CONTRACT).as_deref(), Some(HASH));
    assert_eq!(found(&good, MAYA), None);
    for (one, other) in [
        ("\"status\":\"0x1\"", "\"status\":\"0x0\""),
        ("0xb1947c", "0xb1947d"),
        (&maya.id, &person(2).id),
        (NAME, &NAME.replace('8', "9")),
        (CONTRACT, MAYA),
    ] {
        assert_eq!(found(&good.replacen(one, other, 1), CONTRACT), None, "{other}");
    }
}

#[test]
fn a_search_that_was_cut_short_is_made_again() {
    let maya = person(1);
    let mut it = Names::default();
    let answer = |it: &mut Names, said: Result<Json, Fault>, now| {
        let [Do::Ask(run, ask, _)] = it.take()[..] else { panic!() };
        it.hear(run, ask, said, now);
    };
    it.prove(NAME, NOW);
    answer(&mut it, Ok(record(&maya, 5)), NOW);
    it.tick(NOW + 40_000);
    let [_, Do::Proof(_, Ok(Some(proof)))] = &it.take()[..] else { panic!() };
    assert_eq!((proof.claim.clone(), &proof.holder), (None, &holder(&maya)));

    it.prove(NAME, NOW + 50_000);
    answer(&mut it, Ok(record(&maya, 5)), NOW + 50_000);
    // The chain has no block of that time: the search came to its end, and isn't made again.
    answer(&mut it, Ok(json!({"number": "0x9", "timestamp": "0x1"})), NOW + 50_000);
    assert!(matches!(it.take()[..], [Do::Proof(_, Ok(Some(_)))]));
    it.prove(NAME, NOW + 60_000);
    answer(&mut it, Ok(record(&maya, 5)), NOW + 60_000);
    assert!(matches!(it.take()[..], [Do::Proof(_, Ok(Some(_)))]));
    // Somebody else's record is another matter.
    it.prove(NAME, NOW + 70_000);
    answer(&mut it, Ok(record(&person(2), 5)), NOW + 70_000);
    assert!(matches!(it.take()[..], [Do::Ask(..)]));
    // And one that nobody holds has no proof.
    it.prove(NAME, NOW + 70_000);
    answer(&mut it, Ok(nobody()), NOW + 70_000);
    assert!(matches!(it.take()[..], [Do::Proof(_, Ok(None))]));
}
