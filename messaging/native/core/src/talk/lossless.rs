//! Distribution policy for a call's extra stereo channel. The device owns WebRTC and the audio queue.
use crate::time::{MINUTE, SECOND};
use crate::{calls, wire};
use std::collections::HashMap;

const INITIAL: u32 = 6;
const WINDOW: i64 = 10 * SECOND;

wire! {
    pub struct MusicDrop {
        pub at: i64,
        pub count: i64,
    }
    pub struct MusicListener {
        pub id: String,
        pub wants: bool,
        pub room: bool,
        pub sent: bool,
        pub open: bool,
        pub full: bool,
        pub relayed: bool,
        pub bytes: i64,
        pub dropped: i64,
        pub breaks: u32,
        pub drops: Vec<MusicDrop>,
        pub since: i64,
        pub until: Option<i64>,
        pub relay_since: Option<i64>,
    }
    pub struct MusicReport {
        pub id: String,
        pub open: bool,
        pub bytes: i64,
        pub dropped: i64,
        pub relay: Option<bool>,
    }
    pub struct MusicInstruction {
        pub id: String,
        pub action: String,
        pub why: Option<String>,
    }
    pub struct MusicDistribution {
        pub listeners: Vec<MusicListener>,
        pub cap: u32,
        pub cap_at: Option<i64>,
        pub checked: Option<i64>,
        pub bits: f64,
        pub having: u32,
        pub instructions: Vec<MusicInstruction>,
    }
}

impl MusicListener {
    fn new(id: &str) -> Self {
        Self {
            id: id.into(),
            wants: false,
            room: false,
            sent: false,
            open: false,
            full: false,
            relayed: false,
            bytes: 0,
            dropped: 0,
            breaks: 0,
            drops: Vec::new(),
            since: 0,
            until: None,
            relay_since: None,
        }
    }

    fn rest(&mut self, now: i64) {
        if now.saturating_sub(self.since) > 10 * MINUTE {
            self.breaks = 0;
        }
        self.until = Some(now.saturating_add(MINUTE << self.breaks.min(3)));
        self.breaks = self.breaks.saturating_add(1);
    }

    fn restart(&mut self, now: i64) {
        self.sent = true;
        self.full = false;
        self.since = now;
        self.bytes = 0;
        self.dropped = 0;
        self.drops.clear();
    }

    fn instruction(&self, action: &str, why: Option<&str>) -> MusicInstruction {
        MusicInstruction { id: self.id.clone(), action: action.into(), why: why.map(str::to_owned) }
    }
}

impl MusicDistribution {
    fn peer(&mut self, id: &str) -> &mut MusicListener {
        let i = self.listeners.iter().position(|it| it.id == id).unwrap_or_else(|| {
            self.listeners.push(MusicListener::new(id));
            self.listeners.len() - 1
        });
        &mut self.listeners[i]
    }

    fn look(&mut self, reports: Vec<MusicReport>, now: i64) {
        let values: HashMap<_, _> = reports.iter().map(|it| (it.id.as_str(), it)).collect();
        let mut bytes = 0_i64;
        let mut slow = Vec::new();
        for (i, it) in self.listeners.iter_mut().enumerate() {
            let Some(value) = values.get(it.id.as_str()) else {
                it.open = false;
                continue;
            };
            it.open = value.open;
            bytes = bytes.saturating_add(value.bytes.saturating_sub(it.bytes).max(0));
            it.bytes = value.bytes;
            if value.dropped > it.dropped {
                it.drops.push(MusicDrop { at: now, count: value.dropped.saturating_sub(it.dropped) });
            }
            it.dropped = value.dropped;
            it.drops.retain(|x| now.saturating_sub(x.at) < WINDOW);
            if it.sent && it.drops.iter().fold(0_i64, |n, x| n.saturating_add(x.count)) >= 10 {
                slow.push(i);
            }
            match value.relay {
                Some(true) => {
                    it.relay_since.get_or_insert(now);
                }
                Some(false) => it.relay_since = None,
                None => {}
            }
        }
        if let Some(last) = self.checked.replace(now)
            && now > last
        {
            self.bits = bytes as f64 * 8000.0 / now.saturating_sub(last) as f64;
        }
        // A burst across listeners signals pressure on the sender, not on one receiver.
        match slow.as_slice() {
            [] if self.cap < INITIAL && self.cap_at.is_some_and(|at| now.saturating_sub(at) >= 5 * MINUTE) => {
                self.cap += 1;
                self.cap_at = Some(now);
            }
            [] => {}
            [i] => self.listeners[*i].rest(now),
            _ => {
                let sent = self.listeners.iter().filter(|it| it.sent).count() as u32;
                self.cap = self.cap.min(sent).saturating_sub(1).max(1);
                self.cap_at = Some(now);
                for i in slow {
                    self.listeners[i].drops.clear();
                }
            }
        }
        let resting = |it: &MusicListener| it.until.is_some_and(|until| now < until);
        for it in self.listeners.iter_mut().filter(|it| it.sent) {
            if !it.wants || resting(it) {
                it.sent = false;
                it.since = now;
                self.instructions.push(it.instruction("end", Some(if it.wants { "slow" } else { "off" })));
                continue;
            }
            let relay = it.relay_since.is_some_and(|at| now.saturating_sub(at) >= WINDOW);
            if relay != it.relayed {
                it.relayed = relay;
                self.instructions.push(it.instruction("tell", relay.then_some("relay")));
            }
        }
        let mut direct: Vec<_> = self.listeners.iter_mut().filter(|it| it.sent && it.relay_since.is_none()).collect();
        direct.sort_by_key(|it| it.since);
        while direct.len() > self.cap as usize {
            let it = direct.pop().unwrap();
            it.sent = false;
            it.full = true;
            it.since = now;
            self.instructions.push(it.instruction("end", Some("full")));
        }
        let mut count = direct.len();
        let mut waiting: Vec<_> = self.listeners.iter_mut().filter(|it| !it.sent && it.room && it.wants && !resting(it)).collect();
        waiting.sort_by_key(|it| it.since);
        for it in waiting {
            if count >= self.cap as usize {
                if !it.full {
                    self.instructions.push(it.instruction("tell", Some("full")));
                }
                it.full = true;
            } else {
                it.restart(now);
                count += 1;
                self.instructions.push(it.instruction("begin", None));
            }
        }
    }
}

calls! {
    now {
        /// A call's listener choices, delivery reports and instructions, in device order.
        pub fn music_distribute(state: Option<MusicDistribution>, action: &str, id: &str, on: bool, slow: bool, now: i64, reports: Vec<MusicReport>) -> MusicDistribution {
            let mut state=state.unwrap_or_else(||MusicDistribution{
                listeners:Vec::new(),cap:INITIAL,cap_at:None,checked:None,bits:0.0,having:0,instructions:Vec::new(),
            });
            state.instructions.clear();
            match action {
                "ask"=>state.peer(id).wants=on,
                "offer"=>{
                    let it=state.peer(id);
                    it.restart(now);
                    it.sent=on;
                    it.room=on;
                    it.open=false;
                    it.relay_since=None;
                    it.relayed=false;
                }
                "say"=>if let Some(it)=state.listeners.iter_mut().find(|it|it.id==id) {
                    it.wants=on || slow;
                    if slow && it.sent { it.rest(now); }
                },
                "leave"=>state.listeners.retain(|it|it.id!=id),
                "look"=>state.look(reports,now),
                _=>{}
            }
            state.having=state.listeners.iter().filter(|it|it.sent && it.open && it.relay_since.is_none()).count() as u32;
            state
        }
    }
}
