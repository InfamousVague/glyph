//! What went before beside the networks themselves: signing in, and what a helper keeps.
use super::accounts::Accounts;
use super::*;

fn recorded() -> Json {
    Json::read(include_str!("../../../vectors/helper_bits_v1.json")).unwrap()
}
fn or_null(one: Option<impl Into<Json>>) -> Json {
    one.map_or(Json::Null, Into::into)
}
fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
}

/// Answers what was asked as it was answered then. What is asked at one moment may come in any order. Which servers are
/// switched off is told where there are any, and with each workspace that is added.
fn talk(it: &mut Helper<Accounts>, asked: &[Json], step: &str) {
    let mut asked: Vec<_> = asked.iter().filter(|it| it.says(0) != "servers_off").collect();
    loop {
        let lines = it.lines();
        if lines.is_empty() {
            break;
        }
        for line in lines {
            let mut m = Json::read(&line).unwrap().into_map();
            let id = m.remove("id").unwrap();
            let is = json!([m.remove("op").unwrap(), Json::Map(m).sorted()]);
            if is.says(0) == "servers_off" {
                assert_eq!(it.account.service, LinkedService::Discord, "{step}");
                it.came(NOW, format!("{}\n", json!({"id": id, "ok": true})).as_bytes());
                continue;
            }
            let place = asked.iter().position(|was| is == json!([was.at(0).clone(), was.at(1).sorted()]));
            let was = asked.remove(place.unwrap_or_else(|| panic!("{step}: asked {is}, not of {asked:?}")));
            let key = if was.is(2) { "result" } else { "error" };
            it.came(NOW, format!("{}\n", with(json!({"id": id, "ok": was.is(2)}), key, was.at(3).clone())).as_bytes());
        }
    }
    assert!(asked.is_empty(), "{step}: {asked:?}");
}

#[test]
fn accounts_are_signed_in_to_as_before() {
    for run in recorded().all("signing") {
        let service = LinkedService::ALL.iter().find(|it| Some(it.id()) == run.get_str("service")).unwrap();
        let mut it = Helper::new(Accounts::default(), Account::on(*service, Box::new(Memory::default())), "");
        it.is_here(NOW, true);
        let (mut words, mut had) = ("", ["", ""]);
        for (at, step) in run.all("steps").iter().enumerate() {
            let (given, was) = (step.at(1), step.at(4));
            let name = format!("{service:?} {at}: {} {given}", step.says(0));
            let mut went = true;
            match step.says(0) {
                "start" => it.started(NOW, None),
                "sign_in" => {
                    let cookies: Vec<_> = given.at(0).members().iter().map(|(name, it)| (name.clone(), it.str().unwrap().to_owned())).collect();
                    let (needed, taken) = service.cookies();
                    let is_taken = |it: &(String, String)| needed.contains(&it.0.as_str()) || taken.contains(&it.0.as_str());
                    let cookies: Vec<_> = cookies.into_iter().filter(is_taken).collect();
                    went = it.sign_in(NOW, &cookies, given.says(1), (given.says(2), given.says(3))).is_ok();
                }
                "code" => it.sign_in_by_code(NOW),
                "leave_code" => it.leave_code(NOW),
                "sign_out" => _ = it.sign_out(NOW),
                "hear" => it.came(NOW, format!("{}\n", given.at(0)).as_bytes()),
                "held" => {
                    let file = if given.is(0) { "sessions.json" } else { "session.json" };
                    let held = kept::sign_in(*service, given.at(1).to_string().as_bytes(), file, None);
                    fn as_was(it: &crate::sign_ins::kept::SignIn) -> Json {
                        let cookies = Json::Map(Map(it.cookies.iter().map(|(name, it)| (name.clone(), it.as_str().into())).collect()));
                        json!([cookies, it.agent.clone(), it.site.clone(), it.others.iter().map(as_was).collect::<Vec<_>>()])
                    }
                    // It was asked for only while the account was signed in.
                    if was.says(0) == "ready" {
                        assert_eq!(or_null(held.as_ref().map(as_was)).sorted(), step.at(3).sorted(), "{name}");
                    }
                }
                _ => {
                    // One that wasn't signed in was asked all the same.
                    let Ok(ticket) = it.ask_for(NOW, given.says(0), given.at(1).clone().into_map()) else { continue };
                    talk(&mut it, step.all_of(2), &name);
                    assert_eq!(it.network.answers.pop(), Some((ticket, Ok(step.at(3).clone()))), "{name}");
                    continue;
                }
            }
            talk(&mut it, step.all_of(2), &name);
            let state = match it.account.standing {
                LinkedStanding::Ready => "ready",
                _ if it.signing.is_some() => "signingIn",
                _ => "signedOut",
            };
            assert_eq!(state, was.says(0), "{name}");
            assert_eq!(or_null(it.account.name.clone()), *was.at(1), "{name}");
            assert_eq!(it.account.is_own && it.account.is_ready(), was.is(4), "{name}");
            let code = was.at(3);
            // What was wrong with a code and with all else stood beside each other. Now the last that went wrong does.
            let now = [code.list().map_or("", |_| code.says(4)), was.says(2)];
            if !now[0].is_empty() && (now[0] != had[0] || step.says(0) == "code") {
                words = now[0];
            } else if now[1] != had[1] || ["code", "sign_in", "sign_out", "leave_code"].contains(&step.says(0)) {
                words = now[1];
            }
            had = now;
            // What the app said in words of its own is a code now, or the end of what was asked for.
            match words {
                "That took too long. Try again." => assert_eq!(it.trouble, Some(LinkedTrouble::StillOut), "{name}"),
                _ if words.starts_with("That is missing") || words.starts_with("No ") || words.starts_with("Enter your") => {
                    assert!(step.says(0) != "sign_in" || !went, "{name}");
                }
                _ => assert_eq!(it.account.trouble.as_deref().unwrap_or_default(), words, "{name}"),
            }
            if let Some(signing) = &it.signing
                && code.list().is_some()
            {
                let is = [&signing.link, &signing.who, &signing.page].map(String::as_str);
                assert_eq!((is, signing.agreed), ([code.says(0), code.says(1), code.says(3)], code.is(2)), "{name}");
            }
            if !words.is_empty() && words == now[0] && it.trouble != Some(LinkedTrouble::StillOut) {
                assert_eq!(it.trouble, Some(if code.is(5) { LinkedTrouble::Refused } else { LinkedTrouble::Wait }), "{name}");
            }
        }
    }
}

#[test]
fn logs_are_kept_as_before() {
    let services = [LinkedService::Signal, LinkedService::WhatsApp, LinkedService::Matrix, LinkedService::Slack];
    for it in recorded().all("logs") {
        for (at, service) in services.into_iter().enumerate() {
            assert_eq!(or_null(kept::log_line(service, it.says(0))), *it.at(at + 1), "{service:?} {it}");
        }
    }
}

#[test]
fn sealed_files_are_opened_as_before() {
    for it in recorded().all("seals") {
        let (file, key) = (unhex(it.says(0)), it.at(2).str().map(unhex));
        assert_eq!(or_null(kept::open(&file, it.says(1), key.as_deref()).map(|it| it.to_string())), *it.at(4), "{it}");
    }
}

use super::store::{HelperFault, HelperTask, Store};
use crate::crypto::sha256;
use crate::files::hex;
use std::collections::BTreeMap;
/// Does what the store asks for, with files that are words, and `served` at the other end.
fn work(store: &mut Store, files: &mut BTreeMap<String, String>, served: Option<&str>) -> Vec<String> {
    let mut asked = Vec::new();
    while let Some(step) = store.steps.pop_front() {
        let (name, part) = (step.name.as_str(), format!("{}.part", step.place));
        let sums = |it: Option<&String>| it.map(|it| (it.len() as i64, hex(&sha256(it.as_bytes())))).unwrap_or_default();
        match step.task {
            HelperTask::Fetch => {
                asked.push(format!("https://made.example/helpers/{}", step.place));
                files.insert(part, served.unwrap_or("par").into());
                store.fetched(name, served.is_some());
            }
            HelperTask::CheckPart | HelperTask::Check => {
                let (size, sha) = sums(files.get(if step.task == HelperTask::Check { &step.place } else { &part }));
                store.checked(name, size, &sha);
            }
            HelperTask::Place => {
                let it = files.remove(&part).unwrap();
                files.insert(step.place, it);
                store.placed(name, true);
            }
            HelperTask::DropPart => _ = files.remove(&part),
            HelperTask::Drop => _ = files.remove(&step.place),
            HelperTask::DropOthers => {
                let own = step.place.rsplit_once('/').unwrap().0.to_owned();
                files.retain(|path, _| !path.starts_with(&format!("{name}/")) || path.starts_with(&own));
            }
            HelperTask::Clear => files.retain(|path, _| !path.starts_with(&format!("{}/", step.place))),
        }
    }
    asked
}

#[test]
fn helpers_are_fetched_as_before() {
    for run in recorded().all("stores") {
        let mut store = Store::new(run.get_str("pins").unwrap());
        let mut files = BTreeMap::new();
        for (at, step) in run.all("steps").iter().enumerate() {
            let given = step.at(1);
            let mut asked = Vec::new();
            match step.says(0) {
                "want" => {
                    let name = given.says(0);
                    let size = store.place(name).and_then(|it| files.get(&it).map(|it: &String| it.len() as i64));
                    store.want(name, size);
                    asked = work(&mut store, &mut files, given.at(1).str());
                    let fault = store.fault(name).map(|it| it == HelperFault::WrongFile);
                    let (_, place) = store.ready.pop().unwrap();
                    assert_eq!(json!([or_null(place), or_null(fault)]), *step.at(3), "{at} {given}");
                    assert!(!store.is_wanted(name) && store.part(name).is_none());
                }
                "change" => {
                    let place = store.place("signal").unwrap();
                    let is_whole = files.get(&place).is_some_and(|it| it.len() as i64 == store.pin("signal").unwrap().bytes);
                    if is_whole {
                        files.insert(place.clone(), step.at(4).get_str(&place).unwrap().into());
                    }
                }
                "forget" => {
                    store.forget("signal");
                    work(&mut store, &mut files, None);
                }
                _ => store = Store::new(given.str().unwrap()),
            }
            assert_eq!(Json::from(asked), *step.at(2), "{at} {given}");
            let files = Json::Map(Map(files.iter().map(|(path, it)| (path.clone(), it.as_str().into())).collect()));
            assert_eq!(files, *step.at(4), "{at} {} {given}", step.says(0));
        }
    }
}
