//! Information to request from the circle, then the exceptions to its default.
use crate::wire;
use std::collections::BTreeSet;

wire! {
    pub struct SpaceAlias { pub was: String, pub now: String }
    pub struct SpaceCandidates { pub named: Vec<String>, pub granted: Vec<String> }
    pub struct SpaceDecision { pub id: String, pub yes: bool }
    pub struct SpacePostRights {
        pub open: bool, pub but: Vec<String>, pub removed: Vec<String>, pub admins: Vec<String>, pub moderators: Vec<String>,
    }
}

pub(super) fn candidates(
    named: Vec<String>,
    plugins: Vec<String>,
    moved: Vec<SpaceAlias>,
    owner: String,
    admins: Vec<String>,
    removed: Vec<String>,
) -> SpaceCandidates {
    let mut seen = BTreeSet::new();
    let mut named: Vec<_> = named.into_iter().chain(plugins).filter(|id| seen.insert(id.clone())).collect();
    // Expand once, even if a person's former name is itself somebody's current name.
    let aliases: Vec<_> = moved.into_iter().filter(|m| seen.contains(&m.now)).map(|m| m.was).collect();
    named.extend(aliases.into_iter().filter(|id| seen.insert(id.clone())));
    named.retain(|id| !id.is_empty());
    let mut excluded: BTreeSet<_> = removed.into_iter().collect();
    let granted = std::iter::once(owner).chain(admins).filter(|id| !id.is_empty() && excluded.insert(id.clone())).collect();
    SpaceCandidates { named, granted }
}

pub(super) fn rights(open: bool, post: Vec<SpaceDecision>, run: Vec<SpaceDecision>, removed: Vec<String>) -> SpacePostRights {
    let but = post.into_iter().filter(|p| p.yes != open).map(|p| p.id).collect();
    let mut admins = Vec::new();
    let mut moderators = Vec::new();
    for p in run {
        if p.yes {
            admins.push(p.id);
        } else {
            moderators.push(p.id);
        }
    }
    SpacePostRights { open, but, removed, admins, moderators }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aliases_are_one_step_only() {
        let list = candidates(
            vec!["a".into()],
            vec!["a".into(), "b".into()],
            vec![SpaceAlias { was: "c".into(), now: "a".into() }, SpaceAlias { was: "d".into(), now: "c".into() }],
            "x".into(),
            vec!["m".into(), "x".into()],
            vec!["m".into()],
        );
        assert_eq!(list.named, ["a", "b", "c"]);
        assert_eq!(list.granted, ["x"]);
        let result = rights(true, vec![SpaceDecision { id: "a".into(), yes: false }], vec![SpaceDecision { id: "x".into(), yes: true }], vec![]);
        assert_eq!(result.but, ["a"]);
        assert_eq!(result.admins, ["x"]);
    }
}
