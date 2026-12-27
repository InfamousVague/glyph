//! A voice message carries 48 hexadecimal levels and the whole seconds on its clock.
use super::{is_hex, is_word};
use crate::{calls, wire};

const LEVELS: usize = 48;
const LONGEST: i64 = 9999;

wire! {
    pub struct SpaceWave { pub said: String, pub seconds: i64, pub levels: Vec<f64> }
    pub struct SpaceWaveLimits { pub levels: u32, pub longest: i64, pub largest: i64, pub cached: u32 }
    pub struct SpaceSamplePlan { pub each: i64, pub step: u32 }
}

pub(super) fn canonical(said: &str) -> Option<String> {
    let (seconds, levels) = said.split_once(':')?;
    if !is_word(seconds, 4, |c| c.is_ascii_digit()) || !is_hex(levels, LEVELS) {
        return None;
    }
    Some(format!("{}:{levels}", seconds.parse::<u16>().ok()?))
}

fn reading(samples: &[f64], i: usize) -> f64 {
    let n = samples.len();
    let from = (i * n) as f64 / LEVELS as f64;
    let to = ((i + 1) * n) as f64 / LEVELS as f64;
    if n <= LEVELS {
        let at = ((from + to) / 2.).min((n - 1) as f64);
        let a = at as usize;
        let b = (a + 1).min(n - 1);
        return samples[a] + (samples[b] - samples[a]) * (at - a as f64);
    }
    let part = &samples[from as usize..(to.ceil() as usize).min(n)];
    (part.iter().copied().fold(0., f64::max) + part.iter().sum::<f64>() / part.len() as f64) / 2.
}

fn make(samples: &[f64], micros: i64) -> SpaceWave {
    let seconds = if micros > 0 { (micros / 1_000_000).clamp(1, LONGEST) } else { 0 };
    let mut said = format!("{seconds}:");
    let mut levels = if samples.iter().any(|v| *v >= 0.012) {
        (0..LEVELS).map(|i| reading(samples, i)).collect::<Vec<_>>()
    } else {
        said.push_str(&"1".repeat(LEVELS));
        return SpaceWave { said, seconds, levels: vec![1. / 15.; LEVELS] };
    };
    let most = levels.iter().copied().fold(1e-6, f64::max);
    for v in &mut levels {
        let digit = ((*v / most).clamp(0., 1.) * 15.).round() as u32;
        said.push(char::from_digit(digit, 16).unwrap());
        *v = f64::from(digit) / 15.;
    }
    SpaceWave { said, seconds, levels }
}

calls! {
    now {
        pub fn space_wave_limits() -> SpaceWaveLimits {
            SpaceWaveLimits { levels: LEVELS as u32, longest: LONGEST, largest: 4 * 1024 * 1024, cached: 200 }
        }
        pub fn space_wave_plan(rate: i64, channels: i64) -> SpaceSamplePlan {
            let each = rate.max(1).saturating_mul(channels.max(1));
            SpaceSamplePlan { each, step: (each / 10).clamp(1, u32::MAX.into()) as u32 }
        }
        pub fn space_wave_heard(peaks: Vec<f64>, samples: i64, each: i64) -> Option<SpaceWave> {
            if peaks.is_empty() || each <= 0 { return None; }
            Some(make(&peaks, (samples.saturating_mul(1000) / each).saturating_mul(1000)))
        }
        pub fn space_wave(readings: Vec<f64>, micros: i64) -> SpaceWave { make(&readings, micros) }
        pub fn space_wave_read(text: &str) -> Option<SpaceWave> {
            let said = canonical(text)?;
            let (seconds, levels) = said.split_once(':')?;
            let seconds = seconds.parse().ok()?;
            let levels = levels.chars().map(|c| f64::from(c.to_digit(16).unwrap()) / 15.).collect();
            Some(SpaceWave { said, seconds, levels })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_voice_shape() {
        let tape: serde_json::Value = serde_json::from_str(include_str!("../../vectors/voice_shape_0166.json")).unwrap();
        for row in tape["shapes"].as_array().unwrap() {
            let samples = (0..row[0].as_u64().unwrap()).map(|i| ((i * 11 + 3) % 17) as f64 / 17.).collect();
            let got = space_wave(samples, row[1].as_i64().unwrap());
            assert_eq!(row[2], got.said);
            let back = space_wave_read(&got.said).unwrap();
            assert_eq!(got.levels, back.levels);
            assert_eq!(got.seconds, back.seconds);
        }
        for (i, v) in [0.011999, 0.012].into_iter().enumerate() {
            assert_eq!(tape["threshold"][i], space_wave(vec![v], 0).said);
        }
        for row in tape["read"].as_array().unwrap() {
            assert_eq!(space_wave_read(row[0].as_str().unwrap()).map(|it| it.said).as_deref(), row[1].as_str());
        }
        let plan = space_wave_plan(48000, 2);
        assert_eq!((plan.each, plan.step), (96000, 9600));
        assert_eq!(space_wave_heard(vec![0.2], 192000, plan.each).unwrap().seconds, 2);
        assert!(space_wave_heard(vec![], 0, plan.each).is_none());
    }
}
