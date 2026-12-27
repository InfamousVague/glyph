//! Role and member settings. A selection may outlive its role, a filter or
//! the editor's authority. Look it up again in the current ordered lists.
use super::pages::circle_controls;
use super::{CircleRight, EVERYONE, MOST_ROLES, Rights};
use crate::text::units;
use crate::{calls, names, wire};
use std::collections::HashSet;

names! {
    pub enum AssignmentBlock { Protected, Rank, Owner }
}
wire! {
    pub struct MatrixControlInput {
        pub rights: u32,
        pub mine: u32,
        pub owner: bool,
        pub everyone: bool,
        pub below: bool,
        pub fixed: bool,
        pub index: i64,
        pub top: i64,
        pub count: i64,
    }
    pub struct RoleMatrixInput<'a> {
        pub roles: Vec<MatrixRole>,
        pub columns: Vec<MatrixColumn>,
        pub people: Vec<MatrixPerson>,
        pub selected: Option<&'a str>,
        pub group: &'a str,
        pub query: &'a str,
        pub manage: bool,
        pub owner: bool,
    }
    pub struct MatrixColumn {
        pub right: CircleRight,
        pub text: String,
    }
    pub struct MatrixRole {
        pub id: String,
        pub rights: u32,
        pub below: bool,
    }
    pub struct MatrixPerson {
        pub owner: bool,
        pub admin: bool,
        pub guest: bool,
        pub ranked: bool,
        pub assigned: Vec<String>,
    }
    pub struct RoleMatrix {
        pub columns: Vec<u32>,
        pub selected: Option<u32>,
        pub holders: Vec<u32>,
        pub fixed: Vec<u32>,
        pub check: Vec<u32>,
        pub create: bool,
        pub edit: bool,
    }
    pub struct MatrixControls {
        pub editable: bool,
        pub review: u32,
        pub grants: u32,
        pub up: bool,
        pub down: bool,
        pub duplicate: bool,
    }
    pub struct SpaceRoleChoice {
        pub id: String,
        pub index: Option<u32>,
        pub change: bool,
        pub grants: u32,
    }
    pub struct AssignmentTarget {
        pub owner: bool,
        pub guest: bool,
        pub admin: bool,
        pub edit: bool,
    }
    pub struct HolderChoice {
        pub index: u32,
        pub plan: MemberAssignment,
    }
    pub struct MemberAssignment {
        pub blocked: Option<AssignmentBlock>,
        pub review: bool,
    }
    pub struct SettingsMember {
        pub id: String,
        pub name: String,
        pub owner: bool,
        pub admin: bool,
        pub here: bool,
        pub ranked: bool,
        pub guest: bool,
        pub quick: bool,
        pub roles: Vec<String>,
    }
    pub struct SettingsMatch {
        pub index: u32,
        pub editable: bool,
        pub open: bool,
    }
    pub struct MemberMatches {
        pub filtered: bool,
        pub filter: String,
        pub searching: bool,
        pub rows: Vec<SettingsMatch>,
        pub chosen: Vec<u32>,
        pub banned: Vec<u32>,
        pub selectable: bool,
    }
}
calls! {
    now {
        pub fn circle_space_role(roles: Vec<MatrixRole>, selected: &str, everyone: u32, edit: bool) -> SpaceRoleChoice {
            let index = roles.iter().position(|r| r.id == selected && selected != EVERYONE);
            let role = index.map(|i| &roles[i]);
            let grants = Rights::of_bits(everyone).and(Rights::of_bits(role.map_or(0, |r| r.rights))).bits();
            SpaceRoleChoice {
                id: role.map_or(EVERYONE, |r| r.id.as_str()).into(),
                index: index.map(|i| i as u32),
                change: edit && role.is_none_or(|r| r.below),
                grants,
            }
        }
        pub fn circle_assignment(owner: bool, admin: bool, edit: bool, below: bool, rights: u32) -> MemberAssignment {
            let signing = Rights::of_bits(rights).signs();
            let blocked = if !edit || (!owner && admin) {
                Some(AssignmentBlock::Protected)
            } else if !below {
                Some(AssignmentBlock::Rank)
            } else if signing && !owner {
                Some(AssignmentBlock::Owner)
            } else {
                None
            };
            MemberAssignment { blocked, review: signing || admin }
        }
        /// The same eligibility rules seen from the role's side. Return all
        /// rows at once, in the roster's order, omitting the owner and guests.
        pub fn circle_holder_choices(people: Vec<AssignmentTarget>, owner: bool, below: bool, rights: u32) -> Vec<HolderChoice> {
            people
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.owner && !p.guest)
                .map(|(i, p)| HolderChoice { index: i as u32, plan: circle_assignment(owner, p.admin, p.edit, below, rights) })
                .collect()
        }
        pub fn circle_assignment_next(held: Vec<String>, role: &str, add: bool) -> Vec<String> {
            let mut next = held;
            if add {
                next.push(role.into());
            } else if let Some(i) = next.iter().position(|id| id == role) {
                next.remove(i);
            }
            next
        }
        pub fn circle_signing_changes(previous: u32, next: u32) -> bool {
            Rights::of_bits(previous).signs() != Rights::of_bits(next).signs()
        }
        pub fn circle_matrix(input: RoleMatrixInput) -> RoleMatrix {
            let RoleMatrixInput { roles, columns, people, selected, group, query, manage, owner } = input;
            let query = units::trim(query).to_lowercase();
            let columns = columns
                .iter()
                .enumerate()
                .filter_map(|(i, c)| {
                    let kind = if Rights::SIGNING.has(c.right) {
                        "Admin"
                    } else if matches!(c.right, CircleRight::Claude | CircleRight::Codex) {
                        "Assistants"
                    } else {
                        "Participation"
                    };
                    ((group == "All" || group == kind) && c.text.to_lowercase().contains(&query)).then_some(i as u32)
                })
                .collect();
            let index = roles.iter().position(|r| Some(r.id.as_str()) == selected).or_else(|| (!roles.is_empty()).then_some(0));
            let role = index.map(|i| &roles[i]);
            let mut holders = vec![];
            let mut fixed = vec![];
            let mut check = vec![];
            for (i, p) in people.iter().enumerate() {
                if p.owner || p.admin && !p.ranked {
                    fixed.push(i as u32);
                }
                if !p.guest {
                    check.push(i as u32);
                }
                if role.is_some_and(|r| p.assigned.contains(&r.id)) {
                    holders.push(i as u32);
                }
            }
            let edit = manage && role.is_some_and(|r| r.below && (owner || !Rights::of_bits(r.rights).signs()));
            RoleMatrix { columns, selected: index.map(|i| i as u32), holders, fixed, check, create: manage && roles.len() < MOST_ROLES, edit }
        }
        pub fn circle_matrix_controls(input: MatrixControlInput) -> MatrixControls {
            let MatrixControlInput { rights, mine, owner, everyone, below, fixed, index, top, count } = input;
            let controls = circle_controls(rights, mine, owner, everyone, below);
            let editable = !fixed && controls.reason.is_none();
            MatrixControls {
                editable,
                review: if editable { controls.review } else { 0 },
                grants: if fixed { Rights::ALL.bits() } else { rights },
                up: below && index > 0 && index - 1 > top,
                down: below && index < count.saturating_sub(1),
                duplicate: !everyone && editable && count < MOST_ROLES as i64,
            }
        }
        pub fn circle_member_matches(
            people: Vec<SettingsMember>,
            chosen: Vec<String>,
            banned: Vec<super::pages::CircleAuthor>,
            filter: &str,
            query: &str,
            owner: bool,
            roles: bool,
        ) -> MemberMatches {
            let manage = owner || roles;
            let q = units::trim(query).to_lowercase();
            let filtered = people.len() > 12;
            let filter = if filtered { filter } else { "All" };
            let selection: HashSet<_> = chosen.into_iter().collect();
            let mut chosen = vec![];
            let mut rows = vec![];
            let mut selectable = false;
            for (i, p) in people.iter().enumerate() {
                let editable = manage && p.quick;
                if editable {
                    selectable = true;
                    if selection.contains(&p.id) {
                        chosen.push(i as u32);
                    }
                }
                let fits = match filter {
                    "Online" => p.here,
                    "No roles" => !p.ranked && !p.owner && !p.admin,
                    "Admins" => p.owner || p.admin,
                    _ => true,
                };
                if fits
                    && (q.is_empty()
                        || p.id.to_lowercase().starts_with(&q)
                        || p.name.to_lowercase().contains(&q)
                        || p.roles.iter().any(|r| r.to_lowercase().contains(&q)))
                {
                    rows.push(SettingsMatch { index: i as u32, editable, open: manage && !p.owner && !p.guest });
                }
            }
            let banned = banned
                .iter()
                .enumerate()
                .filter_map(|(i, p)| (q.is_empty() || p.id.to_lowercase().contains(&q) || p.name.to_lowercase().contains(&q)).then_some(i as u32))
                .collect();
            MemberMatches { filtered, filter: filter.into(), searching: !q.is_empty(), rows, chosen, banned, selectable }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn answers() -> Value {
        serde_json::from_str(include_str!("../../vectors/circle_settings_v1.json")).unwrap()
    }
    fn roles() -> Vec<MatrixRole> {
        vec![MatrixRole { id: "x".into(), rights: 48, below: true }, MatrixRole { id: "y".into(), rights: 64, below: true }]
    }

    #[test]
    fn overrides_and_hierarchy_match_the_former_editors() {
        let dart = answers();
        for row in dart["overrides"].as_array().unwrap() {
            let mut roles = roles();
            for role in &mut roles {
                role.below = row[2].as_bool().unwrap();
            }
            let choice = circle_space_role(roles, row[0].as_str().unwrap(), 24, row[1].as_bool().unwrap());
            assert_eq!(row[3], choice.id);
            assert_eq!(row[4], choice.change);
            assert_eq!(row[5], choice.grants);
        }
        for row in dart["moves"].as_array().unwrap() {
            let controls = circle_matrix_controls(MatrixControlInput {
                rights: 8,
                mine: 1023,
                owner: true,
                everyone: false,
                below: row[2].as_bool().unwrap(),
                fixed: false,
                index: row[1].as_i64().unwrap(),
                top: row[0].as_i64().unwrap(),
                count: 3,
            });
            assert_eq!(row[3], controls.up);
            assert_eq!(row[4], controls.down);
        }
        for row in dart["assign"].as_array().unwrap() {
            let b = |index: usize| row[index].as_bool().unwrap();
            let action = circle_assignment(b(0), b(1), b(2), b(3), if b(4) { 1 } else { 8 });
            let label = action.blocked.map(|reason| match reason {
                AssignmentBlock::Protected => "Protected",
                AssignmentBlock::Rank => "At",
                AssignmentBlock::Owner => "Only",
            });
            assert_eq!(row[5].as_str(), label);
            assert_eq!(action.review, b(1) || b(4));
        }
        let targets =
            [(true, false), (false, true), (false, false)].map(|(owner, guest)| AssignmentTarget { owner, guest, admin: false, edit: true });
        let choices = circle_holder_choices(targets.to_vec(), true, true, 8);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].index, 2);
        assert_eq!(choices[0].plan.blocked, None);
        assert!(circle_signing_changes(0, 1));
        assert!(!circle_signing_changes(1, 2));
        assert_eq!(circle_assignment_next(vec!["y".into()], "x", true), ["y", "x"]);
        assert_eq!(circle_assignment_next(vec!["y".into(), "x".into()], "x", false), ["y"]);
    }

    #[test]
    fn filtering_never_adds_a_protected_member_or_loses_a_selection() {
        let dart = answers();
        let person = |id: &str, name: &str| SettingsMember {
            id: id.into(),
            name: name.into(),
            owner: id == "ab",
            admin: id == "bc",
            here: matches!(id, "ab" | "cd"),
            ranked: id == "cd",
            guest: false,
            quick: matches!(id, "cd" | "de"),
            roles: if id == "cd" { vec!["Writers".into()] } else { vec![] },
        };
        let mut people = vec![person("ab", "Amy"), person("bc", "Bill"), person("cd", "Carol"), person("de", "Donald")];
        people.extend(vec![person("nn", "N"); 9]);
        for row in dart["members"].as_array().unwrap() {
            let result = circle_member_matches(
                people.clone(),
                vec!["ab".into(), "cd".into(), "de".into()],
                vec![],
                row[0].as_str().unwrap(),
                row[1].as_str().unwrap(),
                false,
                true,
            );
            let visible: Vec<_> = result.rows.iter().map(|r| &people[r.index as usize].id).collect();
            let chosen: Vec<_> = result.chosen.iter().map(|&i| &people[i as usize].id).collect();
            assert_eq!(row[2], json!(visible));
            assert_eq!(row[3], json!(chosen));
        }
        let small = circle_member_matches(people[..4].to_vec(), vec!["cd".into()], vec![], "Admins", "", false, false);
        assert_eq!(small.filter, "All");
        assert_eq!(small.rows.len(), 4);
        assert!(!small.selectable && small.chosen.is_empty());
    }

    #[test]
    fn matrix_falls_back_to_the_first_role_without_guessing_who_holds_it() {
        let people = vec![
            MatrixPerson { owner: true, admin: true, guest: false, ranked: false, assigned: vec![] },
            MatrixPerson { owner: false, admin: true, guest: false, ranked: true, assigned: vec!["x".into()] },
            MatrixPerson { owner: false, admin: false, guest: true, ranked: false, assigned: vec![] },
        ];
        let columns = vec![
            MatrixColumn { right: CircleRight::Invite, text: "invite".into() },
            MatrixColumn { right: CircleRight::Codex, text: "Ask Codex".into() },
        ];
        let table = circle_matrix(RoleMatrixInput {
            roles: roles(),
            columns,
            people,
            selected: Some("missing"),
            group: "Assistants",
            query: "  CODE ",
            manage: true,
            owner: false,
        });
        assert_eq!(table.selected, Some(0));
        assert_eq!(table.columns, [1]);
        assert_eq!(table.holders, [1]);
        assert_eq!(table.fixed, [0]);
        assert_eq!(table.check, [0, 1]);
        let fixed = circle_matrix_controls(MatrixControlInput {
            rights: 0,
            mine: 1023,
            owner: true,
            everyone: false,
            below: false,
            fixed: true,
            index: -1,
            top: -1,
            count: 0,
        });
        assert_eq!((fixed.grants, fixed.review), (1023, 0));
    }
}
