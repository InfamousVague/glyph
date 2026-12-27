use super::browse::*;
use super::shelf::*;
use crate::json::Json;

#[test]
fn choices_and_circle_grants_match_the_registry() {
    let recording = Json::read(include_str!("../../vectors/plugin_shelf_v1.json")).unwrap();
    let recorded = recording.list().unwrap();
    let all = plugin_catalog(false);
    let store = plugin_catalog(true);
    assert_eq!(all.len(), recorded.len());
    for (plugin, row) in all.iter().zip(recorded) {
        let [id, area, group, order, scope, available, key, answers] = row.list().unwrap() else { panic!() };
        assert_eq!(id.str().unwrap(), plugin.id);
        assert_eq!(PluginArea::named(area.str().unwrap()), Some(plugin.area));
        assert_eq!(PluginGroup::named(group.str().unwrap()), Some(plugin.group));
        assert_eq!(order.int().unwrap(), i64::from(plugin.order));
        let scopes = match plugin.scope {
            BuiltInScope::Device => "device",
            BuiltInScope::Circle => "circle",
            BuiltInScope::Both => "device,circle",
        };
        assert_eq!(scope.str().unwrap(), scopes);
        assert_eq!(available.bool(), Some(store.contains(plugin)));
        assert_eq!(key.str().unwrap(), plugin_switch_key(&plugin.id, plugin.area));
        let mut got = String::new();
        for value in [None, Some(""), Some("on"), Some("off"), Some("ON"), Some("  on")] {
            for grant in [None, Some(false), Some(true)] {
                got.push(if built_in_on(&plugin.id, value, true, false, grant) { '1' } else { '0' });
            }
        }
        assert_eq!(answers.str().unwrap(), got, "{}", plugin.id);
    }
    assert_eq!(plugin_pages(PluginArea::Calls), ["plugin-autoleveler", "plugin-recordcall", "plugin-scribe"]);
    assert!(!built_in_on("performance", Some("on"), false, false, None));
    assert!(!built_in_on("performance", Some("on"), true, true, None));
    assert!(!built_in_on("codes", None, false, true, None));
    assert_eq!(plugin_tuned(""), "1");
    assert_eq!(plugin_tuned(" 14 "), "15");
}

#[test]
fn installed_tools_use_the_local_switch_and_the_circle_grant() {
    let mut it = PluginSwitch {
        id: "xmusic".into(),
        area: PluginArea::Optional,
        device: true,
        circle: true,
        default_on: false,
        choice: None,
        own_switch: None,
        effects: false,
        approved: false,
        call_tool: true,
        music: true,
    };
    let access = |it: &PluginSwitch| plugin_access(vec![it.clone()], false, false, false, None).remove(0);
    assert!(!access(&it).granted);
    it.choice = Some("on".into());
    assert!(access(&it).granted);
    assert!(access(&it).added);
    assert!(!access(&it).denied);
    assert!(!access(&it).personal);
    it.music = false;
    assert!(access(&it).personal);
    it.effects = true;
    assert!(!access(&it).on);
    it.approved = true;
    assert!(access(&it).on);
    it.own_switch = Some(false);
    assert!(!access(&it).on);
    assert_eq!(access(&it).enable, PluginWrite::Network);
    assert!(plugin_circle_grant(true, Some("one"), "one"));
    assert!(!plugin_circle_grant(true, Some("two"), "one"));
}

#[test]
fn switch_order_and_configurable_slots_replay_the_registry() {
    let data = Json::read(include_str!("../../vectors/plugin_policies_v6.json")).unwrap();
    for (i, row) in data.get("writes").unwrap().list().unwrap().iter().enumerate() {
        let bit = |n: usize| i & (1usize << n) != 0;
        let choice = PluginSwitch {
            id: if bit(1) { "github" } else { "sample" }.into(),
            area: if bit(3) { PluginArea::Developer } else { PluginArea::Optional },
            device: true,
            circle: false,
            default_on: false,
            choice: None,
            own_switch: bit(4).then_some(false),
            effects: false,
            approved: false,
            call_tool: bit(2),
            music: false,
        };
        let access = plugin_access(vec![choice], false, false, false, None).remove(0);
        let expected = row.list().unwrap().iter().map(|step| PluginToggle::named(step.str().unwrap()).unwrap()).collect::<Vec<_>>();
        assert_eq!(plugin_toggle(access, bit(0)), expected);
    }
    for (i, row) in data.get("settings").unwrap().list().unwrap().iter().enumerate() {
        let name = if i & 2 != 0 { "settings.plugin" } else { "other" };
        let widgets = if i & 4 != 0 { vec![name.into()] } else { vec![] };
        assert_eq!(Some(plugin_configurable(vec![false, i & 1 != 0], widgets, "settings.plugin")), row.bool());
    }
}

#[test]
fn registration_keeps_the_built_ins_and_existing_sections() {
    use PluginChange::*;
    let check = |change, id: &str, sections: &[&str]| {
        plugin_refusal(
            change,
            PluginEntry { id: id.into(), sdk: Some(1), server: false, has_scope: true, sections: sections.iter().map(|it| it.to_string()).collect() },
            vec!["xone".into()],
            vec!["otherid".into()],
        )
    };
    assert_eq!(check(Replace, "codes", &[]).as_deref(), Some("built_in"));
    assert_eq!(check(Remove, "netsignal", &[]).as_deref(), Some("built_in"));
    assert_eq!(check(Install, "xtwo", &["other"]).as_deref(), Some("bad_section"));
    assert_eq!(check(Install, "xtwo", &["a", "a"]).as_deref(), Some("section_taken"));
    assert_eq!(check(Replace, "xone", &["otherid"]).as_deref(), Some("section_taken"));
    assert_eq!(check(Replace, "xone", &["first", "second"]), None);
    assert_eq!(check(Install, "xtwo", &["ok"]), None);
    assert_eq!(check(Install, "xone", &[]).as_deref(), Some("id_taken"));
    assert_eq!(check(Install, &"a".repeat(33), &[]).as_deref(), Some("bad_id"));
}

#[test]
fn a_listing_is_an_update_only_for_the_same_developer() {
    let copy = |id: &str, developer: Option<&str>, version: &str| ShelfCopy {
        id: id.into(),
        developer: developer.map(Into::into),
        version: version.into(),
        newer_app: false,
    };
    let installed = vec![copy("a", Some("abc"), "1.0.0"), copy("b", None, "1.0.0"), copy("c", Some("aaa"), "1.0.0")];
    let mut listings =
        vec![copy("c", Some("bbb"), "2.0.0"), copy("b", Some("abc"), "1.0.1"), copy("a", Some("abc"), "1.0.1"), copy("d", None, "1.0.0")];
    let got = plugin_offers(installed.clone(), listings.clone(), vec!["d".into()], true);
    assert_eq!(got.offered, [0, 1]);
    assert_eq!(got.changed, [1, 0]);
    assert_eq!(got.updates, [ShelfUpdate { installed: 0, listing: 2 }]);
    listings[2].newer_app = true;
    let got = plugin_offers(installed, listings, vec![], false);
    assert!(got.offered.is_empty());
    assert!(got.updates.is_empty());
    assert_eq!(plugin_listing_problem(false, false, true, true), Some(ListingProblem::NoTexts));
    assert_eq!(plugin_listing_problem(false, true, true, true), Some(ListingProblem::NewerApp));
}

#[test]
fn cards_have_one_place_on_discover_and_different_rules_on_added() {
    use ShelfSource::*;
    let item = |id: &str, source, circle| ShelfItem {
        id: id.into(),
        source,
        area: PluginArea::Optional,
        group: PluginGroup::Tools,
        circle,
        device: true,
        on: true,
    };
    let all = vec![
        item("voicechanger", BuiltIn, false),
        item("scribe", BuiltIn, true),
        item("xx", Stuck, false),
        item("xx", Listing, false),
        item("xy", Store, true),
        item("other", Dev, false),
    ];
    let show = |shelf: Option<&str>, matches| plugin_shelves(all.clone(), true, false, true, true, shelf.map(Into::into), matches);
    let discover = show(None, None);
    assert_eq!(discover.picks, [0]);
    assert_eq!(discover.for_circles, [1]);
    assert_eq!(discover.submitted, [2, 3, 4]);
    assert_eq!(discover.personal, [5]);
    assert_eq!(discover.added, [0, 1, 4, 5]);
    assert_eq!(discover.mine, [0, 4, 5, 2]);
    assert_eq!(discover.discover, [3]);
    let added = show(Some("added"), None);
    assert_eq!(added.found, [0, 1, 2, 4, 5]);
    assert_eq!(added.on_device, [0, 4, 5]);
    assert_eq!(added.not_running, [2]);
    assert_eq!(added.for_circles, [1]);
    assert_eq!(show(Some("added"), Some(vec![1, 2, 5])).on_device, [5]);
    let filtered = show(None, Some(vec![0, 4]));
    assert!(filtered.picks.is_empty());
    assert_eq!(filtered.personal, [0]);
    assert_eq!(filtered.submitted, [4]);
    let actions = |at: usize| plugin_actions(all[at].clone(), true, false, false, false, false);
    assert_eq!(actions(2).add, ShelfAction::None);
    assert_eq!(actions(3).add, ShelfAction::Install);
    assert_eq!(actions(4).remove, ShelfAction::Remove);
    assert_eq!(actions(5).add, ShelfAction::AgreeDev);
    assert_eq!(plugin_tabs(false, true, false, true, true, true, true), ["discover", "added", "updates"]);
}

#[test]
fn consent_is_for_the_copy_shown_and_highlights_new_lines_only() {
    let lines = || vec!["one".into(), "two".into()];
    assert!(!plugin_consent(lines(), vec![], lines()).ask);
    let changed = plugin_consent(lines(), vec!["three".into()], vec!["two".into()]);
    assert!(changed.ask);
    assert_eq!(changed.reaches, [0]);
    assert_eq!(changed.adds, [0]);
    assert!(!plugin_approval(true, false, None, None));
    assert!(!plugin_approval(true, true, Some("a"), Some("b")));
    assert!(plugin_approval(true, true, Some("a"), Some("a")));
}

#[test]
fn a_manual_move_keeps_the_other_threads_in_place() {
    let kept = "12:codes,40:,77:spam,nonsense,:x";
    let parsed = plugin_filing(kept);
    assert_eq!(parsed.len(), 3);
    assert_eq!(parsed[1], PluginFiling { thread: 40, section: String::new() });
    assert_eq!(plugin_file(kept, 40, Some("bills"), None), "12:codes,40:bills,77:spam");
    assert_eq!(plugin_file(kept, 77, None, Some("spam")), "12:codes,40:,77:");
    assert_eq!(plugin_file(kept, 40, Some("codes"), Some("codes")), "12:codes,77:spam");
    assert_eq!(plugin_switches(7, true, vec![false, true, true], "1"), "7:c:011:1");
    let own = ["z", "a"].map(|name| crate::running::Kept { name: name.into(), value: "on".into() });
    assert_eq!(plugin_text_mark(vec![PluginTextChoices { id: "translate".into(), on: true, own: own.into() }]), "translate:1:a=on&z=on");
}

#[test]
fn shelf_details_replay() {
    use ShelfSource::*;
    let data = Json::read(include_str!("../../vectors/plugin_ui_v1.json")).unwrap();
    let item = |source, circle, on| ShelfItem {
        id: "tool".into(),
        area: PluginArea::Optional,
        group: PluginGroup::Tools,
        source,
        circle,
        device: !circle,
        on,
    };
    for (i, row) in data.get("details").unwrap().list().unwrap().iter().enumerate() {
        let bit = |n: usize| i & (1usize << n) != 0;
        let source = [Listing, Store, Stuck, Dev][i / 128];
        let got = plugin_detail(
            item(source, bit(0), bit(1)),
            ShelfStatus {
                no_texts: bit(2),
                sorts: bit(3).then_some(bit(4)),
                installed: bit(5),
                developer: Some("m"),
                listed_by: Some("n"),
                problem: (bit(5) && bit(6)).then_some("paused"),
                dev_problem: bit(5).then_some("paused"),
            },
        );
        assert_eq!(Json::from(vec![got.added, got.paused, got.no_texts, got.updates, got.reviewed]), *row, "{i}");
    }
    for (i, row) in data.get("owners").unwrap().list().unwrap().iter().enumerate() {
        let developer = [None, Some("m"), Some("n")][i / 2];
        let got = plugin_detail(
            item(Listing, false, false),
            ShelfStatus { no_texts: false, sorts: None, installed: i % 2 != 0, developer, listed_by: Some("n"), problem: None, dev_problem: None },
        );
        assert_eq!(got.taken_from.as_deref(), row.str());
    }
}

#[test]
fn switch_rows_and_inline_settings_follow_the_dart_search_page() {
    let data = Json::read(include_str!("../../vectors/plugin_composer_v3.json")).unwrap();
    let rows = data.get("scope").unwrap().list().unwrap();
    let switches = plugin_settings_switches(
        (0..rows.len())
            .map(|i| PluginSettingsSwitch { area: if i & 1 != 0 { PluginArea::Messages } else { PluginArea::Optional }, circle_only: i & 2 != 0 })
            .collect(),
    );
    for (i, row) in rows.iter().enumerate() {
        let [switch, inline] = row.list().unwrap() else { panic!() };
        assert_eq!(Some(switches.contains(&(i as u32))), switch.bool());
        let page = plugin_page_rule(PluginPage {
            id: "sample",
            area: PluginArea::Optional,
            circle_only: false,
            network_soon: None,
            settings: i & 1 != 0,
            on: i & 4 != 0,
            dev_mode: false,
            calls_here: true,
        });
        assert_eq!(Some(page.show_inline), inline.bool());
    }
}

#[test]
fn plugin_settings_visibility_follows_the_device_and_the_page() {
    let page = PluginPage {
        id: "performance",
        area: PluginArea::Developer,
        circle_only: false,
        network_soon: None,
        settings: true,
        on: true,
        dev_mode: false,
        calls_here: true,
    };
    assert_eq!(plugin_page_rule(page.clone()), PluginPageRule { listed: true, shown: false, show_inline: false });
    assert!(plugin_page_rule(PluginPage { dev_mode: true, ..page }).shown);
    assert!(!plugin_page_rule(PluginPage { id: "calls", area: PluginArea::Calls, calls_here: false, ..page }).shown);
    assert!(!plugin_page_rule(PluginPage { area: PluginArea::Connections, network_soon: Some(true), ..page }).listed);
    assert!(!plugin_page_rule(PluginPage { circle_only: true, ..page }).listed);
}

#[test]
fn registration_preserves_the_first_error_and_the_replace_position() {
    let entry = |id: &str, section: &str| PluginEntry { id: id.into(), sdk: None, has_scope: false, server: false, sections: vec![section.into()] };
    let error = plugin_registry_error(vec![entry("a", "one"), entry("b", "one"), entry("a", "two")]).unwrap();
    assert_eq!((error.id.as_str(), error.problem.as_str()), ("b", "section_taken"));
    let current =
        || vec![PluginRegistered { id: "a".into(), sections: vec!["one".into()] }, PluginRegistered { id: "b".into(), sections: vec!["two".into()] }];
    let replacement = plugin_registration(PluginChange::Replace, entry("b", "two"), current());
    assert_eq!(replacement.index, Some(1));
    assert!(replacement.problem.is_none());
    assert!(plugin_registration(PluginChange::Replace, entry("b", "one"), current()).problem.is_some());
    assert_eq!(plugin_pref_write(Some("on"), "on", true), PluginPrefWrite::Skip);
    assert_eq!(plugin_pref_write(None, "on", true), PluginPrefWrite::Retune);
    assert_eq!(plugin_pref_write(None, "off", false), PluginPrefWrite::Store);
}

#[test]
fn the_same_scopes_and_preference_defaults_as_the_device() {
    let data = Json::read(include_str!("../../vectors/plugin_registry_v3.json")).unwrap();
    for (i, expected) in data.get("scope").unwrap().list().unwrap().iter().enumerate() {
        let bit = |n: usize| i & (1usize << n) != 0;
        assert_eq!(Some(in_scope(bit(0), bit(1), bit(2), bit(3).then_some(bit(4)))), expected.bool());
    }
    for (i, expected) in data.get("prefs").unwrap().list().unwrap().iter().enumerate() {
        let value = [None, Some(""), Some("off"), Some("on"), Some("ON")][i / 2];
        assert_eq!(Some(crate::settings::settings_flag("plugin_x_flag", value, Some(i % 2 != 0), false, false)), expected.bool());
    }
}

#[test]
fn reviewed_actions_and_screenshot_refresh_follow_the_device() {
    let data = Json::read(include_str!("../../vectors/plugin_details_v3.json")).unwrap();
    use ShelfSource::*;
    for (i, row) in data.get("views").unwrap().list().unwrap().iter().enumerate() {
        let source = [BuiltIn, Dev, Listing, Store, Stuck][i / 16];
        let bit = |n: usize| i & (1usize << n) != 0;
        let plan = plugin_page_controls(source, bit(0), bit(1), bit(2), bit(3), vec!["heading", "toggle"]);
        assert_eq!(Json::from(vec![plan.tools, plan.preview, plan.reviewed, plan.switchable, plan.settings, plan.describe]), *row);
        if source == Listing {
            assert_eq!(plan.labels, [1]);
        } else {
            assert!(plan.labels.is_empty());
        }
    }
    for row in data.get("images").unwrap().list().unwrap() {
        let [wanted, forget, request, shown, pending] = row.list().unwrap() else { panic!() };
        let shot = |key: &str, done, available| ShelfShot { key: key.into(), done, available };
        let held = vec![shot("a", true, true), shot("b", false, false), shot("c", true, false)];
        let plan = plugin_shots(wanted.list().unwrap().iter().map(|s| s.str().unwrap().into()).collect(), held);
        assert_eq!(Json::from(plan.forget), *forget);
        assert_eq!(Json::from(plan.request), *request);
        assert_eq!(Json::from(plan.shown), *shown);
        assert_eq!(Some(i64::from(plan.pending)), pending.int());
    }
    for row in data.get("states").unwrap().list().unwrap() {
        let [state, ask] = row.list().unwrap() else { panic!() };
        assert_eq!(Some(plugin_disconnect(state.str(), false)), ask.bool());
        assert!(!plugin_disconnect(state.str(), true));
    }
}
