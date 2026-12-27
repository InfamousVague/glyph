//! One account's sign-in helpers and connection checks. Only the earliest of the three wakes needs a device timer.
use super::checks::{self, Answer, Checks, Do};
use super::exchanges::{Approval, Asks, Codes, LetIn, Show, Telegram};
use super::switches::Switches;
use crate::json::Json;
use crate::{calls, names, wire};

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Help {
    pub approval: Approval,
    pub codes: Codes,
    pub checks: Checks,
    // The system clock can lag the timer that fired (notably on a simulated device).
    #[serde(default)]
    floor: i64,
}

pub enum Action {
    Telegram(LetIn),
    Computer(Show),
    Connection(Do),
}

impl Help {
    pub fn new(was_in: &str, in_on: &str, draws: bool, name: &str) -> Self {
        Self { approval: Approval::new(was_in, in_on), codes: Codes::new(draws, name), checks: Checks::default(), floor: 0 }
    }

    #[cfg(test)]
    pub fn changed(&mut self, telegram: Telegram, networks: &[String], now: i64) {
        self.approval.telegram = telegram;
        self.approval.changed();
        self.checks.signed_in(networks, now);
    }

    /// Messages already opened by the account's own device listener.
    pub fn heard(&mut self, kind: &str, body: &Json, now: i64) {
        match kind {
            Approval::KIND => self.approval.heard(body),
            Codes::KIND => self.codes.heard(body, now),
            _ => {}
        }
    }

    pub fn wake(&self) -> Option<i64> {
        [self.approval.wake(), self.codes.wake(), self.checks.wake()].into_iter().flatten().min()
    }

    pub fn tick(&mut self, now: i64) {
        self.approval.tick(now);
        self.codes.tick(now);
        self.checks.tick(now);
    }

    pub fn todo(&mut self) -> Vec<Action> {
        self.approval
            .todo()
            .into_iter()
            .map(Action::Telegram)
            .chain(self.codes.todo().into_iter().map(Action::Computer))
            .chain(self.checks.todo().into_iter().map(Action::Connection))
            .collect()
    }
}

// These helpers also answer immediately when an account packet arrives or a screen closes.
// The host holds one opaque continuation in memory, never in the account's persistent settings.
names! {
    pub enum HelpEvent {
        Wake, TelegramChanged, TelegramSay, TelegramRead, TelegramHeard, TelegramSent, TelegramBegun, TelegramLink,
        CodeHeard, CodeShow, CodeRefresh, CodeClose, CodeEnd, CodeSent,
        Follow, SignedIn, Seen, Look, Check, Said, Answered, Begun, Forget,
    }
    pub enum HelpTask {
        Remember, Say, SayLink, SwitchOn, AskLink, Approve, Display, AskComputer, TellComputer,
        Ping, Slept, Reconnect, Update,
    }
}

wire! {
    pub struct HelpInput<'a> {
        pub memory: &'a [u8],
        pub event: HelpEvent,
        pub now: i64,
        pub telegram: Option<HelpTelegram>,
        pub screen: Option<HelpScreen>,
        pub networks: Option<Vec<String>>,
        pub id: &'a str,
        pub body: &'a str,
        pub yes: bool,
        pub number: u32,
        pub answer: Option<HelpAnswer>,
    }
    pub struct HelpJob {
        pub task: HelpTask,
        pub id: String,
        pub body: String,
        pub number: u32,
        pub manual: bool,
    }
    pub struct HelpTelegram {
        pub ready: bool,
        pub signing_in: bool,
        pub step: String,
        pub wanted: bool,
        pub previous: bool,
        pub name: Option<String>,
    }
    pub struct HelpScreen {
        pub draws: bool,
        pub name: String,
    }
    pub struct HelpRoute {
        pub kind: String,
        pub room: String,
        pub ack: bool,
        pub relay: bool,
    }
    pub struct HelpComputer {
        pub kind: String,
        pub patience: i64,
        pub forgotten: i64,
    }
    pub struct HelpCode {
        pub id: String,
        pub service: String,
        pub code: String,
        pub from: String,
    }
    pub struct HelpAnswer {
        pub connected: bool,
        pub answered: bool,
        pub heard: Option<i64>,
        pub took: Option<i64>,
        pub held: Option<String>,
        pub phone_idle: bool,
        pub out: Vec<String>,
    }
    pub struct HelpLink {
        pub id: String,
        pub standing: u32,
        pub answer: Option<HelpAnswer>,
        pub checked: Option<i64>,
        pub checking: bool,
    }
    pub struct HelpStep {
        pub memory: Vec<u8>,
        pub jobs: Vec<HelpJob>,
        pub shown: Option<HelpCode>,
        pub on: Option<String>,
        pub asking: bool,
        pub links: Vec<HelpLink>,
        pub wake: Option<i64>,
        pub wait_ms: Option<i64>,
    }
    pub struct HelpChoice {
        pub wanted: bool,
        pub was_in: bool,
        pub keep: Option<String>,
    }
}

impl From<Answer> for HelpAnswer {
    fn from(a: Answer) -> Self {
        Self { connected: a.connected, answered: a.answered, heard: a.heard, took: a.took, held: a.held, phone_idle: a.phone_idle, out: a.out }
    }
}

impl From<HelpAnswer> for Answer {
    fn from(a: HelpAnswer) -> Self {
        Self { connected: a.connected, answered: a.answered, heard: a.heard, took: a.took, held: a.held, phone_idle: a.phone_idle, out: a.out }
    }
}

impl Help {
    fn time(&mut self, event: HelpEvent, clock: i64) -> i64 {
        if event == HelpEvent::Wake
            && let Some(deadline) = self.wake()
        {
            self.floor = deadline;
        }
        clock.max(self.floor)
    }

    fn finish(&mut self, now: i64) -> HelpStep {
        use HelpTask as Task;
        let mut jobs = Vec::new();
        let mut remembered = false;
        for action in self.todo() {
            let mut job = HelpJob { task: Task::Update, id: String::new(), body: String::new(), number: 0, manual: false };
            job.task = match action {
                Action::Telegram(LetIn::Keep(_, _)) if remembered => continue,
                Action::Telegram(LetIn::Keep(_, _)) => {
                    remembered = true;
                    Task::Remember
                }
                Action::Telegram(LetIn::Say(body)) => {
                    job.body = body.to_string();
                    Task::Say
                }
                Action::Telegram(LetIn::SayLink(body)) => {
                    job.body = body.to_string();
                    Task::SayLink
                }
                Action::Telegram(LetIn::Begin) => Task::SwitchOn,
                Action::Telegram(LetIn::AskLink) => Task::AskLink,
                Action::Telegram(LetIn::Approve(link)) => {
                    job.body = link;
                    Task::Approve
                }
                Action::Computer(Show::Ask(body)) => {
                    job.id = body.get_str("id").unwrap_or_default().into();
                    job.body = body.to_string();
                    Task::AskComputer
                }
                Action::Computer(Show::Say(body)) => {
                    job.body = body.to_string();
                    Task::TellComputer
                }
                Action::Computer(Show::Changed) => Task::Display,
                Action::Connection(Do::Ask { id, number, by_hand }) => {
                    job.id = id;
                    job.number = number;
                    job.manual = by_hand;
                    Task::Ping
                }
                Action::Connection(Do::Slept(id)) => {
                    job.id = id;
                    Task::Slept
                }
                Action::Connection(Do::Begin(id)) => {
                    job.id = id;
                    Task::Reconnect
                }
                Action::Connection(Do::Changed) => Task::Update,
            };
            jobs.push(job);
        }
        let links = self
            .checks
            .ids()
            .map(|id| {
                let answer = self.checks.answer(id);
                HelpLink {
                    id: id.into(),
                    standing: self.checks.stands(id, now) as u32,
                    checking: self.checks.asking(id),
                    checked: answer.and_then(|(_, checked)| checked),
                    answer: answer.map(|(reply, _)| reply.clone().into()),
                }
            })
            .collect();
        let shown = self.codes.shown().map(|code| HelpCode {
            id: code.id.clone(),
            service: code.service.clone(),
            code: code.code.clone(),
            from: code.from.clone(),
        });
        let wake = self.wake();
        HelpStep {
            memory: serde_json::to_vec(self).unwrap_or_default(),
            jobs,
            links,
            shown,
            on: self.codes.on().map(str::to_owned),
            asking: self.codes.asking(),
            wake,
            wait_ms: wake.map(|at| at.saturating_sub(now)),
        }
    }
}

calls! {
    now {
        /// Sign-in assistance goes to the account's other devices that are
        /// here now. A device using its paired phone does not send on this room.
        pub fn help_route(own: bool, computer: bool) -> Option<HelpRoute> {
            let kind = if computer { Codes::KIND } else { Approval::KIND };
            own.then(|| HelpRoute { kind: kind.into(), room: "live".into(), ack: false, relay: false })
        }
        pub fn help_computer() -> HelpComputer {
            HelpComputer {
                kind: Codes::KIND.into(), patience: super::exchanges::PATIENCE, forgotten: super::exchanges::FORGOTTEN,
            }
        }
        /// A computer accepts a code only from an authenticated device of this account.
        pub fn help_code_from(sealed: bool, own: bool, me: Option<&str>, peer: &str, kind: &str) -> bool {
            sealed && own && me == Some(peer) && kind == Codes::KIND
        }
        pub fn sign_in_network(interfaces: Vec<&str>) -> bool {
            interfaces.into_iter().any(checks::is_network)
        }
        pub fn sign_in_wait(begins: u32) -> i64 {
            checks::begin_after(begins)
        }
        pub fn sign_in_answer(raw: &str, status: bool) -> HelpAnswer {
            Answer::read(&Json::read(raw).unwrap_or_default(), status).into()
        }
        pub fn sign_in_choice(can: bool, off: bool, on: i64, syncing: bool, was: bool, saved: &str, remember: bool) -> HelpChoice {
            let then = saved.parse::<i64>().ok();
            HelpChoice {
                wanted: can && on > if off { Switches::SEED_ON } else { 0 },
                was_in: was && then.is_none_or(|value| on <= value),
                keep: (syncing && (remember && then != Some(on) || was && then.is_none())).then(|| on.to_string()),
            }
        }
        pub fn sign_in_step(input: HelpInput) -> HelpStep {
            let HelpInput { memory, event, now, telegram, screen, networks, id, body, yes, number, answer } = input;
            use HelpEvent as Event;
            let mut help = serde_json::from_slice::<Help>(memory).unwrap_or_else(|_| {
                let mut first = Help::new("", "", false, "");
                first.checks.online = true;
                first
            });
            let now = help.time(event, now);
            if let Some(tg) = telegram {
                let asks = match tg.step.as_str() {
                    "none" => Asks::Nothing,
                    "phone" => Asks::Number,
                    "elsewhere" => Asks::Elsewhere,
                    _ => Asks::More,
                };
                let state = Telegram {
                    ready: tg.ready, signing_in: tg.signing_in, asks, can: tg.wanted, off_by_hand: false, on: Some(1),
                };
                help.approval.context(tg.name.as_deref(), state, tg.previous);
            }
            if let Some(screen) = screen { help.codes.device(screen.draws, &screen.name); }
            if let Some(connected) = &networks {
                help.checks.follow(connected, now, event == Event::SignedIn);
            } else if matches!(event, Event::Said | Event::Check) {
                help.checks.ensure(id);
            }
            match event {
                Event::Wake => help.tick(now),
                Event::TelegramChanged => help.approval.changed(),
                Event::TelegramSay => help.approval.say(),
                Event::TelegramRead => help.approval.read(),
                Event::TelegramHeard => help.heard(Approval::KIND, &Json::read(body).unwrap_or_default(), now),
                Event::TelegramSent => help.approval.sent(yes, now),
                Event::TelegramBegun if yes => help.approval.begun(now),
                Event::TelegramBegun => help.approval.interrupted(),
                Event::TelegramLink => help.approval.link(yes.then_some(body)),
                Event::CodeHeard => help.heard(Codes::KIND, &Json::read(body).unwrap_or_default(), now),
                Event::CodeShow => help.codes.show(id, body, now),
                Event::CodeRefresh => help.codes.refresh(body),
                Event::CodeClose => help.codes.put_away(),
                Event::CodeEnd => help.codes.end(),
                Event::CodeSent => help.codes.confirmed(id, yes),
                Event::Follow | Event::Seen => help.checks.seen(yes, now),
                Event::SignedIn => {}
                Event::Look => help.checks.look(now),
                Event::Check => help.checks.check(id, yes, now),
                Event::Said => help.checks.said(id, yes, now),
                Event::Answered => {
                    help.checks.online = yes;
                    help.checks.answered(number, answer.map(Answer::from), now);
                }
                Event::Begun => help.checks.begun(id, now),
                Event::Forget => help.checks.forget(id),
            }
            help.finish(now)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sign_ins::checks::Answer;

    /// Captured with a local room stand-in, including the v0.16.6 Telegram route.
    #[test]
    fn sign_in_room_requests_are_for_live_devices() {
        for (computer, kind) in [(true, "code-mine"), (false, "telegram-mine")] {
            assert!(help_route(false, computer).is_none());
            let route = help_route(true, computer).unwrap();
            assert_eq!((route.kind.as_str(), route.room.as_str(), route.ack, route.relay), (kind, "live", false, false));
        }
    }

    #[test]
    fn computer_only_hears_its_own_account() {
        let info = help_computer();
        let kind = info.kind.as_str();
        assert_eq!((kind, info.patience, info.forgotten), ("code-mine", 6000, 180000));
        assert!(help_code_from(true, true, Some("a"), "a", kind));
        assert!(!help_code_from(false, true, Some("a"), "a", kind));
        assert!(!help_code_from(true, false, Some("a"), "a", kind));
        assert!(!help_code_from(true, true, Some("a"), "b", kind));
        assert!(!help_code_from(true, true, None, "b", kind));
        assert!(!help_code_from(true, true, Some("a"), "a", "other"));
    }

    #[test]
    fn a_timer_is_authoritative_when_the_device_clock_lags() {
        let mut help = Help::new("", "", false, "phone");
        help.codes.show("signal", "sgnl://linkdevice?test", 10);
        let first = help.finish(10);
        assert_eq!((first.wake, first.wait_ms), (Some(6010), Some(6000)));
        let mut help: Help = serde_json::from_slice(&first.memory).unwrap();
        let now = help.time(HelpEvent::Wake, 20);
        help.tick(now);
        assert!(!help.codes.asking());
        assert_eq!(help.time(HelpEvent::CodeShow, 30), 6010);
        assert_eq!(help.time(HelpEvent::Seen, 7000), 7000);
    }

    fn healthy() -> Option<Answer> {
        Some(Answer { connected: true, answered: true, ..Answer::default() })
    }

    #[test]
    fn wake_moves_from_approval_to_display_to_connection() {
        let mut help = Help::new("", "", false, "phone");
        help.changed(Telegram { ready: true, ..Telegram::default() }, &["work".into()], 0);
        help.approval.sent(false, 0);
        help.codes.show("signal", "sgnl://linkdevice?example", 0);
        let actions = help.todo();
        assert!(actions.iter().any(|a| matches!(a, Action::Connection(Do::Ask { .. }))));
        assert!(actions.iter().any(|a| matches!(a, Action::Computer(Show::Ask(_)))));
        assert!(help.todo().is_empty());
        assert_eq!(help.wake(), Some(5000));
        help.tick(4999);
        assert!(help.todo().is_empty());
        help.tick(5000);
        assert!(matches!(help.todo().as_slice(), [Action::Telegram(LetIn::Say(_))]));
        assert_eq!(help.wake(), Some(6000));
        help.tick(6000);
        assert!(!help.codes.asking());
        assert_eq!(help.wake(), Some(45000));
        help.checks.signed_in(&[], 6001);
        assert_eq!(help.wake(), None);
    }

    #[test]
    fn a_new_sign_in_drops_the_old_check_and_spaces_manual_requests() {
        let mut help = Help::new("", "", false, "");
        help.checks.online = true;
        let networks = ["work".into()];
        let ask = |h: &mut Help| {
            h.todo().into_iter().find_map(|action| match action {
                Action::Connection(Do::Ask { number, by_hand, .. }) => Some((number, by_hand)),
                _ => None,
            })
        };
        help.changed(Telegram::default(), &networks, 0);
        let (first, _) = ask(&mut help).unwrap();
        help.changed(Telegram::default(), &[], 1);
        help.changed(Telegram::default(), &networks, 2);
        let (second, _) = ask(&mut help).unwrap();
        help.checks.answered(first, healthy(), 3);
        assert!(help.checks.asking("work"));
        help.checks.answered(second, healthy(), 4);
        assert!(!help.checks.asking("work"));
        let cases = Json::read(include_str!("../../vectors/signin_timing_v1.json")).unwrap();
        for case in cases.get("manual").unwrap().list().unwrap() {
            let row = case.list().unwrap();
            let now = 4 + row[0].int().unwrap();
            help.checks.check("work", true, now);
            let sent = ask(&mut help);
            assert_eq!(sent.is_some(), row[1].bool().unwrap());
            if let Some((number, manual)) = sent {
                assert!(manual);
                help.checks.answered(number, healthy(), now);
            }
        }
    }
}
