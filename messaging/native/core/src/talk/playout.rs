//! A lossless connection alongside the call's Opus. The device holds the PCM, writes
//! it to the player and reports what is left. All positions count stereo frames.
use super::media::{DRIFT_MOST, DRIFT_NEAR, correction};
use crate::{calls, names, wire};

const RATE: i64 = 48_000;
const START: i64 = RATE * 6 / 10;
const MOST: i64 = RATE * 2;
const LOW: i64 = RATE * 12 / 100;
const STRIKES: usize = 3;
const WINDOW: i64 = 60_000_000; // microseconds
const CHUNKS: usize = 5;
const BYTES: i64 = 48 * 1024;

names! {
    pub enum MusicBufferEvent { Data, Corrupt, Broken, Unsupported, Play, Pause, Opened, Ready, Failed, Report, Low, Close }
}

wire! {
    pub struct MusicStereo {
        pub frames: u32, pub peak: f64, pub pcm: Vec<u8>, pub discard: u32,
    }
    pub struct MusicMeterStep { pub discard: u32, pub silent: bool }
    pub struct MusicThresholds {
        pub start: i64, pub most: i64, pub proving: i64, pub gap: i64, pub low: i64,
        pub drift_most: i64, pub drift_near: i64, pub strikes: u32, pub window: i64,
        pub chunks: u32, pub bytes: i64,
    }
    pub struct MusicBuffer {
        pub playing: bool, pub paused: bool, pub opening: bool, pub opened: bool,
        pub closed: bool, pub priming: bool, pub heard: bool,
        pub next: Option<i64>, pub held: i64, pub waiting: i64, pub flying: i64,
        pub dry: i64, pub given: i64, pub fill: Option<f64>, pub adjust: i32,
        pub troubles: Vec<i64>, pub broken: i64, pub gaps: i64, pub repeats: i64, pub evened: i64,
    }
    pub struct MusicPlayback {
        pub buffer: MusicBuffer,
        pub restart: bool, pub clear: bool, pub hold: bool, pub flush: bool,
        pub open: bool, pub silence: bool, pub close: bool,
        pub gap: i64, pub write: bool, pub watch: Option<i64>, pub hear: Option<bool>, pub why: Option<String>,
    }
    pub struct MusicOutbox {
        pub sent: i64, pub bytes: i64, pub dropped: i64, pub waiting: i64, pub asking: bool,
    }
    pub struct MusicBatch {
        pub outbox: MusicOutbox, pub send: u32, pub discard: u32, pub ask: bool,
    }
}

impl MusicPlayback {
    fn new(buffer: MusicBuffer) -> Self {
        Self {
            buffer,
            restart: false,
            clear: false,
            hold: false,
            flush: false,
            open: false,
            silence: false,
            close: false,
            gap: 0,
            write: false,
            watch: None,
            hear: None,
            why: None,
        }
    }

    fn hear(&mut self, on: bool) {
        if self.buffer.heard != on {
            self.buffer.heard = on;
            self.hear = Some(on);
        }
    }

    fn end(&mut self, why: Option<&str>) {
        self.hear(false);
        self.buffer.closed = true;
        self.buffer.held = 0;
        self.close = self.buffer.opened;
        self.why = why.map(str::to_owned);
    }

    // Pause and resume may empty the player any number of times without a penalty.
    fn trouble(&mut self, now: i64, quiet: bool) {
        self.hear(false);
        self.buffer.given = 0;
        if quiet {
            return;
        }
        self.buffer.troubles.retain(|&at| now.saturating_sub(at) < WINDOW);
        self.buffer.troubles.push(now);
        if self.buffer.troubles.len() >= STRIKES {
            self.end(Some("slow"));
        }
    }

    fn restart(&mut self, clear: bool) {
        self.restart = true;
        self.clear = clear;
        let b = &mut self.buffer;
        b.priming = true;
        b.given = 0;
        b.fill = None;
        b.adjust = 0;
        b.held = 0;
        if clear {
            b.next = None;
            b.waiting = 0;
        }
    }

    // The held chunks are issued in order, with no wait between platform writes.
    fn begin(&mut self) {
        let b = &mut self.buffer;
        if b.held < START || b.opening {
            return;
        }
        if !b.opened {
            b.opening = true;
            self.open = true;
            return;
        }
        b.priming = false;
        b.given = b.held;
        b.flying += b.held;
        b.held = 0;
        b.fill = None;
        b.dry = -1;
        b.paused = !b.playing;
        self.flush = true;
    }

    fn piece(&mut self, at: i64, frames: i64, corrupt: bool, now: i64) {
        let b = &mut self.buffer;
        if b.playing {
            b.paused = false;
        }
        let gap = at.saturating_sub(b.next.unwrap_or(at));
        if gap < 0 {
            b.repeats += 1;
            return;
        }
        if b.waiting.saturating_add(b.flying).saturating_add(b.held).saturating_add(frames) > MOST {
            self.restart(true);
            self.trouble(now, false);
            return;
        }
        if corrupt {
            b.broken += 1;
            self.trouble(now, false);
            return;
        }
        if gap > 0 {
            b.gaps += 1;
            self.trouble(now, false);
            if self.buffer.closed {
                return;
            }
            if gap > RATE {
                self.restart(true);
            } else if !self.buffer.priming {
                self.gap = gap;
            }
        }
        let b = &mut self.buffer;
        b.next = Some(at.saturating_add(frames));
        if b.priming {
            b.held += frames;
            self.hold = true;
            self.begin();
        } else {
            b.adjust = b.fill.map_or(0, |fill| correction(b.adjust, fill - START as f64));
            if b.adjust != 0 {
                b.evened += 1;
            }
            let count = self.gap + frames - i64::from(b.adjust);
            b.given += count;
            b.flying += count;
            self.write = true;
        }
    }

    fn report(&mut self, frames: i64, waiting: i64, dry: i64, now: i64) {
        let b = &mut self.buffer;
        b.flying = (b.flying - frames).max(0);
        if b.priming {
            return;
        }
        let ran = b.dry >= 0 && dry > b.dry;
        b.dry = dry;
        b.waiting = waiting;
        if ran {
            self.restart(false);
            self.trouble(now, self.buffer.paused);
            return;
        }
        let left = waiting.saturating_add(b.flying);
        let fill = left as f64;
        b.fill = Some(b.fill.map_or(fill, |old| old + (fill - old) * 0.02));
        self.watch = Some(left.saturating_sub(LOW).max(0).saturating_mul(1000) / RATE);
        if b.given.saturating_sub(left) >= RATE {
            self.hear(true);
        }
    }
}

calls! {
    now {
        pub fn music_samples(pcm: &[u8]) -> Vec<i16> {
            pcm.chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])).collect()
        }
        pub fn music_stereo(samples: Vec<i16>, peaks: u32) -> MusicStereo {
            let frames = (samples.len() / 2) as u32;
            let mut peak = 0;
            let mut pcm = Vec::with_capacity(samples.len() * 2);
            for sample in samples {
                peak = peak.max(sample.unsigned_abs());
                pcm.extend_from_slice(&sample.to_le_bytes());
            }
            MusicStereo {
                frames, peak: f64::from(peak) / 32768.0, pcm,
                discard: peaks.saturating_sub(199),
            }
        }
        pub fn music_meter_at(written: i64, buffer: MusicBuffer, ends: Vec<i64>) -> MusicMeterStep {
            let at = written.saturating_sub(buffer.waiting).saturating_sub(buffer.flying);
            let discard = ends.iter().take(ends.len().saturating_sub(1)).take_while(|&&end| end < at).count();
            MusicMeterStep { discard: discard as u32, silent: buffer.priming || ends.is_empty() }
        }
        pub fn music_invalid(version: Option<u32>) -> MusicBufferEvent {
            if version.is_some_and(|v| v != 1) { MusicBufferEvent::Unsupported } else { MusicBufferEvent::Broken }
        }
        pub fn music_sink(buffer: MusicBuffer, silent: bool, closing: bool) -> Option<bool> {
            (buffer.opened && (!buffer.closed || closing)).then_some(silent || !buffer.heard)
        }
        pub fn music_thresholds() -> MusicThresholds {
            MusicThresholds {
                start: START, most: MOST, proving: RATE, gap: RATE, low: LOW,
                drift_most: DRIFT_MOST, drift_near: DRIFT_NEAR, strikes: STRIKES as u32,
                window: WINDOW, chunks: CHUNKS as u32, bytes: BYTES,
            }
        }
        pub fn music_buffer() -> MusicBuffer {
            MusicBuffer {
                playing: true, paused: false, opening: false, opened: false, closed: false, priming: true, heard: false,
                next: None, held: 0, waiting: 0, flying: 0, dry: -1, given: 0, fill: None, adjust: 0,
                troubles: vec![], broken: 0, gaps: 0, repeats: 0, evened: 0,
            }
        }
        /// One device event. A report carries the size of the write it answers, in frames.
        pub fn music_playout(
            buffer: MusicBuffer, event: MusicBufferEvent, now: i64,
            at: i64, frames: u32, waiting: i64, dry: i64,
        ) -> MusicPlayback {
            use MusicBufferEvent::*;
            let mut action = MusicPlayback::new(buffer);
            if action.buffer.closed {
                // An open that completed after this listener stopped still owns a platform handle.
                action.close = event == Opened;
                return action;
            }
            match event {
                Data | Corrupt => action.piece(at, i64::from(frames), event == Corrupt, now),
                Broken => {
                    action.buffer.broken += 1;
                    action.trouble(now, false);
                }
                Unsupported => action.end(Some("version")),
                Pause => {
                    action.buffer.playing = false;
                    action.buffer.paused = true;
                }
                Play => action.buffer.playing = true,
                Opened => {
                    action.buffer.opening = false;
                    action.buffer.opened = true;
                    action.silence = true;
                }
                Ready => action.begin(),
                Failed => action.end(Some("sink")),
                Report => action.report(i64::from(frames), waiting, dry, now),
                Low if !action.buffer.priming => {
                    action.restart(false);
                    action.trouble(now, action.buffer.paused || !action.buffer.playing);
                }
                Low => {}
                Close => action.end(None),
            }
            action
        }

        /// The host holds the chunks. Only their lengths cross the boundary. Keep the newest
        /// five after draining whole chunks, and allow only one buffered-amount query at a time.
        pub fn music_batch(
            previous: Option<MusicOutbox>, sizes: Vec<u32>, open: bool, allowed: bool, push: bool, buffered: Option<i64>,
        ) -> MusicBatch {
            let mut outbox = previous.unwrap_or(MusicOutbox { sent: 0, bytes: 0, dropped: 0, waiting: 0, asking: false });
            let (mut send, mut discard, mut ask) = (0, 0, false);
            if !push {
                outbox.asking = false;
                if let Some(n) = buffered { outbox.waiting = n; }
            }
            if open && allowed && (push || buffered.is_some()) {
                for size in &sizes {
                    let next = outbox.waiting.saturating_add(i64::from(*size));
                    if next > BYTES { break; }
                    outbox.waiting = next;
                    outbox.sent += 1;
                    outbox.bytes += i64::from(*size);
                    send += 1;
                }
                if push {
                    discard = (sizes.len() - send).saturating_sub(CHUNKS);
                    outbox.dropped += discard as i64;
                    ask = !outbox.asking;
                    outbox.asking = true;
                }
            } else if push {
                discard = sizes.len();
            }
            MusicBatch { outbox, send: send as u32, discard: discard as u32, ask }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MusicBufferEvent::*;
    use super::*;
    use crate::json::Json;

    fn recording() -> Json {
        Json::read(include_str!("../../vectors/music_playout_v1.json")).unwrap()
    }

    fn event(b: MusicBuffer, what: MusicBufferEvent) -> MusicPlayback {
        music_playout(b, what, 0, 0, 0, 0, 0)
    }

    #[test]
    fn one_open_then_one_flush_and_a_second_of_proof() {
        let tape = recording();
        let mut b = music_buffer();
        for n in 1..=16 {
            let action = music_playout(b, Data, 0, (n - 1) * 1920, 1920, 0, 0);
            assert!(action.hold && !action.flush && !action.write);
            b = action.buffer;
            if n >= 14 {
                let r = tape.get("prime").unwrap().list().unwrap()[(n - 14) as usize].list().unwrap();
                assert_eq!((Some(n), Some(b.held), Some(action.open)), (r[0].int(), r[1].int(), r[2].bool()));
            }
        }
        let opened = event(b, Opened);
        assert!(opened.silence && !opened.flush);
        let ready = event(opened.buffer, Ready);
        assert!(ready.flush);
        assert_eq!((ready.buffer.held, ready.buffer.flying, ready.buffer.given), (0, 30720, 30720));
        for row in tape.get("timers").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let report = music_playout(ready.buffer.clone(), Report, 0, 0, 30720, r[0].int().unwrap(), 0);
            assert_eq!(report.watch, r[1].int());
        }
        for row in tape.get("proof").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let b = MusicBuffer { given: r[0].int().unwrap() + 30000, ..ready.buffer.clone() };
            let report = music_playout(b, Report, 0, 0, 28800, 28080, 0);
            assert_eq!(Some(report.buffer.heard), r[1].bool());
        }
    }

    #[test]
    fn hold_silence_or_start_again_and_expire_strikes_at_a_minute() {
        let tape = recording();
        for row in tape.get("gaps").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let b = MusicBuffer { priming: false, opened: true, heard: true, next: Some(100000), ..music_buffer() };
            let action = music_playout(b, Data, 0, 100000 + r[0].int().unwrap(), 1920, 0, 0);
            assert_eq!(Some(action.buffer.repeats), r[1].int());
            assert_eq!(Some(action.buffer.gaps), r[2].int());
            assert_eq!(Some(action.gap), r[3].int());
            assert_eq!(Some(action.clear), r[4].bool());
            assert_eq!(action.hear, (action.buffer.gaps > 0).then_some(false));
            if action.clear {
                assert!(action.hold && !action.write);
            }
        }
        for row in tape.get("strikesMicros").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let mut action = MusicPlayback::new(music_buffer());
            for at in &r[..3] {
                action = music_playout(action.buffer, Broken, at.int().unwrap(), 0, 0, 0, 0);
            }
            assert_eq!(action.why.as_deref(), r[3].str());
            assert_eq!(action.buffer.broken, 3);
        }
        let paused = event(MusicBuffer { priming: false, heard: true, ..music_buffer() }, Pause);
        let low = event(paused.buffer, Low);
        assert_eq!(low.hear, Some(false));
        assert!(low.restart && low.buffer.troubles.is_empty());
        let stopped = event(music_buffer(), Close);
        let late = event(stopped.buffer, Opened);
        assert!(late.close && !late.silence && !late.flush);
    }

    #[test]
    fn whole_chunks_in_order_through_one_outstanding_query() {
        let tape = recording();
        for row in tape.get("sender").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let (open, allowed, pushes) = (r[0].bool().unwrap(), r[1].bool().unwrap(), r[2].int().unwrap());
            let (mut outbox, mut held) = (None, Vec::new());
            for i in 0..pushes {
                held.push(i);
                let plan = music_batch(outbox, vec![6000; held.len()], open, allowed, true, None);
                assert_eq!(plan.ask, open && allowed && i == 0);
                held.drain(..(plan.send + plan.discard) as usize);
                outbox = Some(plan.outbox);
            }
            let outbox = outbox.unwrap();
            assert_eq!(Some(outbox.sent), r[3].int());
            assert_eq!(Some(outbox.dropped), r[4].int());
            assert_eq!(Some(held.len() as i64), r[5].int());
            if pushes == 40 {
                held.push(pushes);
                let plan = music_batch(Some(outbox), vec![6000; held.len()], true, true, true, None);
                held.drain(..plan.discard as usize);
                let drained = music_batch(Some(plan.outbox), vec![6000; held.len()], true, true, false, Some(0));
                assert_eq!(drained.send as usize, held.len());
                assert_eq!(Json::from(held), tape.get("afterDrain").unwrap().clone());
                assert_eq!((drained.outbox.sent, drained.outbox.bytes), (13, 78000));
                assert!(!drained.ask && !drained.outbox.asking);
            }
        }
    }
}

// LosslessEar._give and level kept the current peak even at the exact boundary.
#[cfg(test)]
#[test]
fn stereo_sink_bytes_and_meter_boundaries() {
    let frames = music_stereo(vec![i16::MIN, i16::MAX, 1, 0], 200);
    assert_eq!(frames.peak, 1.0);
    assert_eq!(frames.pcm, [0, 128, 255, 127, 1, 0, 0, 0]);
    assert_eq!(music_samples(&frames.pcm), [i16::MIN, i16::MAX, 1, 0]);
    assert_eq!(frames.discard, 1);
    let mut buffer = music_buffer();
    buffer.waiting = 1;
    assert_eq!(music_meter_at(11, buffer.clone(), vec![10, 20]).discard, 0);
    assert_eq!(music_meter_at(12, buffer.clone(), vec![10, 20]).discard, 1);
    assert_eq!(music_meter_at(90, buffer, vec![10, 20]).discard, 1);
}
