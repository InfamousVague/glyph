//! The listening end of a music connection. An output can change while an
//! offer is on its way. The existing connection is reused if it has room.
use super::controls::{music_ask, music_bar};
use crate::{calls, json, names, wire};

names! {
    pub enum MusicReceiverEvent {
        Forget, Close, Request, Offer, Connected, Lost, Quality, Decoder,
        Inspect, Output, Apply, Finish, Abort,
    }
}

wire! {
    pub struct MusicReceiver {
        pub through: bool, pub heard: bool, pub room: bool, pub mark: Option<String>,
        pub requested: Option<u32>, pub tries: u32,
        pub bar: Option<String>, pub local: Option<String>, pub remote: Option<String>,
        pub looking: bool, pub again: bool,
    }
    pub struct MusicReaction {
        pub receiver: MusicReceiver, pub cancel: bool, pub reconnect: bool, pub changed: bool,
        pub probe: bool, pub recheck: bool, pub take: Option<bool>, pub packet: Option<String>, pub wait: Option<u32>,
    }
    pub struct MusicOutput {
        pub bar: Option<String>, pub headphones: bool, pub asks: bool,
    }
}

impl MusicReceiver {
    fn close(&mut self) {
        self.through = false;
        self.heard = false;
        self.room = false;
        self.mark = None;
        self.remote = None;
        self.local = None;
    }

    fn reply(&self, dj: Option<&str>, wants: bool, slow: bool) -> Option<String> {
        let (to, mark) = (dj?, self.mark.as_deref()?);
        Some(json!({"k":"ll","to":to,"l":mark,"w":i64::from(wants)}).and("s", slow.then_some(1_i64)).to_string())
    }
}

calls! {
    now {
        pub fn music_receiver() -> MusicReceiver {
            MusicReceiver {
                through: false, heard: false, room: false, mark: None, requested: None, tries: 0,
                bar: Some("device".into()), local: None, remote: None, looking: false, again: false,
            }
        }
        pub fn music_output(enabled: bool, output: &str, rate: i64, device: &str, chosen: &str) -> MusicOutput {
            let headphones = !device.is_empty() && chosen == device;
            let asks = enabled && output == "unknown" && !device.is_empty();
            MusicOutput { headphones, asks, bar: music_bar(enabled, output, headphones, rate) }
        }
        pub fn music_reason(receiver: MusicReceiver, player: bool) -> Option<String> {
            if receiver.heard { return None; }
            if !player { return Some("device".into()); }
            receiver.bar.or(receiver.local).or(receiver.remote)
                .or_else(|| (receiver.through && !receiver.room).then(|| "old".to_owned()))
        }
        /// The flag describes the event: a player exists when requesting, a data channel exists
        /// in the offer, or the decoder has started playing. The platform retains the actual handles.
        pub fn music_receive(
            receiver: MusicReceiver, event: MusicReceiverEvent, dj: Option<&str>,
            mark: Option<&str>, reason: Option<&str>, on: bool,
        ) -> MusicReaction {
            use MusicReceiverEvent::*;
            let mut action = MusicReaction {
                receiver, cancel: false, reconnect: false, changed: false,
                probe: false, recheck: false, take: None, packet: None, wait: None,
            };
            let r = &mut action.receiver;
            match event {
                Forget => {
                    r.close();
                    r.tries = 0;
                    action.cancel = true;
                }
                Close => r.close(),
                Request => if let Some(dj) = dj {
                    let ask = music_ask(dj, r.tries, on, r.bar.is_none());
                    r.tries = r.tries.saturating_add(1);
                    r.requested = ask.lossless;
                    action.packet = Some(ask.packet);
                    action.wait = Some(ask.wait);
                    action.probe = on;
                },
                Offer => {
                    r.mark = mark.map(str::to_owned);
                    r.room = on;
                    r.remote = None;
                    r.local = None;
                    action.take = Some(r.bar.is_none());
                    action.recheck = r.requested.is_some_and(|asked| (asked == 1) != r.bar.is_none());
                }
                Connected => {
                    r.through = true;
                    r.tries = 0;
                    action.cancel = true;
                }
                Lost => {
                    r.through = false;
                    // A connection that never got through retains its outstanding backoff.
                    action.reconnect = true;
                }
                Quality => {
                    r.remote = reason.filter(|word| matches!(*word, "slow" | "full" | "relay")).map(str::to_owned);
                    if r.remote.is_none() { r.local = None; }
                }
                Decoder => {
                    r.heard = on;
                    if on { r.local = None; }
                    if let Some(why) = reason {
                        r.local = Some(why.into());
                        action.packet = r.reply(dj, false, why == "slow");
                    }
                }
                Inspect => {
                    // Coalesce speaker changes and timer ticks during an outstanding route query.
                    action.probe = !r.looking;
                    r.again = r.looking;
                    r.looking = true;
                }
                Output => {
                    action.changed = reason != r.bar.as_deref();
                    if action.changed {
                        r.bar = reason.map(str::to_owned);
                        if r.bar.is_none() { r.local = None; }
                    }
                }
                Apply if r.mark.is_some() && dj.is_some() => {
                    let take = r.bar.is_none();
                    action.take = Some(take);
                    if !take { r.heard = false; }
                    if take && !r.room && r.requested == Some(0) {
                        r.tries = 0;
                        action.cancel = true;
                        action.reconnect = true;
                    } else if r.room {
                        action.packet = r.reply(dj, take, false);
                    }
                }
                Apply => {}
                Finish | Abort => {
                    action.probe = event == Finish && r.again;
                    r.looking = action.probe;
                    r.again = false;
                }
            }
            action
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MusicReceiverEvent::*;
    use super::*;
    use crate::json::Json;

    fn tape() -> Json {
        Json::read(include_str!("../../vectors/music_reception_v1.json")).unwrap()
    }

    fn change(r: MusicReceiver, event: MusicReceiverEvent, reason: Option<&str>, on: bool) -> MusicReaction {
        music_receive(r, event, Some("maya"), Some("link"), reason, on)
    }

    #[test]
    fn retries_keep_their_number_until_connected_or_forgotten() {
        let tape = tape();
        let mut state = music_receiver();
        for row in tape.get("request").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let at = change(state, Output, r[1].str(), false);
            assert_eq!(i64::from(at.receiver.tries), r[2].int().unwrap());
            let ask = change(at.receiver, Request, None, r[0].bool().unwrap());
            assert_eq!(ask.wait.map(i64::from), r[3].int());
            assert_eq!(ask.packet, Some(r[4].to_string()));
            let offered = change(ask.receiver, Offer, None, true);
            let lost = change(offered.receiver, Lost, None, false);
            assert!(lost.reconnect && !lost.cancel);
            state = change(lost.receiver, Close, None, false).receiver;
        }
        let connected = change(state.clone(), Connected, None, false);
        assert!(connected.cancel && connected.receiver.through);
        assert_eq!(connected.receiver.tries, 0);
        let forgotten = change(state, Forget, None, false);
        assert!(forgotten.cancel && !forgotten.receiver.through);
        assert_eq!(forgotten.receiver.tries, 0);
    }

    #[test]
    fn changed_output_reuses_the_link_when_there_is_room() {
        let tape = tape();
        for row in tape.get("output").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let answer = music_output(true, r[0].str().unwrap(), r[1].int().unwrap(), r[2].str().unwrap(), r[3].str().unwrap());
            assert_eq!(Some(answer.headphones), r[4].bool());
            assert_eq!(Some(answer.asks), r[5].bool());
            assert_eq!(answer.bar.as_deref(), r[6].str());
        }
        for row in tape.get("outputChange").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let state = MusicReceiver { requested: r[1].int().map(|n| n as u32), bar: r[2].str().map(str::to_owned), tries: 4, ..music_receiver() };
            let offer = change(state, Offer, None, r[0].bool().unwrap());
            assert_eq!(Some(offer.recheck), r[5].bool());
            let applied = change(offer.receiver, Apply, None, false);
            assert_eq!(Some(applied.reconnect), r[3].bool());
            assert_eq!(applied.cancel, applied.reconnect);
            assert_eq!(applied.receiver.tries, if applied.reconnect { 0 } else { 4 });
            assert_eq!(applied.packet, (!r[4].is_null()).then(|| r[4].to_string()));
        }
        let first = change(music_receiver(), Inspect, None, false);
        assert!(first.probe);
        let mut state = first.receiver;
        for _ in 0..12 {
            let more = change(state, Inspect, None, false);
            assert!(!more.probe);
            state = more.receiver;
        }
        let again = change(state, Finish, None, false);
        assert!(again.probe);
        assert!(!change(again.receiver, Finish, None, false).probe);
    }

    #[test]
    fn slow_and_terminal_decoder_failures_keep_their_distinct_packets() {
        for row in tape().get("fallback").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let state = MusicReceiver { bar: None, mark: Some("link".into()), room: true, ..music_receiver() };
            let local = change(state, Decoder, r[0].str(), false);
            assert_eq!(local.packet, Some(r[1].to_string()));
            let remote = change(local.receiver, Quality, Some("full"), false);
            assert_eq!(music_reason(remote.receiver.clone(), true).as_deref(), r[0].str());
            let clear = change(remote.receiver, Quality, Some(""), false);
            assert_eq!(music_reason(clear.receiver, true), None);
        }
    }
}
