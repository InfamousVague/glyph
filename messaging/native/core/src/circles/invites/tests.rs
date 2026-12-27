use super::*;
use serde_json::Value;

/// What the Dart answered that did this before: `vectors/invites_v1.json`, or a longer one where `INVITES` says which.
fn recorded() -> Value {
    let longer = std::env::var("INVITES").map(|path| std::fs::read_to_string(path).unwrap());
    serde_json::from_str(longer.as_deref().unwrap_or(include_str!("../../../vectors/invites_v1.json"))).unwrap()
}

#[test]
fn what_someone_writes_comes_to_the_word_it_did() {
    for case in recorded()["words"].as_array().unwrap() {
        let said = case[0].as_str().unwrap();
        assert_eq!(tidy(said).as_deref(), case[1].as_str(), "{said:?}");
        let problem = [None, Some(WordProblem::Shape), Some(WordProblem::Reserved)][case[2].as_u64().unwrap() as usize];
        assert_eq!(super::problem(said), problem, "{said:?}");
        assert_eq!(word_in(said).as_deref(), case[3].as_str(), "{said:?}");
    }
}

/// The website's page for a word's link does the same in its own code.
#[test]
fn a_word_comes_to_the_hash_the_key_and_the_seal_it_did() {
    let told = recorded();
    let told_words = told["reserved"].as_array().unwrap().iter().map(|it| it.as_str().unwrap());
    assert!(told_words.eq({
        let mut words = RESERVED;
        words.sort();
        words
    }));
    for case in told["invites"].as_array().unwrap() {
        let [word, address, hashed, secret, clear, sealed] = [0, 1, 2, 3, 4, 5].map(|at| case[at].as_str().unwrap());
        assert_eq!(link(word), address);
        assert_eq!(find(word).to_string(), format!(r#"{{"dir":"word","h":"{hashed}"}}"#));
        assert_eq!(let_go(word).to_string(), format!(r#"{{"dir":"word-drop","h":"{hashed}"}}"#));
        let key = key(word);
        assert_eq!(hex(&key), secret);
        assert_eq!(found(&key, &json!({"b": sealed})).as_deref(), Some(clear));

        let claim = claim(word, &key, clear);
        assert_eq!((claim.get("dir").unwrap().str(), claim.get("h").unwrap().str()), (Some("word-set"), Some(hashed)));
        assert_eq!(found(&key, &claim).as_deref(), Some(clear));
    }
}

#[test]
fn only_the_words_own_key_opens_what_the_relay_answers() {
    let (ours, other) = ([1; 32], [2; 32]);
    let said = claim("bookclub", &ours, "a link");
    assert_eq!(found(&ours, &said).as_deref(), Some("a link"));
    assert_eq!(found(&other, &said), None);
    for said in ["{}", r#"{"b":7}"#, r#"{"b":"!"}"#, r#"{"b":""}"#, r#"{"b":"AAAA"}"#, "[]"] {
        assert_eq!(found(&ours, &Json::read(said).unwrap()), None);
    }
}
