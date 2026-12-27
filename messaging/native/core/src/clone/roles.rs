//! Which roles go into a circle, and what each gives there.
use super::plan::Report;
use super::{list, number, text};
use crate::circles::{CircleRight, EVERYONE, Exception, HUES, MOST_ROLES, Rights, Role, SpaceKind};
use crate::crypto::random;
use crate::files::hex;
use crate::json::{Json, Map};
use crate::text::units;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

const ADMIN: u64 = 1 << 3;
const UNMATCHED: [u32; 14] = [1, 2, 7, 13, 17, 22, 23, 24, 27, 29, 30, 33, 34, 40];

/// The helper gives a decimal string, or a number on an older device. Only the low bits matter.
fn bits(row: &Json, key: &str) -> u64 {
    let Some(value) = row.get(key) else { return 0 };
    if let Some(n) = value.whole() {
        return n as u64;
    }
    let s = units::trim(value.str().unwrap_or_default());
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    let hex = digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X"));
    let base = if hex.is_some() { 16 } else { 10 };
    let mut n = 0_u64;
    for c in hex.unwrap_or(digits).chars() {
        let Some(digit) = c.to_digit(base) else { return 0 };
        n = n.wrapping_mul(base.into()).wrapping_add(digit.into());
    }
    if s.starts_with('-') { n.wrapping_neg() } else { n }
}

pub(super) fn grants(value: &str, role: bool) -> u32 {
    rights(bits(&crate::json!({"p": value}), "p"), role).bits()
}

fn rights(bits: u64, role: bool) -> Rights {
    use CircleRight::*;
    if role && bits & ADMIN != 0 {
        return Rights::ALL;
    }
    let pairs = [(5, Circle), (4, Spaces), (28, Roles), (0, Invite), (11, Write), (20, Voice), (21, Voice), (15, Files)];
    let mut result = Rights::default();
    for (place, right) in pairs {
        if bits & (1_u64 << place) != 0 {
            result = result.and(Rights::of(&[right]));
        }
    }
    result
}

pub(super) const COLORS: [i64; 12] =
    [0x0a6fe0, 0x9a45c9, 0xc8643f, 0x2a9d4b, 0xc27c00, 0x4f5bd5, 0xd9600d, 0x0a86a8, 0xd6336c, 0x1f9e8f, 0xb5279f, 0x4a5a70];

/// Redmean distance in units of 1/512. A tie keeps the first hue in the circle palette.
pub(super) fn hue(color: i64) -> &'static str {
    if color <= 0 {
        return "none";
    }
    let rgb = |c: i64| ((c >> 16) & 255, (c >> 8) & 255, c & 255);
    let (r, g, b) = rgb(color);
    let distance = |&(_, value): &(&str, i64)| {
        let (x, y, z) = rgb(value);
        (1024 + r + x) * (r - x).pow(2) + 2048 * (g - y).pow(2) + (1534 - r - x) * (b - z).pow(2)
    };
    HUES.into_iter().zip(COLORS).min_by_key(distance).unwrap().0
}

pub(super) struct Roles {
    pub all: Vec<Role>,
    pub everyone: Rights,
    by_id: HashMap<String, String>,
}

impl Roles {
    pub fn read(server: &Json, report: &mut Report) -> Self {
        let id = text(server, "id");
        let mut rows = list(server, "roles").iter().filter(|r| r.get_str("id").is_some()).collect::<Vec<_>>();
        let everyone = rows.iter().position(|r| r.get_str("id") == Some(id.as_str()) || r.get("everyone") == Some(&Json::Bool(true)));
        let mut by_id = HashMap::new();
        let everyone = match everyone {
            Some(at) => {
                let row = rows.remove(at);
                by_id.insert(text(row, "id"), EVERYONE.to_owned());
                rights(bits(row, "permissions"), true).and(Rights::of(&[CircleRight::Claude, CircleRight::Codex]))
            }
            None => Rights::ALL,
        };
        let mut all = vec![];
        rows.sort_by_cached_key(|r| Reverse(number(r, "position")));
        for row in rows {
            let raw = text(row, "name");
            if row.get("managed") == Some(&Json::Bool(true)) {
                report.roles_managed.push(raw);
                continue;
            }
            if all.len() >= MOST_ROLES {
                report.roles_over.push(raw);
                continue;
            }
            let name = units::trim(&raw);
            let name = if name.is_empty() { "Role".into() } else { units::trim(&units::start(name, 40)).to_owned() };
            let permissions = bits(row, "permissions");
            if permissions & ADMIN == 0 {
                for place in UNMATCHED {
                    if permissions & (1 << place) != 0 {
                        report.unmatched(place, &name);
                    }
                }
            }
            let role = Role { id: hex(&random::<6>()), name, hue: hue(number(row, "color")).into(), rights: rights(permissions, true) };
            let key = text(row, "id");
            if by_id.get(&key).is_none_or(|had| had != EVERYONE) {
                by_id.insert(key, role.id.clone());
            }
            all.push(role);
        }
        by_id.insert(id, EVERYONE.to_owned());
        Self { all, everyone: everyone.but(Rights::SIGNING), by_id }
    }

    pub fn exceptions(&self, channel: &Json, kind: SpaceKind, report: &mut Report) -> Map {
        let open = Rights::in_space(kind);
        let mut per = BTreeMap::new();
        for row in list(channel, "overwrites") {
            let Some(id) = row.get_str("id") else { continue };
            if row.get_str("type") == Some("member") {
                report.member_overwrites += 1;
                continue;
            }
            let Some(target) = self.by_id.get(id) else { continue };
            let deny = rights(bits(row, "deny"), false).only(open);
            let allow = rights(bits(row, "allow"), false).only(open).but(deny);
            let answer = Exception { allow, deny };
            if answer != Exception::default() {
                per.insert(target.clone(), Json::from(answer.write()));
            }
        }
        Map(per.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    #[test]
    fn a_permission_is_read_from_each_helper_format() {
        for value in [json!({"p": "1099511627776"}), json!({"p": 1_099_511_627_776_i64}), json!({"p": "0x10000000000"})] {
            assert_eq!(bits(&value, "p"), 1 << 40);
        }
        assert_eq!(bits(&json!({"p": "18446744073709551617"}), "p"), 1);
        assert_eq!(bits(&json!({"p": "-1"}), "p"), u64::MAX);
        assert_eq!(bits(&json!({"p": "8?"}), "p"), 0);
        assert_eq!(rights(ADMIN, true), Rights::ALL);
        assert_eq!(rights(ADMIN, false), Rights::default());
        for (place, letter) in [(5, "c"), (4, "s"), (28, "r"), (0, "i"), (11, "w"), (20, "v"), (21, "v"), (15, "f")] {
            assert_eq!(rights(1 << place, true).letters(), letter);
        }
    }

    #[test]
    fn familiar_role_colors() {
        for (color, name) in [(0, "none"), (0x3498db, "blue"), (0xe91e63, "rose"), (0x1f8b4c, "green"), (0x9b59b6, "purple")] {
            assert_eq!(hue(color), name);
        }
    }
}
