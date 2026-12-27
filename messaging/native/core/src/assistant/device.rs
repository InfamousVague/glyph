//! Requests to the assistant device adapter. Keep account scoping and the legacy
//! storage format in one place with the inbox engine.
use super::Assistant;
use super::dm::{Message, Standing, TaskStatus};
use super::engine::{AssistantMessage, TaskState};
use super::setup::Setup;
use crate::json::Json;
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum DeskAction {
        Keep,
        StartLocal,
        StopLocal,
        StartDesk,
        StopDesk,
    }
}
wire! {
    pub struct DeskKeys {
        pub messages: String,
        pub read: String,
        pub kind: String,
        pub live: String,
        pub desk: String,
        pub secret: String,
        pub model: String,
        pub effort: String,
        pub layout: String,
        pub filter: String,
        pub pinned: String,
        pub sync: bool,
    }
    pub struct DeskOwner {
        pub owner: String,
        pub at: i64,
    }
    pub struct DeskText {
        pub words: String,
        pub report: Option<Assistant>,
        pub reveal: bool,
    }
    pub struct DeskChoice {
        pub who: Assistant,
        pub run: bool,
        pub folder: String,
        pub model: String,
        pub effort: String,
        pub budget: f64,
        pub most: i64,
        pub push: bool,
        pub prs: bool,
        pub merge: bool,
        pub release: bool,
    }
    pub struct DeskLine {
        pub id: String,
        pub message: AssistantMessage,
    }
}

fn mark(text: &str) -> i64 {
    units::integer(text).unwrap_or(0)
}

wire! {
    pub struct DeskModelCache {
        pub listed: Option<i64>,
        pub tag: Option<String>,
        pub checked: Option<i64>,
    }
    pub struct DeskModelCheck {
        pub tag: String,
        pub verified: bool,
        pub fetch: bool,
        pub show: String,
    }
    pub struct DeskModelReply {
        pub error: Option<String>,
        pub valid: bool,
        pub skip: bool,
    }
    pub struct DeskHttpLimits {
        pub metadata: i64,
        pub connect: i64,
        pub idle: i64,
        pub headers: i64,
        pub receive: i64,
    }
}

names! {
    pub enum DeskJobAction {
        Dispatch,
        CheckKey,
        Use,
        Interrupted,
        Ignore,
    }
}
wire! {
    pub struct AssistantLogPaths {
        pub messages: String,
        pub tools: String,
        pub system: String,
        pub files: String,
    }
    pub struct DeskJob {
        pub step: super::jobs::TaskStep,
        pub end: Option<super::jobs::TaskEnd>,
        pub enabled: bool,
        pub live: bool,
        pub closed: bool,
    }
}

wire! {
    pub struct DeskPin { pub value: String, pub retire: bool }
}

calls! {
    now {
        pub fn assistant_pinned(value: &str) -> bool { value != "0" }
        pub fn assistant_set_pin(who: Assistant, chat: &str, pinned: bool, legacy: bool) -> Option<DeskPin> {
            (chat == who.name()).then(|| DeskPin { value: if pinned { "1" } else { "0" }.into(), retire: legacy })
        }
        pub fn assistant_can_attach(who: Assistant, started: bool, enabled: Option<bool>) -> bool {
            who != Assistant::Local && enabled.unwrap_or(started)
        }

        pub fn assistant_log_paths(task: &str) -> AssistantLogPaths {
            let stem = super::desk::log_name(task);
            AssistantLogPaths {
                messages: format!("{stem}.json"),
                tools: format!("{stem}.tools.json"),
                system: format!("{stem}.system.txt"),
                files: format!("{stem}.files"),
            }
        }
        pub fn assistant_saving(path: &str, process: i64, sequence: i64) -> String {
            format!("{path}.{process}-{sequence}.tmp")
        }
        pub fn assistant_setup_choice(who: Assistant, settings: &str) -> DeskChoice {
            let s = Setup::read(who, &Json::read(settings).unwrap_or_default());
            DeskChoice {
                who,
                run: s.runs_here,
                folder: s.folder,
                model: s.model,
                effort: s.effort,
                budget: s.budget,
                most: s.most as i64,
                push: s.push,
                prs: s.prs,
                merge: s.merge,
                release: s.release,
            }
        }
        pub fn assistant_job_action(state: DeskJob) -> DeskJobAction {
            use super::jobs::{TaskEnd, TaskStep};
            use DeskJobAction as A;
            match state.step {
                TaskStep::Over if state.end == Some(TaskEnd::NoKey) && state.enabled => A::CheckKey,
                TaskStep::Ask if !state.live => A::Ignore,
                TaskStep::Begin
                | TaskStep::Over
                | TaskStep::Close
                | TaskStep::LetGo
                | TaskStep::Interrupt
                | TaskStep::Save
                | TaskStep::Keep
                | TaskStep::Bring
                | TaskStep::Ask => A::Dispatch,
                _ if state.live => A::Use,
                _ if state.closed => A::Ignore,
                _ => A::Interrupted,
            }
        }

        pub fn assistant_convert_image(path: &str, mac: bool) -> bool {
            mac && path.rsplit_once('.').is_some_and(|(_, ext)| matches!(ext.to_ascii_lowercase().as_str(), "heic" | "heif" | "tif" | "tiff"))
        }
        /// Derive the child-first shutdown order from one snapshot of the task's process tree.
        pub fn assistant_child_order(pid: i64, listing: &str, include_task: bool) -> Vec<i64> {
            let mut children = std::collections::HashMap::<i64, Vec<i64>>::new();
            for row in listing.lines() {
                let mut fields = row.split_whitespace();
                if let (Some(child), Some(parent)) = (fields.next().and_then(units::integer), fields.next().and_then(units::integer))
                    && child > 0
                {
                    children.entry(parent).or_default().push(child);
                }
            }
            let mut visited = std::collections::HashSet::new();
            let mut order = vec![];
            let mut work = vec![(pid, false)];
            while let Some((id, done)) = work.pop() {
                if done {
                    if id != pid || include_task {
                        order.push(id);
                    }
                } else if visited.insert(id) {
                    work.push((id, true));
                    if let Some(kids) = children.get(&id) {
                        work.extend(kids.iter().rev().map(|&c| (c, false)));
                    }
                }
            }
            order
        }

        pub fn assistant_local_limits() -> DeskHttpLimits {
            DeskHttpLimits { metadata: 60_000, connect: 4000, idle: 30000, headers: 30000, receive: 300000 }
        }
        pub fn assistant_model_pull(tag: &str) -> Option<String> {
            super::engine::local_known(tag).then(|| crate::json!({"model":tag,"stream":true}).to_string())
        }
        pub fn assistant_model_check(body: &str, cache: DeskModelCache, now: i64, ttl: i64) -> Option<DeskModelCheck> {
            let request = Json::read(body)?;
            let tag = request.get_str("model").filter(|tag| super::engine::local_known(tag))?;
            let fresh = |at: Option<i64>| ttl > 0 && at.is_some_and(|time| now.saturating_sub(time) < ttl);
            let verified = cache.tag.as_deref() == Some(tag) && fresh(cache.checked);
            Some(DeskModelCheck {
                tag: tag.into(),
                verified,
                fetch: !verified && !fresh(cache.listed),
                show: crate::json!({"model":tag}).to_string(),
            })
        }
        pub fn assistant_model_installed(tags: Vec<&str>, tag: &str) -> bool {
            tags.contains(&tag)
        }
        /// A blank line is a keepalive. The protocol's own diagnostic takes
        /// precedence over an HTTP error. The final empty frame carries status only.
        pub fn assistant_local_reply(status: i64, line: Option<&str>) -> DeskModelReply {
            let http = || (status != 200).then(|| format!("HTTP {status}"));
            let Some(line) = line else { return DeskModelReply { error: http(), valid: true, skip: true } };
            if units::trim(line).is_empty() {
                return DeskModelReply { error: None, valid: true, skip: true };
            }
            let Some(row) = Json::read(line).filter(|v| v.map().is_some()) else {
                return DeskModelReply { error: None, valid: false, skip: false };
            };
            let error = row.get("error").filter(|v| !v.is_null()).map(|v| v.text().map_or_else(|| v.to_string(), |s| s.into_owned())).or_else(http);
            DeskModelReply { error, valid: true, skip: false }
        }
        pub fn assistant_local_answer(words: &str) -> Option<String> {
            let answer = units::trim(words);
            (!answer.is_empty()).then(|| answer.to_owned())
        }

        pub fn assistant_keys(who: Assistant) -> DeskKeys {
            let name = who.name();
            DeskKeys {
                messages: who.key().into(),
                read: who.read_key().into(),
                kind: format!("{name}-dm"),
                live: format!("{name}-dm-live"),
                desk: format!("{name}_desk"),
                secret: format!("{name}_key_desk"),
                model: format!("{name}_pick_model"),
                effort: format!("{name}_pick_effort"),
                layout: format!("{name}_layout"),
                filter: format!("{name}_filter"),
                pinned: format!("{name}_dm_pinned"),
                sync: who != Assistant::Local,
            }
        }
        pub fn assistant_owner(who: Assistant, address: &str, fallback: &str, read: &str) -> DeskOwner {
            let owner = if who == Assistant::Local {
                "local".into()
            } else if address.is_empty() {
                fallback.to_lowercase()
            } else {
                address.to_lowercase()
            };
            DeskOwner { owner, at: mark(read) }
        }
        pub fn assistant_keeps(who: Assistant, turned: bool) -> bool {
            who == Assistant::Local || !turned
        }
        pub fn assistant_save_mark(who: Assistant, turned: bool, old: &str, next: &str) -> bool {
            assistant_keeps(who, turned) && mark(next) > mark(old)
        }
        pub fn assistant_remote_mark(who: Assistant, old: i64, next: &str) -> Option<i64> {
            let at = mark(next);
            (who != Assistant::Local && at > old).then_some(at)
        }
        pub fn assistant_compose(who: Assistant, text: &str, reply: bool) -> Option<DeskText> {
            let words = units::trim(text);
            (!words.is_empty()).then(|| DeskText { words: words.into(), report: (who != Assistant::Local).then_some(who), reveal: !reply })
        }
        pub fn assistant_desk_action(who: Assistant, settings: &str, enabled: bool, desktop: bool, local: bool, running: bool) -> DeskAction {
            let opts = super::models::assistant_options(who, settings, enabled, desktop);
            match who {
                Assistant::Local if opts.local && !local => DeskAction::StartLocal,
                Assistant::Local if !opts.local && local => DeskAction::StopLocal,
                Assistant::Local => DeskAction::Keep,
                _ if opts.run && !running => DeskAction::StartDesk,
                _ if !opts.run && running => DeskAction::StopDesk,
                _ => DeskAction::Keep,
            }
        }
        pub fn assistant_setup_json(s: DeskChoice) -> String {
            // Validation is on read. A settings editor can write a value outside the current picker.
            let desk = Setup {
                assistant: s.who,
                runs_here: s.run,
                folder: s.folder,
                model: s.model,
                effort: s.effort,
                budget: s.budget,
                most: 0,
                push: s.push,
                prs: s.prs,
                merge: s.merge,
                release: s.release,
                more: Default::default(),
            };
            let mut kept = desk.json().into_map();
            kept.set("most", s.most);
            Json::Map(kept).to_string()
        }
        pub fn assistant_line_json(id: &str, m: AssistantMessage) -> String {
            Message {
                id: id.into(),
                is_mine: m.mine,
                text: m.text,
                at: m.at,
                root: m.root,
                progress: m.progress,
                files: m.files.and_then(|s| Json::read(&s)?.map().cloned()),
                model: m.model,
                effort: m.effort,
                more: Default::default(),
            }
            .json()
            .to_string()
        }
        pub fn assistant_read_line(text: &str) -> Option<DeskLine> {
            let m = Message::read(&Json::read(text)?)?;
            Some(DeskLine { message: (&m).into(), id: m.id })
        }
        pub fn assistant_standing_json(task: &str, s: TaskState) -> String {
            Standing {
                task: task.into(),
                status: s.status,
                at: s.at,
                runner: s.runner,
                session: s.session,
                cost: s.cost,
                doing: s.doing,
                heard: s.heard,
                more: Default::default(),
            }
            .json()
            .to_string()
        }
        pub fn assistant_task_open(status: TaskStatus) -> bool {
            status.is_open()
        }
        pub fn assistant_begin_current(enabled: bool, closed: bool, current: Option<u32>, number: u32, status: TaskStatus) -> bool {
            enabled && !closed && current == Some(number) && status == TaskStatus::Running
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Assistant::*;
    #[test]
    fn account_changes_and_marks() {
        assert_eq!(assistant_keys(Codex).read, "codex_dm_read");
        assert_eq!(assistant_owner(Local, "A", "B", "bad").owner, "local");
        assert_eq!(assistant_owner(Claude, "", "AbC", "bad").owner, "abc");
        assert_eq!(assistant_owner(Codex, "MiX", "other", "0x11").at, 17);
        assert!(assistant_save_mark(Local, true, "15", " 0x10 "));
        assert!(!assistant_save_mark(Codex, true, "15", " 0x10 "));
        assert!(!assistant_save_mark(Codex, false, "16", " 0x10 "));
        assert!(assistant_save_mark(Codex, false, "bad", "1"));
        assert_eq!(assistant_remote_mark(Local, 19, "20"), None);
        assert_eq!(assistant_remote_mark(Claude, 19, "20"), Some(20));
    }
    #[test]
    fn pin_and_visibility() {
        use super::super::views::TaskView;
        assert!(assistant_pinned(""));
        assert!(!assistant_pinned("0"));
        assert!(assistant_set_pin(Claude, "codex", true, true).is_none());
        assert!(assistant_set_pin(Claude, "claude", false, true).unwrap().retire);
        assert!(!assistant_can_attach(Local, true, Some(true)));
        let all = super::super::host::assistant_view("focus", "all");
        assert!(all.visible.contains(&None));
        assert!(!all.visible.contains(&Some(TaskView::Archived)));
        let work = super::super::host::assistant_view("focus", "working");
        assert_eq!(work.visible, [Some(TaskView::Working)]);
    }
    #[test]
    fn changes_and_writes() {
        assert!(assistant_compose(Claude, "  ", false).is_none());
        let t = assistant_compose(Codex, " a ", false).unwrap();
        assert_eq!((t.words.as_str(), t.report, t.reveal), ("a", Some(Codex), true));
        assert!(assistant_compose(Local, " c ", true).unwrap().report.is_none());
        assert_eq!(assistant_desk_action(Claude, "{}", true, true, false, false), DeskAction::StartDesk);
        assert_eq!(assistant_desk_action(Claude, "{}", true, true, false, true), DeskAction::Keep);
        assert_eq!(assistant_desk_action(Local, "{}", false, true, true, false), DeskAction::StopLocal);
        assert!(!assistant_begin_current(true, false, Some(2), 1, TaskStatus::Running));
        assert!(!assistant_begin_current(true, false, Some(2), 2, TaskStatus::Stopped));
        assert!(!assistant_task_open(TaskStatus::Asking));
    }
    #[test]
    fn saved_lines() {
        let line = r#"{"i":"1","b":"me","t":"hi","at":1,"r":"1","p":1,"f":{},"mo":"opus","ef":"high"}"#;
        let saved = assistant_read_line(line).unwrap();
        assert_eq!(assistant_line_json(&saved.id, saved.message), line);
        assert!(assistant_read_line(&line.replace(":1,", ":1.5,")).is_none());
    }
}

#[cfg(test)]
mod model_examples {
    use super::*;
    #[test]
    fn local_cache_is_scoped_to_the_exact_model() {
        let tag = "gemma3:1b";
        let cache = || DeskModelCache { listed: Some(1), tag: Some(tag.into()), checked: Some(0) };
        let body = assistant_model_pull(tag).unwrap();
        assert_eq!(body, r#"{"model":"gemma3:1b","stream":true}"#);
        assert!(assistant_model_check(&body, cache(), 59, 60).unwrap().verified);
        let step = assistant_model_check(&body, cache(), 60, 60).unwrap();
        assert!(!step.verified && !step.fetch);
        assert_eq!(step.show, r#"{"model":"gemma3:1b"}"#);
        assert!(assistant_model_check(&body, cache(), 59, 0).unwrap().fetch);
        assert!(assistant_model_check("{}", cache(), 59, 60).is_none());
        assert!(assistant_model_pull("other").is_none());
    }
    #[test]
    fn local_errors_and_keepalives() {
        assert_eq!(assistant_local_reply(404, Some(r#"{"error":"busy"}"#)).error.as_deref(), Some("busy"));
        assert_eq!(assistant_local_reply(404, None).error.as_deref(), Some("HTTP 404"));
        assert!(assistant_local_reply(200, Some(" ")).skip);
        assert!(!assistant_local_reply(200, Some("[]")).valid);
        assert!(assistant_local_answer("  ").is_none());
    }
}

#[cfg(test)]
mod process_examples {
    use super::*;
    #[test]
    fn platform_media_and_children() {
        assert!(assistant_convert_image("/f.A.HEIF", true));
        assert!(!assistant_convert_image("b.tif", false));
        let rows = "2 1\n3 1\n4 2\nother\n1 4";
        assert_eq!(assistant_child_order(1, rows, true), [4, 2, 3, 1]);
        assert_eq!(assistant_child_order(1, rows, false), [4, 2, 3]);
    }
}

#[cfg(test)]
mod task_examples {
    use super::super::jobs::{TaskEnd, TaskStep};
    use super::*;
    #[test]
    fn tasks_and_paths() {
        let names = assistant_log_paths("a/b");
        assert_eq!(names.messages, "a_b.json");
        assert_eq!(names.tools, "a_b.tools.json");
        assert_eq!(names.system, "a_b.system.txt");
        assert_eq!(names.files, "a_b.files");
        assert_eq!(assistant_saving(&names.messages, 42, 7), "a_b.json.42-7.tmp");
        let action = |step| assistant_job_action(DeskJob { step, end: Some(TaskEnd::NoKey), enabled: true, live: false, closed: false });
        assert_eq!(action(TaskStep::Over), DeskJobAction::CheckKey);
        assert_eq!(action(TaskStep::Ask), DeskJobAction::Ignore);
        assert_eq!(action(TaskStep::Edit), DeskJobAction::Interrupted);
        let mut settings = assistant_setup_choice(Assistant::Claude, "{}");
        settings.most = 25;
        let kept = assistant_setup_json(settings);
        assert_eq!(Json::read(&kept).unwrap().get("most").and_then(Json::int), Some(25));
        assert_eq!(assistant_setup_choice(Assistant::Claude, &kept).most, 8);
    }
}
