use super::*;
use crate::circles::MOST_ROLES;
use crate::crypto::tests::fix;
use crate::files::unhex;

#[test]
fn plans_match_the_app_examples() {
    let cases = Json::read(include_str!("../../../vectors/clone_plan_v1.json")).unwrap();
    for case in cases.list().unwrap() {
        let want = case.get("output").unwrap();
        for role in list(want.get("extra").unwrap(), "ro") {
            fix(&unhex(role.get_str("id").unwrap()).unwrap());
        }
        for space in list(want, "spaces") {
            fix(&unhex(space.get_str("s").unwrap()).unwrap());
        }
        let picked = case.get("picked").and_then(Json::list).map(|ids| ids.iter().map(|id| id.str().unwrap().to_owned()).collect::<Vec<_>>());
        let plan = Plan::make(case.get("layout").unwrap(), picked.as_deref(), case.get("threads").unwrap().bool().unwrap());
        assert_eq!(plan.words(), *want);
    }
}

#[test]
fn the_highest_roles_fit_first_and_empty_categories_keep_their_order() {
    let roles = (0..MOST_ROLES + 5)
        .map(|i| json!({"id": i.to_string(), "position": i as i64, "name": format!("Role {i}"), "managed": i == 1}))
        .collect::<Vec<_>>();
    let channels =
        (0..MOST_GROUPINGS + 2).map(|i| json!({"id": i.to_string(), "type": "category", "name": format!("Group {i}")})).collect::<Vec<_>>();
    let plan = Plan::make(&json!({"roles": roles, "channels": channels}), None, true);
    let extra = Json::from(plan.extra);
    assert_eq!(list(&extra, "ro").len(), MOST_ROLES);
    assert_eq!(list(&extra, "ro")[0].get_str("n"), Some("Role 34"));
    assert_eq!(plan.report.roles_over, ["Role 4", "Role 3", "Role 2", "Role 0"]);
    assert_eq!(plan.report.roles_managed, ["Role 1"]);
    assert_eq!(plan.groupings.len(), MOST_GROUPINGS + 2);
    assert_eq!(list(&extra, "gp").len(), MOST_GROUPINGS);
    assert_eq!(list(&extra, "gp")[49].str(), Some("Group 49"));
}

#[test]
fn only_the_longest_prefix_of_the_page_is_kept() {
    let heading = |i: usize| format!("{} {i}", "🌵".repeat(35));
    let channels = (0..335)
        .map(|i| {
            json!({
                "id": format!("c{i}"), "type": "text", "name": heading(i), "position": i as i64, "topic": "🌿",
                "overwrites": vec![json!({"id": "g", "allow": "2048"})],
            })
        })
        .collect::<Vec<_>>();
    let mut plan = Plan::make(&json!({"id": "g", "name": "Club", "channels": channels}), None, true);
    let count = plan.spaces.len();
    assert!((1..335).contains(&count));
    assert_eq!(plan.report.spaces_over, (count..335).map(heading).collect::<Vec<_>>());
    assert_eq!(plan.topics.0.len(), count);
    assert_eq!(plan.space_of.0.len(), count);
    assert_eq!(plan.extra.get("po").unwrap().members().len(), count);
    let size = Record::first_page_bytes(&plan.name, plan.extra.clone(), plan.spaces.clone());
    assert!(size <= ROOM);

    let seed = "f".repeat(64);
    let mut exceptions = plan.extra.remove("po").unwrap().into_map();
    exceptions.set(&seed, json!({"@": "w/"}));
    plan.extra.set("po", exceptions);
    plan.spaces.push(Space::new(&seed, &heading(count), SpaceKind::Text, count as i64));
    assert!(Record::first_page_bytes(&plan.name, plan.extra, plan.spaces) > ROOM);
}
