//! Records built from the circle and role editors. A received record always keeps its original body.
use super::record::{Circle, Space};
use super::rights::{Exception, MOST_ROLES, Rights, Role};
use super::turns::{NewCircleRole, NewCircleSpace, read};
use crate::json::{Json, Map};
use crate::text::units;
use crate::{calls, json, wire};

wire! {
    pub struct CircleAssignment<'a> {
        pub id: &'a str,
        pub roles: Vec<String>,
    }
    pub struct CircleAdjustment<'a> {
        pub id: &'a str,
        pub allow: u32,
        pub deny: u32,
    }
    pub struct CircleAdjustments<'a> {
        pub seed: &'a str,
        pub changes: Vec<CircleAdjustment<'a>>,
    }
    pub struct CircleAdminEntry<'a> {
        pub id: &'a str,
        pub grant: &'a str,
    }
    pub struct CircleDraft<'a> {
        pub owner: &'a str,
        pub name: &'a str,
        pub version: i64,
        pub hue: &'a str,
        pub icon: &'a str,
        pub picture: Option<&'a str>,
        pub spaces: Vec<String>,
        pub admins: Vec<CircleAdminEntry<'a>>,
        pub generation: i64,
        pub grants: Option<&'a str>,
        pub rest: &'a str,
        pub by: Option<&'a str>,
        pub key: Option<&'a str>,
        pub signature: Option<&'a str>,
    }
}

fn object(text: &str) -> Map {
    if let Some(Json::Map(map)) = Json::read(text) { map } else { Map::default() }
}
fn role(r: NewCircleRole) -> Json {
    Role { id: r.id.into(), name: r.name.into(), hue: r.hue.into(), rights: Rights::of_bits(r.rights) }.write()
}
fn adjustment(allow: u32, deny: u32) -> Exception {
    Exception { allow: Rights::of_bits(allow), deny: Rights::of_bits(deny) }
}
fn sorted(entries: impl Iterator<Item = (String, Json)>) -> Map {
    let mut entries: Vec<_> = entries.collect();
    entries.sort_by(|a, b| units::order(&a.0, &b.0));
    Map(entries)
}

calls! {
    now {
        pub fn circle_as_kept(seed: &str, owner: &str, record: &str, mine: bool) -> Option<String> {
            Some(Circle {seed:seed.into(),owner:owner.into(),record:read(record)?,mine}.write().to_string())
        }
        pub fn circle_space_text(space: NewCircleSpace, order: i64) -> String {
            let mut s=Space::new(space.seed.unwrap_or_default(),space.name,space.kind,order);
            s.grouping=space.grouping.map(str::to_owned);
            s.rest=object(space.rest);
            s.write().to_string()
        }
        pub fn circle_draft(draft: CircleDraft) -> String {
            let mut b=object(draft.rest);
            b.set("o",draft.owner);
            b.set("v",draft.version);
            b.set("n",draft.name);
            b.set("h",draft.hue);
            b.set("i",draft.icon);
            if let Some(p)=draft.picture {b.set("p",p);}
            b.set("sp",draft.spaces.iter().filter_map(|s|Json::read(s)).collect::<Vec<_>>());
            b.set("g",sorted(draft.admins.into_iter().map(|a|(a.id.into(),a.grant.into()))));
            if draft.generation>0 {b.set("gv",draft.generation);}
            if let Some(sig)=draft.grants {b.set("gs",sig);}
            json!({"b":Json::Map(b).to_string(),"by":draft.by,"k":draft.key,"s":draft.signature}).to_string()
        }
        pub fn circle_role_text(input: NewCircleRole) -> String {role(input).to_string()}
        pub fn circle_exception_text(allow: u32, deny: u32) -> String {adjustment(allow,deny).write()}
        pub fn circle_role_words(roles: Option<Vec<NewCircleRole>>, assignments: Option<Vec<CircleAssignment>>, everyone: Option<u32>, overrides: Option<Vec<CircleAdjustments>>) -> String {
            let mut fields=Map::default();
            if let Some(roles)=roles {
                fields.set("ro",roles.into_iter().take(MOST_ROLES).map(role).collect::<Vec<_>>());
            }
            if let Some(assignments)=assignments {
                fields.set("ra",sorted(assignments.into_iter().filter(|a|!a.roles.is_empty()).map(|a|(a.id.into(),a.roles.into()))));
            }
            if let Some(everyone)=everyone {fields.set("re",Rights::of_bits(everyone).list());}
            if let Some(all)=overrides.filter(|all|!all.is_empty()) {
                fields.set("po",sorted(all.into_iter().map(|a|{
                    let entries=a.changes.into_iter().filter(|e| e.allow!=0 || e.deny!=0);
                    (a.seed.into(),sorted(entries.map(|e|(e.id.into(),adjustment(e.allow,e.deny).write().into()))).into())
                })));
            }
            Json::Map(fields).to_string()
        }
    }
}
