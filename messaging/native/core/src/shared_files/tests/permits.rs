use super::{at, list, yes};
use crate::json::Json;
use crate::shared_files::engine::*;
use std::sync::LazyLock;

static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/drop_permits_v1.json")).unwrap());
const ACCOUNT: &str = "11111111111111111111111111111111";

#[test]
fn approval_and_feature_must_match_before_consulting_the_registry() {
    for (bits, expected) in list(at(&DATA, "plugins")).iter().enumerate() {
        let flag = |mask: usize| bits & mask != 0;
        let pack = DropCandidate { reviewed: flag(4), approved: flag(8), paused: flag(16), drop: !flag(32), pin: flag(32) };
        let hits = if drop_available(flag(1), flag(2)) { drop_candidates(flag(64), vec![pack.clone(), pack]) } else { vec![] };
        assert_eq!(hits, if yes(expected) { vec![0, 1] } else { vec![] });
    }
}

#[test]
fn unlocking_never_restores_a_grant() {
    let original = DropSession { account: Some(ACCOUNT.into()), buddy: Some(ACCOUNT.into()), epoch: 0, locked: false };
    for (bits, expected) in list(at(&DATA, "access")).iter().enumerate() {
        let flag = |mask: usize| bits & mask != 0;
        let session = DropSession {
            account: (!flag(4)).then(|| ACCOUNT.into()),
            buddy: (!flag(8)).then(|| ACCOUNT.into()),
            epoch: i64::from(flag(1)),
            locked: flag(2),
        };
        let [initial, keep] = list(expected) else { panic!() };
        assert_eq!(drop_session(session.clone(), None), yes(initial));
        // Device and address are compared by the live device callback only after this check.
        assert_eq!(drop_session(session, Some(original.clone())) && !flag(16) && !flag(32), yes(keep));
    }
    assert!(!drop_session(DropSession { account: Some("unknown".into()), buddy: Some("unknown".into()), ..original }, None));
}

#[test]
fn a_delivery_needs_a_current_grant_and_own_devices_need_vouching() {
    for row in list(at(&DATA, "routing")) {
        let [own, same, hub, expected] = list(row) else { panic!() };
        assert_eq!(drop_vouch(yes(own), if yes(same) { "one" } else { "two" }, "one", hub.str()), expected.bool());
    }
    for row in list(at(&DATA, "periods")) {
        let [until, arrived, expected] = list(row) else { panic!() };
        assert_eq!(drop_current(until.int(), 5, yes(arrived)), yes(expected));
    }
    for pin in [true, false] {
        assert_eq!(drop_incoming(&drop_kind(pin), true, true, 0, ACCOUNT), Some(pin));
    }
}
