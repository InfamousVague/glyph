//! The recording desk's levels and the combined waveform. PCM itself stays in recording.rs.
use crate::recording::GainPoint;
use crate::{calls, wire};

const FLOOR: f64 = -54.0;
const UNITY: f64 = 0.75;
const LOW: f64 = -42.0;

wire! {
    pub struct DeskVoice {
        pub id: String,
        pub name: String,
        pub live: bool,
        pub recorded: bool,
    }
    pub struct DeskTrack {
        pub key: String,
        pub name: String,
        pub live: bool,
    }
    pub struct DeskLevel {
        pub peak: f64,
        pub rms: f64,
        pub gain: f64,
    }
    pub struct DeskMeter {
        pub peak: f64,
        pub rms: f64,
    }
    pub struct DeskSamples {
        pub levels: Vec<f64>,
        pub points: Vec<GainPoint>,
        pub fixed: Option<f64>,
    }
}

fn db(gain: f64) -> f64 {
    20.0 * gain.log10()
}

fn level(place: f64) -> f64 {
    if place <= 0.01 {
        return 0.0;
    }
    let value = if place >= UNITY { (place - UNITY) / (1.0 - UNITY) * db(2.0) } else { LOW * (1.0 - place / UNITY) };
    10.0_f64.powf(value / 20.0)
}

fn position(gain: f64) -> f64 {
    if gain <= 0.0 {
        return 0.0;
    }
    let value = db(gain);
    if value >= 0.0 { (UNITY + value / db(2.0) * (1.0 - UNITY)).clamp(0.0, 1.0) } else { (UNITY * (1.0 - value / LOW)).clamp(0.01, UNITY) }
}

fn waveform(rows: Vec<DeskSamples>, start: i64, step: i64) -> Vec<f64> {
    let mut out = vec![0.0; rows.iter().map(|it| it.levels.len()).max().unwrap_or_default()];
    for row in rows {
        let mut points = row.points.iter().peekable();
        let mut gain = row.fixed.unwrap_or(1.0);
        for (i, (sum, value)) in out.iter_mut().zip(row.levels).enumerate() {
            let at = start.saturating_add((i as i64).saturating_mul(step));
            if row.fixed.is_none() {
                while points.peek().is_some_and(|p| p.sample <= at) {
                    gain = points.next().unwrap().gain;
                }
            }
            *sum += value * gain;
        }
    }
    for level in &mut out {
        *level = level.min(1.0);
    }
    out
}

calls! {
    now {
        pub fn studio_tracks(voices: Vec<DeskVoice>) -> Vec<DeskTrack> {
            voices.into_iter().filter(|v|v.id=="me" || v.live || v.recorded).map(|v|DeskTrack{
                live:v.id=="me" || v.live, key:v.id, name:v.name,
            }).collect()
        }
        /// Mono PCM, little endian. Ignore a final incomplete sample.
        pub fn studio_level(bytes: &[u8]) -> DeskMeter {
            let mut peak=0_u16;
            let mut power=0.0;
            let (frames,_)=bytes.as_chunks::<2>();
            for &frame in frames {
                let v=i16::from_le_bytes(frame).unsigned_abs();
                peak=peak.max(v);
                power+=f64::from(v)*f64::from(v);
            }
            DeskMeter{peak:f64::from(peak)/32768.0,rms:(power/frames.len().max(1) as f64).sqrt()/32768.0}
        }
        pub fn studio_gain(place: f64) -> f64 {level(place)}
        pub fn studio_place(gain: f64) -> f64 {position(gain)}
        pub fn studio_db(level: f64) -> f64 {db(level).max(FLOOR)}
        pub fn studio_meter(voices: Vec<DeskLevel>) -> DeskMeter {
            let mut peak=0.0;
            let mut power=0.0;
            for voice in voices {
                peak+=voice.peak*voice.gain;
                power+=(voice.rms*voice.gain).powi(2);
            }
            DeskMeter{peak:peak.min(1.0),rms:power.sqrt().min(1.0)}
        }
        pub fn studio_wave(rows: Vec<DeskSamples>, start: i64, step: i64) -> Vec<f64> {waveform(rows,start,step)}
        pub fn studio_tick(pixels: f64) -> u32 {
            [1,2,5,10,15,30,60,120,300,600].into_iter().find(|n|f64::from(*n)*pixels>=56.0).unwrap_or(1200)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fader_and_waveform_use_the_same_unity_gain() {
        assert_eq!(position(level(UNITY)), UNITY);
        let track = DeskSamples { levels: vec![0.5, 0.5], points: vec![GainPoint { sample: 10, gain: 0.0 }], fixed: None };
        assert_eq!(waveform(vec![track], 0, 10), [0.5, 0.0]);
    }
}
