//! What installing, loading, withdrawing and removing packs came to in the app, and each rule in words.
use super::drafts::Source;
use super::installed::*;
use super::review::Trusted;
use crate::json::{Json, Map};
use std::collections::BTreeMap;

/// What the app has around the packs: its files, its choices, and what it told the person.
#[derive(Default)]
struct Host {
    files: BTreeMap<String, Vec<u8>>,
    choices: BTreeMap<String, String>,
    told: Vec<String>,
}

impl Host {
    fn choose(&mut self, name: String, value: &str) {
        self.choices.insert(name, value.into());
    }
    fn did(&mut self, all: Vec<Do>) {
        for one in all {
            match one {
                Do::Write(path, bytes) => drop(self.files.insert(path, bytes)),
                Do::Delete(path) => self.files.retain(|name, _| !name.starts_with(&format!("{path}/"))),
                Do::Keep(name, value) => self.choose(name, &value),
                Do::Clear(from, only_on) => {
                    let all = self.choices.iter_mut().filter(|(name, value)| name.starts_with(&from) && (!only_on || *value == "on"));
                    all.for_each(|(_, value)| value.clear());
                }
                Do::Switch(id, on) => self.choose(format!("plugin_{id}"), if on { "on" } else { "off" }),
                Do::Tell(what, id) => self.told.push(format!("{what} {id}")),
                Do::Sort => {}
            }
        }
    }
    fn json(&self, path: &str) -> Option<Json> {
        Json::read(std::str::from_utf8(self.files.get(path)?).ok()?)
    }
    fn choice(&self, name: &str) -> Option<Json> {
        Json::read(self.choices.get(name)?)
    }
    fn kept(&self, is_developer: bool) -> Kept {
        let folders = |of: &str| {
            let names = self.files.keys().filter_map(|path| Some(path.strip_prefix(of)?.rsplit_once('/')?.0.to_owned()));
            names.collect::<std::collections::BTreeSet<_>>()
        };
        let copies = folders("store/").into_iter().map(|path| {
            let (id, version) = path.split_once('/').unwrap();
            let file = |name: &str| format!("store/{path}/{name}");
            Copy {
                id: id.into(),
                version: version.into(),
                package: self.files.get(&file(PACKAGE)).cloned(),
                approval: self.json(&file("approval.json")),
                listing: self.json(&file("listing.json")),
                changed: 0,
            }
        });
        let drafts = folders("dev/").into_iter().map(|id| Source {
            package: self.files[&format!("dev/{id}/{PACKAGE}")].clone(),
            shown: None,
            source: self.json(&format!("dev/{id}/source.json")),
            changed: 0,
            id,
        });
        Kept {
            revoked: self.json("revoked.json"),
            unverified: self.json("unverified.json"),
            floor: self.choice("plugins_floor"),
            paused: self.choice("plugins_paused"),
            copies: copies.collect(),
            drafts: drafts.collect(),
            is_developer,
        }
    }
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
fn here(app: &str) -> Here {
    Here { app: app.into(), on_phone: true, has_store: true, has_drafts: true, has_services: true }
}

/// The packs as the screens have them.
fn views(all: &Installed) -> [Json; 2] {
    let store = all.store.iter().map(|one| {
        let paused = (one.is_running && one.is_paused).then_some("paused");
        let problem = one.problem.or(paused).map(str::to_owned);
        Json::List(vec![
            one.id.clone().into(),
            one.version.clone().into(),
            one.is_running.into(),
            problem.into(),
            one.developer.clone().into(),
            one.since.into(),
        ])
    });
    let drafts = all.drafts.iter().map(|one| {
        let problem = all.draft_problem(one).map(str::to_owned);
        let issues = one.issues.len() as i64;
        Json::List(vec![
            one.id.clone().into(),
            one.is_running.into(),
            problem.into(),
            all.is_unagreed(one).into(),
            one.newest.is_some().into(),
            issues.into(),
        ])
    });
    [Json::List(store.collect()), Json::List(drafts.collect())]
}

/// What is another than after the step before; null for what is gone.
fn since(was: &BTreeMap<String, String>, now: &BTreeMap<String, String>) -> Json {
    let new = now.iter().filter(|(name, value)| was.get(*name) != Some(value)).map(|(name, value)| (name.clone(), value.clone().into()));
    let gone = was.keys().filter(|name| !now.contains_key(*name)).map(|name| (name.clone(), Json::Null));
    Json::Map(Map(new.chain(gone).collect()))
}

/// The files, each by its hash; where a draft came from as it is, but for what was agreed to, which the app had in words.
fn files(host: &Host) -> BTreeMap<String, String> {
    let shown = host.files.iter().map(|(path, bytes)| {
        let whole = host.json(path).filter(|_| path.ends_with("source.json")).map(|it| {
            let mut source = it.into_map();
            let is_agreed = !source.get("agreed").unwrap().is_null();
            source.set("agreed", is_agreed.then_some(true));
            Json::Map(source).to_string()
        });
        (path.clone(), whole.unwrap_or_else(|| hash(bytes)[..8].into()))
    });
    shown.collect()
}

#[test]
fn packs_come_and_go_as_in_the_app() {
    let recorded = std::env::var("PACKS_INSTALLED").map(|path| std::fs::read_to_string(path).unwrap());
    let recorded = Json::read(recorded.as_deref().unwrap_or(include_str!("../../vectors/packs_installed_v1.json")).trim()).unwrap();
    let of = |name: &str| list(recorded.get(name).unwrap());
    let icon = recorded.get_str("icon").unwrap();
    let packages: Vec<Vec<u8>> = of("packages").iter().map(|one| text(one).replace("$icon", icon).into_bytes()).collect();
    let texts = |name: &str| of(name).iter().map(|one| text(one).to_owned()).collect::<Vec<_>>();
    let trusted = Trusted { keys: texts("keys"), team: Some(texts("team")), ..Trusted::default() };
    for (at, run) in of("runs").iter().enumerate() {
        let [start, steps] = list(run) else { panic!() };
        let mut host = Host::default();
        let mut is_developer = text(&list(start)[1]) == "on";
        let mut all = Installed::open(here(text(&list(start)[0])), trusted.clone(), Kept { is_developer, ..Kept::default() });
        host.did(std::mem::take(&mut all.to_do));
        let (mut had, mut had_files, mut had_choices) = (views(&all), BTreeMap::new(), BTreeMap::new());
        for (step, it) in list(steps).iter().enumerate() {
            let [now, op, said, notices, store, drafts, choices, held] = list(it) else { panic!() };
            let (now, op) = (now.int().unwrap(), list(op));
            let package = || packages[op[1].int().unwrap() as usize].clone();
            let is_withdrawal = text(&op[0]) == "withdraw";
            let answer = match text(&op[0]) {
                "install" => {
                    let wanted = Wanted {
                        package: package(),
                        approval: op[2].clone(),
                        listed_at: Some(77),
                        is_on: is_so(&op[3]),
                        agreed: op[4].str().map(Into::into),
                        replaces: op[5].str().map(Into::into),
                    };
                    all.check_wanted(wanted, now).and_then(|ready| {
                        host.files.extend(ready.files.iter().cloned());
                        all.install(ready)
                    })
                }
                "remove" => all.remove(text(&op[1]), is_so(&op[2])).then_some(()).ok_or("not_found"),
                "load" => all.load(package(), op[2].clone(), is_so(&op[3]), now),
                "agree" => {
                    let sha256 = all.draft(text(&op[1])).and_then(|draft| draft.sha256.clone()).unwrap_or_default();
                    all.agree(text(&op[1]), &sha256)
                }
                "drop" => all.drop_draft(text(&op[1])).then_some(()).ok_or("not_found"),
                name => {
                    match name {
                        "slowed" => all.slowed(text(&op[1])),
                        "goon" => all.go_on(text(&op[1])),
                        "develop" => {
                            is_developer = is_so(&op[1]);
                            all.develop(is_developer);
                        }
                        "set" => host.choose(text(&op[1]).into(), text(&op[2])),
                        "withdraw" => all.withdraw(&op[1], now),
                        "restart" => all = Installed::open(here(text(&op[1])), trusted.clone(), host.kept(is_developer)),
                        other => panic!("{other}"),
                    }
                    Ok(())
                }
            };
            host.did(std::mem::take(&mut all.to_do));
            let told = std::mem::take(&mut host.told);
            let place = format!("run {at}, step {step}: {}", Json::List(op.iter().filter(|it| it.map().is_none()).cloned().collect()));
            if !is_withdrawal {
                assert_eq!(answer.err(), said.str(), "{place}");
            }
            assert_eq!(Json::from(told.into_iter().map(|one| one.replace("loaded", "api_loaded")).collect::<Vec<_>>()), *notices, "{place}");
            let shown = views(&all);
            for (now, (had, was)) in shown.iter().zip(had.iter().zip([store, drafts])) {
                let was = if was.is_null() { had } else { was };
                assert_eq!(now.to_string(), was.to_string(), "{place}");
            }
            let own = host.choices.iter().filter(|(_, value)| !value.is_empty()).map(|(name, value)| (name.clone(), value.clone()));
            let (own, now_files) = (own.collect(), files(&host));
            assert_eq!(since(&had_choices, &own).sorted().to_string(), choices.sorted().to_string(), "{place}");
            assert_eq!(since(&had_files, &now_files).sorted().to_string(), held.sorted().to_string(), "{place}");
            (had, had_files, had_choices) = (shown, now_files, own);
        }
    }
}

#[test]
fn withdrawals_are_kept_across_restarts() {
    let recorded = Json::read(include_str!("../../vectors/packs_run_v1.json").trim()).unwrap();
    let review = recorded.get("review").unwrap();
    let team = list(review.get("team").unwrap()).iter().map(|one| text(one).to_owned()).collect();
    let signed =
        list(review.get("revocations").unwrap()).iter().map(list).find(|row| super::review::is_teams(&row[0]) && is_so(&row[1])).unwrap()[0].clone();
    let sha = text(signed.get("sha256").unwrap());
    let id = text(signed.get("plugin").unwrap());
    let list = crate::json!({"revoked": vec![signed.clone()]});
    let mut host = Host::default();
    let mut all = Installed::open(here("0.16.6"), Trusted { team: Some(team), ..Trusted::default() }, Kept::default());
    all.withdraw(&list, 1);
    assert!(all.is_revoked(id, sha));
    for now in 2..=3 {
        host.did(std::mem::take(&mut all.to_do));
        let saved = host.json("revoked.json").unwrap();
        assert_eq!(saved.get("revoked"), list.get("revoked"));
        let plan = super::device::plugin_folder(&saved.to_string(), "{}", true, false, Some(true));
        let kept = Kept { revoked: Json::read(&plan.withdrawn), ..host.kept(false) };
        all = Installed::open(here("0.16.6"), Trusted::default(), kept);
        assert!(all.is_revoked(id, sha));
        assert!(!all.is_revoked(id, &"cd".repeat(32)));
        all.withdraw(&Json::Null, now);
    }
}

fn recorded_withdrawal() -> (Json, Trusted) {
    let recorded = Json::read(include_str!("../../vectors/packs_run_v1.json").trim()).unwrap();
    let review = recorded.get("review").unwrap();
    let team = list(review.get("team").unwrap()).iter().map(|one| text(one).to_owned()).collect();
    let mut rows = list(review.get("revocations").unwrap()).iter().map(list);
    let row = rows.find(|row| super::review::is_teams(&row[0]) && is_so(&row[1])).unwrap();
    (row[0].clone(), Trusted { team: Some(team), ..Trusted::default() })
}

fn reopen_plugins(host: &Host, shipped: &str, trusted: Trusted) -> Installed {
    let mut kept = host.kept(false);
    let saved = kept.revoked.take().unwrap_or_default().to_string();
    let folder = super::device::plugin_folder(&saved, shipped, true, false, Some(true));
    kept.revoked = Json::read(&folder.withdrawn);
    Installed::open(here("0.16.6"), trusted, kept)
}

fn another_team() -> Trusted {
    Trusted { team: Some(vec![format!("0x{}", "cd".repeat(20))]), ..Trusted::default() }
}

#[test]
fn plugin_history_from_an_earlier_version() {
    let (signed, team) = recorded_withdrawal();
    let id = text(signed.get("plugin").unwrap());
    let sha = text(signed.get("sha256").unwrap());
    let released = crate::json!({"v": 1, "at": 1, "revoked": vec![signed.clone()], "retired": Json::List(vec![])});
    for (roster, confirmed) in [(team, true), (another_team(), false), (Trusted { team: Some(vec![]), ..Trusted::default() }, false)] {
        let mut host = Host::default();
        host.files.insert("revoked.json".into(), released.to_string().into_bytes());
        let mut all = reopen_plugins(&host, "{}", Trusted::default());
        assert!(all.is_revoked(id, sha));
        assert!(all.revocation(id, sha).is_none());
        assert!(!all.is_revoked(id, &"cd".repeat(32)));
        assert!(!all.is_revoked("other", sha));
        all.withdraw(&Json::Null, 2);
        host.did(all.to_do);
        let mut all = reopen_plugins(&host, "{}", Trusted::default());
        assert!(all.is_revoked(id, sha));
        assert!(all.revocation(id, sha).is_none());
        all.trusted = roster;
        all.withdraw(&Json::Null, 3);
        assert_eq!(all.is_revoked(id, sha), confirmed);
        assert_eq!(all.revocation(id, sha).is_some(), confirmed);
        host.did(all.to_do);
        let all = reopen_plugins(&host, "{}", Trusted::default());
        assert_eq!(all.is_revoked(id, sha), confirmed);
        assert_eq!(all.revocation(id, sha).is_some(), confirmed);
    }
}

#[test]
fn plugin_history_after_the_first_write() {
    let (signed, team) = recorded_withdrawal();
    let id = text(signed.get("plugin").unwrap());
    let sha = text(signed.get("sha256").unwrap());
    let mut host = Host::default();
    let mut all = reopen_plugins(&host, "{}", team);
    all.withdraw(&crate::json!({"revoked": vec![signed.clone()]}), 1);
    let first = all.to_do.into_iter().find(|one| matches!(one, Do::Write(..))).unwrap();
    host.did(vec![first]);
    let all = reopen_plugins(&host, "{}", Trusted::default());
    assert!(all.is_revoked(id, sha));
    assert_eq!(all.revocation(id, sha).unwrap().json(), signed);
}

#[test]
fn plugin_history_follows_the_current_team() {
    let (signed, team) = recorded_withdrawal();
    let id = text(signed.get("plugin").unwrap());
    let sha = text(signed.get("sha256").unwrap());
    let saved = crate::json!({"revoked": vec![signed.clone()]});
    for at_start in [true, false] {
        let mut host = Host::default();
        let mut all = reopen_plugins(&host, "{}", team.clone());
        all.withdraw(&saved, 1);
        host.did(all.to_do);
        let mut all = reopen_plugins(&host, "{}", if at_start { another_team() } else { Trusted::default() });
        if !at_start {
            assert!(all.is_revoked(id, sha));
            all.trusted = another_team();
            all.withdraw(&saved, 2);
        }
        assert!(!all.is_revoked(id, sha));
        assert!(all.revocation(id, sha).is_none());
        host.did(all.to_do);
        assert!(!reopen_plugins(&host, "{}", Trusted::default()).is_revoked(id, sha));
    }
}

#[test]
fn plugin_history_keeps_only_applicable_entries() {
    let (signed, _) = recorded_withdrawal();
    let id = text(signed.get("plugin").unwrap());
    let sha = text(signed.get("sha256").unwrap());
    let supplied = crate::json!({"revoked": vec![signed.clone()]});
    let mut host = Host::default();
    let mut all = reopen_plugins(&host, &supplied.to_string(), Trusted::default());
    assert!(!all.is_revoked(id, sha));
    all.withdraw(&supplied, 1);
    assert!(!all.is_revoked(id, sha));
    host.did(all.to_do);
    assert!(!reopen_plugins(&host, "{}", Trusted::default()).is_revoked(id, sha));
    let mut other = signed.clone().into_map();
    other.set("why", format!("{}!", text(signed.get("why").unwrap())));
    let changed = crate::json!({"v": 1, "at": 2, "revoked": vec![Json::Map(other)], "retired": Json::List(vec![])});
    host.files.insert("revoked.json".into(), changed.to_string().into_bytes());
    assert!(!reopen_plugins(&host, "{}", Trusted::default()).is_revoked(id, sha));
}

#[test]
fn a_reviewed_copy_stays_off_after_its_withdrawal() {
    use super::review::Revocation;
    use crate::crypto::{chain_public, chain_sign, keccak256};
    use crate::files::hex;
    use crate::json;

    let recorded = Json::read(include_str!("../../vectors/packs_installed_v1.json").trim()).unwrap();
    let packages = list(recorded.get("packages").unwrap());
    let steps = list(&list(&list(recorded.get("runs").unwrap())[0])[1]);
    let install = steps.iter().map(|step| list(&list(step)[1])).find(|op| text(&op[0]) == "install" && op[1].int() == Some(1)).unwrap();
    let package = text(&packages[1]).replace("$icon", text(recorded.get("icon").unwrap())).into_bytes();
    let sha = hash(&package);
    let approval = install[2].clone();
    let trusted = Trusted { keys: vec![text(approval.get("key").unwrap()).into()], ..Trusted::default() };
    let mut all = Installed::open(here("0.16.6"), trusted.clone(), Kept::default());
    let wanted = Wanted { package, approval, agreed: Some(sha.clone()), is_on: true, ..Wanted::default() };
    let ready = all.check_wanted(wanted, 1).unwrap();
    let mut host = Host::default();
    host.files.extend(ready.files.iter().cloned());
    all.install(ready).unwrap();
    assert!(all.store[0].is_running);

    let own = [3; 32];
    let address = format!("0x{}", hex(&keccak256(&chain_public(&own).unwrap()[1..])[12..]));
    let words = Revocation::team_words("bills", &sha, 2, "Updated");
    let digest = keccak256(format!("\x19Ethereum Signed Message:\n{}{words}", words.len()).as_bytes());
    let signed = format!("0x{}", hex(&chain_sign(&own, &digest).unwrap()));
    let record = json!({"v": 2, "plugin": "bills", "sha256": sha.clone(), "at": 2, "why": "Updated", "key": address.clone(), "sig": signed});
    let received = json!({"revoked": vec![record.clone()]});
    all.withdraw(&received, 3);
    assert!(all.store[0].is_running);
    all.trusted.team = Some(vec![address]);
    all.withdraw(&received, 4);
    assert!(!all.store[0].is_running);
    host.did(all.to_do);

    let again = Installed::open(here("0.16.6"), trusted.clone(), host.kept(false));
    assert!(!again.store[0].is_running);
    assert_eq!(again.store[0].problem, Some("revoked"));
    assert!(again.trusted.team.is_none());
    let mut other = record.into_map();
    other.set("why", "Replaced");
    let kept = Kept { revoked: Some(json!({"revoked": vec![Json::Map(other)]})), ..host.kept(false) };
    let again = Installed::open(here("0.16.6"), trusted, kept);
    assert!(again.store[0].is_running);
    assert!(!again.is_revoked("bills", &sha));
}
