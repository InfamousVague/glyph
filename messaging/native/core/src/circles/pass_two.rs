//! Synthetic, unsigned answers captured from the Dart adapters at adb500989.
use super::choices::*;
use super::forms::*;
use super::offers::*;
use super::record::{Circle, SpaceKind};
use super::rights::{CircleRight, Rights};
use super::turns::{NewCircleRole, NewCircleSpace};
use crate::hosting::{HostWeight, HostingLimits};
use crate::json::Json;
use crate::talk::Channel;

fn cases() -> Json {
    Json::read(include_str!("../../vectors/circle_choices_v2.json")).unwrap()
}

#[test]
fn labels_and_notes_keep_their_old_representation() {
    let cases = cases();
    for item in cases.get("names").unwrap().list().unwrap() {
        let pair = item.list().unwrap();
        assert_eq!(circle_cap_name(pair[0].str()).as_deref(), pair[1].str());
    }
    for item in cases.get("notes").unwrap().list().unwrap() {
        let pair = item.list().unwrap();
        let written = circle_read_note(&pair[0].to_string()).map(circle_write_note).and_then(|s| Json::read(&s)).unwrap_or(Json::Null);
        assert_eq!(written, pair[1]);
    }
    for item in cases.get("inSpace").unwrap().list().unwrap() {
        let pair = item.list().unwrap();
        let kind = SpaceKind::of(pair[0].str().unwrap());
        let rights = circle_rights_menu(kind);
        assert_eq!(Rights::of(&rights), Rights::in_space(kind));
        assert_eq!(Json::from(rights.iter().map(|r| *r as i64).collect::<Vec<_>>()), pair[1]);
    }
}

#[test]
fn only_whole_unambiguous_arguments_offer_a_review() {
    let cases = cases();
    let record = cases.get_str("manifest").unwrap();
    let me = cases.get_str("owner").unwrap();
    let people =
        [("sam1", "Sam"), ("sam2", "Sam"), ("anne", "Anne ~ Smith")].map(|(id, name)| CircleAccessCandidate { id, name, guest: false, quick: false });
    for (input, expected) in cases.get("commands").unwrap().members() {
        let items = circle_completions(record, me, input, people.to_vec());
        let labels: Vec<_> = items
            .into_iter()
            .map(|i| {
                if i.kind == CircleSuggestion::Review {
                    assert_eq!(i.verb, "check");
                    assert_eq!(i.person, Some(0));
                    assert!(i.space.is_some() && i.right.is_some() && i.fill.is_empty());
                    "Check access".to_owned()
                } else {
                    assert!(i.fill.ends_with(&format!("{} ", i.token)));
                    i.token
                }
            })
            .collect();
        assert_eq!(Json::from(labels), *expected, "{input}");
        assert!(circle_completions(record, "sam1", input, people.to_vec()).is_empty());
    }
    let mut people = people;
    people[0].quick = true;
    people[1].guest = true;
    let items = circle_completions(record, me, "/remove @sam", people.to_vec());
    assert_eq!(items[0].token, "@sam~sam1");
    let items = circle_completions(record, me, "/remove @sam~sam1 writer", people.to_vec());
    assert_eq!(items[0].role.as_deref(), Some("writer"));
    assert_eq!(items[0].kind, CircleSuggestion::Review);
}

#[test]
fn reasons_match_the_member_menu() {
    let cases = cases();
    let record = cases.get_str("manifest").unwrap();
    for item in cases.get("permissions").unwrap().list().unwrap() {
        let row = item.list().unwrap();
        let right = CircleRight::ALL[row[2].int().unwrap() as usize];
        let answer = circle_explain(record, "", row[0].str().unwrap(), row[1].str().unwrap(), right, false).unwrap();
        use CircleBasis::*;
        let why = match answer.basis {
            Post => "Requires chat.write".into(),
            Admin => "Admin access · circle permissions".into(),
            Call => "Admins-only call".into(),
            ReadOnly => "Read-only space".into(),
            Direct => "Direct grant".into(),
            Override => format!("Space override · {}", answer.role),
            Everyone => "@everyone".into(),
            Role => answer.role,
            Missing => "No grant".into(),
        };
        assert_eq!(Some(answer.allowed), row[3].bool(), "{item}");
        assert_eq!(Some(why.as_str()), row[4].str(), "{item}");
        assert!(answer.offer.is_none() && answer.toggle.is_none());
    }
}

#[test]
fn the_body_and_the_room_hashes_match_the_old_editor() {
    let cases = cases();
    let held = cases.get("json").unwrap();
    let circle = Circle::read(held).unwrap();
    let m = &circle.record;
    let roles = m.roles.iter().map(|r| NewCircleRole { id: &r.id, name: &r.name, hue: &r.hue, rights: r.rights.bits() }).collect();
    let assignments = m.given.iter().rev().map(|(id, roles)| CircleAssignment { id, roles: roles.clone() }).collect();
    let overrides = m
        .exceptions
        .iter()
        .rev()
        .map(|(seed, per)| CircleAdjustments {
            seed,
            changes: per.iter().rev().map(|(id, e)| CircleAdjustment { id, allow: e.allow.bits(), deny: e.deny.bits() }).collect(),
        })
        .collect();
    let fields = circle_role_words(Some(roles), Some(assignments), Some(m.everyone().bits()), Some(overrides));
    let Json::Map(mut expected) = cases.get("roles").unwrap().clone() else { panic!() };
    expected.remove("mg1");
    assert_eq!(fields, Json::Map(expected).to_string());
    let spaces = m
        .spaces
        .iter()
        .map(|s| {
            let extra = Json::Map(s.rest.clone()).to_string();
            circle_space_text(
                NewCircleSpace { seed: Some(&s.seed), name: &s.name, kind: s.kind, grouping: s.grouping.as_deref(), rest: &extra },
                s.order,
            )
        })
        .collect();
    let rest = cases.get("roles").unwrap().to_string();
    let said = circle_draft(CircleDraft {
        owner: &circle.owner,
        name: &m.name,
        version: 0,
        hue: &m.hue,
        icon: &m.icon,
        picture: None,
        spaces,
        admins: vec![],
        generation: 0,
        grants: None,
        rest: &rest,
        by: None,
        key: None,
        signature: None,
    });
    assert_eq!(said, cases.get_str("manifest").unwrap());
    assert_eq!(circle_as_kept(&circle.seed, &circle.owner, &said, false), Some(held.to_string()));
    let channels = std::iter::once((&circle.seed, None)).chain(m.ordered().into_iter().map(|s| (&s.seed, circle.channel(s).only_admins_of)));
    let channels = channels
        .map(|(seed, admins_only_by)| Channel {
            seed: seed.clone(),
            name: String::new(),
            owner: circle.owner.clone(),
            mine: false,
            group: None,
            circle: Some(circle.seed.clone()),
            blend: false,
            kind: SpaceKind::Voice,
            admins_only_by,
        })
        .collect();
    assert_eq!(Json::from(circle_relay_rooms(&circle.room(), channels)), *cases.get("rooms").unwrap());
}

#[test]
fn a_paused_relay_stays_paused_and_a_failed_first_start_rolls_back() {
    use CircleOperation::*;
    use CircleSwitch::*;
    let cases = cases();
    for item in cases.get("switches").unwrap().list().unwrap() {
        let row = item.list().unwrap();
        let (enabled, on, selected, fail) = (row[0].bool().unwrap(), row[1].bool().unwrap(), row[2].bool().unwrap(), row[3].bool().unwrap());
        let mut host = CircleHost {
            enabled,
            present: true,
            signed_in: true,
            current: true,
            away: false,
            on,
            was_on: on,
            empty: !selected,
            failed: fail,
            circles_only: true,
        };
        let mut log = vec![];
        let mut error = None;
        let mut stage = Begin;
        loop {
            let plan = circle_relay_switch(stage, host.clone());
            if plan.stop {
                log.push("stop");
            }
            match plan.action {
                Prepare => {
                    log.push("prepare");
                    stage = Prepared;
                }
                Start => {
                    log.push("start");
                    host.on = true;
                    stage = Started;
                }
                Load | Choose => {
                    if plan.action == Load {
                        log.push("load");
                    }
                    log.push(if enabled { "choose" } else { "remove" });
                    log.push("sync");
                    host.empty = !enabled;
                    stage = Applied;
                }
                Failed => {
                    error = Some("error");
                    break;
                }
                Finish => break,
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(Json::from(log), row[4], "{item}");
        assert_eq!(error, row[5].str());
        let limits = HostingLimits {
            disk: 101,
            shares: vec![HostWeight { room: "public".into(), weight: 2 }],
            public: true,
            up: 0,
            down: 0,
            month: 0,
            reset_day: 1,
            wifi_only: false,
            drive: String::new(),
            direct_when_down: false,
            storage_pay: false,
        };
        let chosen = if host.empty { vec![] } else { vec!["circle"] };
        assert_eq!(Some(circle_offer_shares(limits, chosen, vec!["circle".into()])[0].disk), row[6].int());
    }
}

#[test]
fn grants_require_the_selected_circle_address_and_host() {
    let grants = [("a", "here", "me"), ("a", "here", "other"), ("a", "there", "me"), ("b", "here", "me"), ("a", "here", "")];
    let rows = grants.map(|(room, address, host)| CircleHostedGrant { room, address, host, relay: "r", said: host });
    let result = circle_host_grants(vec!["a"], rows.to_vec(), "r", "here", "me", true);
    assert_eq!(result.grants, ["me", ""]);
    assert!(result.keeper);
    assert!(!circle_host_grants(vec![], rows.to_vec(), "r", "here", "me", true).keeper);
}

#[test]
fn live_cards_keep_the_last_selection_or_fall_back_to_the_highest_rank() {
    use crate::spaces::live::{LiveCard, LiveGoal, live_goal, live_join, live_quiet, live_select, live_vote};
    let fixture = Json::read(include_str!("../../vectors/circle_live_v2.json")).unwrap();
    let cards = fixture
        .get("rooms")
        .unwrap()
        .list()
        .unwrap()
        .iter()
        .map(|row| {
            let v = row.list().unwrap();
            LiveCard {
                seed: v[0].str().unwrap(),
                latest: v[1].int().unwrap(),
                voices: v[2].int().unwrap() as u32,
                active: v[3].bool().unwrap(),
                mentioned: v[4].bool().unwrap(),
                connected: v[5].bool().unwrap(),
                snoozed: v[6].bool().unwrap(),
                ready: v[7].bool(),
                mine: v[8].bool().unwrap_or(false),
            }
        })
        .collect::<Vec<_>>();
    for row in fixture.get("cases").unwrap().list().unwrap() {
        let v = row.list().unwrap();
        let plan = live_select(cards.clone(), v[0].bool().unwrap(), v[1].str()).unwrap();
        let at = |i: u32| cards[i as usize].seed;
        assert_eq!(Json::from(plan.order.iter().copied().map(at).collect::<Vec<_>>()), v[2]);
        assert_eq!(plan.index as i64, v[3].int().unwrap());
        assert_eq!(Some(at(plan.current)), v[4].str());
        assert_eq!(plan.next.map(at), v[5].str());
    }
    assert_eq!(live_goal(999, 1000, 2, Some(2)), LiveGoal::Ready);
    assert_eq!(live_goal(999, 1000, 3, Some(2)), LiveGoal::Waiting);
    assert_eq!(live_goal(999, 999, 2, Some(2)), LiveGoal::Ended);
    assert!(live_quiet(300_000, Some(0), true, false, false, false));
    assert!(!live_quiet(300_000, Some(1), true, false, false, false));
    assert!(!live_join(true, true, true, true, true, true, true).enter);
    assert_eq!(live_vote(true, false, false, false, true, true), Some(vec![0]));
    assert_eq!(live_vote(true, false, true, false, true, true), None);
    assert_eq!(live_vote(true, false, true, true, false, true), None);
}

#[test]
fn rooms_only_count_people_while_the_device_is_there() {
    for (others, expected) in [0, 1, 2].into_iter().zip([1, 2, 3]) {
        assert_eq!(super::shown::online(false, others), 0);
        assert_eq!(super::shown::online(true, others), expected);
    }
}

#[test]
fn local_notifications_do_not_mask_remote_work_or_delay_it() {
    for (requests, remotes) in [("L", false), ("R", true), ("LL", false), ("RL", true), ("LR", true), ("RR", true), ("LRL", true), ("LLLR", true)] {
        let mut alarm = None;
        for (i, ch) in requests.chars().enumerate() {
            let next = circle_relay_alarm(alarm, ch == 'R');
            assert_eq!(next.delay, (i == 0).then_some(2000));
            alarm = Some(next);
        }
        assert_eq!(alarm.unwrap().remotes, remotes);
        assert!(!circle_relay_alarm(None, false).remotes);
    }
}

#[test]
fn all_waiters_share_one_count_across_each_burst() {
    use CircleSweep::*;
    for (requests, expected) in [(vec![0], 1), (vec![3, 0], 3), (vec![1, 2, 0], 6), (vec![3, 3, 1, 0], 10)] {
        let mut result = circle_relay_sweep(None, None);
        for (i, overlap) in requests.into_iter().enumerate() {
            assert_eq!(result.action, Run);
            for _ in 0..overlap {
                result = circle_relay_sweep(Some(result), None);
                assert_eq!(result.action, Wait);
            }
            result = circle_relay_sweep(Some(result), Some(i as i64 + 1));
        }
        assert_eq!(result.action, Finish);
        assert_eq!(result.total, expected);
    }
}
