//! How devices kept their choices and unfinished messages the same in the app, and each rule in words.
use super::portable::{Document, Draft, Topic, hidden_name};
use crate::account::rows::{Rows, same};
use crate::json;
use crate::json::{Json, Map};
use std::collections::BTreeSet;
use std::sync::LazyLock;

/// The recording, or a larger one that is not in the repository.
static RECORDED: LazyLock<Json> = LazyLock::new(|| {
    let more = std::env::var("PACKS_SYNC").map(|path| std::fs::read_to_string(path).unwrap());
    let text = more.as_deref().unwrap_or(include_str!("../../vectors/packs_sync_v1.json"));
    Json::read(text.replace("$long", &"x".repeat(8192)).replace("$over", &"é".repeat(4097)).trim()).unwrap()
});

fn part(name: &str) -> &'static [Json] {
    RECORDED.get(name).and_then(Json::list).unwrap()
}
fn list(it: &Json) -> &[Json] {
    it.list().unwrap()
}
fn text(it: &Json) -> &str {
    it.str().unwrap()
}
fn is_so(it: &Json) -> bool {
    *it == Json::Bool(true)
}
fn maybe(it: &Json) -> Option<&Map> {
    it.map()
}

/// What was kept, without the unfinished messages whose time is over: the app let go of those in its file later.
fn living(kept: &str, now: i64) -> Json {
    let mut it = Json::read(kept).unwrap().into_map();
    let mut items = it.get("items").unwrap().clone().into_map();
    let ends = |row: &Json| row.get("value").unwrap().get("until").or(row.get("expires")).and_then(Json::int);
    items.0.retain(|(_, row)| ends(row).is_none_or(|end| end > now));
    it.set("items", items);
    it.into()
}

const TOPICS: [Topic; 6] = [Topic::Connections, Topic::Preferences, Topic::Reminders, Topic::Filters, Topic::Drafts, Topic::Packs];

#[test]
fn documents_are_met_as_in_the_app() {
    let [base, runs] = part("documents") else { panic!() };
    let (base, nothing) = (base.int().unwrap(), Document::default().to_keep());
    for (run, it) in list(runs).iter().enumerate() {
        let [topic, steps] = list(it) else { panic!() };
        let topic = TOPICS[topic.int().unwrap() as usize];
        let mut documents = [Document::default(), Document::default(), Document::default()];
        let mut choices: [Map; 3] = Default::default();
        let (mut relay, mut revision, mut epoch, mut told) = (Json::Null, 0, "e1", Json::Null);
        for (at, it) in list(steps).iter().enumerate() {
            let [n, op, kept, record, shown] = list(it) else { panic!() };
            let (n, op) = (n.int().unwrap() as usize, list(op));
            let (document, own, device) = (&mut documents[n], &mut choices[n], ["phone", "desk", "tab"][n]);
            let place = format!("run {run}, step {at}: {}", &Json::List(op.to_vec()).to_string().chars().take(300).collect::<String>());
            let here = |own: &Map| Map(own.0.iter().filter(|(name, value)| topic.takes(name, text(value))).cloned().collect());
            match text(&op[0]) {
                "sync" => {
                    document.look(topic, &here(own), device, |_| false);
                    let read = maybe(&relay).cloned().unwrap_or_default();
                    let next = document.meet(topic, &read, &revision.to_string(), epoch, base);
                    assert_eq!(next.is_ok(), is_so(&op[1]), "{place}: {next:?}");
                    if next.is_ok() {
                        document.choices(topic).into_iter().for_each(|(name, value)| own.set(name, value));
                        document.followed(&here(own));
                    }
                    if let Ok(Some(next)) = next {
                        document.written(&next, epoch);
                        relay = next.into();
                        revision += 1;
                    }
                }
                "relay" => {
                    relay = op[1].clone();
                    revision += 1;
                }
                "lost" => (relay, revision, epoch) = (Json::Null, 0, "e2"),
                "draft" => {
                    let from = op[3].list().map(|from| Draft {
                        id: text(&from[0]).into(),
                        text: text(&from[1]).into(),
                        until: from[2].int().unwrap(),
                        n: from[3].int().unwrap(),
                        device: text(&from[4]).into(),
                    });
                    let new = op[5].str().map_or("none", |id| id.split_once(':').unwrap().1);
                    let id = document.write(("a", text(&op[1])), text(&op[2]), from.as_ref(), new, device, op[4].int().unwrap());
                    assert_eq!(id.as_deref(), op[5].str(), "{place}");
                }
                "first" => document.move_first(text(&op[1]), device),
                "rename" => document.rename(text(&op[1]), text(&op[2]), device),
                "forget" => document.list(text(&op[1]), None, device),
                _ => own.set(text(&op[1]), op[2].clone()),
            }
            let now = living(&document.to_keep(), base);
            let was = living(if text(kept).is_empty() { &nothing } else { text(kept) }, base);
            assert!(same(&now, &was), "{place}\n  was {was}\n  now {now}");
            assert_eq!(Document::read(&document.to_keep()).as_ref(), Some(&*document), "{place}");
            if record.str() != Some("=") {
                told = record.clone();
            }
            assert!(same(&relay, &told), "{place}\n  was {told}\n  now {relay}");
            let now = match topic {
                Topic::Drafts => {
                    let chat = format!("{}:", hidden_name("a", "draft", "one", None));
                    let all = document.drafts(base).into_iter().filter(|draft| draft.id.starts_with(&chat));
                    let shown = |draft: Draft| {
                        let length = crate::text::units::length(&draft.text) as i64;
                        json!([draft.id, length, draft.until, draft.n, draft.device])
                    };
                    Json::List(all.map(shown).collect())
                }
                Topic::Connections => {
                    // The app draws every line that is something, those with a place first.
                    let is_drawn = |name: &&str| document.value(name).is_some_and(|value| value.get_str("network").is_some());
                    let order: Vec<_> = document.order().into_iter().filter(is_drawn).collect();
                    let was: Vec<_> = list(shown).iter().map(text).collect();
                    assert!(was.starts_with(&order), "{place}: {order:?} {was:?}");
                    assert_eq!(document.names().filter(is_drawn).collect::<BTreeSet<_>>(), was.into_iter().collect(), "{place}");
                    continue;
                }
                _ => own.clone().into(),
            };
            assert!(same(&now, shown), "{place}\n  was {shown}\n  now {now}");
        }
    }
}

#[test]
fn lines_changed_apart_are_joined_as_in_the_app() {
    for it in part("joins") {
        let [all, was, _] = list(it) else { panic!() };
        let mut rows = Rows::default();
        assert!(list(all).iter().all(|record| rows.join(record)));
        assert!(same(rows.record().get("items").unwrap(), was), "{all}\n  was {was}\n  now {:?}", rows.record());
    }
}

#[test]
fn only_choices_that_are_kept_the_same_are_taken_and_only_with_a_value_of_theirs() {
    for it in part("choices") {
        let [name, value, was] = list(it) else { panic!() };
        let is_one = [Topic::Preferences, Topic::Filters].iter().any(|topic| topic.takes(text(name), text(value)));
        assert_eq!(is_one, is_so(was), "{name} {value}");
    }
}

#[test]
fn a_line_goes_by_a_name_that_says_nothing() {
    for it in part("names") {
        let [account, service, user, of, was] = list(it) else { panic!() };
        assert_eq!(hidden_name(text(account), text(service), text(user), of.str()), text(was));
    }
}

#[test]
fn released_portable_restore_distinguishes_unknown_and_damaged_revisions() {
    let restore = |value| Document::read(&format!(r#"{{"v":1,"items":{{}},"observed":{{}},"accepted":{value}}}"#));
    assert!(!restore("null").unwrap().has_lost("0", ""));
    assert!(restore(r#""a""#).unwrap().has_lost("0", ""));
    assert!(restore("3").is_none());
    assert!(restore("true").is_none());
}
