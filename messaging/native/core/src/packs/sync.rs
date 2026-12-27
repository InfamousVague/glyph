//! How local plugins participate in the account switch list. Installing a
//! portable module or a visual effect always requires a local person.
use super::names::{pack_of, version};
use crate::running::Core;
use crate::sign_ins::{
    switches::{Switches, will_do},
    turns::{PluginHere, PluginSaid},
};
use crate::{calls, wire};

wire! {
    pub struct LocalPlugin {
        pub id: String,
        pub on: bool,
        pub network: bool,
        pub soon: bool,
        pub listed: bool,
        pub status: Option<String>,
        pub helper: bool,
        pub version: Option<String>,
        pub reviewed: bool,
        pub portable: bool,
        pub effects: bool,
        pub chosen: bool,
    }
    pub struct PluginRetry {
        pub failures: u32,
        pub after: i64,
    }
    pub struct SyncedListing {
        pub version: String,
        pub portable: bool,
        pub effects: bool,
        pub newer: bool,
    }
    pub struct PluginFetchInput {
        pub allowed: bool,
        pub installed: bool,
        pub listing: Option<SyncedListing>,
        pub withdrawn: bool,
        pub synced: Option<String>,
        pub hash: Option<String>,
        pub now: i64,
    }
    pub struct PluginFetchPlan {
        pub action: String,
        pub retry: Option<PluginRetry>,
        pub invalid: Option<String>,
    }
}

impl LocalPlugin {
    fn here(self) -> Option<PluginHere> {
        let mut entry = PluginHere { id: self.id, on: self.on, signed_in: false, version: None, chosen: self.chosen };
        if self.network {
            if self.soon || !self.listed {
                return None;
            }
            entry.signed_in = matches!(self.status.as_deref(), Some("ready" | "signingIn"));
            entry.chosen = self.on;
        } else if self.version.is_some() {
            entry.chosen = self.reviewed;
            entry.on &= self.reviewed;
            entry.version = self.version.filter(|_| self.reviewed);
        }
        Some(entry)
    }
}

fn first_bad(listed: &str, asked: Option<&str>) -> Option<String> {
    let asked = asked?;
    [listed, asked].into_iter().find(|v| version(v).is_none()).map(Into::into)
}

fn fetch(
    allowed: bool,
    installed: bool,
    listing: Option<SyncedListing>,
    withdrawn: bool,
    synced: Option<&str>,
    retry: Option<PluginRetry>,
    now: i64,
) -> PluginFetchPlan {
    let plan = |action: &str| PluginFetchPlan { action: action.into(), retry: retry.clone(), invalid: None };
    if !allowed || installed {
        return plan("never");
    }
    let Some(l) = listing else { return plan(if withdrawn { "never" } else { "refresh" }) };
    if l.portable {
        return plan("never");
    }
    if l.newer {
        return plan("later");
    }
    if let Some(invalid) = first_bad(&l.version, synced) {
        return PluginFetchPlan { invalid: Some(invalid), ..plan("later") };
    }
    if !will_do(&l.version, synced) {
        return plan("later");
    }
    if l.effects {
        return plan("never");
    }
    if retry.as_ref().is_some_and(|r| r.after > now) {
        return plan("later");
    }
    plan("install")
}

calls! {
    now {
        /// None means the host has not bound an account preference store.
        pub fn plugin_sync_enabled(choice: Option<&str>) -> bool {
            choice.is_some_and(|value| value != "off")
        }
        /// Echoes from an in-progress remote action and local development
        /// packages never become a new switch on the account.
        pub fn plugin_sync_write(choice: Option<&str>, applying: bool, reviewed: Option<bool>) -> bool {
            plugin_sync_enabled(choice) && !applying && reviewed != Some(false)
        }
        pub fn plugin_sync_id(id: &str) -> String {
            pack_of(id).unwrap_or(id).into()
        }
        pub fn plugin_sync_seed() -> i64 {
            Switches::SEED_ON
        }
        pub fn plugin_sync_said(line: Option<PluginSaid>, enabled: bool) -> i64 {
            line.filter(|l| enabled && l.on).map_or(0, |l| l.at.max(1))
        }
        pub fn plugin_sync_here(plugins: Vec<LocalPlugin>) -> Vec<PluginHere> {
            plugins.into_iter().filter_map(LocalPlugin::here).collect()
        }
        pub fn plugin_sync_turn(plugin: LocalPlugin, on: bool) -> String {
            if plugin.network {
                if on && !plugin.on && plugin.helper || plugin.soon || !plugin.listed { "" } else { "network" }
            } else if plugin.version.is_some() && (!plugin.reviewed || on && (plugin.portable || plugin.effects)) {
                ""
            } else {
                "turn"
            }
            .into()
        }
        pub fn plugin_sync_listing(listed: &str, synced: Option<&str>) -> PluginFetchPlan {
            PluginFetchPlan { invalid: first_bad(listed, synced), action: if will_do(listed, synced) { "install" } else { "later" }.into(), retry: None }
        }
        pub fn plugin_sync_reply(ok: bool, code: &str, previous: Option<PluginRetry>, now: i64) -> PluginFetchPlan {
            let (action, retry) = if ok {
                ("done", None)
            } else if matches!(code, "revoked" | "not_here" | "developer_changed" | "id_installed") {
                ("never", previous)
            } else {
                let n = previous.map_or(0, |r| r.failures.min(5));
                ("later", Some(PluginRetry { failures: n + 1, after: now.saturating_add(60_000_000 << n) }))
            };
            PluginFetchPlan { action: action.into(), retry, invalid: None }
        }
    }
    turn {
        /// Retry state belongs to the device's registry, keyed by the reviewed
        /// artifact. The host clock supplies microseconds, as in 0.16.6.
        pub fn plugin_sync_offer(core: &mut Core, input: PluginFetchInput) -> PluginFetchPlan {
            let retry = input.hash.as_ref().and_then(|hash| core.packs.retries.get(hash)).cloned();
            fetch(input.allowed, input.installed, input.listing, input.withdrawn, input.synced.as_deref(), retry, input.now)
        }
        /// An installation can fail temporarily, fail permanently or complete.
        /// Permanent refusals schedule no further attempt for this switch.
        pub fn plugin_sync_result(core: &mut Core, hash: &str, ok: bool, code: &str, now: i64) -> String {
            let retries = &mut core.packs.retries;
            let result = plugin_sync_reply(ok, code, retries.remove(hash), now);
            if let Some(retry) = result.retry {
                retries.insert(hash.into(), retry);
            }
            result.action
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn only_personal_switches_are_sent() {
        let data = Json::read(include_str!("../../vectors/plugin_host_v3.json")).unwrap();
        for row in data.get("sync").unwrap().list().unwrap() {
            let [choice, applying, reviewed, enabled, send] = row.list().unwrap() else { panic!() };
            assert_eq!(Some(plugin_sync_enabled(choice.str())), enabled.bool());
            assert_eq!(Some(plugin_sync_write(choice.str(), applying.bool().unwrap(), reviewed.bool())), send.bool());
        }
    }

    #[test]
    fn recorded_device_outcomes() {
        let data = Json::read(include_str!("../../vectors/plugin_sync_v1.json")).unwrap();
        for test in data.get("versions").unwrap().list().unwrap() {
            let [listed, synced, want] = test.list().unwrap() else { panic!() };
            let answer = plugin_sync_listing(listed.str().unwrap(), synced.str());
            assert_eq!(answer.invalid.is_none().then_some(answer.action == "install"), want.bool());
        }
        for (i, c) in data.get_str("fetch").unwrap().chars().enumerate() {
            let bit = |j: usize| i & (1 << j) != 0;
            let listing = bit(1).then(|| SyncedListing { version: "1.0.0".into(), portable: bit(4), effects: bit(5), newer: bit(6) });
            let version = if bit(8) { "2.0.0" } else { "1.0.0" };
            let mut plan = fetch(bit(0), bit(7), listing, bit(2) && !bit(3), Some(version), None, 100);
            if plan.action == "install" {
                plan = plugin_sync_reply(!bit(9), "revoked", None, 200)
            }
            assert_eq!(plan.action.chars().next().unwrap(), c, "combination {i}");
        }
    }
    #[test]
    fn recorded_fetches_use_the_hash_and_the_exact_retry_deadline() {
        let mut device = crate::running::tests::Device::new([]);
        let ask = |device: &mut crate::running::tests::Device, hash: &str, now| {
            device.turn(|core| {
                plugin_sync_offer(
                    core,
                    PluginFetchInput {
                        allowed: true,
                        installed: false,
                        listing: Some(SyncedListing { version: "1.0.0".into(), portable: false, effects: false, newer: false }),
                        withdrawn: false,
                        synced: None,
                        hash: Some(hash.into()),
                        now,
                    },
                )
            })
        };
        assert_eq!(ask(&mut device, "a", 20).action, "install");
        assert_eq!(device.turn(|core| plugin_sync_result(core, "a", false, "offline", 20)), "later");
        let early = ask(&mut device, "a", 21);
        assert_eq!(early.action, "later");
        assert_eq!(early.retry.unwrap(), PluginRetry { failures: 1, after: 60_000_020 });
        assert_eq!(ask(&mut device, "b", 21).action, "install");
        assert_eq!(device.turn(|core| plugin_sync_result(core, "b", true, "", 21)), "done");
        assert_eq!(ask(&mut device, "a", 60_000_020).action, "install");
        assert_eq!(device.turn(|core| plugin_sync_result(core, "a", false, "bad", 60_000_020)), "later");
        let due = ask(&mut device, "a", 180_000_020);
        assert_eq!(due.action, "install");
        assert_eq!(due.retry.unwrap(), PluginRetry { failures: 2, after: 180_000_020 });
        assert_eq!(device.turn(|core| plugin_sync_result(core, "a", false, "revoked", 180_000_020)), "never");
        assert_eq!(device.turn(|core| plugin_sync_result(core, "a", true, "", 180_000_020)), "done");
        assert!(ask(&mut device, "a", 180_000_020).retry.is_none());
    }

    #[test]
    fn retries_by_artifact_end_at_thirty_two_minutes() {
        let mut retry = None;
        for wait in [1, 2, 4, 8, 16, 32, 32] {
            retry = plugin_sync_reply(false, "away", retry, 300).retry;
            assert_eq!(retry.as_ref().unwrap().after, 300 + wait * 60_000_000);
        }
        assert!(plugin_sync_reply(true, "", retry, 100).retry.is_none());
    }
}
