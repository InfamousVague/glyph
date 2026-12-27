use super::*;
use crate::crypto::{kem_public, key_fits, public_key};
use serde_json::Value;

pub const SEED: &str = "3686fd7567124fdd77e4f14bdf1006429f504c6da535c15960bf0c6baabdcd07";

/// What the Dart answered that did this before: `vectors/keys_v1.json`, or a longer one where `KEYS` says which.
pub fn recorded() -> Value {
    let longer = std::env::var("KEYS").map(|path| std::fs::read_to_string(path).unwrap());
    serde_json::from_str(longer.as_deref().unwrap_or(include_str!("../../../vectors/keys_v1.json"))).unwrap()
}

pub fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

pub fn sign(own: &[u8], words: &str) -> Vec<u8> {
    crate::crypto::sign(own, words.as_bytes()).unwrap()
}

/// Someone by a number: their private key, their public one and their name.
pub fn person(n: u8) -> (Vec<u8>, Vec<u8>, String) {
    let own = vec![n; 32];
    let by = public_key(&own).unwrap();
    (own, by.clone(), name_of(&by).unwrap())
}

/// The inbox with the private key `[key; 32]` that person `n` says is their `device`'s.
pub fn says(n: u8, device: &str, key: u8, kem: Option<u8>) -> SaidInbox {
    let (own, by, id) = person(n);
    let draft = SaidInbox::new(device, &by, public_key(&[key; 32]).unwrap(), kem.map(|seed| kem_public(&[seed; 64]))).unwrap();
    let signatures = draft.words(SEED).iter().map(|words| sign(&own, words)).collect();
    SaidInbox::read(&id, &draft.signed(signatures)).unwrap()
}

fn device(n: usize) -> String {
    format!("{n:032x}")
}

fn devices(book: &Inboxes, n: u8) -> Vec<String> {
    book.checked.get(&person(n).2).into_iter().flatten().map(|it| it.device.clone()).collect()
}

/// The same signatures over something else.
fn forged(mut said: SaidInbox) -> SaidInbox {
    said.signature[20] ^= 1;
    said
}

#[test]
fn an_inbox_is_read_as_it_was_recorded() {
    let told = recorded();
    let seed = text(&told["circle"]["seed"]);
    let maya = text(&told["people"]["maya"]["id"]);
    for case in told["inboxes"].as_array().unwrap() {
        let mut said = told["hers"].clone();
        match case["but"].as_object() {
            Some(but) => {
                for (name, one) in but {
                    said[name] = one.clone();
                }
                said.as_object_mut().unwrap().retain(|_, one| !one.is_null());
            }
            None => said = case["said"].clone(),
        }
        let said = SaidInbox::read(maya, &Json::read(&said.to_string()).unwrap());
        let is = said.and_then(|it| it.check(seed)).map(|it| serde_json::json!([it.id, it.device, hex(&it.key), it.kem.is_some()]));
        assert_eq!(is.unwrap_or_default(), case["is"], "{}", case["what"]);
    }
}

#[test]
fn a_room_keeps_the_inboxes_that_were_recorded() {
    let told = recorded();
    let seed = text(&told["circle"]["seed"]);
    for (n, book) in told["books"].as_array().unwrap().iter().enumerate() {
        let mut inboxes = Inboxes::default();
        for (i, step) in book["heard"].as_array().unwrap().iter().enumerate() {
            let from = ["owner", "admin", "sam"][step["from"].as_u64().unwrap() as usize];
            let said = SaidInbox::read(text(&told["people"][from]["id"]), &Json::read(text(&step["said"])).unwrap()).unwrap();
            if step["asks"] == true {
                // Who asks for the key is to be answered, so theirs is checked whoever hears it.
                inboxes.keep(said.check(seed));
            } else {
                inboxes.heard(seed, said, book["may"] == true);
            }
            if step["check"] == true {
                inboxes.check(seed, None);
            }
            let mut good: Vec<_> = inboxes.checked.values().flatten().map(|it| format!("{}:{}:{}", it.id, it.device, hex(&it.key))).collect();
            let mut waiting: Vec<_> = inboxes.waiting(None).iter().map(|it| format!("{}:{}", it.id, it.device)).collect();
            good.sort();
            waiting.sort();
            let at = format!("step {i} of book {n}");
            assert_eq!((good.len(), waiting.len()), (step["good"].as_u64().unwrap() as usize, step["waiting"].as_u64().unwrap() as usize), "{at}");
            assert_eq!(hex(&sha256(serde_json::json!([good, waiting]).to_string().as_bytes()))[..12], *text(&step["are"]), "{at}");
        }
    }
}

#[test]
fn it_is_said_in_the_form_it_was() {
    let told = recorded();
    let seed = text(&told["circle"]["seed"]);
    let maya = &told["people"]["maya"];
    let hers = Json::read(&told["hers"].to_string()).unwrap();
    let said = SaidInbox::read(text(&maya["id"]), &hers).unwrap();
    let own = unhex(text(&maya["own"])).unwrap();
    assert!(key_fits(&own));
    let signatures = said.words(seed).iter().map(|words| sign(&own, words)).collect();
    // In the order the Dart wrote them, which this recording's reader does not keep.
    let order = ["t", "k", "d", "b", "sig", "q", "sq"].map(|name| (name.to_owned(), hers.get(name).unwrap().clone()));
    assert_eq!(said.signed(signatures).to_string(), Json::Map(crate::json::Map(order.to_vec())).to_string());
}

#[test]
fn an_inbox_nobody_signed_is_never_kept_whoever_hears_it() {
    for changes in [true, false] {
        let mut book = Inboxes::default();
        book.heard(SEED, forged(says(1, &device(1), 9, None)), changes);
        assert_eq!(book.count(), 0);
        book.check(SEED, None);
        assert_eq!((book.count(), book.waiting(None).len()), (0, 0));
    }
}

#[test]
fn a_forged_one_neither_takes_the_place_of_a_devices_own_nor_is_taken_for_it() {
    let mut book = Inboxes::default();
    let (hers, forged) = (says(1, &device(1), 9, None), forged(says(1, &device(1), 8, None)));
    book.heard(SEED, hers.clone(), false);
    book.heard(SEED, forged.clone(), false);
    book.check(SEED, None);
    assert_eq!(book.checked[&hers.id], [hers.check(SEED).unwrap()]);

    // The forged one first: hers is checked as it comes, and kept.
    let mut book = Inboxes::default();
    book.heard(SEED, forged, false);
    book.heard(SEED, hers.clone(), false);
    assert_eq!(book.checked[&hers.id], [hers.check(SEED).unwrap()]);
}

#[test]
fn a_device_has_one_inbox_and_a_person_at_most_eight_the_newest() {
    for changes in [true, false] {
        let mut book = Inboxes::default();
        for n in 0..10 {
            book.heard(SEED, says(1, &device(n), 9, None), changes);
        }
        book.heard(SEED, says(1, &device(4), 10, None), changes);
        book.heard(SEED, says(2, &device(4), 9, None), changes);
        book.check(SEED, None);
        assert_eq!(devices(&book, 1), [2, 3, 5, 6, 7, 8, 9, 4].map(device));
        assert_eq!(devices(&book, 2), [device(4)]);
        assert_eq!(book.checked[&person(1).2][7].key, public_key(&[10; 32]).unwrap());
    }
}

#[test]
fn what_is_checked_aside_gives_way_to_what_was_said_meanwhile() {
    let key = |book: &Inboxes| book.checked[&person(1).2][0].key.clone();
    let mut book = Inboxes::default();
    book.heard(SEED, says(1, &device(1), 9, None), false);
    let said = book.waiting(None);
    let found = check_all(SEED, &said);
    // The next is checked as it comes, and so there is none that waits as the third does.
    book.heard(SEED, says(1, &device(1), 10, None), false);
    book.heard(SEED, says(1, &device(1), 11, None), false);
    book.found(&said, found);
    assert_eq!(key(&book), public_key(&[10; 32]).unwrap());
    book.check(SEED, None);
    assert_eq!((key(&book), book.count()), (public_key(&[11; 32]).unwrap(), 1));
}

#[test]
fn a_new_key_goes_to_everyone_who_may_have_it_and_not_to_the_device_that_made_it() {
    let mut book = Inboxes::default();
    for (n, at) in [(1, 1), (1, 2), (2, 1), (3, 1)] {
        book.heard(SEED, says(n, &device(at), 9, None), true);
    }
    let out = person(3).2;
    let mut to: Vec<_> = book.for_key(&person(1).2, &device(1), |id| id != out).into_iter().map(|it| (it.id, it.device)).collect();
    to.sort();
    let mut expected = [(person(1).2, device(2)), (person(2).2, device(1))];
    expected.sort();
    assert_eq!(to, expected);
}

#[test]
fn an_ml_kem_key_counts_only_signed_beside_its_inbox() {
    let (hers, his) = (says(1, &device(1), 9, Some(1)), says(2, &device(1), 8, Some(2)));
    assert!(hers.check(SEED).unwrap().kem.is_some());
    let mixed = SaidInbox { kem: his.kem, ..hers.clone() };
    assert_eq!(mixed.check(SEED).unwrap().kem, None);
    // Said in another circle, neither signature holds.
    assert_eq!(hers.check(&SEED.replace('3', "4")), None);
}

#[test]
fn a_room_full_of_strangers_takes_no_more_than_it_may() {
    let mut book = Inboxes::default();
    let said = says(1, &device(1), 9, None);
    let one = said.check(SEED).unwrap();
    for n in 0..MOST_PEOPLE + 5 {
        book.heard(SEED, SaidInbox { id: device(n), ..said.clone() }, false);
        book.keep(Some(Inbox { id: device(n + MOST_PEOPLE), ..one.clone() }));
    }
    assert_eq!((book.waiting.len(), book.count()), (MOST_PEOPLE, MOST_PEOPLE));
    // Whoever is in it already still changes theirs.
    book.keep(Some(Inbox { id: device(MOST_PEOPLE), device: device(2), ..one }));
    assert_eq!(book.count(), MOST_PEOPLE + 1);
}
