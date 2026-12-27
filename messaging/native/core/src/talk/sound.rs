//! How sound and picture are asked for at their best, and which device they come from.
use std::collections::HashSet;

/// A description of a connection with Opus at its highest: all of 48 kHz, no pauses left out, and what is lost mended. It
/// goes between making a description and setting it.
pub fn best_opus(sdp: &str, kbps: u32, stereo: bool) -> String {
    opus(sdp, kbps, stereo, true)
}

fn opus(sdp: &str, kbps: u32, stereo: bool, fec: bool) -> String {
    let lines: Vec<&str> = sdp.split("\r\n").collect();
    let codecs: HashSet<&str> = lines.iter().filter_map(|line| opus_in(line)).collect();
    let (stereo, rate) = (if stereo { "1" } else { "0" }, (u64::from(kbps) * 1000).to_string());
    let wanted = [("minptime", "10"), ("useinbandfec", if fec { "1" } else { "0" }), ("stereo", stereo), ("sprop-stereo", stereo)];
    let wanted = wanted.into_iter().chain([("maxaveragebitrate", rate.as_str()), ("maxplaybackrate", "48000"), ("cbr", "1"), ("usedtx", "0")]);
    let line = |codec: &str, had: &str| {
        let mut all: Vec<(&str, &str)> = Vec::new();
        let had = had.split(';').filter_map(|one| one.split_once('=')).filter(|(key, _)| !key.is_empty());
        for (key, value) in had.map(|(key, value)| (key.trim(), value.trim())).chain(wanted.clone()) {
            match all.iter_mut().find(|one| one.0 == key) {
                Some(one) => one.1 = value,
                None => all.push((key, value)),
            }
        }
        format!("a=fmtp:{codec} {}", all.iter().map(|(key, value)| format!("{key}={value}")).collect::<Vec<_>>().join(";"))
    };
    let had: HashSet<&str> = lines.iter().filter_map(|line| said(line)).map(|it| it.0).collect();
    let mut out = Vec::new();
    for one in &lines {
        if let Some((codec, had)) = said(one).filter(|it| codecs.contains(it.0)) {
            out.push(line(codec, had));
            continue;
        }
        out.push((*one).to_owned());
        if let Some(codec) = opus_in(one).filter(|codec| !had.contains(codec)) {
            out.push(line(codec, ""));
        }
    }
    out.join("\r\n")
}

/// What a line says of one codec: its number, and how it is to be used.
fn said(line: &str) -> Option<(&str, &str)> {
    line.strip_prefix("a=fmtp:")?.split_once(' ')
}
/// The number a line gives Opus.
fn opus_in(line: &str) -> Option<&str> {
    let (attribute, value) = line.split_once(':')?;
    if !attribute.eq_ignore_ascii_case("a=rtpmap") {
        return None;
    }
    let (codec, name) = value.split_once(' ')?;
    let is_opus = name.get(..10).is_some_and(|name| name.eq_ignore_ascii_case("opus/48000"));
    (is_opus && !codec.is_empty() && codec.bytes().all(|c| c.is_ascii_digit())).then_some(codec)
}

crate::wire! {
    /// By how much smaller each copy of a picture is, and the bits a second it may take.
    pub struct CallPicture {
        pub smaller: f64,
        pub bits: u32,
    }
    pub struct CallDevice {
        pub id: String,
        pub name: String,
    }
    /// An empty id means the system's own device.
    pub struct CallChoice {
        pub id: String,
        pub missing: bool,
    }
}

/// The size a camera is asked for, by the height chosen in Settings, and the most bits its picture is sent at.
pub fn camera(height: u32) -> (u32, u32, u32) {
    match height {
        0..=480 => (854, 480, 1_500_000),
        481..=720 => (1280, 720, 4_000_000),
        721..=1080 => (1920, 1080, 12_000_000),
        _ => (3840, 2160, 25_000_000),
    }
}

/// One other gets the whole picture. The more there are, the smaller each copy is, as if it came from 1080 lines.
pub fn picture(height: u32, others: usize) -> CallPicture {
    let (_, tall, most) = camera(height);
    let (smaller, bits) = match others {
        0 | 1 => return CallPicture { smaller: 1.0, bits: most },
        2 => (1.5, 4_000_000),
        3 | 4 => (2.0, 2_000_000),
        _ => (3.0, 1_000_000),
    };
    CallPicture { smaller: smaller * f64::from(tall.max(1080)) / 1080.0, bits: most.min(bits) }
}

/// The chosen device among those there are, each with its name: by its id, or else by its name where only one has it,
/// for some systems give a device a new id each time it is plugged in.
pub fn device(id: &str, name: &str, there: &[(String, String)]) -> CallChoice {
    if id.is_empty() || there.iter().any(|one| one.0 == id) {
        return CallChoice { id: id.into(), missing: false };
    }
    // A Mac lists the system's own as "default", under the name of the device that is it now.
    let mut named = there.iter().filter(|one| !name.is_empty() && one.1 == name && one.0 != "default");
    match (named.next(), named.next()) {
        (Some(one), None) => CallChoice { id: one.0.clone(), missing: false },
        _ => CallChoice { id: String::new(), missing: true },
    }
}

crate::calls! {
    now {
        pub fn call_opus(sdp: &str, kbps: u32, stereo: bool, fec: bool) -> String {
            opus(sdp, kbps, stereo, fec)
        }
        pub fn call_picture(height: u32, others: u32) -> CallPicture { picture(height, others as usize) }
        pub fn call_device(id: &str, name: &str, there: Vec<CallDevice>) -> CallChoice {
            let there: Vec<_> = there.into_iter().map(|it| (it.id, it.name)).collect();
            device(id, name, &there)
        }
    }
}
