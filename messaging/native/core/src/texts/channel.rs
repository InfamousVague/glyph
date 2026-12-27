//! Android SMS channel choices. The caller owns method invocations, futures
//! and weak references. Missing results here are ordinary for older phones.
use super::adapter::{SmsHost, SmsMember, sms_google_group};
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum SmsWriteEffect { Read, Change, Deletion, Kept }
    pub enum SmsFallback { Nothing, Yes, No, NoModel, NoLanguage, TranslationFailed, NoRows, NoFlags, NoBuddies, Zero }
    pub enum SmsPartSource { Held, Visible, Draft, Phone }
    pub enum SmsPartResult { Leave, Retry, Weigh }
}
wire! {
    pub struct SmsMutation {
        pub method: String,
        pub effects: Vec<SmsWriteEffect>,
    }
    pub struct SmsCall {
        pub allowed: bool,
        pub optional: bool,
        pub fallback: Option<String>,
        pub wait_for_prefs: bool,
    }
    pub struct SmsMethod {
        pub allowed: bool,
        pub missing: SmsFallback,
    }
    pub struct SmsDisplay {
        pub address: String,
        pub name: Option<String>,
        pub business: Option<String>,
        pub group: Option<String>,
    }
    pub struct SmsCaption {
        pub title: String,
        pub people: String,
        pub group: bool,
    }
}

fn label<'a>(address: &'a str, name: Option<&'a str>, business: Option<&'a str>) -> &'a str {
    name.filter(|s| !s.is_empty()).or_else(|| business.filter(|s| !s.is_empty())).unwrap_or(address)
}

fn optional(method: &str, host: &SmsHost) -> Option<SmsMethod> {
    use SmsFallback::*;
    let (allowed, missing) = match method {
        "callStarted" | "callEnded" | "dial" => (host.local, Nothing),
        "ringIncoming" | "ringEnded" | "notifyInbox" | "cancelInbox" | "keepNetworks" | "askBattery" => (host.android, Nothing),
        "screen" => (host.screen, Yes),
        "identityForget" => (host.network, No),
        "rcsGroup" => (true, No),
        "addEvent" | "remind" | "addContact" | "openMap" | "addHiddenLists" => (host.local, No),
        "hiddenLists" => (host.local, NoFlags),
        "summaryStatus" | "summaryPrepare" => (host.local, NoModel),
        "summarize" => (host.local, Nothing),
        "smartReplies" => (host.local, NoRows),
        "translate" => (host.texts, if host.texts { TranslationFailed } else { NoLanguage }),
        "translateLanguages" => (host.texts, NoRows),
        "translateModel" => (host.texts, No),
        _ => return None,
    };
    Some(SmsMethod { allowed, missing })
}

fn fallback(missing: SmsFallback) -> Option<&'static str> {
    use SmsFallback::*;
    Some(match missing {
        Nothing => return None,
        Yes => "true",
        No => "false",
        NoModel => r#""unavailable""#,
        NoLanguage => r#"{"state":"unavailable"}"#,
        TranslationFailed => r#"{"state":"failed"}"#,
        NoRows => "[]",
        NoFlags => "{}",
        NoBuddies => r#""[]""#,
        Zero => "0",
    })
}

calls! {
    now {
        /// Only accepted writes synthesize local notifications. Android has
        /// no change stream for archive or deletion. The deletion counter
        /// advances before refreshing the account's kept conversations.
        pub fn sms_mutations() -> Vec<SmsMutation> {
            use SmsWriteEffect::*;
            [
                ("markRead", vec![Read]), ("archive", vec![Change]),
                ("deleteThread", vec![Deletion, Kept]), ("deleteThreads", vec![Deletion, Kept]),
                ("deleteMessage", vec![Deletion, Kept]),
            ].into_iter().map(|(method, effects)| SmsMutation { method: method.into(), effects }).collect()
        }

        /// Required calls must propagate exceptions. Only a successful call
        /// with an absent result uses these defaults for older providers.
        pub fn sms_provider(method: &str, network: bool, store: bool) -> SmsMethod {
            use SmsFallback::*;
            let (allowed,missing)=match method {
                "buddiesKeep"=>(network,Nothing),
                "buddiesKept"=>(network,NoBuddies),
                "update"|"updateCheck"|"updateInstall"|"updateBackground"|"updatePage"|"setAutoUpdate"=>(!store,Nothing),
                "restartApp"|"netSmsAvailable"|"requestDefault"|"openLink"|"openApp"|"saveFile"|"copyPicture"|
                "keyboardHere"|"ghostPeers"|"deskUnrestricted"|"perfOn"=>(true,No),
                "archivedCount"|"mmsRetry"|"voiceLength"|"voiceLevel"=>(true,Zero),
                "netPeers"|"groups"|"netSmsDrain"|"searchContacts"|"pickFiles"|"pickImages"|"sharedFiles"|"deskList"|"deskAddresses"=>(true,NoRows),
                "gmWebState"|"gmWebPair"|"gmWebPairGoogle"|"gmWebUnpair"|"requestSms"|"conversationsPage"|
                "videoPreview"|"devLogRead"|"mmsStatus"|"telegram"|"signins"|"rcs"|"voice"|"handover"|"buddies"|"me"|"prefs"=>(true,NoFlags),
                _=>(true,Nothing),
            };
            SmsMethod{allowed,missing}
        }
        /// Optional methods alone may swallow a refusal, exception or missing plugin.
        /// A linked phone can translate even when this device has no model of its own.
        pub fn sms_optional(method: &str, host: SmsHost) -> SmsMethod {
            optional(method, &host).unwrap_or(SmsMethod { allowed: false, missing: SmsFallback::Nothing })
        }
        /// A missing result and a refused call have distinct meanings. Older
        /// providers can omit a successful answer even on required operations.
        pub fn sms_call(method: &str, host: SmsHost, store: bool) -> SmsCall {
            let choice = optional(method, &host);
            // Media probes are available on all providers. A failed or
            // malformed probe has the same value as a missing answer.
            let optional = choice.is_some() || matches!(method, "voiceLength" | "videoPreview");
            let plan = choice.unwrap_or_else(|| sms_provider(method, host.network, store));
            // Restart after the writes already requested settle, even if one failed.
            // Later writes need not delay it. The host retains the pending futures.
            let wait_for_prefs = method == "restartApp";
            SmsCall { allowed: plan.allowed, optional, fallback: fallback(plan.missing).map(str::to_owned), wait_for_prefs }
        }
        pub fn sms_capability(host: SmsHost, listed: bool) -> bool {
            host.local || listed
        }
        /// None asks the linked provider for its live list. A local provider
        /// (including a phone overlay) never has to supply that list.
        pub fn sms_capability_check(host: SmsHost, capable: bool) -> Option<bool> {
            if capable && !host.local { None } else { Some(sms_capability(host, false)) }
        }
        /// The channel uses -1 for no open conversation. Thread zero is distinct.
        pub fn sms_open_thread(thread: Option<i64>) -> i64 {
            thread.unwrap_or(-1)
        }
        pub fn sms_model_action(delete: bool) -> String {
            if delete { "delete" } else { "fetch" }.into()
        }
        /// Each unrecognized platform value is passed as None. Keep order,
        /// duplicates and even empty strings from the model.
        pub fn sms_suggestions(words: Vec<Option<String>>) -> Vec<String> {
            words.into_iter().flatten().collect()
        }
        pub fn sms_label(address: &str, name: Option<&str>, business: Option<&str>) -> String {
            label(address, name, business).into()
        }
        /// A single visible writer on a group notification is not the name of the group.
        /// An explicit title, even an empty one, always wins.
        pub fn sms_caption(people: Vec<SmsDisplay>, title: Option<String>, grouped: bool) -> SmsCaption {
            let many = people.len() > 1;
            let names = if people.is_empty() {
                "Unknown".into()
            } else {
                people.iter().map(|p| {
                    let name = label(&p.address, p.name.as_deref(), p.business.as_deref());
                    if many { name.split_once(' ').map_or(name, |(first,_)|first) } else { name }
                }).collect::<Vec<_>>().join(", ")
            };
            let one_writer = people.len() == 1 && sms_google_group(
                people.into_iter().map(|p| SmsMember { address: p.address, group: p.group }).collect()
            ).is_some();
            let title = title.unwrap_or_else(|| if one_writer { "Group chat".into() } else { names.clone() });
            SmsCaption { title, people: names, group: grouped || many || one_writer }
        }
        /// Keep the actual words including spaces. Empty and whitespace-only hints are absent.
        pub fn sms_heard(value: Option<String>) -> Option<String> {
            value.filter(|v| !units::trim(v).is_empty())
        }
        pub fn sms_channel_label(name: &str, conversation: bool, title: Option<&str>) -> String {
            if conversation { title.unwrap_or(name) } else { name }.into()
        }
        pub fn sms_may_have_rcs(installed: bool, supported: bool) -> bool {
            installed && supported
        }
        /// A pending read takes priority over a weakly held image. A draft never asks the provider.
        pub fn sms_part_source(held: bool, visible: bool, draft: bool) -> SmsPartSource {
            use SmsPartSource::*;
            if held { Held } else if visible { Visible } else if draft { Draft } else { Phone }
        }
        /// Android can publish a provider row before its file is filled in.
        pub fn sms_part_present(length: Option<i64>) -> bool {
            length.is_some_and(|n| n > 0)
        }
        pub fn sms_part_result(id: i64, current: bool, present: bool) -> SmsPartResult {
            use SmsPartResult::*;
            if !current { Leave } else if !present { Retry } else if id > 0 { Weigh } else { Leave }
        }
        pub fn sms_preview_head(document: bool) -> Option<u32> {
            document.then_some(64)
        }
        pub fn sms_video_missing(picture: bool, duration: i64) -> bool {
            !picture && duration == 0
        }
        pub fn sms_record_seconds(accepted: bool, seconds: Option<i64>) -> Option<i64> {
            accepted.then_some(seconds.unwrap_or(60))
        }
        pub fn sms_copy_needed(path: &str) -> bool {
            path.starts_with("content:")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::adapter::{SmsSource, sms_host};
    use super::*;

    fn host(remote: bool, texts: bool) -> SmsHost {
        sms_host(SmsSource {
            remote,
            standalone: !texts,
            phone_texts: false,
            own: false,
            browser: false,
            calls: false,
            files: false,
            wide: false,
            system: "android".into(),
            native_android: true,
        })
    }

    #[test]
    fn store_updates_and_required_call_defaults() {
        use SmsFallback::*;
        for op in ["update", "updateCheck", "updateInstall", "updateBackground", "updatePage", "setAutoUpdate"] {
            assert!(!sms_provider(op, true, true).allowed);
            assert!(sms_provider(op, false, false).allowed);
        }
        assert_eq!(sms_provider("buddiesKept", false, false), SmsMethod { allowed: false, missing: NoBuddies });
        assert!(sms_provider("buddiesKeep", true, false).allowed);
        for (op, fallback) in
            [("openApp", No), ("saveFile", No), ("voiceLength", Zero), ("deskList", NoRows), ("voice", NoFlags), ("status", Nothing)]
        {
            assert_eq!(sms_provider(op, false, true), SmsMethod { allowed: true, missing: fallback });
        }
    }

    #[test]
    fn sms_fallbacks_distinguish_strings_from_lists_and_required_errors() {
        let call = |op| sms_call(op, host(true, true), false);
        for (op, optional, answer) in [
            ("buddiesKept", false, Some(r#""[]""#)),
            ("voiceLength", true, Some("0")),
            ("voiceLevel", false, Some("0")),
            ("callStarted", true, None),
            ("screen", true, Some("true")),
            ("rcsGroup", true, Some("false")),
            ("summaryStatus", true, Some(r#""unavailable""#)),
            ("translate", true, Some(r#"{"state":"failed"}"#)),
            ("smartReplies", true, Some("[]")),
            ("hiddenLists", true, Some("{}")),
        ] {
            let plan = call(op);
            assert_eq!(plan.optional, optional, "{op}");
            assert_eq!(plan.fallback.as_deref(), answer, "{op}");
        }
        assert!(call("restartApp").wait_for_prefs);
        for method in ["prefs", "setPref", "identityForget", "send", "updateInstall"] {
            assert!(!call(method).wait_for_prefs, "{method}");
        }
        assert!(!call("buddiesKept").allowed);
        assert!(call("translate").allowed);
        let disabled = sms_call("translate", host(true, false), false);
        assert!(!disabled.allowed);
        assert_eq!(disabled.fallback.as_deref(), Some(r#"{"state":"unavailable"}"#));
        assert!(!sms_call("updateCheck", host(false, true), true).allowed);
        assert_eq!(call("unknown"), SmsCall { allowed: true, optional: false, fallback: None, wait_for_prefs: false });
    }

    #[test]
    fn missing_media_and_malformed_language_rows_take_optional_defaults() {
        for remote in [false, true] {
            for (method, json) in [("voiceLength", "0"), ("videoPreview", "{}"), ("translateLanguages", "[]")] {
                assert_eq!(
                    sms_call(method, host(remote, true), false),
                    SmsCall { allowed: true, optional: true, fallback: Some(json.into()), wait_for_prefs: false }
                );
            }
            assert!(!sms_call("voiceLevel", host(remote, true), false).optional);
        }
        for current in [false, true] {
            for empty in [false, true] {
                assert_eq!(sms_part_result(-1, current, !empty) == SmsPartResult::Retry, current && empty);
            }
        }
    }

    #[test]
    fn recorded_optional_calls_and_answers() {
        use SmsFallback::*;
        for remote in [false, true] {
            for texts in [false, true] {
                let invoke = |op| sms_optional(op, host(remote, texts));
                for (op, fallback) in [
                    ("callStarted", Nothing),
                    ("ringIncoming", Nothing),
                    ("screen", Yes),
                    ("openMap", No),
                    ("summaryPrepare", NoModel),
                    ("summarize", Nothing),
                    ("smartReplies", NoRows),
                    ("hiddenLists", NoFlags),
                    ("addHiddenLists", No),
                ] {
                    assert_eq!(invoke(op), SmsMethod { allowed: !remote, missing: fallback });
                }
                for (op, fallback) in
                    [("translate", if texts { TranslationFailed } else { NoLanguage }), ("translateLanguages", NoRows), ("translateModel", No)]
                {
                    assert_eq!(invoke(op), SmsMethod { allowed: texts, missing: fallback });
                }
                assert!(invoke("rcsGroup").allowed);
                assert_eq!(invoke("identityForget").allowed, !remote || !texts);
            }
        }
    }

    #[test]
    fn local_phone_never_consults_a_link_capability_list() {
        for capable in [true, false] {
            assert_eq!(sms_capability_check(host(false, true), capable), Some(true));
        }
        assert_eq!(sms_capability_check(host(true, true), false), Some(false));
        assert_eq!(sms_capability_check(host(true, true), true), None);
    }

    #[test]
    fn contacts_come_first_and_groups_keep_their_own_titles() {
        let p = SmsDisplay { address: "B".into(), name: Some("".into()), business: Some("AC ME".into()), group: None };
        let q = SmsDisplay { address: "A".into(), name: Some(" Lee".into()), business: Some("X".into()), group: None };
        assert_eq!(sms_caption(vec![], None, false).title, "Unknown");
        assert_eq!(sms_caption(vec![p.clone()], None, false).title, "AC ME");
        assert_eq!(sms_caption(vec![p.clone(), q], None, false).title, "AC, ");
        let group = SmsDisplay { group: Some("notice".into()), business: None, ..p };
        assert_eq!(sms_caption(vec![group.clone()], None, false), SmsCaption { title: "Group chat".into(), people: "B".into(), group: true });
        assert_eq!(sms_caption(vec![group], Some("".into()), false).title, "");
        assert_eq!(sms_heard(Some("  word  ".into())).as_deref(), Some("  word  "));
        assert_eq!(sms_heard(Some("\u{feff} ".into())), None);
        assert_eq!(sms_channel_label("channel", false, Some("title")), "channel");
        assert_eq!(sms_channel_label("channel", true, Some("")), "");
    }

    #[test]
    fn media_handles_never_replace_a_newer_request() {
        use SmsPartResult::*;
        use SmsPartSource::*;
        assert_eq!(sms_part_source(true, true, true), Held);
        assert_eq!(sms_part_source(false, true, true), Visible);
        assert_eq!(sms_part_source(false, false, true), Draft);
        assert_eq!(sms_part_source(false, false, false), Phone);
        assert!(!sms_part_present(None) && !sms_part_present(Some(0)) && sms_part_present(Some(1)));
        assert_eq!(sms_part_result(3, true, false), Retry);
        assert_eq!(sms_part_result(3, false, false), Leave);
        assert_eq!(sms_part_result(3, true, true), Weigh);
        assert_eq!(sms_part_result(-3, true, true), Leave);
        assert_eq!(sms_preview_head(true), Some(64));
        assert_eq!(sms_preview_head(false), None);
        assert!(!sms_video_missing(true, 0) && !sms_video_missing(false, 1) && sms_video_missing(false, 0));
        assert_eq!(sms_record_seconds(false, Some(10)), None);
        assert_eq!(sms_record_seconds(true, None), Some(60));
        assert_eq!(sms_record_seconds(true, Some(-1)), Some(-1));
        assert!(sms_copy_needed("content://some/file") && !sms_copy_needed("/file"));
    }

    #[test]
    fn accepted_writes_have_ordered_local_effects() {
        use SmsWriteEffect::*;
        let writes = sms_mutations();
        let effects = |name: &str| writes.iter().find(|row| row.method == name).map(|row| row.effects.as_slice()).unwrap_or_default();
        for name in ["deleteThread", "deleteThreads", "deleteMessage"] {
            assert_eq!(effects(name), [Deletion, Kept]);
        }
        assert_eq!(effects("archive"), [Change]);
        assert_eq!(effects("markRead"), [Read]);
        for name in ["editMessage", "cancelChat", "retryDownload"] {
            assert!(effects(name).is_empty());
        }
    }
}
