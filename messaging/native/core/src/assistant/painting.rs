//! One drawing per request. Only the device has the bearer token and handles HTTP or the Codex process.
pub(crate) mod device;
use super::pictures::{self, Drawing, Next, PictureKind, PictureProblem, PictureService, Reply, SignIn};
use crate::json::Json;
use crate::running::Core;
use crate::{calls, names, wire};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Sessions {
    open: BTreeMap<u32, Session>,
    signing_in: BTreeMap<u32, SignIn>,
}

struct Session {
    drawing: Drawing,
    reply: Option<Reply>,
    bridge: bool,
}

names! {
    pub enum PictureAction { Post, Notify, Tool, Wait, Fetch, Show, Ready, Failed }
}
wire! {
    pub struct PictureStep {
        pub action: PictureAction,
        pub problem: Option<PictureProblem>,
        /// For HTTP, the headers and the request. For Codex, the tool and arguments.
        pub headers: Vec<String>,
        pub text: String,
        pub delay: i64,
        pub bytes: Vec<u8>,
    }
}

impl PictureStep {
    fn empty() -> Self {
        Self { action: PictureAction::Ready, problem: None, headers: Vec::new(), text: String::new(), delay: 0, bytes: Vec::new() }
    }
    fn fail(problem: PictureProblem) -> Self {
        Self { action: PictureAction::Failed, problem: Some(problem), ..Self::empty() }
    }
}

impl Session {
    fn next(&mut self, step: Result<Next, PictureProblem>) -> PictureStep {
        let mut out = PictureStep::empty();
        match step {
            Err(problem) => return PictureStep::fail(problem),
            Ok(Next::Ready) => {}
            Ok(Next::Picture(bytes)) => {
                out.action = PictureAction::Show;
                out.bytes = bytes;
            }
            Ok(Next::Fetch(url)) => {
                out.action = PictureAction::Fetch;
                out.text = url;
            }
            Ok(Next::Wait(delay)) => {
                out.action = PictureAction::Wait;
                out.delay = delay;
            }
            Ok(Next::Call(_, params)) if self.bridge => {
                out.action = PictureAction::Tool;
                out.text = params.to_string();
            }
            Ok(it) => {
                let (method, params, tell) = match it {
                    Next::Call(method, params) => (method, params, false),
                    Next::Tell(method) => (method, Json::Map(Default::default()), true),
                    _ => unreachable!(),
                };
                let (headers, body) = self.drawing.request(method, params, tell);
                out.action = if tell { PictureAction::Notify } else { PictureAction::Post };
                out.headers = headers.into_iter().flat_map(|(name, value)| [name.into(), value]).collect();
                out.text = body;
            }
        }
        out
    }

    fn read(&mut self, content_type: &str, session: Option<&str>, bytes: &[u8], done: bool) -> Option<PictureStep> {
        if self.drawing.session.is_none() {
            self.drawing.session = session.map(Into::into);
        }
        let mut reply = self.reply.take().unwrap_or_else(|| self.drawing.answer(content_type));
        let result = match reply.read(bytes) {
            Some(answer) => answer,
            None if done => reply.end(),
            None => {
                self.reply = Some(reply);
                return None;
            }
        };
        let step = result.and_then(|it| self.drawing.brought(&it));
        Some(self.next(step))
    }
}

calls! {
    now {
        /// How the service is known to this account.
        pub fn picture_identity(service: PictureService) -> String {
            service.identity()
        }
        /// Where this account's sign-ins are kept.
        pub fn picture_vault(owner: &str) -> String {
            pictures::vault_name(owner)
        }
        /// What is said to the service about the picture.
        pub fn picture_direction(kind: PictureKind) -> String {
            kind.direction().into()
        }
        /// What size to make it.
        pub fn picture_side(kind: PictureKind) -> u32 {
            kind.side()
        }
        /// A service's HTTP refusal.
        pub fn picture_refusal(status: u32) -> Option<PictureProblem> {
            pictures::refusal(status as u16)
        }
        /// The service's name in the settings of Codex.
        pub fn picture_codex_name(service: PictureService, owner: &str) -> String {
            service.codex_name(owner)
        }
        /// How to start Codex with that service alone. Tests use a server on this computer.
        pub fn picture_settings(service: PictureService, owner: &str, test_port: Option<u32>) -> Vec<String> {
            match test_port {
                Some(port) => service.settings_at(owner, &format!("http://127.0.0.1:{port}/test")).into(),
                None => service.codex_settings(owner).into(),
            }
        }
        /// Where to send the sign-in or a renewal.
        pub fn picture_trade_url(service: PictureService) -> String {
            pictures::trade_url(&service)
        }
        /// What to send for a renewal.
        pub fn picture_renewal(service: PictureService, refresh: &str) -> String {
            pictures::renewal(&service, refresh)
        }
        /// What a sign-in brought, ready to keep in the vault.
        pub fn picture_grant(answer: &str, had: Option<&str>, now: i64) -> Option<String> {
            pictures::grant(answer, had, now)
        }
        /// Whether to renew a sign-in.
        pub fn picture_stale(kept: &str, now: i64) -> bool {
            pictures::is_stale(kept, now)
        }
    }
    turn {
        /// The service's sign-in page.
        pub fn picture_login(core: &mut Core, id: u32, service: PictureService) -> Option<String> {
            let visit = SignIn::new(service)?;
            let url = visit.url();
            core.assistants.pictures.signing_in.insert(id, visit);
            Some(url)
        }
        /// What to trade for a sign-in. Empty for a refusal and absent for a bad callback.
        pub fn picture_callback(core: &mut Core, id: u32, method: &str, host: &str, target: &str) -> Option<String> {
            let visit = core.assistants.pictures.signing_in.get_mut(&id)?;
            Some(visit.came(method, host, target)?.map(|code| visit.trade(&code)).unwrap_or_default())
        }
        /// A single picture, or only a check that this service is available.
        pub fn picture_start(
            core: &mut Core,
            id: u32,
            service: PictureService,
            kind: Option<PictureKind>,
            prompt: &str,
            tools: Option<&str>,
        ) -> PictureStep {
            let mut drawing = match Drawing::new(service, kind.map(|it| (it, prompt))) {
                Ok(it) => it,
                Err(problem) => return PictureStep::fail(problem),
            };
            let step = match tools {
                Some(tools) => drawing.begin_with(&Json::read(tools).unwrap_or(Json::Null)),
                None => Ok(drawing.begin()),
            };
            let session = core.assistants.pictures.open.entry(id).or_insert(Session { drawing, reply: None, bridge: tools.is_some() });
            session.next(step)
        }
        /// More of the service's answer. No more is needed once there is a next step.
        pub fn picture_read(core: &mut Core, id: u32, content_type: &str, session: Option<&str>, bytes: &[u8], done: bool) -> Option<PictureStep> {
            let Some(it) = core.assistants.pictures.open.get_mut(&id) else { return Some(PictureStep::fail(PictureProblem::Invalid)) };
            it.read(content_type, session, bytes, done)
        }
        /// What Codex brought, a notification sent or the end of a wait.
        pub fn picture_next(core: &mut Core, id: u32, answer: Option<&str>) -> PictureStep {
            let Some(it) = core.assistants.pictures.open.get_mut(&id) else { return PictureStep::fail(PictureProblem::Invalid) };
            let step = if let Some(text) = answer { it.drawing.brought(&Json::read(text).unwrap_or(Json::Null)) } else { it.drawing.again() };
            it.next(step)
        }
        /// The sign-in or drawing ended.
        pub fn picture_close(core: &mut Core, id: u32) {
            core.assistants.pictures.open.remove(&id);
            core.assistants.pictures.signing_in.remove(&id);
        }
    }
}
