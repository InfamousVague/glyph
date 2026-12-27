use super::*;
use crate::{
    packs::{
        carry::{PortableListed, PortableMatch},
        portable::Topic,
    },
    running::Kept,
};
use records::*;
use serde_json::{Value, json};

/// The pre-switch device answers, using only fixture names and synthetic
/// unsigned account records. No registry, installer or transport is started.
fn old() -> Value {
    serde_json::from_str(include_str!("../../../vectors/registry_dart_v1.json")).unwrap()
}

#[test]
fn placement_precedes_custom_hints() {
    let mut placement = vec![];
    for i in 0u32..32 {
        let bit = |b: u32| i & (1u32 << b) != 0;
        let f = registry_feature(bit(0), bit(1), bit(2).then(|| bit(3)), bit(4));
        placement.push(json!([
            f.circle_only,
            f.available,
            format!("{:?}", f.add).to_ascii_lowercase(),
            format!("{:?}", f.hint).to_ascii_lowercase()
        ]));
    }
    assert_eq!(json!(placement), old()["placement"]);
    let network: Vec<_> = (0..8).map(|v| registry_network(v & 1 != 0, v & 2 != 0, v & 4 != 0)).collect();
    assert_eq!(json!(network), old()["network"]);
    assert!(registry_homes().iter().all(|p| p.area != PluginArea::Connections));
}

#[test]
fn order_and_duplicate_slot_fills_are_preserved() {
    let rows = registry_index(vec![
        RegistryEntry { circle: true, text: false, incoming: true },
        RegistryEntry { circle: false, text: true, incoming: false },
        RegistryEntry { circle: true, text: true, incoming: true },
    ]);
    assert_eq!(json!(rows.circles), old()["circles"]);
    assert_eq!(json!(rows.text), old()["text"]);
    assert_eq!(json!(rows.incoming), old()["incoming"]);
    let fills = registry_fills("card", vec![vec![Some("card"), None], vec![None, Some("card"), Some("card")], vec![Some("else")]]);
    assert_eq!(json!(fills.into_iter().map(|s| (s.entry, s.slot)).collect::<Vec<_>>()), old()["slots"]);
    assert_eq!(registry_prefix("caps"), "plugin_caps_");
    assert_eq!(registry_error("caps", "first\nprivate"), "caps: first");
}

#[test]
fn actual_sender_and_single_contact_fallback() {
    let mut cases = vec![];
    for list in [vec![], vec![("a", "Ana")], vec![("a", "Ana"), ("b", "")], vec![("a", ""), ("a", "Ana")]] {
        for outgoing in [false, true] {
            for address in ["", "a", "b", "z"] {
                let people =
                    list.iter().map(|(address, name)| PluginPerson { address: (*address).into(), name: Some((*name).into()), group: None }).collect();
                let row = registry_sender(people, address, outgoing);
                cases.push(json!([row.contact, row.senders, row.group]));
            }
        }
    }
    assert_eq!(json!(cases), old()["sender"]);
}

#[test]
fn batch_retains_order_and_matches_sms_caption_groups() {
    let member =
        |name: &str, group: Option<&str>| PluginPerson { address: "sender".into(), name: Some(name.into()), group: group.map(str::to_owned) };
    let headers = registry_headers(vec![
        RegistryThread { people: vec![member("", None), member("Jo", None)], grouped: false, heard: true },
        RegistryThread { people: vec![member("", None)], grouped: false, heard: false },
        RegistryThread { people: vec![], grouped: true, heard: true },
        RegistryThread { people: vec![member("Jo", Some("room"))], grouped: false, heard: false },
    ]);
    assert_eq!(
        headers,
        [
            RegistryHeader { contact: true, group: true, use_heard: true, outgoing: Some(false) },
            RegistryHeader { contact: false, group: false, use_heard: false, outgoing: None },
            RegistryHeader { contact: false, group: true, use_heard: true, outgoing: Some(false) },
            RegistryHeader { contact: true, group: true, use_heard: false, outgoing: None },
        ]
    );
    assert!(registry_headers(vec![]).is_empty());
}

#[test]
fn settings_and_display_match_dart() {
    let levels = [None, Some(""), Some("other"), Some("relaxed"), Some("balanced"), Some("strict")].map(|level| registry_kinds(level, vec![]).level);
    assert_eq!(json!(levels), old()["levels"]);
    assert_eq!(json!(registry_kinds(None, vec![false, true, true, false]).enabled), old()["kinds"]);
    let hidden: Vec<_> = ["debt", "political", "sales", "scams", "reminders", "food", "deliveries", "appointments", "notices"]
        .into_iter()
        .filter(|k| registry_kind(k).hidden)
        .collect();
    assert_eq!(json!(hidden), old()["hidden"]);
    let mut terms = vec![];
    for id in ["kinds", "spam", "a"] {
        for key in ["level", "other"] {
            for n in [0, 1] {
                terms.push(registry_levels(id, Some(key), n));
            }
        }
    }
    assert_eq!(json!(terms), old()["terms"]);
    let choice = registry_option(vec!["a", "b", "a"], None, Some("a"));
    assert_eq!(choice.selected, Some(0));
    assert_eq!(choice.checked, [true, false, true]);
    assert_eq!(registry_option(vec!["a"], Some(""), Some("a")).selected, None);
    assert_eq!(json!([" _ hi", "שלום", "п4", "3a", ""].map(registry_letter)), old()["letters"]);
    assert_eq!(registry_badge(0), None);
    assert_eq!(registry_badge(100).as_deref(), Some("99+"));
    assert!(!registry_buttons(true, true, true, true, false, 1).tap);
}

#[test]
fn unknown_catalog_is_not_a_withdrawal() {
    let mut values = vec![];
    for catalog in [None, Some(vec![]), Some(vec!["a"])] {
        for id in ["a", "x"] {
            let row = registry_listing(id, vec!["b", "a", "a"], catalog.clone());
            values.push(json!([row.index.map(i64::from).unwrap_or(-1), row.withdrawn]));
        }
    }
    assert_eq!(json!(values), old()["listing"]);
    assert_eq!(json!(["done", "later", "never"].map(registry_acknowledge)), old()["on"]);
}

fn data() -> RegistryData {
    RegistryData { connections: vec![], choices: vec![], timers: vec![], packs: vec![], reminders_ready: false, packs_ready: false }
}
#[test]
fn part_readiness_is_specific_to_each_topic() {
    let mut ready = vec![];
    for slot in 0..6 {
        for reminders_ready in [false, true] {
            for packs_ready in [false, true] {
                ready.push(registry_read(slot, RegistryData { reminders_ready, packs_ready, ..data() }).ready);
            }
        }
    }
    assert_eq!(json!(ready), old()["ready"]);
    let row = |name: &str, value: &str| Kept { name: name.into(), value: value.into() };
    let kept =
        registry_read(Topic::Preferences as u32, RegistryData { choices: vec![row("unrelated", "on"), row("plugin_translate_to", "!")], ..data() });
    assert_eq!(kept.lines, "{}");
    assert!(!registry_draft(""));
    assert!(!registry_watch(""));
}

#[test]
fn only_other_devices_reminders_are_marked_and_null_removes() {
    let slot = Topic::Reminders as u32;
    let timers = vec![
        RegistryTimer { name: "space:x".into(), until: 40, mirrored: false },
        RegistryTimer { name: "space:y".into(), until: 55, mirrored: true },
    ];
    let part = registry_read(slot, RegistryData { timers, reminders_ready: true, ..data() });
    assert_eq!(json!([part.lines, part.others]), old()["timers"]);
    let writes = registry_put(slot, r#"{"x":7,"y":null,"z":"8","a":false}"#, vec![]);
    assert!(writes.mirror);
    let times: std::collections::BTreeMap<_, _> = writes.timers.into_iter().map(|t| (t.name, t.until)).collect();
    assert_eq!(json!([writes.clear, times]), old()["reminders"]);
    assert!(!registry_put(slot, "!", vec![]).mirror);
}

#[test]
fn settings_revalidate_values_and_workspace_flags() {
    let slot = Topic::Packs as u32;
    let packs = vec![("p", "a"), ("q", "d"), ("r", "")]
        .into_iter()
        .map(|(name, value)| RegistrySetting { name: name.into(), value: Some(value.into()), allowed: vec!["a".into(), "b".into()] })
        .collect::<Vec<_>>();
    let part = registry_read(slot, RegistryData { packs: packs.clone(), packs_ready: true, ..data() });
    assert_eq!(serde_json::from_str::<Value>(&part.lines).unwrap(), old()["settings"]);
    let writes = registry_put(slot, r#"{"p":"a","q":"d","r":"","s":"a"}"#, packs);
    assert_eq!(writes.choices, [Kept { name: "p".into(), value: "a".into() }]);
    let id = Topic::Connections as u32;
    let row = |name: &str, record: &str| PortableMatch { name: name.into(), record: record.into(), connected: true, index: 0, workspace: None };
    let part = registry_read(
        id,
        RegistryData { connections: vec![row("a", "{}"), row("b", "{}"), row("a", r#"{"enabled":false,"hidden":"no"}"#)], ..data() },
    );
    assert_eq!(part.lines, r#"{"a":{"enabled":false,"hidden":"no"},"b":{}}"#);
    let writes = registry_put(id, &part.lines, vec![]);
    assert_eq!(writes.workspaces, [RegistryWorkspace { name: "a".into(), enabled: Some(false), hidden: None }]);
    assert!(registry_links("account", vec![], vec![PortableListed { id: "old".into(), connected: false }]).changed);
    assert!(!registry_links("account", vec![], vec![]).changed);
}

#[test]
fn scope_permission_is_asked_only_when_granted() {
    let old: Value = serde_json::from_str(include_str!("../../../vectors/registry_guard_dart_v1.json")).unwrap();
    let mut results = vec![];
    for binding in [PluginBinding::Expired, PluginBinding::Device, PluginBinding::Circle] {
        for device in [false, true] {
            for circle in [false, true] {
                results.push(registry_authorization(binding, device, circle));
            }
        }
    }
    assert_eq!(json!(results), old);
}

#[test]
fn custom_kind_words_use_the_same_delimiters_as_notifications() {
    let old: Value = serde_json::from_str(include_str!("../../../vectors/registry_terms_dart_v1.json")).unwrap();
    let rows = ["", "  a,\nb,  b,,  hi\r\n", "\u{feff} a , \t b,\u{2028}"].map(|s| registry_terms(Some(s)));
    assert_eq!(json!(rows), old);
}
