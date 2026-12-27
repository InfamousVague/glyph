//! Requests that may outlive an open page: reading the phone, saving the
//! previous draft revision, and choosing when a message will be delivered.
use super::rows::{Reaction, Stage};
use crate::text::units;
use crate::{calls, names, wire};
use std::collections::HashMap;

names! {
    pub enum PageReadEvent {
        Asked,
        Begin,
        Received,
        Failed,
        Shown,
    }
    pub enum ScheduleLength {
        Hour,
        Evening,
        Tomorrow,
        Monday,
    }
}
wire! {
    /// Phone-specific fields of a row. Text and files stay in the adapter until it sends the row.
    pub struct PhoneMessageInfo<'a> {
        pub outgoing: bool,
        pub state: &'a str,
        pub kind: &'a str,
        pub via: Option<&'a str>,
        pub notice: Option<&'a str>,
        pub flat: bool,
        pub handed: bool,
        pub address: &'a str,
        pub at: i64,
        pub reactions: Vec<String>,
    }
    pub struct PhoneMessageMarks {
        pub stage: Stage,
        pub flat: bool,
        pub line: bool,
        pub writer: bool,
        pub reactions: Vec<Reaction>,
    }
    pub struct OpenReading {
        pub again: bool,
        pub queued_mark: bool,
        pub reading_mark: bool,
        pub asked: u32,
        pub proceed: bool,
        pub older: bool,
        pub mark: bool,
        pub fail: bool,
    }
    pub struct DraftChanges {
        pub reset: bool,
        pub remember: bool,
        pub wait: Option<u32>,
        pub save: bool,
        pub offer: bool,
    }
    /// A local calendar date followed by an elapsed duration. Across a
    /// clock change, the next morning and 24 hours later can be different.
    pub struct ScheduleChoice {
        pub length: ScheduleLength,
        pub day: u32,
        pub hour: u32,
        pub minute: u32,
        pub after_minutes: u32,
    }
    pub struct SchedulePicker {
        pub days: u32,
        pub hour_step: u32,
        pub minute_step: u32,
        pub ahead: bool,
    }
    pub struct ScheduledBatch {
        pub kind: String,
        pub target: String,
        pub rows: Vec<u32>,
    }
}

calls! {
    now {
        /// The page derives its layout from the route only for rows handed over by the phone.
        /// A message just sent and a map preview already have an explicit layout.
        pub fn chat_phone_marks(message: PhoneMessageInfo<'_>) -> PhoneMessageMarks {
            let PhoneMessageInfo { outgoing, state, kind, via, notice, flat, handed, address, at, reactions } = message;
            let stage = match (outgoing, state) {
                (false, _) => Stage::Came,
                (_, "sending") => Stage::Sending,
                (_, "waiting") => Stage::Waiting,
                (_, "delivered") => Stage::Delivered,
                (_, "read") => Stage::Read,
                (_, "failed") => Stage::Failed,
                _ => Stage::Sent,
            };
            PhoneMessageMarks {
                stage,
                flat: flat || handed && (kind == "net" || via == Some("net")),
                line: crate::recaps::maps::chat_map_notice(notice),
                writer: !outgoing && !address.is_empty(),
                reactions: reactions.into_iter().map(|emoji| Reaction { emoji, by: "?".into(), at, count: 1 }).collect(),
            }
        }
        /// A restarted core was just repopulated, including the row to be deleted.
        pub fn chat_retry_drop(failures: u32) -> bool {
            failures == 1
        }
        /// Overlapping reads collapse to one more. A read mark follows the
        /// replacement when a short response or failure was superseded.
        pub fn chat_reading(
            previous: Option<OpenReading>,
            event: PageReadEvent,
            read: bool,
            closed: bool,
            limit: u32,
            count: u32,
            front: bool,
        ) -> OpenReading {
            use PageReadEvent::*;
            let mut state = previous.unwrap_or(OpenReading {
                again: false,
                queued_mark: false,
                reading_mark: false,
                asked: 0,
                proceed: false,
                older: false,
                mark: false,
                fail: false,
            });
            state.proceed = false;
            state.mark = false;
            state.fail = false;
            match event {
                Asked => {
                    state.again = true;
                    state.queued_mark |= read;
                }
                Begin => {
                    state.proceed = std::mem::take(&mut state.again);
                    state.reading_mark = std::mem::take(&mut state.queued_mark);
                    state.asked = limit;
                }
                Received => {
                    state.proceed = !state.again || state.asked >= limit;
                    if !state.proceed {
                        state.queued_mark |= state.reading_mark;
                    }
                    state.older = count >= state.asked;
                }
                Failed => {
                    state.fail = !state.again;
                    if state.again {
                        state.queued_mark |= state.reading_mark;
                    }
                }
                Shown => state.mark = state.reading_mark && front,
            }
            if closed {
                state.mark = false;
                state.again = false;
                state.proceed = false;
            }
            state
        }
        /// The revision this editor continues, never a different device's new words.
        pub fn draft_copy_at(text: &str, copies: Vec<&str>) -> Option<u32> {
            copies.into_iter().position(|it| it == text).map(|i| i as u32)
        }
        /// A disappearing account invalidates even a pending save. Editing
        /// a sent message never changes the draft waiting behind the edit.
        pub fn draft_changes(enabled: bool, same: bool, editing: bool, changed: bool, empty: bool) -> DraftChanges {
            let save = enabled && same;
            let remember = changed && !editing;
            let wait = (save && remember).then_some(if empty { 0 } else { 450 });
            DraftChanges { reset: !save, remember, wait, save, offer: enabled && !editing && empty }
        }
        pub fn schedule_choices(hour: u32, minute: u32, weekday: u32) -> Vec<ScheduleChoice> {
            use ScheduleLength::*;
            let at = |length, day, hour, minute, after_minutes| ScheduleChoice { length, day, hour, minute, after_minutes };
            let mut times = vec![at(Hour, 0, hour, minute, 60)];
            if hour < 17 {
                times.push(at(Evening, 0, 18, 0, 0));
            }
            times.push(at(Tomorrow, 1, 9, 0, 0));
            if (5..=7).contains(&weekday) {
                // On Sunday, tomorrow morning is already the first Monday.
                times.push(at(Monday, 8 - weekday, 9, 0, if weekday == 7 { 7 * 24 * 60 } else { 0 }));
            }
            times
        }
        pub fn schedule_words(target: bool, text: &str) -> Option<String> {
            let words = units::trim(text);
            (target && !words.is_empty()).then(|| words.to_owned())
        }
        pub fn schedule_picker(now: i64, selected: i64) -> SchedulePicker {
            SchedulePicker { days: 8, hour_step: 1, minute_step: 5, ahead: selected > now }
        }
        /// The feed arrives in time order. Group once per change instead of
        /// making every open composer search it again at each redraw.
        pub fn scheduled_batches(kinds: Vec<String>, targets: Vec<String>) -> Vec<ScheduledBatch> {
            let mut batches: Vec<ScheduledBatch> = vec![];
            let mut by_chat = HashMap::new();
            for (i, (kind, target)) in kinds.into_iter().zip(targets).enumerate() {
                let row = *by_chat.entry((kind.clone(), target.clone())).or_insert(batches.len());
                if row == batches.len() {
                    batches.push(ScheduledBatch { kind, target, rows: vec![] });
                }
                batches[row].rows.push(i as u32);
            }
            batches
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;
    use crate::json::Json;
    fn recordings() -> Json {
        Json::read(include_str!("../../vectors/chat_requests_v1.json")).unwrap()
    }
    #[test]
    fn phone_rows_as_drawn_before_the_move() {
        let cases = Json::read(include_str!("../../vectors/chat_adapters_v1.json")).unwrap();
        for row in cases.get("marks").unwrap().list().unwrap() {
            let flag = |key| row.get(key).unwrap().bool().unwrap();
            let marks = chat_phone_marks(PhoneMessageInfo {
                outgoing: flag("outgoing"),
                state: row.get_str("state").unwrap(),
                kind: row.get_str("kind").unwrap(),
                via: row.get_str("via"),
                notice: Some("call"),
                flat: flag("flat"),
                handed: flag("handed"),
                address: row.get_str("address").unwrap(),
                at: 43,
                reactions: vec!["🎉".into(), "👍".into()],
            });
            assert_eq!(marks.stage, Stage::named(row.get_str("stage").unwrap()).unwrap());
            assert_eq!((marks.flat, marks.writer, marks.line), (flag("draw"), flag("writer"), true));
            assert_eq!(marks.reactions, ["🎉", "👍"].map(|emoji| Reaction { emoji: emoji.into(), by: "?".into(), at: 43, count: 1 }));
        }
        assert!(chat_retry_drop(1));
        assert!(!chat_retry_drop(2));
    }

    #[test]
    fn overlapping_reads() {
        use PageReadEvent::*;
        let examples = recordings();
        for example in examples.get("reads").unwrap().list().unwrap() {
            let flag = |k| example.get(k).unwrap().bool().unwrap();
            let mut state = chat_reading(None, Asked, flag("read"), false, 3, 0, false);
            let (mut asked, mut shown, mut marks) = (vec![], vec![], vec![]);
            let mut limit = 3;
            loop {
                state = chat_reading(Some(state), Begin, false, false, limit, 0, false);
                if !state.proceed {
                    break;
                }
                asked.push(i64::from(state.asked));
                if asked.len() == 1 {
                    if flag("grow") {
                        limit = 6;
                    }
                    if let Some(read) = example.get("other").unwrap().bool() {
                        state = chat_reading(Some(state), Asked, read, false, limit, 0, false);
                    }
                }
                let failed = asked.len() == 1 && flag("fail");
                state = chat_reading(Some(state), if failed { Failed } else { Received }, false, flag("close"), limit, 3, false);
                if state.fail {
                    break;
                }
                if !state.proceed {
                    continue;
                }
                shown.push(i64::from(state.older));
                state = chat_reading(Some(state), Shown, false, false, limit, 3, flag("front"));
                if state.mark {
                    marks.push(asked.len() as i64);
                }
            }
            assert_eq!(state.fail, flag("error"));
            for (key, actual) in [("asked", asked), ("shown", shown), ("marks", marks)] {
                assert_eq!(*example.get(key).unwrap(), Json::from(actual));
            }
        }
    }
    #[test]
    fn remote_draft_changes() {
        let examples = recordings();
        for example in examples.get("sync").unwrap().list().unwrap() {
            let flag = |k| example.get(k).unwrap().bool().unwrap();
            let now = example.get_str("text").unwrap();
            let changes = draft_changes(flag("enabled"), flag("same"), flag("editing"), now != "old", now.is_empty());
            let updated = flag("reset");
            let remembered = if updated { changes.reset } else { changes.remember };
            let last = if remembered { now } else { "old" };
            let delay = changes.wait.filter(|_| !updated);
            let save = (if updated { !changes.reset } else { delay.is_some() }) && changes.save;
            assert_eq!(Some(last), example.get_str("last"));
            assert_eq!(Json::from(delay.into_iter().map(i64::from).collect::<Vec<_>>()), *example.get("delays").unwrap());
            assert_eq!(Json::from(save.then_some(last).into_iter().collect::<Vec<_>>()), *example.get("sent").unwrap());
        }
        assert_eq!(draft_copy_at("a", vec!["b", "a", "a"]), Some(1));
    }
    #[test]
    fn times_across_the_week() {
        let examples = recordings();
        for example in examples.get("times").unwrap().list().unwrap() {
            let number = |k| example.get(k).unwrap().int().unwrap() as u32;
            let times = schedule_choices(number("hour"), number("minute"), number("week"));
            let answers = times
                .into_iter()
                .map(|it| {
                    use ScheduleLength::*;
                    let label = match it.length {
                        Hour => "In 1 hour",
                        Evening => "This evening",
                        Tomorrow => "Tomorrow morning",
                        Monday => "Monday morning",
                    };
                    json!([label, i64::from((it.day * 24 + it.hour) * 60 + it.minute + it.after_minutes)])
                })
                .collect::<Vec<_>>();
            assert_eq!(Json::from(answers), *example.get("answers").unwrap());
        }
        assert_eq!(schedule_words(true, "  yes  ").as_deref(), Some("yes"));
        assert_eq!(schedule_words(true, "  "), None);
        assert_eq!(schedule_words(false, "words"), None);
        assert!(!schedule_picker(20, 20).ahead);
        let batches = scheduled_batches(vec!["text".into(), "inbox".into(), "text".into()], vec!["a".into(), "a".into(), "a".into()]);
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].rows, [0, 2]);
    }
}
