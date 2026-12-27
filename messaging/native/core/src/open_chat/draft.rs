//! One press on Send. A page holds the draft while the transport works. Each step is tied to the same destination,
//! and only an untouched composer takes a draft back.
use super::going::{self, Asks, Chat, GiveBack, Going, NoWay, Sender, What};
use super::rows::ChatKind;
use super::screen::{ChatFact, ChatFacts, view};
use super::words::{BubbleEffect, answer_text, sent_with};
use crate::text::format::Named;
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum ClearDraft { Now, OnAcceptance, Never }
    pub enum DraftPrompt { Topic, Group }
    pub enum DraftChange { Words, Files, Edit, Destination, Reply, Account, Mentions, Options, Upload }
    pub enum DraftResume { Proceed, Abandon, Retargeted, Expired }
    /// The linked send operation for an admitted draft. Workspace text carries
    /// mention entities. Account uploads report each accepted file separately.
    pub enum LinkedDispatch {
        Direct,
        Reply,
        ThreadReply,
        Compose,
        Files,
        ThreadFiles,
        AccountFiles,
    }
}

wire! {
    /// Everything that identifies the place where the draft was begun. An epoch changes on signing out and back in.
    pub struct DraftPlace {
        pub network: String,
        pub account: String,
        pub epoch: i64,
        pub chat: String,
        pub target: Option<String>,
        pub destination: Option<String>,
    }
    /// An editable suggestion passed from a recap to a conversation.
    pub struct ComposerOffer {
        pub key: String,
        pub words: String,
    }
    pub struct ComposerTransfer {
        pub waiting: Vec<ComposerOffer>,
        pub selected: Option<String>,
    }
    /// A local picker result. Only private copies can be discarded by a composer.
    pub struct DraftFile<'a> {
        pub path: &'a str,
        pub owned: bool,
    }
    pub struct DraftPlan {
        pub going: Going,
        pub dispatch: Option<LinkedDispatch>,
        pub clear: ClearDraft,
        pub pending: bool,
        pub track_files: bool,
        pub body: String,
        /// Names that need confirmation before sending.
        pub groups: Vec<String>,
    }
    /// The batch and composer at the end of the attempt.
    pub struct DraftOutcome {
        pub clear: ClearDraft,
        pub why: Option<NoWay>,
        pub files: u32,
        pub accepted: u32,
        pub same_place: bool,
        pub untouched: bool,
        pub linked: bool,
    }
    pub struct DraftReturn {
        pub back: GiveBack,
        /// Drop these many files from the front of the original batch.
        pub drop_files: u32,
        pub clear: bool,
    }
}

calls! {
    now {
        /// Check again before each file, and after a wait for confirmation.
        pub fn draft_same(bound: DraftPlace, current: DraftPlace) -> bool {
            bound == current
        }
        /// Which way the words and files go, and when the box is ready for the next message.
        pub fn draft_send(
            chat: ChatFacts,
            from: Sender,
            text: &str,
            quote: Option<&str>,
            effect: Option<BubbleEffect>,
            named: Vec<Named>,
        ) -> DraftPlan {
            prepare(chat, from, text, quote, effect, named)
        }
        /// Resume a topic freshness check or a group notification prompt. Topic
        /// checks precede mention selection, while group approval covers the
        /// complete outgoing draft, options and identity at confirmation time.
        pub fn draft_resume(prompt: DraftPrompt, approved: bool, changes: Vec<DraftChange>) -> DraftResume {
            use DraftChange::*;
            use DraftResume::*;
            if changes.iter().any(|change| matches!(change, Words | Files | Edit)) {
                return Abandon;
            }
            if prompt == DraftPrompt::Group && (!approved || changes.iter().any(|change| *change != Destination)) {
                return Abandon;
            }
            if changes.contains(&Destination) {
                Retargeted
            } else if approved {
                Proceed
            } else {
                Expired
            }
        }

        /// A failed send gives back just what did not go, and never writes over a new draft.
        pub fn draft_return(outcome: DraftOutcome, written: &str, left: &str) -> DraftReturn {
            let DraftOutcome { clear, why, files, accepted, same_place, untouched, linked } = outcome;
            let delivered = why.is_none() || why == Some(NoWay::CaptionLeft);
            let drop_files = if delivered || !same_place { files } else { accepted.min(files) };
            let clear_after = clear == ClearDraft::OnAcceptance && why.is_none() && same_place && untouched;
            let back = match why {
                Some(_) if clear == ClearDraft::Now && linked => {
                    if same_place && untouched && left.is_empty() {
                        if delivered { GiveBack::Words } else { GiveBack::All }
                    } else if written.is_empty() {
                        GiveBack::Nothing
                    } else {
                        GiveBack::Offer
                    }
                }
                Some(reason) if clear == ClearDraft::Now => going::give_back(written, reason, left, same_place, !untouched),
                Some(_)
                    if clear == ClearDraft::OnAcceptance
                        && !same_place
                        && !units::trim(written).is_empty()
                        && units::trim(left) != units::trim(written) =>
                {
                    GiveBack::Offer
                }
                _ => GiveBack::Nothing,
            };
            DraftReturn { back, drop_files, clear: clear_after }
        }

        /// Keep only the last suggestion for each conversation. Opening a specific
        /// message or thread never consumes it, and an explicit draft wins.
        pub fn composer_handoff(
            waiting: Vec<ComposerOffer>, key: &str, offer: Option<String>, draft: Option<String>, focused: bool,
        ) -> ComposerTransfer {
            let mut waiting = waiting;
            let at = waiting.iter().position(|row| row.key == key);
            let selected = if let Some(words) = offer {
                if let Some(i) = at {
                    waiting[i].words = words;
                } else {
                    waiting.push(ComposerOffer { key: key.into(), words });
                }
                None
            } else if focused || draft.is_some() {
                draft
            } else {
                at.map(|i| waiting.remove(i).words)
            };
            ComposerTransfer { waiting, selected }
        }

        /// Which discarded entries to delete, once each and in selection order.
        /// A retained draft or upload takes precedence over a discarded duplicate.
        /// Indices keep the original device paths on the host.
        pub fn draft_release(discarded: Vec<DraftFile>, kept: Vec<&str>) -> Vec<u32> {
            use std::collections::HashSet;
            let kept: HashSet<_> = kept.into_iter().collect();
            let mut seen = HashSet::new();
            discarded.into_iter().enumerate().filter_map(|(i, file)| {
                (file.owned && !kept.contains(file.path) && seen.insert(file.path)).then_some(i as u32)
            }).collect()
        }

        /// A local draft stays separate from edits. A copy from another device needs an explicit press.
        pub fn draft_can_load(enabled: bool, same: bool, editing: bool, empty: bool, still_there: bool) -> bool {
            enabled && same && !editing && empty && still_there
        }
    }
}

pub(crate) fn with_effect(mut body: String, effect: Option<BubbleEffect>) -> String {
    match effect {
        Some(BubbleEffect::Loud) => body.push_str(" (sent with Loud effect)"),
        Some(BubbleEffect::Slam) => body.push_str(" (sent with Slam effect)"),
        _ => {}
    }
    body
}

fn prepare(chat: ChatFacts, from: Sender, text: &str, quote: Option<&str>, effect: Option<BubbleEffect>, named: Vec<Named>) -> DraftPlan {
    use ChatFact::*;
    let has = |fact| chat.facts.contains(&fact);
    let view = view(&chat);
    let files = chat.files > 0;
    let words = units::trim(text);
    let linked = matches!(view.kind, ChatKind::Network | ChatKind::Thread);
    let space = view.kind == ChatKind::Space;
    let google = has(Google);
    let mut groups = Vec::new();
    let body = if linked {
        let units: Vec<_> = if named.is_empty() { Vec::new() } else { text.encode_utf16().collect() };
        for name in named.iter().filter(|it| it.id.starts_with("role:")) {
            let Some(part) = units.get(name.start as usize..).and_then(|s| s.get(..name.length as usize)) else { continue };
            let group = String::from_utf16_lossy(part);
            if !group.is_empty() && !groups.contains(&group) {
                groups.push(group);
            }
        }
        if has(Workspace) && files { words.into() } else { text.into() }
    } else if space || words.is_empty() {
        if space { text.into() } else { String::new() }
    } else {
        let body = quote.map_or_else(|| words.to_owned(), |reply| answer_text(sent_with(reply).text, words));
        with_effect(body, effect)
    };
    let thread = view.kind == ChatKind::Thread || has(InThread);
    let target = has(Replying) || thread;
    let helper = has(AccountHelper) || has(Workspace);
    let track_files = linked && (helper || target);
    let addresses: Vec<_> = chat.to.iter().map(String::as_str).collect();
    let writable = view.closed.is_none();
    let route = if linked {
        let allowed = has(Files) && (!thread || has(ThreadFiles)) && (!has(Replying) || has(Workspace));
        Chat::Network { blocked: has(Blocked), writable, files: allowed }
    } else if space {
        Chat::Space { blocked: has(Blocked), writable, files: has(Files), waiting: view.waiting }
    } else if google {
        Chat::GoogleGroup { known: writable }
    } else if has(Group) {
        Chat::FriendGroup { closed: !writable }
    } else {
        Chat::People { to: &addresses, friend: has(Friend) }
    };
    let refused = |why| Going { step: None, why: Some(why), or_text: false, caption: false, old: false };
    let going = if chat.files > view.most_files {
        refused(NoWay::TooManyFiles)
    } else if !linked && !space && !writable {
        refused(if has(Blocked) { NoWay::Blocked } else { NoWay::Closed })
    } else {
        going::way(Asks::Written, route, What { words: !words.is_empty(), files }, from)
    };
    let clear = if going.why.is_some() {
        ClearDraft::Never
    } else if google || space && files {
        ClearDraft::OnAcceptance
    } else {
        ClearDraft::Now
    };
    let pending = !linked && !space && clear == ClearDraft::Now;
    let dispatch = if linked && going.why.is_none() {
        use LinkedDispatch as Via;
        Some(match (files, helper, thread, target) {
            (true, true, _, _) => Via::AccountFiles,
            (true, _, true, _) => Via::ThreadFiles,
            (true, _, _, _) => Via::Files,
            (false, _, _, _) if has(Workspace) => Via::Compose,
            (false, _, true, _) => Via::ThreadReply,
            (false, _, _, true) => Via::Reply,
            _ => Via::Direct,
        })
    } else {
        None
    };
    DraftPlan { going, dispatch, clear, pending, track_files, body, groups }
}

#[cfg(test)]
mod tests {
    use super::super::going::SendStep;
    use super::*;

    #[test]
    fn a_prompt_only_authorizes_the_draft_it_reviewed() {
        use crate::json::Json;
        use DraftChange::*;
        let book = Json::read(include_str!("../../vectors/chat_review.json")).unwrap();
        for row in book.get("cases").unwrap().list().unwrap() {
            let [group, approved, changes, wanted] = row.list().unwrap() else { panic!() };
            let prompt = if group.bool().unwrap() { DraftPrompt::Group } else { DraftPrompt::Topic };
            let changes = changes
                .list()
                .unwrap()
                .iter()
                .map(|change| match change.str().unwrap() {
                    "files" => Files,
                    "edit" => Edit,
                    "words" => Words,
                    "destination" => Destination,
                    "notify" | "broadcast" => Options,
                    "tags" => Mentions,
                    "reply" => Reply,
                    "account" => Account,
                    "upload" => Upload,
                    what => panic!("{what}"),
                })
                .collect();
            let answer = draft_resume(prompt, approved.bool().unwrap(), changes);
            assert_eq!(format!("{answer:?}"), wanted.str().unwrap(), "{row:?}");
        }
        // A merged conversation may switch the underlying destination during the prompt.
        assert_eq!(draft_resume(DraftPrompt::Group, true, vec![Destination]), DraftResume::Retargeted);
    }

    #[test]
    fn linked_dispatch_matches_the_released_composer() {
        use crate::json::Json;
        use ChatFact::*;
        let book = Json::read(include_str!("../../vectors/chat_linked_dispatch.json")).unwrap();
        for row in book.get("cases").unwrap().list().unwrap() {
            let route = row.get_str("route").unwrap();
            let target = row.get_str("target").unwrap();
            let mut facts = vec![Files, ThreadFiles];
            if route != "direct" {
                facts.push(AccountHelper);
            }
            if route == "workspace" {
                facts.push(Workspace);
            }
            if target == "reply" {
                facts.push(Replying);
            }
            let kind = if target == "thread" { ChatKind::Thread } else { ChatKind::Network };
            let files = u32::from(row.get("files").unwrap().bool().unwrap());
            let plan = draft_send(ChatFacts { kind, facts, files, to: vec![] }, Sender::Own, "  Hello  ", None, None, vec![]);
            assert_eq!(format!("{:?}", plan.dispatch.unwrap()), row.get_str("step").unwrap());
            assert_eq!(Some(plan.track_files), row.get("track").unwrap().bool());
            assert_eq!(plan.body, if route == "workspace" && files != 0 { "Hello" } else { "  Hello  " });
        }

        let chat = ChatFacts { kind: ChatKind::Network, facts: vec![Files, Replying], files: 1, to: vec![] };
        let rejected = draft_send(chat, Sender::Own, "caption", None, None, vec![]);
        assert_eq!((rejected.going.why, rejected.dispatch), (Some(NoWay::NoFiles), None));
    }

    #[test]
    fn recap_suggestions_wait_for_the_right_composer_and_are_taken_once() {
        use crate::json::Json;
        let book = Json::read(include_str!("../../vectors/chat_handoff.json")).unwrap();
        let mut waiting = vec![];
        for row in book.get("transitions").unwrap().list().unwrap() {
            let [key, offer, draft, focused, selected] = row.list().unwrap() else { panic!() };
            let result =
                composer_handoff(waiting, key.str().unwrap(), offer.str().map(String::from), draft.str().map(String::from), focused.bool().unwrap());
            assert_eq!(result.selected.as_deref(), selected.str(), "{row:?}");
            waiting = result.waiting;
        }
        assert!(waiting.is_empty());
    }

    #[test]
    fn only_unused_private_copies_are_released_once() {
        use crate::json::Json;
        let book = Json::read(include_str!("../../vectors/chat_copies.json")).unwrap();
        for row in book.get("cases").unwrap().list().unwrap() {
            let discarded = row.get("discarded").unwrap().list().unwrap();
            let files = discarded
                .iter()
                .map(|it| {
                    let [path, owned] = it.list().unwrap() else { panic!() };
                    DraftFile { path: path.str().unwrap(), owned: owned.bool().unwrap() }
                })
                .collect();
            let kept = row.get("kept").unwrap().list().unwrap().iter().map(|it| it.str().unwrap()).collect();
            let release = draft_release(files, kept);
            let paths: Vec<_> = release.into_iter().map(|i| discarded[i as usize].list().unwrap()[0].clone()).collect();
            assert_eq!(Json::List(paths), *row.get("release").unwrap());
        }
    }

    #[test]
    fn a_batch_only_gives_back_what_is_left() {
        let finish = |same, untouched, why| {
            draft_return(
                DraftOutcome { clear: ClearDraft::Now, why: Some(why), files: 5, accepted: 2, same_place: same, untouched, linked: true },
                "draft",
                "",
            )
        };
        assert_eq!(finish(true, true, NoWay::Refused), DraftReturn { back: GiveBack::All, drop_files: 2, clear: false });
        assert_eq!(finish(false, true, NoWay::Refused), DraftReturn { back: GiveBack::Offer, drop_files: 5, clear: false });
        assert_eq!(finish(true, false, NoWay::Refused).back, GiveBack::Offer);
        assert_eq!(finish(true, true, NoWay::CaptionLeft), DraftReturn { back: GiveBack::Words, drop_files: 5, clear: false });
    }

    #[test]
    fn words_and_files_of_each_kind() {
        use ChatFact::*;
        let plan = |kind, facts, files| {
            draft_send(
                ChatFacts { kind, to: vec!["@ann".into()], facts, files },
                Sender::Own,
                " hello ",
                Some("Hi"),
                Some(BubbleEffect::Slam),
                vec![],
            )
        };
        let first = plan(ChatKind::Friend, vec![Friend], 1);
        assert_eq!(first.body, "> Hi\nhello (sent with Slam effect)");
        assert_eq!(first.going.step, Some(SendStep::Files));
        assert!(first.pending);
        assert_eq!(plan(ChatKind::Texts, vec![Google], 1).clear, ClearDraft::OnAcceptance);
        assert_eq!(plan(ChatKind::Space, vec![Waiting], 0).going.why, Some(NoWay::SlowMode));
        assert_eq!(plan(ChatKind::Space, vec![Files], 1).clear, ClearDraft::OnAcceptance);
        assert_eq!(plan(ChatKind::Network, vec![Blocked], 0).going.why, Some(NoWay::Blocked));
        assert_eq!(plan(ChatKind::Network, vec![Replying, Files], 1).going.why, Some(NoWay::NoFiles));
        let network = plan(ChatKind::Network, vec![Replying, Files, Workspace], 2);
        assert!(network.track_files);
        assert_eq!(network.going.step, Some(SendStep::NetworkFiles));
        assert_eq!(network.body, "hello");
        assert_eq!(plan(ChatKind::Thread, vec![Files, ThreadFiles], 11).going.why, Some(NoWay::TooManyFiles));
        assert_eq!(plan(ChatKind::Friend, vec![Files], 6).going.why, Some(NoWay::TooManyFiles));
    }

    #[test]
    fn a_reply_is_bound_to_the_message_and_its_account() {
        let original = DraftPlace {
            network: "team".into(),
            account: "ann".into(),
            epoch: 3,
            chat: "room".into(),
            target: Some("source".into()),
            destination: Some("remote".into()),
        };
        assert!(draft_same(original.clone(), original.clone()));
        for current in [
            DraftPlace { account: "bob".into(), ..original.clone() },
            DraftPlace { epoch: 4, ..original.clone() },
            DraftPlace { chat: "other".into(), ..original.clone() },
            DraftPlace { target: None, ..original.clone() },
            DraftPlace { destination: Some("different".into()), ..original.clone() },
        ] {
            assert!(!draft_same(original.clone(), current));
        }
    }

    #[test]
    fn repeated_group_names_need_one_confirmation() {
        let role = |start| Named { start, length: 4, id: "role:42".into() };
        let chat = ChatFacts { kind: ChatKind::Network, to: vec![], facts: vec![ChatFact::Workspace], files: 0 };
        let plan = draft_send(chat, Sender::Own, "😀 @all @all", None, None, vec![role(3), role(8)]);
        assert_eq!(plan.groups, ["@all"]);
    }

    #[test]
    fn an_accepted_send_clears_only_the_original_draft() {
        let finished = |why, same_place, untouched| {
            draft_return(
                DraftOutcome { clear: ClearDraft::OnAcceptance, why, files: 1, accepted: 0, same_place, untouched, linked: false },
                "words",
                "words",
            )
        };
        assert!(finished(None, true, true).clear);
        assert!(!finished(None, true, false).clear);
        assert!(!finished(None, false, true).clear);
        assert!(!finished(Some(NoWay::Refused), true, true).clear);
    }
}
