//! Desktop projection of a link transition. Keep the Android PairStep and
//! the network frames untouched. Only decoded result bodies go to futures.
use super::client::{PairCommit, PairDelivery, pair_delivery, pair_relay_action, pair_step_effect};
use super::desktop::pair_relay_state;
use super::{
    PairEndpoint, PairSave, PairState, PairStep, pair_confirm, pair_dial, pair_due, pair_event, pair_request, pair_show, pair_stored, receive,
};
use crate::json::Json;
use crate::linked::said;
use crate::running::Core;
use crate::{calls, names, wire};

names! {
    pub enum PairRelaySignal { Dial, Connected, Text, Forget, End }
    pub enum PairRelayOp { Idle, Dial, Greet, Wait, Close }
    pub enum PairSessionOp {
        Bind, Unavailable, Write, Timeout, Refuse, Ready, Resolve, Reject,
        Event, Close, SavePair, SaveLink, Open, Wake
    }
}

wire! {
    /// Only the public QR contents are shared with the screen.
    pub struct PairDesktopOffer {
        pub key: Vec<u8>,
        pub secret: Vec<u8>,
        pub name: String,
        pub mode: String,
        pub relay: String,
    }
    /// Host sockets and binary frames stay outside the protocol state.
    pub struct PairRelayFlow {
        pub dialing: bool,
        pub connected: bool,
        pub closed: bool,
        pub joined: bool,
        pub peer: bool,
        pub forgetting: bool,
        pub sent: bool,
        pub frames: bool,
    }
    pub struct PairRelayEffects {
        pub flow: PairRelayFlow,
        pub action: PairRelayOp,
        pub delete: Option<String>,
        pub end: bool,
        pub complete: bool,
        pub notify: bool,
    }
    /// A number identifies a pending request, except for Wake where it is
    /// the absolute deadline. Text carries an event name or a failure reason.
    pub struct PairSessionAction {
        pub op: PairSessionOp,
        pub number: i64,
        pub text: String,
        pub json: String,
    }
    pub struct PairSessionPlan {
        pub state: Option<PairState>,
        pub frames: Vec<Vec<u8>>,
        pub actions: Vec<PairSessionAction>,
    }
}

impl PairSessionOp {
    fn action(self, number: i64) -> PairSessionAction {
        PairSessionAction { op: self, number, text: String::new(), json: String::new() }
    }
}

fn event(name: &str, args: Option<&Json>) -> PairSessionAction {
    PairSessionAction {
        text: name.into(),
        json: args.filter(|v| !v.is_null()).map_or_else(|| "{}".into(), ToString::to_string),
        ..PairSessionOp::Event.action(0)
    }
}

fn delivery(m: &Json, opened: bool) -> Option<PairSessionAction> {
    use PairSessionOp::*;
    let error = m.get("err").filter(|v| !v.is_null());
    let kind = pair_delivery(m.get_str("t"), error.is_some(), opened, m.get("ok") == Some(&Json::Bool(true)));
    let id = || m.get("id").and_then(Json::int);
    Some(match kind {
        PairDelivery::Skip => return None,
        PairDelivery::Refused => PairSessionAction { text: said(error?), ..Refuse.action(0) },
        PairDelivery::Ready => PairSessionAction { json: m.to_string(), ..Ready.action(0) },
        PairDelivery::Success => PairSessionAction { json: m.get("r").unwrap_or(&Json::Null).to_string(), ..Resolve.action(id()?) },
        PairDelivery::Failure => PairSessionAction {
            text: m.get("e").filter(|v| !v.is_null()).map(said).unwrap_or_else(|| "The phone could not do that".into()),
            ..Reject.action(id()?)
        },
        PairDelivery::Event => event(m.get_str("m")?, m.get("a")),
    })
}

fn session(core: &mut Core, line: u32, request: bool, run: impl FnOnce(&mut Core, &mut Option<Json>) -> PairStep) -> PairSessionPlan {
    let before = core.pair.lines.get(&line).map(|it| &it.state);
    let opened = before.is_some_and(|s| s.live);
    let confirmed = before.is_some_and(|s| s.theirs);
    let mut message = None;
    let step = run(core, &mut message);
    project(core, line, opened, confirmed, request, step, message)
}

fn project(core: &mut Core, line: u32, opened: bool, confirmed: bool, request: bool, mut step: PairStep, message: Option<Json>) -> PairSessionPlan {
    use PairSessionOp::*;
    let state = step.state.as_ref();
    let effect = pair_step_effect(state.map(|s| s.save), state.is_some_and(|s| s.mine), state.is_some_and(|s| s.theirs), confirmed);
    // The local key has already been removed by the time the host asks to
    // send its goodbye. Complete that transition before closing the channel.
    if effect.commit == PairCommit::Acknowledge {
        let done = pair_stored(core, line, true);
        return project(core, line, opened, confirmed, false, done, None);
    }
    let mut actions = Vec::new();
    if request {
        actions.push(match step.message.take().and_then(|s| s.parse().ok()) {
            Some(id) => Bind.action(id),
            None => Unavailable.action(0),
        });
    }
    if !step.frames.is_empty() {
        actions.push(Write.action(0));
    }
    actions.extend(step.timed_out.into_iter().map(|id| Timeout.action(id)));
    if let Some(action) = message.as_ref().and_then(|m| delivery(m, opened)) {
        let refused = action.op == Refuse;
        actions.push(action);
        if refused {
            return PairSessionPlan { state: step.state, frames: step.frames, actions };
        }
    }
    if effect.confirmed {
        actions.push(event("confirmed", None));
    }
    match effect.commit {
        PairCommit::Close => actions.push(Close.action(0)),
        PairCommit::Forget => actions.push(event("unpaired", None)),
        PairCommit::Material => actions.push(match state.map(|s| s.save) {
            Some(PairSave::Link) => SaveLink.action(0),
            Some(PairSave::Paired) => SavePair.action(0),
            _ => Close.action(0),
        }),
        PairCommit::Proceed => {
            if !opened && state.is_some_and(|s| s.live) {
                actions.push(Open.action(0));
            }
            if let Some(at) = step.wake {
                actions.push(Wake.action(at));
            }
        }
        PairCommit::Acknowledge => unreachable!("handled above"),
    }
    PairSessionPlan { state: step.state, frames: step.frames, actions }
}

impl PairRelayFlow {
    fn action(&self) -> super::client::PairRelayAction {
        pair_relay_action(self.closed, self.dialing, self.connected, self.forgetting, self.sent)
    }
}

fn current_offer(core: &Core, text: &str) -> bool {
    core.pair.offer.as_ref().is_some_and(|pending| !pending.phone && pending.offer.as_text(false) == text)
}

calls! {
    now {
        pub fn pair_relay_new() -> PairRelayFlow {
            PairRelayFlow { dialing: false, connected: false, closed: false, joined: false, peer: false, forgetting: false, sent: false, frames: false }
        }
        /// A delayed dial may only greet a still-open channel. When the
        /// pending operation is a removal, its delete follows that greeting
        /// immediately, and no presence update or frame can reopen it.
        pub fn pair_relay_step(flow: PairRelayFlow, signal: PairRelaySignal, message: Option<&str>) -> PairRelayEffects {
            use PairRelaySignal::*;
            let mut out = PairRelayEffects { flow, action: PairRelayOp::Idle, delete: None, end: false, complete: false, notify: false };
            let f = &mut out.flow;
            if f.closed { return out }
            match signal {
                Dial if f.action().dial => {
                    f.dialing = true;
                    out.action = PairRelayOp::Dial;
                }
                Connected if f.dialing => {
                    f.dialing = false;
                    f.connected = true;
                    out.action = PairRelayOp::Greet;
                }
                Forget => {
                    f.forgetting = true;
                    out.action = if f.action().close { PairRelayOp::Close } else { PairRelayOp::Wait };
                }
                Text if f.frames => {
                    if let Some(next) = message.and_then(|m| pair_relay_state(m, f.joined, f.peer)) {
                        f.joined = next.joined;
                        f.peer = next.peer;
                        out.end = next.end;
                        out.notify = true;
                    }
                }
                End => {
                    f.closed = true;
                    f.connected = false;
                    f.dialing = false;
                    f.joined = false;
                    f.peer = false;
                    out.end = true;
                    out.complete = true;
                    out.notify = !f.forgetting;
                }
                _ => {}
            }
            f.frames = f.connected && !f.forgetting;
            out.delete = f.action().delete;
            f.sent |= out.delete.is_some();
            out
        }
    }
    turn {
        /// Start the lifetime when the computer shows the code, even if
        /// it takes several attempts before a socket reaches the phone.
        pub fn pair_desktop_offer(core: &mut Core, name: &str, how: &str, relay: &str) -> Option<PairDesktopOffer> {
            let relay = crate::text::units::trim(relay);
            super::pair_offer(core, name, &super::desktop::pair_offer_mode(how, relay), relay)?;
            let shown = &core.pair.offer.as_ref()?.offer;
            Some(PairDesktopOffer {
                key: shown.public.clone(), secret: shown.secret.to_vec(),
                name: shown.name.clone(), mode: shown.mode.clone(), relay: shown.relay.clone(),
            })
        }
        /// A late cancellation can only remove the code that was on screen.
        pub fn pair_discard_offer(core: &mut Core, text: &str) {
            if current_offer(core, text) { super::pair_cancel(core); }
        }
        pub fn pair_session_start(
            core: &mut Core, line: u32, endpoint: PairEndpoint<'_>, own: Option<&[u8]>,
            offer: Option<&str>, key: Option<&[u8]>, link: Option<&[u8]>
        ) -> Option<PairSessionPlan> {
            if let Some(own) = own {
                if !pair_show(core, own, offer?) { return None }
            } else if let Some(text) = offer && !current_offer(core, text) {
                return None
            }
            Some(session(core, line, false, |core, _| pair_dial(core, line, endpoint, key, link)))
        }
        pub fn pair_session_frame(core: &mut Core, line: u32, frame: &[u8]) -> PairSessionPlan {
            session(core, line, false, |core, message| receive(core, line, frame, message))
        }
        pub fn pair_session_request(core: &mut Core, line: u32, method: &str, args: Option<&str>, timeout: i64) -> PairSessionPlan {
            session(core, line, true, |core, _| pair_request(core, line, method, args, timeout))
        }
        pub fn pair_session_event(core: &mut Core, line: u32, name: &str, args: Option<&str>) -> PairSessionPlan {
            session(core, line, false, |core, _| {
                if name == "confirmed" { pair_confirm(core, line) } else { pair_event(core, line, name, args) }
            })
        }
        pub fn pair_session_stored(core: &mut Core, line: u32, ok: bool) -> PairSessionPlan {
            session(core, line, false, |core, _| pair_stored(core, line, ok))
        }
        pub fn pair_session_due(core: &mut Core, line: u32) -> PairSessionPlan {
            session(core, line, false, |core, _| pair_due(core, line))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{pair_accept, pair_answer, pair_frame, pair_material};
    use super::PairSessionOp::*;
    use super::*;
    use crate::json;

    fn ops(plan: &PairSessionPlan) -> Vec<PairSessionOp> {
        plan.actions.iter().map(|a| a.op).collect()
    }

    fn endpoint(name: &str) -> PairEndpoint<'_> {
        PairEndpoint { local: true, name, app: "1", how: "both" }
    }

    #[test]
    fn offers_are_bound_to_the_original_desktop_code_and_expiration() {
        use super::super::{client, desktop, outside, pair_close, pair_pending};
        let record = Json::read(include_str!("../../vectors/desktop_offer_v1.json")).unwrap();
        let d = &mut Core::default();
        for case in record.get("offers").unwrap().list().unwrap() {
            let row = case.list().unwrap();
            d.now = 0;
            let shown = pair_desktop_offer(d, "Desk", "both", row[0].str().unwrap()).unwrap();
            let expiry = [599_999, 600_000, 600_001].map(|age| desktop::pair_expired(age, desktop::OFFER_LIFE));
            assert_eq!(
                json!([row[0].clone(), shown.secret.len() as i64, shown.name.as_str(), shown.mode.as_str(), shown.relay.as_str(), expiry.to_vec()]),
                *case
            );
            let text = outside::pair_words(&shown.key, &shown.secret, &shown.name, &shown.mode, &shown.relay, false).unwrap();
            let dial = pair_session_start(d, 3, endpoint("Desk"), None, Some(&text), None, None).unwrap();
            assert_eq!(ops(&dial), [Write, Wake]);
            pair_close(d, 3);
            d.now = 599_999;
            assert!(pair_session_start(d, 4, endpoint("Desk"), None, Some(&text), None, None).is_some());
            pair_close(d, 4);
            d.now = 600_001;
            assert!(pair_pending(d).is_none());
            let replacement = pair_desktop_offer(d, "Desk", "local", "").unwrap();
            pair_discard_offer(d, &text);
            assert!(pair_session_start(d, 5, endpoint("Desk"), None, Some(&text), None, None).is_none());
            let live = outside::pair_words(&replacement.key, &replacement.secret, "Desk", "local", "", false).unwrap();
            assert!(pair_pending(d).is_some());
            pair_discard_offer(d, &live);
            assert!(pair_pending(d).is_none());
        }
        for case in record.get("cancel").unwrap().list().unwrap() {
            use client::PairReleaseOp as Release;
            let row = case.list().unwrap();
            let mut dropped = false;
            let mut steps = vec![];
            for step in client::pair_cancel_order(row[0].str().unwrap()) {
                match step {
                    Release::Cancel => steps.push("cancel"),
                    Release::DropOffer => dropped = true,
                    Release::Close => steps.push("close"),
                    Release::Notify => steps.push("notify"),
                    Release::Look => steps.push("look"),
                    _ => panic!("unexpected cancellation step"),
                }
            }
            assert_eq!(json!([row[0].clone(), dropped, steps]), *case);
        }
    }

    #[test]
    fn desktop_and_android_observe_the_same_frames_and_store_barriers() {
        let (desk, phone) = (&mut Core::default(), &mut Core::default());
        let key = [1; 32];
        let dial = pair_session_start(desk, 1, endpoint("desk"), None, None, Some(&key), None).unwrap();
        assert_eq!(ops(&dial), [Write, Wake]);
        let back = pair_accept(phone, 1, endpoint("phone"), &dial.frames[0], Some(&key), None, None);
        let ready = pair_session_frame(desk, 1, &back.frames[0]);
        let hold = pair_frame(phone, 1, &ready.frames[0]);
        assert_eq!(hold.state.unwrap().save, PairSave::Hold);
        let next = pair_material(phone, 1);
        let greeting = pair_stored(phone, 1, true);
        let write = pair_session_frame(desk, 1, &greeting.frames[0]);
        assert_eq!(ops(&write), [Ready, SaveLink]);
        assert!(write.frames.is_empty());
        assert_eq!(pair_material(desk, 1), next);
        let opened = pair_session_stored(desk, 1, true);
        assert_eq!(ops(&opened), [Write, Open, Wake]);
        assert_eq!(pair_frame(phone, 1, &opened.frames[0]).state.unwrap().save, PairSave::Promote);
        pair_stored(phone, 1, true);

        let sent = pair_session_request(desk, 1, "conversations", None, 300);
        assert_eq!(ops(&sent), [Bind, Write, Wake]);
        let request = pair_frame(phone, 1, &sent.frames[0]);
        let envelope = Json::read(request.message.as_ref().unwrap()).unwrap();
        let id = sent.actions[0].number;
        assert_eq!(envelope.get("id").unwrap().int(), Some(id));
        let reply = pair_answer(phone, 1, id, r#"[1,2]"#, None);
        let delivered = pair_session_frame(desk, 1, &reply.frames[0]);
        assert_eq!(ops(&delivered), [Resolve, Wake]);
        assert_eq!(delivered.actions[0].number, id);
        assert_eq!(delivered.actions[0].json, "[1,2]");

        let pending = pair_session_request(desk, 1, "messages", None, 20);
        // A timeout loses the response. The request still travels on the
        // ordered channel before the later unpair event.
        let received = pair_frame(phone, 1, &pending.frames[0]);
        let envelope = Json::read(received.message.as_ref().unwrap()).unwrap();
        assert_eq!(envelope.get("id").unwrap().int(), Some(pending.actions[0].number));
        assert_eq!(envelope.get_str("m"), Some("messages"));
        desk.now += 20;
        let due = pair_session_due(desk, 1);
        assert_eq!(ops(&due), [Timeout, Wake]);
        assert_eq!(pending.actions[0].number, due.actions[0].number);

        let goodbye = pair_session_event(desk, 1, "unpaired", None);
        assert_eq!(ops(&goodbye), [Write, Close]);
        let forgotten = pair_frame(phone, 1, &goodbye.frames[0]);
        assert_eq!(forgotten.state.unwrap().save, PairSave::Forget);
    }

    #[test]
    fn desktop_delivery_preserves_nulls_errors_and_event_order() {
        let resolve = delivery(&json!({"t":"res","id":22,"ok":true}), true).unwrap();
        assert_eq!(resolve.json, "null");
        let reject = delivery(&json!({"t":"res","id":22,"ok":false}), true).unwrap();
        assert_eq!(reject.op, Reject);
        assert_eq!(reject.text, "The phone could not do that");
        let desk = &mut Core::default();
        let refused = project(desk, 1, false, false, false, PairStep::end(), Some(json!({"err":"unknown"})));
        assert_eq!(ops(&refused), [Refuse]);
        assert_eq!(refused.actions[0].text, "unknown");
        let cancel = project(desk, 1, true, false, false, PairStep::end(), Some(json!({"t":"ev","m":"cancel"})));
        assert_eq!(ops(&cancel), [Event, Close]);
        assert_eq!(cancel.actions[0].json, "{}");
        let state = PairState {
            id: "id".into(),
            live: true,
            pairing: true,
            code: "".into(),
            name: "".into(),
            mode: "both".into(),
            mine: true,
            theirs: true,
            save: PairSave::Paired,
        };
        let step = PairStep { state: Some(state), ..PairStep::end() };
        let theirs = project(desk, 1, true, false, false, step.clone(), None);
        assert_eq!(ops(&theirs), [Event, SavePair]);
        assert_eq!(theirs.actions[0].text, "confirmed");
        let ours = project(desk, 1, true, true, false, step, None);
        assert_eq!(ops(&ours), [SavePair]);
    }

    #[test]
    fn relay_forget_follows_the_greeting_and_prevents_late_frames() {
        use PairRelaySignal::*;
        let dial = pair_relay_step(pair_relay_new(), Dial, None);
        assert_eq!(dial.action, PairRelayOp::Dial);
        let second = pair_relay_step(dial.flow, Dial, None);
        assert_eq!(second.action, PairRelayOp::Idle);
        let early = pair_relay_step(second.flow, Forget, None);
        assert_eq!(early.action, PairRelayOp::Wait);
        assert!(early.delete.is_none());
        let late = pair_relay_step(early.flow, Connected, None);
        assert_eq!(late.action, PairRelayOp::Greet);
        assert_eq!(late.delete.as_deref(), Some(r#"{"delete":true}"#));
        assert!(!late.flow.frames);
        let ignored = pair_relay_step(late.flow, Text, Some(r#"{"ok":true,"peer":true}"#));
        assert!(!ignored.notify && !ignored.flow.peer && ignored.delete.is_none());
        let done = pair_relay_step(ignored.flow, End, None);
        assert!(done.end && done.complete && !done.notify);
        assert_eq!(pair_relay_step(done.flow, Connected, None).action, PairRelayOp::Idle);
        assert_eq!(pair_relay_step(pair_relay_new(), Forget, None).action, PairRelayOp::Close);
    }

    #[test]
    fn relay_departure_keeps_the_socket_and_close_notifies_once() {
        use PairRelaySignal::*;
        let dial = pair_relay_step(pair_relay_new(), Dial, None);
        let greeting = pair_relay_step(dial.flow, Connected, None);
        assert!(greeting.flow.frames && greeting.delete.is_none());
        let up = pair_relay_step(greeting.flow, Text, Some(r#"{"ok":true,"peer":true}"#));
        assert!(up.notify && up.flow.joined && up.flow.peer && !up.end);
        let left = pair_relay_step(up.flow, Text, Some(r#"{"peer":false}"#));
        assert!(left.notify && left.end && left.flow.joined && !left.flow.peer && left.flow.frames);
        let remove = pair_relay_step(left.flow.clone(), Forget, None);
        assert!(remove.delete.is_some() && !remove.flow.frames);
        assert!(pair_relay_step(remove.flow, Forget, None).delete.is_none());
        let close = pair_relay_step(left.flow, End, None);
        assert!(close.complete && close.notify && close.end && close.flow.closed);
        let again = pair_relay_step(close.flow, End, None);
        assert!(!again.complete && !again.notify && !again.end);
    }
}
