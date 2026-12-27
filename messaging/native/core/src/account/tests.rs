//! What today's Dart did with the rows, the parts, the times things were left and whose things a device has
//! (`vectors/account_record_v1.json`), done again here.
use super::parts::{self, RECORDS};
use super::rows::{Row, Rows, same};
use super::standings::Standings;
use super::things;
use crate::crypto::sha256;
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use std::collections::BTreeMap;
use std::sync::LazyLock;

static RECORDED: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/account_record_v1.json").trim()).unwrap());

fn recorded(name: &str) -> &'static [Json] {
    list(RECORDED.get(name).unwrap())
}
fn list(it: &Json) -> &[Json] {
    it.list().unwrap()
}
fn text(it: &Json) -> &str {
    it.str().unwrap()
}
fn is(it: &Json) -> bool {
    it.bool().unwrap()
}
fn mark(it: &Json) -> String {
    hex(&sha256(it.to_string().as_bytes())[..4])
}

#[test]
fn the_parts_are_as_they_were() {
    for part in recorded("parts") {
        let [id, personal, removes, waits, standing] = list(part) else { panic!("{part}") };
        let now = [parts::personal, parts::removes, parts::waits, parts::standing].map(|rule| rule(text(id)));
        assert_eq!(now, [personal, removes, waits, standing].map(is), "{id}");
    }
    assert_eq!(RECORDS, ["connections", "preferences", "reminders", "filters", "drafts", "packs"], "a slot's number is never moved");
}

#[test]
fn rows_are_joined_as_they_were() {
    for (at, run) in recorded("rows").iter().enumerate() {
        let mut rows = Rows::default();
        for step in list(run.get("steps").unwrap()) {
            let [did, said, after] = list(step) else { panic!("{step}") };
            let mut ok = true;
            match did {
                Json::List(edit) => {
                    let (name, value, device) = (text(&edit[0]), &edit[1], text(&edit[2]));
                    let had = rows.get(name).cloned();
                    if is(&edit[3]) {
                        rows.seed(name, value, device);
                    } else if had.as_ref().is_none_or(|had| !same(had.value(), value)) {
                        rows.put(name, Row::after(had.as_ref(), value, device));
                    }
                }
                record => ok = rows.join(record),
            }
            assert_eq!((ok, mark(&rows.record().into())), (text(said) == "ok", text(after).into()), "{at}: {step}");
        }
    }
}

#[test]
fn things_left_are_kept_as_they_were() {
    let int = |it: &Json| it.int().unwrap();
    for run in recorded("standings") {
        let steps = list(run.get("steps").unwrap());
        let first = list(&steps[0]);
        let undated: Vec<_> = list(&first[1]).iter().map(text).collect();
        let mut left = Standings::read(text(run.get("had").unwrap()), &undated, int(&first[2]));
        assert_eq!(left.to_keep(), first[3].to_string());
        for step in &steps[1..] {
            let it = list(step);
            let (id, now) = (text(&it[1]), int(&it[5]));
            left.left(id, it[2].int(), int(&it[3]), is(&it[4]), now);
            assert!(it[6].is_null() || mark(&Json::read(&left.to_keep()).unwrap()) == text(&it[6]), "{step}");
            assert_eq!((left.left_since(id, now), left.after(id, now)), (is(&it[7]), int(&it[8])), "{step}");
            assert!(it.get(9).is_none_or(|said| mark(&left.said()) == text(said)), "{step}");
        }
    }
}

#[test]
fn a_devices_things_change_hands_as_they_did() {
    let pieces: Vec<_> = recorded("pieces").iter().map(text).collect();
    for run in recorded("things") {
        let mut kept = BTreeMap::<String, String>::new();
        for step in list(run) {
            let [set, moved, to, was, me, said, after] = list(step) else { panic!("{step}") };
            kept.extend(set.map().unwrap().0.iter().map(|(key, value)| (key.clone(), text(value).into())));
            let choice = |key: &str| kept.get(key).cloned().unwrap_or_default();
            let (other, new) = match is(moved) {
                true => (None, things::moved(choice, was.str().unwrap_or(""), text(to))),
                false => {
                    let (other, new) = things::turn_to(choice, &pieces, text(to), was.str(), text(me));
                    (Some(other), new)
                }
            };
            kept.extend(new);
            kept.retain(|_, value| !value.is_empty());
            let mut now: Vec<_> = kept.iter().map(|(key, value)| (key.clone(), Json::from(value.as_str()))).collect();
            now.sort_by(|a, b| crate::text::units::order(&a.0, &b.0));
            assert_eq!((other, &Json::from(Map(now))), (said.bool(), after), "{step}");
        }
    }
}

#[test]
fn of_two_values_the_newer_stays_by_its_own_word() {
    use std::cmp::Ordering::{self, Equal, Greater, Less};
    let row = |n: i64, value: Json| Row::read(&json!({"n": n, "d": "a", "value": value})).unwrap();
    let newer = |part, line, a: Json, b: Json| -> Ordering {
        let (a, b) = (row(1, a), row(9, b));
        assert_eq!(parts::newer(part, line, &a, &b), parts::newer(part, line, &b, &a).reverse());
        parts::newer(part, line, &a, &b)
    };
    // A friend, a circle, a chat: by when it was said, then left over held, on over off, blocked over both.
    assert_eq!(newer("friends", "x", json!({"at": 5_i64}), json!({"gone": 4_i64})), Greater);
    assert_eq!(newer("friends", "x", json!({"at": 5_i64}), json!({"gone": 5_i64})), Less);
    assert_eq!(newer("friends", "x", json!({"at": 5_i64, "s": "blocked"}), json!({"gone": 5_i64})), Greater);
    assert_eq!(newer("chats", "x", json!({"at": 5_i64, "on": true}), json!({"at": 5_i64, "on": false})), Greater);
    assert_eq!(newer("circles", "x", json!({"at": 1_i64}), "odd".into()), Greater);
    assert_eq!(newer("rail", "order", json!({"at": 1_i64, "order": "[]"}), json!({"at": 2_i64})), Greater);
    assert_eq!(newer("assistant_read", "x", 3_i64.into(), 4_i64.into()), Less);
    // Where one was taken away, or the part has no word of its own, the counts say it.
    assert_eq!(newer("friends", "x", Json::Null, json!({"at": 5_i64})), Equal);
    assert_eq!(newer("topics", "x", 1_i64.into(), 2_i64.into()), Equal);
    // Two devices that meet, neither changed: the one that shows less of the person.
    let first = |part, line, a: Json, b: Json| parts::newer(part, line, &row(0, a), &row(0, b));
    assert_eq!(first("audience", "listed", false.into(), true.into()), Greater);
    assert_eq!(first("audience", "presence", "online".into(), "invisible".into()), Less);
    assert_eq!(first("vouches", "shown", true.into(), false.into()), Less);
    assert_eq!(newer("vouches", "shown", true.into(), false.into()), Equal);
}
