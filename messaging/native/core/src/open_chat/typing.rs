//! Who is typing, in the order they began. An indication is never kept.
use crate::running::Core;
use crate::time::SECOND;
use crate::{calls, wire};
use std::collections::HashMap;

const STALE: u64 = (30 * SECOND) as u64;
const WAKE: &str = "chat typing";

#[derive(Default)]
pub(super) struct Typing(HashMap<String, Vec<WhoTypes>>);

wire! {
    pub struct ChatTiming {
        pub life: i64,
        pub every: i64,
        pub stale: i64,
        pub here_life: i64,
        pub here_every: i64,
    }
    pub struct TypingChat {
        pub chat: String,
        pub people: Vec<WhoTypes>,
    }
    pub struct TypingPanel {
        pub chats: Vec<TypingChat>,
        pub wait: Option<i64>,
        pub changed: bool,
    }
    pub struct TypingOutbox {
        pub say: Option<bool>,
        pub last: Option<i64>,
    }
    pub struct WhoTypes {
        pub who: String,
        pub until: i64,
    }
    pub struct TypingSignal {
        pub who: String,
        pub on: bool,
        pub at: Option<i64>,
    }
}

calls! {
    now {
        pub fn chat_timing() -> ChatTiming {
            ChatTiming { life: 6 * SECOND, every: 3 * SECOND, stale: STALE as i64, here_life: 50 * SECOND, here_every: 20 * SECOND }
        }
        /// Presence is reciprocal and respects the account's invisible mode.
        pub fn chat_presence(enabled: bool, mode: &str) -> bool {
            enabled && mode != "invisible"
        }
        pub fn chat_here(allowed: bool, active: bool, tick: bool) -> Option<bool> {
            (allowed != active || tick && allowed).then_some(allowed)
        }
        /// In a synchronous view the host keeps just this snapshot and its one timer handle.
        pub fn typing_panel(chats: Vec<TypingChat>, chat: Option<&str>, signal: Option<TypingSignal>, now: i64, life: i64) -> TypingPanel {
            panel(chats, chat, signal, now, life)
        }
        pub fn typing_names(chats: Vec<TypingChat>, chat: &str, now: i64) -> Vec<String> {
            chats
                .into_iter()
                .find(|group| group.chat == chat)
                .into_iter()
                .flat_map(|it| it.people)
                .filter(|who| who.until > now)
                .map(|who| who.who)
                .collect()
        }
        pub fn typing_composed(text: &str, last: Option<i64>, now: i64) -> TypingOutbox {
            let say = typing_say(!crate::text::units::trim(text).is_empty(), last, now);
            TypingOutbox { say, last: say.map_or(last, |on| on.then_some(now)) }
        }
        /// A chat handed over by a host that reads the typing line synchronously.
        /// Without a new signal this just lets elapsed indications expire.
        pub fn typing_active(people: Vec<WhoTypes>, signal: Option<TypingSignal>, now: i64, life: i64) -> Vec<WhoTypes> {
            let mut people = people;
            heard(&mut people, signal, now, life);
            people
        }
        /// Whether the typing indicator in a composer is due again.
        pub fn typing_say(has_words: bool, last_on: Option<i64>, now: i64) -> Option<bool> {
            match (has_words, last_on) {
                (true, Some(at)) if now.saturating_sub(at) < chat_timing().every => None,
                (false, None) => None,
                _ => Some(has_words),
            }
        }
    }
    turn {
        /// Someone began or stopped typing, or said again that they still are.
        pub fn typing_heard(core: &mut Core, chat: &str, who: &str, on: bool, at: Option<i64>) {
            let people = core.open_chats.typing.0.entry(chat.to_owned()).or_default();
            heard(people, Some(TypingSignal {who: who.to_owned(), on, at}), core.now, chat_timing().life);
            expire(core);
        }
        /// The account or device changed.
        pub fn typing_clear(core: &mut Core) {
            core.open_chats.typing.0.clear();
            core.not_later(WAKE);
        }
    }
    watch {
        /// Those whose indication has not expired.
        pub fn typing_in(core: &Core, chat: &str) -> Vec<String> {
            core.open_chats.typing.0.get(chat).into_iter().flatten().map(|person| person.who.clone()).collect()
        }
    }
}

fn panel(mut chats: Vec<TypingChat>, chat: Option<&str>, signal: Option<TypingSignal>, now: i64, life: i64) -> TypingPanel {
    let changed = if let (Some(chat), Some(signal)) = (chat, signal) {
        let at = chats.iter().position(|group| group.chat == chat).unwrap_or_else(|| {
            chats.push(TypingChat { chat: chat.into(), people: vec![] });
            chats.len() - 1
        });
        let people = &mut chats[at].people;
        let had = people.iter().any(|p| p.who == signal.who);
        let before = people.len();
        heard(people, Some(signal.clone()), now, life);
        !signal.on || people.len() != before || !had && people.iter().any(|p| p.who == signal.who)
    } else {
        let mut changed = false;
        for group in &mut chats {
            let before = group.people.len();
            heard(&mut group.people, None, now, life);
            changed |= group.people.len() != before;
        }
        changed
    };
    chats.retain(|group| !group.people.is_empty());
    let first = chats.iter().flat_map(|it| &it.people).map(|p| p.until).min();
    let wait = first.map(|at| if at < now { 0 } else { at.saturating_sub(now).saturating_add(20) });
    TypingPanel { chats, changed, wait }
}

fn heard(people: &mut Vec<WhoTypes>, signal: Option<TypingSignal>, now: i64, life: i64) {
    people.retain(|person| person.until > now);
    if let Some(TypingSignal { who, on, at }) = signal {
        if !on {
            people.retain(|person| person.who != who);
        } else if at.is_none_or(|at| now.abs_diff(at) <= STALE) && life > 0 {
            let until = now.saturating_add(life);
            if let Some(person) = people.iter_mut().find(|person| person.who == who) {
                person.until = until;
            } else {
                people.push(WhoTypes { who, until });
            }
        }
    }
}

fn expire(core: &mut Core) {
    let now = core.now;
    let mut wake = None;
    core.open_chats.typing.0.retain(|_, people| {
        people.retain(|person| person.until > now);
        wake = people.iter().map(|person| person.until).chain(wake).min();
        !people.is_empty()
    });
    match wake {
        Some(at) => core.later(WAKE, at.saturating_sub(now), expire),
        None => core.not_later(WAKE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::running::tests::Device;
    #[test]
    fn typing_and_presence_recordings() {
        use crate::json::Json;
        let fixture = Json::read(include_str!("../../vectors/chat_decisions_v1.json")).unwrap();
        let mut chats = vec![];
        let mut notices = 0;
        for example in fixture.get("typing").unwrap().list().unwrap() {
            let now = example.get("time").unwrap().int().unwrap();
            let signal = TypingSignal { who: example.get_str("id").unwrap().into(), on: example.get("on").unwrap().bool().unwrap(), at: None };
            let response = typing_panel(chats, example.get_str("chat"), Some(signal), now, chat_timing().life);
            chats = response.chats;
            notices += i64::from(response.changed);
            for chat in ["x", "y"] {
                assert_eq!(Json::from(typing_names(chats.clone(), chat, now)), *example.get(chat).unwrap());
            }
            assert_eq!(Some(notices), example.get("notices").unwrap().int());
        }
        let mut active = false;
        let said = [false, true, true, false, false, true, false, false]
            .into_iter()
            .filter_map(|may| {
                let say = chat_here(may, active, false);
                active = may;
                say
            })
            .collect::<Vec<_>>();
        assert_eq!(Json::from(said), *fixture.get("here").unwrap());
        assert_eq!(chat_here(true, true, true), Some(true));
        assert_eq!(chat_here(false, true, true), Some(false));
        assert!(!chat_presence(true, "invisible"));
    }
    #[test]
    fn repeated_signals_keep_the_order_and_expire() {
        let mut device = Device::new([]);
        device.now = 100_000;
        device.turn(|core| {
            typing_heard(core, "a", "late", true, Some(60_000));
            typing_heard(core, "a", "first", true, None);
            typing_heard(core, "a", "second", true, None);
        });
        device.now += 3 * SECOND;
        device.turn(|core| typing_heard(core, "a", "first", true, None));
        assert_eq!(typing_in(&device.core, "a"), ["first", "second"]);
        device.now += 3 * SECOND;
        device.turn(|_| ());
        assert_eq!(typing_in(&device.core, "a"), ["first"]);
        device.turn(typing_clear);
        assert!(typing_in(&device.core, "a").is_empty());
    }
}
