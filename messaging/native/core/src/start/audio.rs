//! PCM in the app's stereo cue files. Only the data chunk is changed.
//! A RIFF chunk of odd size is padded by one byte, outside its length.
use crate::calls;
use std::ops::Range;

fn word(wav: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(wav.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn data(wav: &[u8]) -> Option<Range<usize>> {
    let mut at = 12usize;
    while wav.len().saturating_sub(at) >= 8 {
        let len = word(wav, at + 4)? as usize;
        let start = at + 8;
        let end = start.checked_add(len)?;
        if end > wav.len() {
            return None;
        }
        if &wav[at..at + 4] == b"data" {
            return Some(start..end);
        }
        at = end.checked_add(len & 1)?;
    }
    None
}

calls! {
    now {
        pub fn cue_micros(wav: &[u8]) -> Option<i64> {
            (data(wav)?.len() as i64 * 1_000_000).checked_div(word(wav, 28)? as i64)
        }
        /// A zero-length answer means to play the original resource as is.
        pub fn cue_scaled(wav: &[u8], volume: f64) -> Option<Vec<u8>> {
            if volume >= 0.999 { return Some(vec![]); }
            let pcm = data(wav)?;
            let mut out = wav.to_vec();
            for sample in out[pcm].chunks_exact_mut(2) {
                let n = i16::from_le_bytes([sample[0],sample[1]]);
                let scaled = (f64::from(n)*volume).round() as i16;
                sample.copy_from_slice(&scaled.to_le_bytes());
            }
            Some(out)
        }
        pub fn cue_peaks(wav: &[u8]) -> Option<Vec<f64>> {
            let frames = wav[data(wav)?].chunks_exact(4);
            let count = frames.len();
            let mut peaks = [0u16;36];
            let mut high = 1;
            for (i, pair) in frames.enumerate() {
                let left = i16::from_le_bytes([pair[0],pair[1]]).unsigned_abs();
                let right = i16::from_le_bytes([pair[2],pair[3]]).unsigned_abs();
                let bar = (i as u64 * peaks.len() as u64 / count as u64) as usize;
                peaks[bar] = peaks[bar].max(left).max(right);
                high = high.max(peaks[bar]);
            }
            Some(peaks.into_iter().map(|v|f64::from(v)/f64::from(high)).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn odd_chunks_and_stereo() {
        let mut wav = vec![0u8; 54];
        wav[16] = 13;
        wav[28..32].copy_from_slice(&8000u32.to_le_bytes());
        wav[34..38].copy_from_slice(b"data");
        wav[38] = 12;
        wav[42..46].copy_from_slice(&[1, 128, 255, 127]);
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/device_choices_v1.json")).unwrap();
        assert_eq!(cue_micros(&wav), cases["micros"].as_i64());
        assert_eq!(serde_json::json!(cue_scaled(&wav, 0.5).unwrap()[42..46]), cases["sample"]);
        assert_eq!(cue_scaled(&wav[..48], 0.5), None);
        assert_eq!(cue_peaks(&wav).unwrap()[0], 1.0);
        assert_eq!(cue_peaks(&wav).unwrap()[35], 0.0);
    }
}
