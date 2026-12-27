//! Recovery words and the backup: the published vectors, then what today's Dart made of the same words and passwords
//! (`vectors/account_words_v1.json`).
use super::backup::*;
use super::testing::{bent, list, text};
use super::words::*;
use crate::crypto::{chain_key, name_of, public_key, random, sha256, tests::fix, words_seed};
use crate::files::{gzip, hex, unhex};
use crate::json;
use crate::json::Json;
use crate::locks::tests::Dice;
use crate::text::base64;
use std::sync::LazyLock;

static RECORDED: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/account_words_v1.json").trim()).unwrap());

fn recorded(name: &str) -> &'static [Json] {
    list(RECORDED.get(name).unwrap())
}
fn words(typed: &str) -> Words {
    Words::read(typed).unwrap()
}
/// New words, made of these bytes.
fn of(bytes: &[u8]) -> Words {
    fix(bytes);
    Words::new()
}
pub fn nothing() -> Carried {
    let none = || Json::List(vec![]).into();
    Carried { username: String::new(), name: "".into(), bio: "".into(), lists_key: String::new().into(), friends: none(), circles: none() }
}

#[test]
fn the_list_and_the_words_are_bip39s() {
    assert_eq!(hex(&sha256(include_bytes!("words.txt"))), "2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda");
    for (byte, said) in [
        (0, "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about"),
        (0x7f, "legal winner thank year wave sausage worth useful legal winner thank yellow"),
        (0x80, "letter advice cage absurd amount doctor acoustic avoid letter advice cage above"),
        (0xff, "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo wrong"),
    ] {
        assert_eq!(of(&[byte; 16]).text(), said);
        assert_eq!(words(said).text(), said);
    }
    assert!(Words::read(&("abandon ".repeat(23) + "art")).is_some() && Words::read(&("zoo ".repeat(23) + "vote")).is_some());
    let seed = words_seed(&("abandon ".repeat(11) + "about"), "");
    assert_eq!(hex(&seed[..16]), "5eb00bbddcf069084889a8ab91555681");
}

#[test]
fn the_keys_are_what_every_wallet_makes_of_the_words() {
    // BIP-32's first vector, then the address wallets show for BIP-39's first words.
    let seed = unhex("000102030405060708090a0b0c0d0e0f").unwrap();
    let key = |path: &[u32]| hex(&chain_key(&seed, path.into()).unwrap());
    assert_eq!(key(&[1 << 31]), "edb2e14f9ee77d26dd93b4ecede8d16ed408ce149b6cd80b0715a2d911a0afea");
    assert_eq!(key(&[1 << 31, 1]), "3c6cb8d0f6a264c91ea8b5030fadaa8e538b020f0a387421a12de9319dc93368");
    assert_eq!(of(&[0; 16]).keys().address(), "0x9858EfFD232B4033E47d90003D41EC34EcaEda94");
    assert_eq!(words("test test test test test test test test test test test junk").keys().address(), "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266");
}

#[test]
fn the_same_words_give_the_same_keys_for_ever() {
    for one in recorded("words") {
        let [bytes, said, seed, _, address, identity, id, mine] = list(one) else { panic!("{one}") };
        let (it, bytes) = (words(text(said)), unhex(text(bytes)).unwrap());
        if bytes.len() == 16 {
            assert_eq!(of(&bytes).text(), text(said));
        }
        let keys = it.keys();
        assert_eq!((hex(keys.seed()), keys.address()), (text(seed).into(), text(address)));
        assert_eq!(hex(&keys.identity()), text(identity));
        assert_eq!(name_of(&public_key(&keys.identity()).unwrap()).unwrap(), text(id));
        assert_eq!(hex(&super::kept::mine_key(keys.seed())), text(mine));
    }
    for one in recorded("signed") {
        let [at, message, signature] = list(one) else { panic!("{one}") };
        let keys = words(text(&list(&recorded("words")[at.int().unwrap() as usize])[1])).keys();
        assert_eq!(keys.sign(text(message)), text(signature));
        let signature = unhex(text(signature)).unwrap().try_into().unwrap();
        assert_eq!(crate::money::tx::signer(&crate::money::tx::text_hash(text(message)), &signature).as_deref(), Some(keys.address()));
    }
}

#[test]
fn typed_words_are_read_as_they_were() {
    let (mut good, mut bad) = (0, 0);
    for one in recorded("typed") {
        let [typed, tidy, valid, odd] = list(one) else { panic!("{one}") };
        let tidy: Vec<_> = list(tidy).iter().map(text).collect();
        let read = Words::read(text(typed));
        assert_eq!(read.is_some(), valid.bool().unwrap(), "{typed}");
        assert_eq!(strange(text(typed)), list(odd).iter().map(text).collect::<Vec<_>>());
        read.inspect(|it| assert_eq!(it.text(), tidy.join(" ")));
        *if valid.bool().unwrap() { &mut good } else { &mut bad } += 1;
    }
    assert!(good > 20 && bad > 20);
}

#[test]
fn one_word_wrong_or_out_of_place_is_no_account() {
    let mut dice = Dice(5);
    let mut passed = 0;
    for _ in 0..400 {
        let it = of(&std::array::from_fn::<u8, 16, _>(|_| dice.below(256) as u8));
        let mut all: Vec<_> = it.text().split(' ').collect();
        let (a, b) = (dice.below(12), dice.below(12));
        all.swap(a, b);
        let other = all.join(" ");
        passed += usize::from(other != it.text() && Words::read(&other).is_some());
    }
    assert!(passed < 60, "one in sixteen has a checksum that fits by chance: {passed}");
}

/// The key a sealed copy was made with, without its slow making.
fn key(kept: &Json) -> PasswordKey {
    PasswordKey::read(text(kept)).unwrap()
}

#[test]
fn a_password_is_stretched_as_the_copy_says_and_no_less() {
    for one in recorded("kdfs") {
        let [said, kept, rest @ ..] = list(one) else { panic!("{one}") };
        let stretch = Stretch::read(&Json::read(text(said)).unwrap());
        assert_eq!(stretch.is_some(), !kept.is_null(), "{said}");
        if let Some(stretch) = stretch {
            let made = stretch.work("correct horse é");
            assert_eq!(&*made.text(), text(kept));
            assert_eq!([made.proof(), made.verifier()], [text(&rest[0]), text(&rest[1])]);
        }
    }
    for one in recorded("kept_keys") {
        assert!(PasswordKey::read(text(&list(one)[0])).is_none(), "{one}");
    }
}

#[test]
fn both_copies_are_sealed_and_opened_as_they_were() {
    for one in recorded("sealed") {
        let at = |key| text(one.get(key).unwrap());
        let (address, json, password) = (at("address"), at("json"), key(one.get("pk").unwrap()));
        let backup = Backup::open_with_password(at("pw"), &password, address).unwrap();
        assert_eq!(backup.json().to_string(), json);
        let keys = backup.words().keys();
        let other = Backup::open_with_words(at("seed"), &keys).unwrap();
        assert_eq!(other.json(), backup.json());
        assert_eq!(bound(&backup.identity(), address).unwrap(), at("bind"));

        // Made here of the same parts, and sealed to the byte.
        let made = Backup::new(&backup.words(), &backup.identity(), backup.carried(), backup.json().get("at").unwrap().int().unwrap());
        assert_eq!(made.json().to_string(), json);
        let nonce = |copy: &str| fix(&base64::decode(Json::read(copy).unwrap().get_str("c").unwrap()).unwrap()[..12]);
        nonce(at("pw"));
        assert_eq!(made.for_password(&password, address), at("pw"));
        nonce(at("seed"));
        assert_eq!(made.for_words(&keys), at("seed"));

        // Neither opens as the other, as another account's, or with another key.
        assert!(Backup::open_with_words(at("pw"), &keys).is_none() && Backup::open_with_password(at("seed"), &password, address).is_none());
        let swapped = at("seed").replace("\"seed\"", "\"argon2id\"");
        assert!(Backup::open_with_password(&swapped, &password, address).is_none());
        assert!(Backup::open_with_password(at("pw"), &password, "0x9858EfFD232B4033E47d90003D41EC34EcaEda94").is_none());
        assert!(Backup::open_with_password(at("pw"), &Stretch::new().work_quickly(), address).is_none());
        assert!(Backup::open_with_words(at("seed"), &Words::new().keys()).is_none());
    }
}

#[test]
fn what_is_in_a_backup_is_read_as_it_was() {
    let own = of(&unhex(text(&list(&recorded("words")[0])[0])).unwrap());
    for one in recorded("read") {
        let [said, read] = list(one) else { panic!("{one}") };
        let it = Backup::read(text(said));
        assert_eq!(it.is_some(), !read.is_null(), "{said}");
        let Some(it) = it else { continue };
        let again = Backup::new(&own, &it.identity(), it.carried(), 0);
        for (key, one) in read.members().iter().filter(|(key, _)| key != "at" && key != "m") {
            assert_eq!(again.json().get(key), Some(one), "{key} of {said}");
        }
        assert_eq!(Some(it.mode()), read.get_str("m"));
    }
}

#[test]
fn a_backup_no_account_can_be_made_of_is_none() {
    let own = Words::new();
    let good = json!({"v": 1, "w": own.text(), "i": hex(&own.keys().identity())});
    assert!(Backup::read(&good.to_string()).is_some());
    let with = |key: &str, one: Json| {
        let mut it = good.clone().into_map();
        it.set(key, one);
        Backup::read(&Json::from(it).to_string()).is_none()
    };
    assert!(with("w", "abandon abandon".into()) && with("i", "00".repeat(32).into()) && with("i", "ab".into()) && with("v", 2.into()));
}

#[test]
fn what_other_devices_added_and_a_later_version_wrote_is_not_lost() {
    let own = Words::new();
    let line = |key: &str, id: &str| Json::read(&format!(r#"{{"{key}":"{id}","p":"picture","bp":"banner"}}"#)).unwrap();
    let lines = |key: &str, ids: &[&str]| Json::from(ids.iter().map(|id| line(key, id)).collect::<Vec<_>>());
    let backup = |friends: &[&str], circles: &[&str], key: &str| {
        let carried =
            Carried { friends: lines("i", friends).into(), circles: lines("s", circles).into(), lists_key: key.repeat(32).into(), ..nothing() };
        Backup::new(&own, &own.keys().identity(), carried, 5)
    };
    let (here, kept) = (backup(&["a", "b"], &["x"], "11"), backup(&["b", "c", "gone"], &["y", "left"], "22"));
    let mut later = kept.json().clone().into_map();
    later.set("later", json!({"a": 1}));
    let kept = Backup::read(&Json::from(later).to_string()).unwrap();
    let stays = |line, one: &Json| match line {
        Line::Friend => one.get_str("i") != Some("gone"),
        Line::Circle => one.get_str("s") != Some("left"),
    };
    let all = here.joined(&kept, stays, 9);
    assert_eq!((all.json().get("f"), all.json().get("c")), (Some(&lines("i", &["a", "b", "c"])), Some(&lines("s", &["x", "y"]))));
    assert_eq!((all.json().get("later"), all.json().get("at")), (Some(&json!({"a": 1})), Some(&9.into())));
    assert_eq!(all.carried().lists_key.as_str(), "11".repeat(32));
    assert_eq!(here.clone().with_lists_key_of(&kept).carried().lists_key.as_str(), "22".repeat(32));
    assert_eq!(all.lighter().json().get("f").unwrap().to_string(), r#"[{"i":"a"},{"i":"b"},{"i":"c"}]"#);
    assert_eq!(here.holds(), backup(&["b", "a"], &["x"], "33").holds());
    assert_ne!(here.holds(), all.holds());
}

#[test]
fn nothing_a_relay_or_a_person_gives_does_harm() {
    let mut dice = Dice(8);
    let one = &recorded("sealed")[5];
    let (copy, password) = (text(one.get("pw").unwrap()), key(one.get("pk").unwrap()));
    let whole = Json::read(copy).unwrap();
    let inside = Json::read(text(one.get("json").unwrap())).unwrap();
    for _ in 0..3000 {
        let bad = bent(&whole, &mut dice);
        Stretch::read(&bad);
        assert!(
            bad == whole
                || bad.get("c") == whole.get("c")
                || Backup::open_with_password(&bad.to_string(), &password, text(one.get("address").unwrap())).is_none()
        );
        // What is sealed is the account's own, and read no less carefully.
        Backup::read(&bent(&inside, &mut dice).to_string()).inspect(|it| {
            let again = Backup::new(&it.words(), &it.identity(), it.carried(), 0);
            again.joined(it, |_, _| true, 1).lighter().holds();
        });
        let typed = String::from_utf8_lossy(&dice.bytes(80)).into_owned();
        assert!(Words::read(&typed).is_none());
        strange(&typed);
    }
    Words::read(&"abandon ".repeat(1 << 16));
    assert!(gzip(&random::<32>()).len() < 100);
}
