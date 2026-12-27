use super::*;
use crate::crypto::name_of;
use crate::files::{hex, unhex};
use crate::json::Json;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::Value;

/// What the app's Dart answered before this took its place.
fn recorded() -> Value {
    serde_json::from_str(include_str!("../../vectors/automod_v1.json")).unwrap()
}

/// The cases every Uplink library's automod is held to.
fn shared() -> Value {
    serde_json::from_str(include_str!("../../vectors/automod.json")).unwrap()
}

fn list(of: &Value) -> &[Value] {
    of.as_array().unwrap()
}

fn text(of: &Value) -> &str {
    of.as_str().unwrap()
}

fn number(of: &Value) -> usize {
    of.as_u64().unwrap() as usize
}

fn json(from: &str) -> Json {
    Json::read(from).unwrap()
}

fn rules(from: &str) -> Rules {
    Rules::read(&json(from))
}

/// The rules of a shared case, which are the default's where it has none.
fn rules_of(case: &Value) -> Rules {
    rules(&case["rules"].to_string())
}

fn kind(of: Kind) -> &'static str {
    KINDS[of as usize]
}

/// A verdict as it is recorded: the action and the severity, then a line for each reason.
fn said(verdict: &Verdict) -> String {
    let reasons = verdict.reasons.iter().map(|it| format!("\n{} {} {}", kind(it.kind), it.severity, it.shown));
    format!("{} {}{}", ACTIONS[verdict.action as usize], verdict.severity, reasons.collect::<String>())
}

fn said_of_name(unfit: Option<Unfit>) -> String {
    unfit.map_or(String::new(), |it| format!("{} {}", kind(it.kind), it.shown))
}

fn now(text: &str) -> String {
    said(&check(text, &Rules::default()))
}

fn name_now(name: &str) -> String {
    said_of_name(check_name(name, &Rules::default()))
}

fn judges_the_same(all: &Value) {
    let sets: Vec<_> = list(&all["rules"]).iter().map(|it| rules(&it.to_string())).collect();
    for it in list(&all["texts"]) {
        assert_eq!(said(&check(text(&it[1]), &sets[number(&it[0])])), text(&it[2]), "{it}");
    }
    for it in list(&all["names"]) {
        assert_eq!(said_of_name(check_name(text(&it[1]), &sets[number(&it[0])])), text(&it[2]), "{it}");
    }
}

#[test]
fn it_judges_as_it_always_did() {
    judges_the_same(&recorded()["judged"]);
}

/// Ninety thousand more, too many to keep here: `AUTOMOD` says where they are.
#[test]
fn it_judges_a_large_recording_the_same() {
    let Ok(file) = std::env::var("AUTOMOD") else { return };
    let all: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    judges_the_same(&all["judged"]);
    for it in list(&all["tables"]) {
        assert_eq!((&*now(text(&it[0])), &*name_now(text(&it[0]))), (text(&it[1]), text(&it[2])), "{it}");
    }
}

#[test]
fn it_answers_what_every_library_must() {
    let all = shared();
    for case in list(&all["messages"]) {
        let verdict = check(text(&case["text"]), &rules_of(case));
        let mut kinds: Vec<_> = verdict.reasons.iter().map(|it| kind(it.kind)).collect();
        kinds.sort_unstable();
        kinds.dedup();
        let wanted: Vec<_> = list(&case["categories"]).iter().map(text).collect();
        assert_eq!((ACTIONS[verdict.action as usize], &kinds), (text(&case["action"]), &wanted), "{case}");
        assert_eq!(usize::from(verdict.severity), number(&case["severity"]), "{case}");
    }
    for case in list(&all["names"]) {
        let unfit = check_name(text(&case["name"]), &rules_of(case));
        assert_eq!(unfit.is_none(), case["ok"].as_bool().unwrap(), "{case}");
        assert_eq!(unfit.map(|it| kind(it.kind)), case["category"].as_str(), "{case}");
    }
    for case in list(&all["texts"]) {
        assert_eq!(Approval::new("", 0, text(&case["text"]), "", "").words, text(&case["h"]), "{case}");
    }
}

#[test]
fn every_library_signs_and_takes_the_same() {
    // Read by the core's own reader, which keeps the order things are written in.
    let all = json(include_str!("../../vectors/automod.json"));
    let all = all.get("signed").unwrap();
    let text = |of: &Json, name| String::from(of.get(name).unwrap().str().unwrap());
    let room = &text(all, "room");
    for packet in ["rules", "kinds", "epoch"].map(|name| all.get(name).unwrap()) {
        let it = SignedRules::read(packet.get("packet").unwrap()).unwrap();
        assert_eq!((it.words_to_sign(room), &it.write()), (text(packet, "bytes"), packet.get("packet").unwrap()));
        assert!(it.is_signed(room, &it.key) && !it.is_signed("another", &it.key) && !it.is_signed(room, ""));
    }
    let packet = all.get("approval").unwrap();
    let it = Approval::read(packet.get("packet").unwrap()).unwrap();
    assert_eq!((it.words_to_sign(room), &it.write()), (text(packet, "bytes"), packet.get("packet").unwrap()));
    assert!(it.is_signed(room) && !it.is_signed("another"));
    assert_eq!(Approval { signature: it.signature.clone(), ..Approval::new(&it.message, it.edited, &text(packet, "text"), &it.by, &it.key) }, it);
}

/// Someone who signs: their private key, who they are, and their public key in hexadecimal.
struct Hand(SigningKey, String, String);

impl Hand {
    fn new(own: &str) -> Self {
        let own = SigningKey::from_slice(&unhex(own).unwrap()).unwrap();
        let key = own.verifying_key().to_sec1_point(true).as_bytes().to_vec();
        Self(own, name_of(&key).unwrap(), hex(&key))
    }

    fn sign(&self, words: &str) -> String {
        let signature: Signature = self.0.sign(words.as_bytes());
        hex(&signature.to_bytes())
    }

    /// The rules it says after `before`, as the host does it.
    fn next(&self, room: &str, rules: Rules, before: Option<&SignedRules>, begins: Option<i64>) -> Option<SignedRules> {
        let begun = begins.map(|now| {
            let number = next_epoch(before, now);
            Epoch { number, signature: self.sign(&epoch_words(&self.2, room, number)) }
        });
        let mut it = SignedRules::next(rules, before, &self.1, &self.2, begun)?;
        it.signature = self.sign(&it.words_to_sign(room));
        Some(it)
    }
}

/// The owner of a space, and an admin of it.
fn hands() -> [Hand; 2] {
    let all = recorded();
    [0, 1].map(|at| Hand::new(text(&all["keys"][at])))
}

#[test]
fn rules_follow_each_other_as_they_did() {
    let (all, hands) = (recorded(), hands());
    let mut before = None;
    for it in list(&all["next"]) {
        if number(&it["step"]) == 0 {
            before = it.get("before").map(|before| SignedRules::read(&json(&before.to_string())).unwrap());
        }
        let (room, who) = (text(&it["room"]), number(&it["who"]));
        let next = hands[who].next(room, rules_of(it), before.as_ref(), (who == 0).then(|| it["now"].as_i64().unwrap()));
        assert_eq!(next.as_ref().map(|next| next.write().to_string()).as_deref(), it["next"].as_str(), "{it}");
        if let Some(next) = &next {
            assert_eq!(next.words_to_sign(room), text(list(&it["signed"]).last().unwrap()));
            assert!(next.is_signed(room, &hands[0].2));
        }
        before = next;
    }
}

/// What was sent is written the same again unless `again` says otherwise, and `words`, where they are given, are signed.
fn is_the_same_packet(it: &Value, again: Json, words: String) {
    assert_eq!(again.to_string(), text(it.get("again").unwrap_or(&it["packet"])), "{it}");
    assert!(it.get("words").is_none_or(|wanted| words == text(wanted)), "{it}");
}

#[test]
fn it_takes_and_refuses_what_it_did() {
    let (all, owner) = (recorded(), &hands()[0].2);
    let mut taken: Vec<SignedRules> = Vec::new();
    for it in list(&all["packets"]) {
        let read = SignedRules::read(&json(text(&it["packet"])));
        assert_eq!(read.is_some(), it.get("room").is_some(), "{it}");
        let Some(read) = read else { continue };
        let room = text(&it["room"]);
        is_the_same_packet(it, read.write(), read.words_to_sign(room));
        assert_eq!(read.is_signed(room, owner), it["signed"].as_bool().unwrap(), "{it}");
        taken.push(read);
        let (read, other) = (&taken[taken.len() - 1], &taken[number(&it["newer"][0])]);
        assert_eq!([read.is_newer(other), other.is_newer(read)], [1, 2].map(|at| it["newer"][at].as_bool().unwrap()), "{it}");
    }
    for it in list(&all["approvals"]) {
        let read = Approval::read(&json(text(&it["packet"])));
        assert_eq!(read.is_some(), it.get("room").is_some(), "{it}");
        let Some(read) = read else { continue };
        let (room, covers) = (text(&it["room"]), &it["covers"]);
        is_the_same_packet(it, read.write(), read.words_to_sign(room));
        assert_eq!(read.is_signed(room), it["signed"].as_bool().unwrap(), "{it}");
        assert_eq!(read.covers(covers[0].as_i64().unwrap(), text(&covers[1])), covers[2].as_bool().unwrap(), "{it}");
    }
}

#[test]
fn rules_are_read_as_they_were() {
    for it in list(&recorded()["read"]) {
        let read = rules(text(&it[0]));
        assert_eq!(read.write().to_string(), text(&it[1]), "{it}");
        assert_eq!(Rules::read(&read.write()), read, "{it}");
    }
}

#[test]
fn a_model_is_asked_and_understood_as_it_was() {
    let all = recorded();
    assert_eq!(QUESTION, text(&all["question"]));
    for it in list(&all["prompts"]) {
        assert_eq!(prompt(text(&it[0]), &check(text(&it[0]), &Rules::default())), text(&it[1]));
    }
    for it in list(&all["answers"]) {
        let read = review(text(&it[0]));
        let opinion = read.as_ref().map(|it| ["fine", "breaks", "unsure"][it.opinion as usize]);
        assert_eq!((opinion, read.as_ref().map(|it| &*it.why)), (it[1].as_str(), it[2].as_str()), "{it}");
    }
    // A mark or a letter that is no plain one is no part of the word, and what is cut has no half letter in it.
    let why = review(&format!("**Fine**: {}\u{1f680}more", "x".repeat(198))).unwrap().why;
    assert_eq!(why, format!("{}…", "x".repeat(198)));
    assert_eq!(review(&format!("unsure {}", "x".repeat(200))).unwrap().why, "x".repeat(200));
    assert_eq!(review("fined"), None);
}

/// What the code takes for granted of the file.
#[test]
fn the_lexicon_is_as_it_is_read() {
    let all: Value = serde_json::from_str(include_str!("lexicon.json")).unwrap();
    let plain = |c: char| c.is_ascii();
    for name in ["homoglyphs", "fold"] {
        assert!(!all[name].as_object().unwrap().keys().any(|key| key.chars().any(plain)), "{name}");
    }
    for name in ["drop", "breaks"] {
        let ranges: Vec<_> = list(&all[name]).iter().map(|it| (number(&it[0]), number(&it[1]))).collect();
        assert!(ranges[0].0 > 127 && ranges.iter().all(|it| it.0 <= it.1) && ranges.windows(2).all(|it| it[0].1 < it[1].0), "{name}");
    }
    for name in ["leet", "leet2"] {
        assert!(!all[name].as_object().unwrap().keys().any(|key| key.chars().any(char::is_alphabetic)), "{name}");
    }
    assert!(["symbols", "apart"].iter().all(|name| text(&all[name]).is_ascii()));
    assert!(LEXICON.terms.iter().all(|term| !term.flat.contains('*')));
    // A capital that looks like a Latin letter is there where its small one is.
    let alike = all["homoglyphs"].as_object().unwrap();
    let capitals = ('\u{391}'..='\u{42f}').filter(|c| alike.contains_key(&c.to_lowercase().to_string()));
    assert_eq!(capitals.filter(|c| !alike.contains_key(&c.to_string())).collect::<String>(), "");
}

/// Rules an admin and the owner say one after the other, as they come to a device in any order.
#[test]
fn the_owner_ends_what_an_admin_says_and_the_last_version_wins() {
    let [owner, admin] = hands();
    let own = || Rules::default();
    let first = admin.next("room", own(), None, None).unwrap();
    let last = SignedRules { version: (1 << 53) - 1, ..first.clone() };
    assert!(last.is_newer(&first) && !first.is_newer(&last) && !first.is_newer(&first));
    assert_eq!(admin.next("room", own(), Some(&last), None), None);
    // Though their clock is behind, and the version they follow is the highest there is.
    let ended = owner.next("room", own(), Some(&last), Some(5)).unwrap();
    let again = owner.next("room", own(), Some(&ended), Some(5)).unwrap();
    assert_eq!((ended.version, ended.epoch.as_ref().unwrap().number, again.epoch.as_ref().unwrap().number), (1, 5, 6));
    assert!(ended.is_newer(&last) && again.is_newer(&ended));
    // An admin goes on in that epoch, and of two at once the higher signature is the one every device takes.
    let one = admin.next("room", own(), Some(&ended), None).unwrap();
    let two = admin.next("room", rules(r#"{"l":"strict"}"#), Some(&ended), None).unwrap();
    assert_eq!((one.version, &one.epoch), (2, &ended.epoch));
    assert_eq!((one.is_newer(&two), two.is_newer(&one)), (one.signature > two.signature, two.signature > one.signature));
}

#[test]
fn nobody_begins_an_epoch_but_the_owner() {
    let [owner, admin] = hands();
    let it = admin.next("room", Rules::default(), None, Some(5)).unwrap();
    assert!(!it.is_signed("room", &owner.2) && it.is_signed("room", &admin.2));
    // Nor is one theirs of another space, or under another number, or rules under another name than the key's.
    let it = owner.next("room", Rules::default(), None, Some(5)).unwrap();
    let signed = |mut it: SignedRules| {
        it.signature = owner.sign(&it.words_to_sign("room"));
        it.is_signed("room", &owner.2)
    };
    let epoch = it.epoch.clone().unwrap();
    assert!(signed(it.clone()));
    assert!(!signed(SignedRules { epoch: Some(Epoch { number: 6, ..epoch }), ..it.clone() }));
    assert!(!signed(SignedRules { by: admin.1.clone(), ..it }));
}

#[test]
fn a_space_s_own_words_are_kept_short_and_read_back_the_same() {
    // The cut leaves a gap at its end, which goes too, or it would be read back as another word than was signed.
    let word = format!("{} more", "x".repeat(63));
    let read = Rules::read(&crate::json!({ "b": vec![Json::from(&*word), Json::from("\u{a0} ")] }));
    assert_eq!(read.write().get("b"), Some(&vec![Json::from("x".repeat(63))].into()));
    assert_eq!(Rules::read(&read.write()), read);
    let many = Rules::read(&crate::json!({ "h": (0..201).map(|n| Json::from(n.to_string())).collect::<Vec<_>>() }));
    assert_eq!(many.write().get("h").and_then(Json::list).map(<[Json]>::len), Some(200));
}

#[test]
fn a_level_decides_what_is_done() {
    let all = |said: &str| LEVELS.map(|level| ACTIONS[check(said, &rules(&format!(r#"{{"l":"{level}"}}"#))).action as usize]);
    assert_eq!(all("you loser"), ["allow", "allow", "allow", "hold"]);
    assert_eq!(all("retarded"), ["allow", "allow", "hold", "block"]);
    assert_eq!(all("kill yourself"), ["allow", "block", "block", "block"]);
}

#[test]
fn the_worst_comes_first_then_words_scams_floods_and_the_space_s_own() {
    let said = "loser, claim your airdrop at www.a.example @a @b @c @d @e @f, retarded spoiler mixtape kys";
    let verdict = check(said, &rules(r#"{"h":["mixtape"],"b":["spoiler"]}"#));
    let order: Vec<_> = verdict.reasons.iter().map(|it| format!("{} {}", it.severity, it.shown)).collect();
    assert_eq!(order, ["4 k*s", "4 s*****r", "3 r****d", "3 scam", "3 mentions", "3 m*****e", "2 l***r"]);
}

#[test]
fn abuse_weighs_more_when_it_is_aimed_at_someone() {
    let of = |said: &str| check(said, &Rules::default()).severity;
    assert_eq!((of("what a loser"), of("you loser"), of("@ann what a loser")), (1, 2, 2));
    // Never more than held.
    assert_eq!((of("stupid bitch"), of("you are a stupid bitch")), (3, 3));
}

#[test]
fn a_kind_goes_by_its_own_setting_but_not_with_the_automod_off() {
    let of = |set: &str, said: &str| ACTIONS[check(said, &rules(set)).action as usize];
    assert_eq!(of(r#"{"cat":{"slur":"allow"}}"#, "nigger"), "allow");
    assert_eq!(of(r#"{"cat":{"profanity":"block"}}"#, "oh shit"), "block");
    assert_eq!(of(r#"{"l":"off","cat":{"profanity":"block"}}"#, "oh shit"), "allow");
    // The space's own words have none: they are in two lists for that.
    assert_eq!(of(r#"{"b":["spoiler"],"cat":{"custom":"allow"}}"#, "a spoiler"), "block");
}

#[test]
fn a_word_is_found_however_it_is_hidden() {
    let ways = "NIGGERS/niiiggerrr/n1gger/n!gger/nígger/𝓷𝓲𝓰𝓰𝓮𝓻/nіggеr/n\u{200b}igger/n i g g e r/n.i.g.g.e.r/n-igger/nig ger/n*gger/\
                **nigger**/||nigger||/www.nigger.example/\u{202e}reggin/xXniggerXx/n1663r";
    for way in ways.split('/') {
        assert_eq!(now(way), "block 4\nslur 4 n****r", "{way}");
    }
    // A digit is no more than a vowel or what it looks like, two words are one only where that is long, and two letters show.
    for fine in ["snigger", "niger", "nig", "ni88er", "ki ke", "n*****", "******"] {
        assert_eq!(now(fine), "allow 0", "{fine}");
    }
}

#[test]
fn a_phrase_is_found_run_together_and_taken_back_by_a_dont() {
    for said in ["kill yourself", "k1ll your-self", "killyourself", "k i l l y o u r s e l f", "#killyourself"] {
        assert!(now(said).starts_with("block 4\nselfharm 4 kill"), "{said}");
    }
    for said in ["don't kill yourself", "never kill yourself", "i won't kill you"] {
        assert_eq!(now(said), "allow 0", "{said}");
    }
    // Mild words are not looked for with letters left out, nor in a web address, nor a scam's where they are starred out.
    for said in ["sh*it", "www.shit.example", "cl*im your airdrop at www.a.example"] {
        assert_eq!(now(said), "allow 0", "{said}");
    }
    // What is no threat is not taken back.
    assert_eq!(now("don't say nigger"), "block 4\nslur 4 n****r");
}

#[test]
fn what_is_fine_is_fine_in_its_phrase_only() {
    assert_eq!((now("a maine coon"), now("a coon")), ("allow 0".into(), "hold 3\nslur 3 c**n".into()));
    assert_eq!(now("a maine coon and a coon"), "hold 3\nslur 3 c**n");
}

#[test]
fn a_flood_is_held_or_noticed() {
    let of = |one: &str, times: usize| now(&vec![one; times].join(" "));
    assert_eq!((of("http://a.example", 3), of("http://a.example", 4)), ("allow 0".into(), "allow 2\nspam 2 links".into()));
    assert_eq!((of("@ann", 5), of("@ann", 6), of("@", 9)), ("allow 0".into(), "hold 3\nspam 3 mentions".into(), "allow 0".into()));
    assert_eq!((of("go", 9), of("go", 10), of("a", 40)), ("allow 0".into(), "allow 2\nspam 2 repeat".into(), "allow 0".into()));
}

#[test]
fn a_space_s_own_words_are_found_in_their_order() {
    let own = rules(r#"{"b":["the red wedding","Spoiler"],"h":["pump coin","mixtape"]}"#);
    let of = |said: &str| said_of(&check(said, &own));
    fn said_of(verdict: &Verdict) -> String {
        said(verdict).replacen('\n', ": ", 1).replace('\n', ", ")
    }
    assert_eq!(of("sp0ilers of THE RED WEDDING"), "block 4: custom 4 the red wedding, custom 4 s*****r");
    assert_eq!(of("mixtapes, pump coin"), "hold 3: custom 3 pump coin, custom 3 m*****e");
    // More words than one have no suffix, and are not looked for run together.
    assert_eq!((of("pump coins"), of("pumpcoin"), of("the red red wedding")), ("allow 0".into(), "allow 0".into(), "allow 0".into()));
}

#[test]
fn a_name_is_looked_at_as_a_whole() {
    let of = |name: &str, set: &str| said_of_name(check_name(name, &rules(set)));
    assert_eq!((name_now("Matt"), name_now(""), name_now("xXn1gger")), (String::new(), String::new(), "slur n****r".into()));
    assert_eq!((name_now("hope you die"), name_now("nig.ger 1")), ("threat h********e".into(), "slur n****r".into()));
    // Not where names are not looked at, nor for a kind that is allowed, nor with the automod off.
    assert_eq!((of("nigger", r#"{"n":false}"#), of("nigger", r#"{"l":"off"}"#), of("nigger", r#"{"cat":{"slur":"allow"}}"#)), Default::default());
    assert_eq!(of("nigger", r#"{"cat":{"slur":"hold"}}"#), "slur n****r");
    // A blocked word of the space's own is looked for anywhere in it, a held one not at all.
    assert_eq!(of("my red wedding day", r#"{"b":["red wedding"],"h":["day"]}"#), "custom r********g");
    assert_eq!(of("holiday", r#"{"h":["day"]}"#), "");
    // The first of the list is the one that is shown, and a mild word is no reason where it takes some undoing to find.
    assert_eq!(of("onetwo", r#"{"b":["two","one"]}"#), "custom t*o");
    assert_eq!((name_now("shit"), name_now("sh*it")), ("profanity s**t".into(), String::new()));
}

/// Texts of what is hard to read, made by a small generator that always makes the same.
#[test]
fn no_text_stops_it() {
    let signs = "nig19er*|.-@! \n/\u{202e}\u{202c}\u{200b}\u{301}\u{fdfa}нⅧ🚀\u{fffd}\u{10ffff}\0éßİﬃ漢ا".chars().map(String::from);
    let bits: Vec<_> = signs.chain("kill you self ** || http:// www. maine coon don't".split(' ').map(String::from)).collect();
    let own = rules(r#"{"b":["**","🚀","*","kill 1","nn","http://a.b","\u202e"],"h":["漢","İ","n i g","@you",". . ."]}"#);
    let mut seed = 1u64;
    let mut under = |most: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % most
    };
    for _ in 0..2000 {
        let few = 1 + under(bits.len());
        let said: String = (0..under(40)).map(|_| &*bits[(under(few) * 7 + few) % bits.len()]).collect();
        let (verdict, name) = (check(&said, &own), check_name(&said, &own));
        assert!(verdict.severity <= 4 && verdict.reasons.iter().all(|it| !it.shown.is_empty()), "{said:?}");
        assert!(name.is_none_or(|it| !it.shown.is_empty()), "{said:?}");
        let read = Rules::read(&crate::json!({ "b": vec![Json::from(&*said)] }));
        assert_eq!(Rules::read(&read.write()), read);
        let _ = review(&said);
    }
    for bit in ["n1gger", "don't", "kill your ", "*a", "Ⅷ"] {
        let long = bit.repeat(4000);
        let _ = (check(&long, &own), check_name(&long, &own));
    }
}

#[test]
fn no_packet_stops_it() {
    let all = recorded();
    for it in list(&all["packets"]).iter().chain(list(&all["approvals"])).take(60) {
        let packet = text(&it["packet"]);
        for (at, c) in packet.char_indices() {
            let without = format!("{}{}", &packet[..at], &packet[at + c.len_utf8()..]);
            if let Some(it) = Json::read(&without) {
                let _ = (SignedRules::read(&it), Approval::read(&it), Rules::read(&it));
            }
        }
    }
}
