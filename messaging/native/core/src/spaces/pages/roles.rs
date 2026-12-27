//! Presentation values for the roster editor. The signed wire representation stays in roster.
use crate::json::Json;
use crate::spaces::roster::{PERMS, Perm, Role, Roster};
use crate::wire;

wire! {
    pub struct SpaceRoleData {
        pub id: String, pub name_json: String, pub rank: i64, pub color: Option<String>,
        pub permissions: Vec<String>, pub extra: Vec<String>, pub rest: String,
    }
    pub struct SpaceAssignment { pub id: String, pub value: String }
    pub struct SpaceRosterData {
        pub owner: String, pub version: i64, pub roles: Vec<SpaceRoleData>,
        pub assigned: Vec<SpaceAssignment>, pub grants: Vec<SpaceAssignment>,
        pub banned: Vec<String>, pub muted: Vec<String>, pub newcomer: String,
        pub by: Option<String>, pub key: Option<String>, pub signature: Option<String>,
    }
}

impl SpaceRoleData {
    pub(super) fn read(raw: &Json) -> Option<Self> {
        let role = Role::read(raw)?;
        // Unknown nulls survive in an editor, but do not appear in what was signed.
        let mut other = raw.map()?.clone();
        other.0.retain(|(k, _)| !matches!(k.as_str(), "id" | "n" | "p" | "r" | "c"));
        Some(Self {
            id: role.id,
            name_json: role.name.to_string(),
            rank: role.rank,
            color: role.color,
            permissions: PERMS.iter().filter(|(p, _)| role.perms.contains(p)).map(|(_, n)| n.to_string()).collect(),
            extra: role.other_perms,
            rest: Json::Map(other).to_string(),
        })
    }

    pub(super) fn into_role(self) -> Role {
        let mut other = Json::read(&self.rest).map(Json::into_map).unwrap_or_default();
        other.0.retain(|(_, value)| !value.is_null());
        Role {
            id: self.id,
            name: Json::read(&self.name_json).unwrap_or_default(),
            rank: self.rank,
            color: self.color,
            perms: self.permissions.iter().filter_map(|n| Perm::named(n)).collect(),
            other_perms: self.extra,
            other,
        }
    }
}

impl SpaceRosterData {
    pub(super) fn read(raw: &Json) -> Option<Self> {
        let r = Roster::read(raw)?;
        // Keep source order on the screen. Only writing a roster sorts its maps and sets.
        let entries = |key| {
            raw.get(key)
                .and_then(Json::map)
                .into_iter()
                .flat_map(|m| &m.0)
                .map(|(id, v)| SpaceAssignment { id: id.clone(), value: crate::spaces::said(v) })
                .collect()
        };
        let names = |key| raw.get(key).and_then(Json::list).into_iter().flatten().map(crate::spaces::said).collect();
        let roles = raw.get("roles").and_then(Json::list).into_iter().flatten().filter_map(SpaceRoleData::read).collect();
        Some(Self {
            owner: r.owner,
            version: r.version,
            roles,
            assigned: entries("a"),
            grants: entries("g"),
            banned: names("b"),
            muted: names("m"),
            newcomer: r.newcomer,
            by: r.by,
            key: r.key,
            signature: r.signature,
        })
    }

    pub(super) fn write(self) -> String {
        let mut r = Roster::default();
        r.owner = self.owner;
        r.version = self.version;
        r.roles = self.roles.into_iter().map(SpaceRoleData::into_role).collect();
        r.assigned = self.assigned.into_iter().map(|e| (e.id, e.value)).collect();
        r.grants = self.grants.into_iter().map(|e| (e.id, e.value)).collect();
        r.banned = self.banned.into_iter().collect();
        r.muted = self.muted.into_iter().collect();
        r.newcomer = self.newcomer;
        r.by = self.by;
        r.key = self.key;
        r.signature = self.signature;
        Json::Map(r.write()).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_order_and_editor_fields() {
        let raw = Json::read(r##"{"o":"","v":2,"roles":[{"id":"mod","n":"Mod","p":["chat","future"],"r":20,"x":null,"c":"#FF7700","y":false}],"a":{"z":"m","a":"m"},"b":["z","a"]}"##).unwrap();
        let book = SpaceRosterData::read(&raw).unwrap();
        assert_eq!(book.assigned[0].id, "z");
        assert_eq!(book.roles[0].rest, r#"{"x":null,"y":false}"#);
        assert_eq!(book.roles[0].extra, ["future"]);
        assert_eq!(book.write(), Json::Map(Roster::read(&raw).unwrap().write()).to_string());
    }
}
