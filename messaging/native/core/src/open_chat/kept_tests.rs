//! Recordings of the app's list exchanges, before its caller was changed.
use super::*;

fn recordings() -> Json {
    Json::read(include_str!("../../vectors/chat_decisions_v1.json")).unwrap()
}
fn field<'a>(it: &'a Json, name: &str) -> &'a Json {
    it.get(name).unwrap()
}
fn flag(it: &Json, name: &str) -> bool {
    field(it, name).bool().unwrap()
}
fn document(it: &Json, key: &str) -> Option<String> {
    let value = field(it, key);
    (!value.is_null()).then(|| value.to_string())
}
fn permitted(example: &Json, remote: Option<&str>, local: &str, base: &str) -> Vec<String> {
    let names = kept_candidates(remote, local, base);
    names.into_iter().filter(|k| !flag(example, "only") || k == LINKS).collect()
}
fn wrote(plan: &ListExchange) -> Option<Json> {
    plan.remote.as_deref().map(|doc| Json::read(doc).unwrap())
}

#[test]
fn lists_and_hidden_messages() {
    let cases = recordings();
    for example in field(&cases, "lists").list().unwrap() {
        let mut here = field(example, "local").clone().into_map();
        let local = Json::from(here.clone()).to_string();
        let remote = document(example, "remote");
        let mut base = field(example, "base").to_string();
        let mut held = field(example, "held").to_string();
        let names = kept_names("");
        let mut save = |changes: Vec<SavedList>| {
            for change in changes {
                if names.base == change.key {
                    base = change.value;
                } else if names.held == change.key {
                    held = change.value;
                } else {
                    panic!("unexpected choice {}", change.key);
                }
            }
        };
        if flag(example, "hold") {
            save(kept_hold("", &local).unwrap());
        }
        let keys = permitted(example, remote.as_deref(), &local, &base);
        let mut writes = 0;
        let conflicts = field(example, "conflicts").int().unwrap();
        let writing = flag(example, "write");
        let mut sent = None;
        let mut changed = false;
        let mut restore = None;
        loop {
            let plan = kept_merge(KeptMerge {
                account: "",
                remote: remote.as_deref(),
                local: &local,
                base: &base,
                held: &held,
                writing,
                keys: keys.clone(),
                phone: &field(example, "phone").to_string(),
            });
            assert_eq!(plan.fault, None);
            if plan.remote.is_some() {
                writes += 1;
                if writes <= conflicts {
                    if kept_retry(writes as u32, Some("conflict")) {
                        continue;
                    }
                    break;
                }
                sent = wrote(&plan);
            }
            for change in plan.saving {
                if names.base == change.key {
                    base = change.value;
                } else if names.held == change.key {
                    held = change.value;
                } else {
                    panic!("unexpected choice {}", change.key);
                }
            }
            for edit in plan.edits {
                assert_eq!(edit.before, here.get(&edit.key).and_then(Json::str).unwrap_or_default());
                here.set(&edit.key, edit.value);
                changed = true;
            }
            if let Some(phones) = plan.phones {
                let mine = kept_restore(&phones, field(example, "phone").get_str("phone"));
                if let Some(mine) = mine {
                    let threads = Map(mine.threads.into_iter().map(|t| (t.key, Json::Int(t.at))).collect());
                    restore = Some(json!({"threads":threads,"msgs":mine.msgs}));
                    changed = true;
                }
            }
            break;
        }
        assert_eq!(writes, field(example, "writes").int().unwrap());
        assert_eq!(sent.unwrap_or_default(), *field(example, "sent"));
        assert_eq!(restore.unwrap_or_default(), *field(example, "restore"));
        assert_eq!(Json::from(here), *field(example, "here"));
        assert_eq!(base, example.get_str("saved").unwrap());
        assert_eq!(held, example.get_str("holding").unwrap());
        if !writing {
            assert_eq!(changed, flag(example, "changed"));
        }
    }
}

#[test]
fn from_satellite() {
    let cases = recordings();
    for example in field(&cases, "recover").list().unwrap() {
        let home = document(example, "home");
        let edge = field(example, "edge").to_string();
        let keys = permitted(example, Some(&edge), "{}", "{}");
        let plan = kept_recover(home.as_deref(), &edge, keys);
        assert_eq!(plan.fault, None);
        assert_eq!(wrote(&plan).unwrap_or_default(), *field(example, "sent"));
    }
}

#[test]
fn mirrored_links() {
    let cases = recordings();
    for example in field(&cases, "links").list().unwrap() {
        let remote = document(example, "remote");
        let local = example.get_str("local").unwrap();
        let plan = kept_links(remote.as_deref(), local);
        assert_eq!(plan.fault, None);
        assert_eq!(wrote(&plan).unwrap_or_default(), *field(example, "sent"));
        assert_eq!(plan.edits.first().map_or(local, |it| it.value.as_str()), example.get_str("here").unwrap());
    }
}

fn change(clock: Option<ListClock>, event: ListEvent) -> KeptChange<'static> {
    KeptChange { clock, event, account: "amy", active: false, linking: false, pending: "", before: 0, random: 0 }
}

#[test]
fn pending_edits_and_unchanged_relay_failures() {
    use ListEvent::*;
    let first = kept_next(change(None, Edited));
    assert_eq!(first.push_ms, Some(5_000));
    assert_eq!(first.saving.unwrap(), SavedList { key: "kept_pending_amy".into(), value: "yes".into() });
    let second = kept_next(KeptChange { active: true, pending: "yes", ..change(Some(first.clock), Edited) });
    assert_eq!(second.push_ms, None);
    assert_eq!(second.clock.edits, 2);
    let race = kept_next(KeptChange { pending: "yes", before: 1, ..change(Some(second.clock), Pushed) });
    assert_eq!(race.saving, None);
    let mut clock = race.clock;
    for seconds in [5, 10, 20, 40, 80, 160, 320, 320] {
        let retry = kept_next(KeptChange { pending: "yes", random: seconds - 1, ..change(Some(clock), Failed) });
        assert_eq!(retry.push_ms, Some((seconds * 2 - 1) * 1000));
        clock = retry.clock;
    }
    let edited = kept_next(KeptChange { active: true, pending: "yes", ..change(Some(clock), Edited) });
    assert_eq!(edited.push_ms, Some(5_000));
    let written = kept_next(KeptChange { active: true, pending: "yes", before: 3, ..change(Some(edited.clock), Pushed) });
    assert_eq!(written.saving.unwrap().value, "");
    assert!(!kept_retry(1, None));
    assert!(!kept_retry(1, Some("other")));
    assert!(!kept_retry(3, Some("conflict")));
}

#[test]
fn links_coalesce_and_back_off() {
    use ListEvent::*;
    assert!(!kept_next(KeptChange { account: "", ..change(None, LinksBegin) }).start_links);
    let begin = kept_next(change(None, LinksBegin));
    assert!(begin.start_links);
    let again = kept_next(KeptChange { linking: true, ..change(Some(begin.clock), LinksBegin) });
    assert!(!again.start_links);
    let done = kept_next(KeptChange { linking: true, ..change(Some(again.clock), LinksDone) });
    assert_eq!(done.links_ms, Some(350));
    let mut clock = done.clock;
    for seconds in [2, 4, 8, 16, 32, 64, 128, 256, 256] {
        let retry = kept_next(KeptChange { linking: true, ..change(Some(clock), LinksFailed) });
        assert_eq!(retry.links_ms, Some(seconds * 1000));
        clock = retry.clock;
    }
}

#[test]
fn never_overwrite_an_unreadable_or_missing_copy() {
    for (doc, base, why) in [
        (None, r#"{"inbox_a_pinned":"one"}"#, ListFault::Lost),
        (Some(r#"{"v":2}"#), "{}", ListFault::Version),
        (Some(r#"{"v":1,"inbox":[]}"#), "{}", ListFault::Malformed),
        (Some(r#"{"v":1,"removed":"not a map"}"#), "{}", ListFault::Malformed),
        (Some(r#"{"v":1,"phones":false}"#), "{}", ListFault::Malformed),
        (Some(r#"{"v":1}"#), "broken", ListFault::Malformed),
    ] {
        let plan = kept_merge(KeptMerge { account: "amy", remote: doc, local: "{}", base, held: "{}", writing: true, keys: vec![], phone: "{}" });
        assert_eq!(plan.fault, Some(why));
        assert!(plan.remote.is_none() && plan.saving.is_empty() && plan.edits.is_empty());
    }
}

#[test]
fn account_changes_and_late_edits() {
    let cases = Json::read(include_str!("../../vectors/chat_adapters_v1.json")).unwrap();
    for row in field(&cases, "kept").list().unwrap() {
        let account = row.get_str("account").unwrap();
        let joined = row.get_str("joined");
        let same = Some(flag(row, "same"));
        assert_eq!(kept_check("amy", account, same, None, joined, true).valid, flag(row, "valid"));
        let check = kept_check("amy", account, same, Some("1"), joined, true);
        assert_eq!(check.valid, flag(row, "links"));
        assert_eq!(check.link_failure, if check.valid { ListEvent::LinksFailed } else { ListEvent::LinksSkipped });
        assert_eq!(kept_apply(row.get_str("before").unwrap(), row.get_str("current").unwrap()), flag(row, "apply"));
        let start = kept_start(account, flag(row, "writing"), Some(7));
        assert_eq!(start.before, 7);
        assert_eq!(start.phone, flag(row, "writing"));
        assert_eq!(start.completed, ListEvent::named(row.get_str("event").unwrap()).unwrap());
    }
    assert_eq!(kept_start("amy", false, None).before, 0);
    assert!(!kept_check("amy", "amy", None, None, None, false).valid);
    assert!(!kept_check("amy", "bob", None, None, None, true).valid);
    assert!(kept_check("amy", "amy", None, None, None, true).valid);
    assert_eq!(kept_problem(ListFault::Recovery), "List recovery context changed.");
}
