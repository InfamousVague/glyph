//! What a face sees across turns, including the gap where the host is still writing the files.
use super::messages::*;
use super::shop::*;
use super::turns::*;
use crate::json::Json;
use crate::running::{QUESTIONS, tests::Device};

fn list(it: &Json) -> &[Json] {
    it.list().unwrap()
}

fn setup() -> (Device, Vec<u8>, Json) {
    let recorded = Json::read(include_str!("../../vectors/packs_installed_v1.json").trim()).unwrap();
    let texts = |name: &str| list(recorded.get(name).unwrap()).iter().map(|it| it.str().unwrap().to_owned()).collect();
    let run = &list(recorded.get("runs").unwrap())[1];
    let step = list(&list(&list(run)[1])[0]);
    let op = list(&step[1]);
    let source = &list(recorded.get("packages").unwrap())[op[1].int().unwrap() as usize];
    let bytes = source.str().unwrap().replace("$icon", recorded.get_str("icon").unwrap()).into_bytes();
    let mut device = Device::new([]);
    device.now = step[0].int().unwrap();
    device.turn(|core| {
        packs_begin(
            core,
            PackStart {
                app: "0.16.6".into(),
                phone: true,
                store: true,
                drafts: true,
                services: true,
                developer: true,
                team: Some(texts("team")),
                keys: texts("keys"),
                revoked: String::new(),
                unverified: String::new(),
                floor: String::new(),
                paused: String::new(),
                copies: vec![],
                sources: vec![],
            },
        )
    });
    (device, bytes, op[2].clone())
}

fn asked(device: &Device, name: &str) -> usize {
    device.asked.iter().filter(|it| QUESTIONS[it.question as usize].name == name).count()
}

#[test]
fn a_copy_appears_only_after_its_files_are_written() {
    let (mut device, bytes, approval) = setup();
    let want = |device: &mut Device| {
        device.turn(|core| {
            pack_want(
                core,
                PackWanted {
                    package: bytes.clone(),
                    approval: approval.to_string(),
                    listed_at: Some(77),
                    on: true,
                    agreed: approval.get_text("sha256"),
                    replaces: None,
                    floor: String::new(),
                },
                Some(vec![]),
            )
        })
    };
    let visible = |device: &Device| packs_shown(&device.core, true).unwrap().store;
    assert!(visible(&device).is_empty());
    let got = want(&mut device);
    assert_eq!(got.problem, None);
    assert!(got.files.iter().any(|one| one.path.ends_with("package.ghostplugin") && one.bytes == bytes));
    assert!(visible(&device).is_empty());
    assert_eq!(want(&mut device).problem.as_deref(), Some("busy"));
    assert_eq!(device.turn(|core| pack_written(core, false)).as_deref(), Some("io"));
    assert!(visible(&device).is_empty());
    assert_eq!(asked(&device, "pack_switch"), 0);
    let plan = want(&mut device);
    assert_eq!(plan.problem, None);
    let listing = plan.files.iter().find(|one| one.path.ends_with("listing.json")).unwrap();
    let record = Json::read(std::str::from_utf8(&listing.bytes).unwrap()).unwrap();
    assert_eq!(record.get("installedAt").and_then(Json::int), Some(device.now));
    device.now += 5500;
    assert_eq!(device.turn(|core| pack_written(core, true)), None);
    let copy = visible(&device).remove(0);
    assert!(copy.running);
    assert_eq!(Some(copy.since), record.get("installedAt").and_then(Json::int));
    assert_eq!(Json::read(&copy.listing).unwrap().sorted(), record);
    assert_eq!(asked(&device, "pack_switch"), 1);
    device.turn(|core| pack_pause(core, "widegh", true));
    assert!(visible(&device)[0].paused);
    assert!(device.turn(|core| pack_remove(core, "widegh", true)));
    assert!(visible(&device).is_empty());
    assert!(asked(&device, "pack_delete") > 0);
}

#[test]
fn only_the_reviewed_draft_may_run() {
    let (mut device, bytes, approval) = setup();
    let shown = vec!["Permission as shown here".to_owned()];
    let draft = |device: &Device| packs_shown(&device.core, true).unwrap().drafts.remove(0);
    assert_eq!(device.turn(|core| pack_load(core, bytes, r#"{"kind":"paste"}"#, true, Some(shown.clone()))), None);
    assert!(draft(&device).consent);
    assert!(device.turn(|core| pack_agree(core, "widegh", "another")).is_some());
    assert!(draft(&device).consent);
    let sha = approval.get_str("sha256").unwrap();
    assert_eq!(device.turn(|core| pack_agree(core, "widegh", sha)), None);
    assert_eq!(draft(&device).agreed, Some(shown));
    assert!(!draft(&device).consent);
    device.turn(|core| pack_develop(core, false));
    assert!(!draft(&device).running);
}

#[test]
fn a_restored_pause_follows_only_the_copy_it_names() {
    use crate::running::{_know, Kept};
    let (mut device, bytes, approval) = setup();
    let load = |device: &mut Device, paused: &str| {
        let choice = Kept { name: "plugins_paused".into(), value: paused.into() };
        device.turn(|core| _know(core, vec![choice], vec![]));
        assert_eq!(device.turn(|core| pack_load(core, bytes.clone(), "{}", true, None)), None);
        packs_shown(&device.core, true).unwrap().drafts.remove(0)
    };
    let sha = approval.get_str("sha256").unwrap();
    let kept = format!(r#"{{"xwidegh":"{sha}"}}"#);
    assert!(!load(&mut device, "").paused);
    assert_eq!(load(&mut device, &kept).problem.as_deref(), Some("paused"));
    device.turn(|core| pack_pause(core, "widegh", false));
    assert!(!packs_shown(&device.core, true).unwrap().drafts[0].paused);
    assert!(load(&mut device, &kept).paused);
    assert!(!load(&mut device, r#"{"xwidegh":"another"}"#).paused);
}

#[test]
fn programs_are_reused_by_their_digest_and_cost_counts_texts() {
    let (_, bytes, approval) = setup();
    let sha = approval.get_str("sha256").unwrap();
    let run = |key: &str, package: Option<&[u8]>| pack_run(key, package, vec![], vec![], None);
    assert!(run("wrong", Some(&bytes)).is_none());
    assert!(run(sha, Some(&bytes)).is_some());
    assert!(run(sha, None).is_some());
    let lines = pack_lines(sha, None, true).unwrap();
    assert!(!lines.is_empty());
    assert_eq!(pack_lines(sha, Some(&bytes), true), Some(lines));
    let first = pack_cost(None, 0, 30_000, 16, None);
    assert!(!first.again);
    assert_eq!(first.texts, 16);
    let next = pack_cost(Some(first), 50_000, 40_000, 1, None);
    assert!(next.again);
    let last = pack_cost(Some(next), 50_000, 50_000, 1, Some(90_000));
    assert!(!last.strikes.is_empty());
}

#[test]
fn marketplace_starts_late_and_stops() {
    let mut device = Device::new([]);
    device.turn(|core| market_follow(core, true));
    device.wait(super::market::FIRST - 1, |_| {});
    assert_eq!(asked(&device, "market_due"), 0);
    device.wait(1, |_| {});
    assert_eq!(asked(&device, "market_due"), 1);
    device.wait(super::market::EVERY, |_| {});
    assert_eq!(asked(&device, "market_due"), 2);
    device.turn(|core| market_follow(core, false));
    device.wait(super::market::EVERY, |_| {});
    assert_eq!(asked(&device, "market_due"), 2);
}
