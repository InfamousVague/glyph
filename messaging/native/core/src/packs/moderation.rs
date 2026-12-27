//! The review queue and the checks between seeing a submission and approving its exact package.
use super::{
    compare,
    format::{self, Asked},
};
use crate::{calls, crypto::sha256, files::hex, json::Json, names, wire};
use std::collections::HashMap;

names! {
    pub enum ReviewRecovery { SignIn, Manual }
}
wire! {
    pub struct ReviewSeen {
        pub hash: String,
        pub shots: Vec<String>,
        pub revoke: bool,
    }
    pub struct ReviewRevision {
        pub reset: bool,
        pub shots: Vec<String>,
        pub revoke: bool,
    }
    pub struct ReviewDelivery {
        pub refresh: bool,
        pub clear_note: bool,
        pub retry: Option<ReviewRecovery>,
    }
    pub struct ReviewEntry {
        pub sid: String,
        pub name: String,
        pub plugin: String,
        pub developer: Option<String>,
        pub version: String,
        pub status: String,
        pub current: bool,
    }
    pub struct ReviewList {
        pub waiting: Vec<String>,
        pub reviewing: Vec<String>,
        pub requested: Vec<String>,
        pub recent: Vec<String>,
        pub versions: Vec<ReviewCurrent>,
    }
    pub struct ReviewCurrent {
        pub plugin: String,
        pub version: String,
    }
    pub struct ReviewListing {
        pub plugin: String,
        pub version: String,
        pub sha256: String,
        pub developer: Option<String>,
        pub shots: Vec<String>,
        pub status: String,
    }
    pub struct ReviewAudit {
        pub sha256: String,
        pub canonical: bool,
        pub valid: bool,
        pub mismatch: bool,
        pub open: bool,
        pub previous_sha: Option<String>,
        pub expected_shots: u32,
    }
    pub struct ReviewAccess {
        pub identity: bool,
        pub trusted: bool,
        pub wrong: bool,
        pub failed: bool,
        pub received: u32,
        pub unreadable: bool,
    }
}

fn queue(open: Vec<ReviewEntry>, recent: Vec<ReviewEntry>, query: &str) -> ReviewList {
    let query = query.trim().to_lowercase();
    let matches = |r: &ReviewEntry| {
        query.is_empty()
            || format!("{} {} @{} {}", r.name, r.plugin, r.developer.as_deref().unwrap_or("null"), r.version).to_lowercase().contains(&query)
    };
    let mut by_id = HashMap::new();
    let mut versions = vec![];
    for r in recent.iter().chain(&open) {
        if r.current && r.status == "approved" && by_id.insert(&r.plugin, ()).is_none() {
            versions.push(ReviewCurrent { plugin: r.plugin.clone(), version: r.version.clone() });
        }
    }
    let group = |status: &str| open.iter().filter(|r| r.status == status && matches(r)).map(|r| r.sid.clone()).collect();
    ReviewList {
        waiting: group("submitted"),
        reviewing: group("in_review"),
        requested: group("changes_requested"),
        recent: recent.into_iter().filter(matches).map(|r| r.sid).collect(),
        versions,
    }
}

fn audit(bytes: &[u8], app: &str, row: ReviewListing, previous: Option<&[u8]>, advertised: Option<&str>) -> ReviewAudit {
    let sha256 = hex(&sha256(bytes));
    let read = format::read(bytes, Asked { app, to_send: true });
    let canonical = read.canonical.is_some_and(|(b, _)| b == bytes);
    let pack = read.pack.as_ref();
    let valid = canonical && sha256 == row.sha256 && pack.is_some_and(|p| p.id == row.plugin && p.version == row.version);
    let shots = pack.and_then(|p| p.json.get("shots")).and_then(Json::list).unwrap_or_default();
    let mismatch = pack.is_some_and(|p| p.developer != row.developer || !shots.iter().filter_map(Json::str).eq(row.shots.iter().map(String::as_str)));
    let previous_sha = previous.zip(advertised).and_then(|(bytes, expected)| {
        if bytes.is_empty() || hex(&crate::crypto::sha256(bytes)) != expected {
            return None;
        }
        let was = format::read(bytes, Asked::default()).pack?;
        (was.id == pack?.id).then(|| expected.to_owned())
    });
    ReviewAudit {
        sha256,
        canonical,
        valid,
        mismatch,
        open: matches!(row.status.as_str(), "submitted" | "in_review"),
        previous_sha,
        expected_shots: shots.len() as u32,
    }
}

fn refusal(read: &ReviewAudit, access: &ReviewAccess) -> Option<&'static str> {
    if !access.identity {
        Some("identity")
    } else if !access.trusted {
        Some("trust")
    } else if !read.valid {
        Some("package")
    } else if !read.open {
        Some("closed")
    } else if read.mismatch || access.wrong {
        Some("listing")
    } else if access.failed {
        Some("failed")
    } else if access.received < read.expected_shots {
        Some("loading")
    } else if access.unreadable {
        Some("picture")
    } else {
        None
    }
}

calls! {
    now {
        pub fn review_list(open:Vec<ReviewEntry>,recent:Vec<ReviewEntry>,query:&str)->ReviewList {
            queue(open,recent,query)
        }
        /// Compute hashes locally. A previous version is eligible for revocation only if it belongs to this plugin.
        pub fn review_audit(bytes:&[u8],app:&str,row:ReviewListing,previous:Option<&[u8]>,advertised:Option<&str>) -> ReviewAudit {
            audit(bytes,app,row,previous,advertised)
        }
        /// Retain a decision only for the same package and the same ordered pictures.
        pub fn review_revision(seen:Option<ReviewSeen>,hash:&str,previous:Option<&str>,parsed:Option<Vec<String>>,listed:Vec<String>) -> ReviewRevision {
            let shots = parsed.unwrap_or(listed);
            let reset = seen.as_ref().is_some_and(|old| old.hash != hash || old.shots != shots);
            let revoke = !reset && previous.is_some() && seen.is_some_and(|old| old.revoke);
            ReviewRevision { reset, shots, revoke }
        }
        /// A retry reuses the original signed decision; a refusal is never sent again automatically.
        pub fn review_delivery(decision:&str,delegated:bool,error:Option<&str>) -> ReviewDelivery {
            let retry = if super::author_panel::review_retry(error) { Some(ReviewRecovery::SignIn) }
                else if error == Some("unreachable") { Some(ReviewRecovery::Manual) } else { None };
            ReviewDelivery {
                refresh: error.is_none() && delegated && decision == "approve",
                clear_note: error.is_none() && decision != "start",
                retry,
            }
        }
        /// A missing download blocks approval without claiming a mismatch.
        pub fn review_blocked(read:ReviewAudit,access:ReviewAccess) -> Option<String> {
            refusal(&read,&access).map(String::from)
        }
        pub fn review_pretty(bytes:&[u8]) -> Option<String> {
            compare::pretty(bytes)
        }
        pub fn review_diff(before:Vec<String>, after:Vec<String>, most:u32) -> Option<Vec<String>> {
            compare::diff(&before,&after,most as usize)
        }
        pub fn review_shown(lines:Vec<String>,context:u32) -> Vec<String> {
            compare::shown(lines,context as usize)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recorded_revisions_and_retries() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/market_review_v9.json")).unwrap();
        for r in cases["revision"].as_array().unwrap() {
            let strings = |i: usize| serde_json::from_value::<Vec<String>>(r[i].clone()).unwrap();
            // v0.16.6 starts unchecked. Only an already displayed item can have a selected switch.
            let revoke = r[8].as_bool().unwrap();
            let seen = r[0].as_str().map(|hash| ReviewSeen { hash: hash.into(), shots: strings(1), revoke });
            assert!(seen.is_some() || !revoke);
            let next = review_revision(seen, "package", r[4].as_str(), r[2].as_array().map(|_| strings(2)), strings(3));
            assert_eq!(next.shots, strings(5));
            assert_eq!(next.reset, r[6].as_bool().unwrap());
            assert_eq!(next.revoke, r[7].as_bool().unwrap());
        }
        for r in cases["delivered"].as_array().unwrap() {
            let next = review_delivery(r[0].as_str().unwrap(), r[1].as_bool().unwrap(), r[2].as_str());
            let retry = next.retry.map(|why| match why {
                ReviewRecovery::SignIn => "signIn",
                ReviewRecovery::Manual => "manual",
            });
            assert_eq!(next.refresh, r[3].as_bool().unwrap());
            assert_eq!(next.clear_note, r[4].as_bool().unwrap());
            assert_eq!(retry, r[5].as_str());
        }
    }

    #[test]
    fn queues_keep_server_order_and_current_is_independent_of_search() {
        let row = |id: &str, status: &str| ReviewEntry {
            sid: id.into(),
            name: id.into(),
            plugin: "demo".into(),
            developer: Some("alex".into()),
            version: "1.2.3".into(),
            status: status.into(),
            current: true,
        };
        let q =
            queue(vec![row("Next", "submitted"), row("New", "submitted"), row("Gone", "changes_requested")], vec![row("Past", "approved")], " NE");
        assert_eq!(q.waiting, ["Next", "New"]);
        assert_eq!(q.versions[0].version, "1.2.3");
        assert!(q.recent.is_empty());
    }
    #[test]
    fn failed_download_is_not_a_false_accusation() {
        let mut read =
            ReviewAudit { sha256: String::new(), canonical: true, valid: true, mismatch: false, open: true, previous_sha: None, expected_shots: 1 };
        let mut access = ReviewAccess { identity: true, trusted: true, wrong: false, failed: true, received: 0, unreadable: false };
        assert_eq!(refusal(&read, &access), Some("failed"));
        access.failed = false;
        assert_eq!(refusal(&read, &access), Some("loading"));
        access.received = 1;
        assert_eq!(refusal(&read, &access), None);
        read.mismatch = true;
        assert_eq!(refusal(&read, &access), Some("listing"));
    }
}
