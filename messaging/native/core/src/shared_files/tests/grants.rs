use super::{at, list, number, text, yes};
use crate::json::Json;
use crate::shared_files::screen::*;
use std::sync::LazyLock;

static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/drop_grants_v1.json")).unwrap());

#[test]
fn order_and_grant_identity_survive_duplicates_and_partial_refreshes() {
    let token = |s: &str| u32::from(s.as_bytes()[0]);
    let old =
        [("p", true), ("a", false), ("a", false), ("q", true), ("b", false)].map(|(id, location)| DropExisting { location, token: Some(token(id)) });
    for row in list(at(&DATA, "merge")) {
        let [pin, keys, mask, want] = list(row) else { panic!() };
        let incoming = list(keys).iter().enumerate().map(|(i, key)| (number(mask) & (1 << i) != 0).then(|| token(text(key)))).collect();
        let got = drop_merge(yes(pin), old.to_vec(), incoming);
        assert_eq!(got.len(), list(want).len());
        for (item, pair) in got.iter().zip(list(want)) {
            let [previous, incoming] = list(pair) else { panic!() };
            assert_eq!(item.previous.map(i64::from), previous.int());
            assert_eq!(item.incoming.map(i64::from), incoming.int());
        }
    }
}

#[test]
fn revoking_one_plugin_does_not_revoke_the_other() {
    let keys = [("a", false), ("b", true), ("a", true), ("b", false)];
    for (mask, row) in list(at(&DATA, "grants")).iter().enumerate() {
        let [peers, pins, remove] = list(row) else { panic!() };
        let out = drop_review(
            keys.into_iter().enumerate().map(|(i, (peer, location))| DropAccess { peer, location, allowed: mask & (1 << i) != 0 }).collect(),
        );
        assert_eq!(out.peers, list(peers).iter().map(text).collect::<Vec<_>>());
        assert_eq!(out.pins, list(pins).iter().map(text).collect::<Vec<_>>());
        assert_eq!(out.remove, list(remove).iter().map(|x| number(x) as u32).collect::<Vec<_>>());
    }
    assert_eq!(i64::from(drop_sweep_millis()), number(at(&DATA, "sweep")));
}

#[test]
fn account_route_requires_hub_and_friends_must_be_verified() {
    for (mask, row) in list(at(&DATA, "route")).iter().enumerate() {
        let bit = |n: usize| mask & n != 0;
        let route = drop_transport(bit(1), bit(2), bit(4), bit(8), bit(16));
        if row.is_null() {
            assert!(route.is_none());
            continue;
        }
        let [kind, hub, ack] = list(row) else { panic!() };
        let route = route.unwrap();
        assert_eq!(route.kind, text(kind));
        assert_eq!((route.hub_only, route.ack), (yes(hub), yes(ack)));
    }
}
