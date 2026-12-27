//! Voice notes recorded or played on a computer. The host owns the recorder,
//! files and process handles. Command arguments are never shell text.
use crate::{calls, names, wire};

names! {
    pub enum DeskRecorderResult { Begin, SpawnFailed, Exited, Running }
    pub enum DeskRecorderAction { Start, Keep, Missing, Failed }
    pub enum DeskClipSource { Wav, Aac }
    pub enum DeskVoiceControl { PauseMedia, PauseNative, HaltMedia, HaltOgg, HaltNative }
}

const RATE: u32 = 16_000;
const SECOND: i64 = RATE as i64 * 2;
const FILE_SECONDS: i64 = 300;
const PLAIN_SECONDS: i64 = 120;
const AAC: i64 = 3_000;
const HEADER: i64 = 64 * 1024;

wire! {
    pub struct DeskRecorder {
        pub action:DeskRecorderAction,
        pub index:u32,
        pub discard:bool,
        pub name:String,
    }
    pub struct DeskEncoding {
        pub input:String,
        pub output:String,
        pub command:Vec<String>,
    }
    pub struct DeskMicStart {
        pub seconds:Option<i64>,
        pub denied:bool,
    }
    pub struct DeskSoundPlan {
        pub bundled:String,
        pub manage:bool,
        pub repeat:bool,
        pub volume:f64,
    }
    pub struct DeskVoiceConfig {
        pub settle:u32,
        pub interrupt:u32,
        pub rate: u32,
        pub raw: i64,
        pub plain_seconds: i64,
        pub file_seconds: i64,
        pub file_bytes: i64,
        pub encoded: i64,
        pub tools: Vec<String>,
    }
    pub struct DeskLevelRead {
        pub start: i64,
        pub length: i64,
        pub full: bool,
    }
    pub struct DeskWav {
        pub start: i64,
        pub length: i64,
        pub millis: i64,
    }
    pub struct DeskVoiceClip {
        pub file: String,
        pub millis: i64,
    }
    pub struct DeskRecordingLimit {
        pub seconds: i64,
        pub bytes: i64,
    }
    pub struct DeskPlayback {
        pub dart: bool,
        pub ogg: bool,
        pub halt_native: bool,
        pub halt_ogg: bool,
    }
}

fn wav(bytes: &[u8]) -> bool {
    bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE")
}

fn sound(bytes: &[u8]) -> Option<DeskWav> {
    if !wav(bytes) {
        return None;
    }
    let mut rate = SECOND;
    let mut at = 12;
    while bytes.len() - at >= 8 {
        let chunk = &bytes[at..];
        let said = u32::from_le_bytes(chunk[4..8].try_into().ok()?) as usize;
        let left = chunk.len() - 8;
        if chunk.starts_with(b"data") {
            // Live recorders can leave zero or a sentinel length until close.
            let length = if said > 0 && said <= left { said } else { left } as i64;
            return Some(DeskWav { start: (at + 8) as i64, length: length & !1, millis: (length * 1000).checked_div(rate).unwrap_or_default() });
        }
        if chunk.starts_with(b"fmt ") && chunk.len() >= 20 {
            rate = u32::from_le_bytes(chunk[16..20].try_into().ok()?).into();
        }
        if said.checked_add(said & 1)? > left {
            break;
        }
        at += 8 + said + (said & 1);
    }
    None
}

fn movie(bytes: &[u8]) -> Option<i64> {
    let start = bytes.get(4..)?.windows(4).position(|v| v == b"mvhd")? + 8;
    let body = &bytes[start..];
    let (rate, units) = if *body.first()? == 1 {
        (u32::from_be_bytes(body.get(20..24)?.try_into().ok()?), i64::from_be_bytes(body.get(24..32)?.try_into().ok()?))
    } else {
        (u32::from_be_bytes(body.get(12..16)?.try_into().ok()?), i64::from(u32::from_be_bytes(body.get(16..20)?.try_into().ok()?)))
    };
    units.wrapping_mul(1000).checked_div(rate.into())
}

fn ogg(bytes: &[u8]) -> Option<i64> {
    if !bytes.starts_with(b"OggS") || bytes.len() < 58 {
        return None;
    }
    let at = 27 + usize::from(bytes[26]);
    let header = bytes.get(at..at + 30)?;
    let (rate, skip) = if header.starts_with(b"OpusHead") {
        (48_000, i64::from(u16::from_le_bytes(header[10..12].try_into().ok()?)))
    } else if header.starts_with(b"\x01vorbis") {
        (u32::from_le_bytes(header[12..16].try_into().ok()?), 0)
    } else {
        return None;
    };
    // A page completing no packet has no granule. Search back at most
    // one maximum-size page for the last completed packet.
    let end = bytes.len() - 27;
    for pos in (end.saturating_sub(65_307)..=end).rev() {
        if !bytes[pos..].starts_with(b"OggS") {
            continue;
        }
        let granule = i64::from_le_bytes(bytes[pos + 6..pos + 14].try_into().ok()?);
        if granule == -1 {
            continue;
        }
        let count = granule.wrapping_sub(skip).max(0);
        return count.wrapping_mul(1000).checked_div(rate.into());
    }
    None
}

fn wav_header(bytes: u32) -> Vec<u8> {
    let mut header = b"RIFF".to_vec();
    header.extend(bytes.wrapping_add(36).to_le_bytes());
    header.extend(b"WAVEfmt ");
    header.extend(16u32.to_le_bytes());
    header.extend([1, 0, 1, 0]);
    header.extend(RATE.to_le_bytes());
    header.extend((RATE * 2).to_le_bytes());
    header.extend([2, 0, 16, 0]);
    header.extend(b"data");
    header.extend(bytes.to_le_bytes());
    header
}

calls! {
    now {
        pub fn desk_voice_config() -> DeskVoiceConfig {
            DeskVoiceConfig{settle:250,interrupt:2000,rate: RATE,raw: SECOND,plain_seconds: PLAIN_SECONDS,file_seconds:FILE_SECONDS,
                file_bytes:FILE_SECONDS*AAC+HEADER,encoded:AAC,tools:["pw-record","parecord","arecord","ffmpeg"].map(String::from).to_vec()}
        }
        pub fn desk_program_paths(name:&str,path:Option<&str>) -> Vec<String> {
            path.unwrap_or_default().split(':').filter(|v|!v.is_empty()).map(|dir| {
                let slash=if dir.ends_with('/') {""} else {"/"};
                format!("{dir}{slash}{name}")
            }).collect()
        }
        pub fn desk_record_command(tool:&str, program:&str, output:&str) -> Option<Vec<String>> {
            let rate=RATE.to_string();
            let named=format!("--rate={rate}");
            let args: Vec<&str> = match tool {
                "pw-record"=>vec!["--rate",&rate,"--channels","1","--format","s16"],
                "parecord"=>vec![&named,"--channels=1","--format=s16le","--file-format=wav"],
                "arecord"=>vec!["-q","-t","wav","-f","S16_LE","-r",&rate,"-c","1"],
                "ffmpeg"=>vec!["-nostdin","-loglevel","error","-y","-f","alsa","-i","default","-ac","1","-ar",&rate,
                            "-c:a","pcm_s16le","-flush_packets","1"],
                _=>return None,
            };
            Some(std::iter::once(program).chain(args).chain([output]).map(String::from).collect())
        }
        pub fn desk_encode_command(program:&str, wav:&str, output:&str) -> Vec<String> {
            [program,"-nostdin","-loglevel","error","-y","-i",wav,"-vn","-c:a","aac","-b:a","24k",output].map(String::from).to_vec()
        }
        /// A failed spawn owns no file. A recorder that died while settling
        /// may have written one, so discard it before trying the next tool.
        pub fn desk_recorder(count:u32, previous:u32, result:DeskRecorderResult, at:i64) -> DeskRecorder {
            use DeskRecorderAction::*;
            use DeskRecorderResult::*;
            let index=match result { Begin=>0,Running=>previous,_=>previous.saturating_add(1) };
            let action=if count==0 {Missing} else if index>=count {Failed} else if result==Running {Keep} else {Start};
            let name=if action==Start {format!("recording-{at}.wav")} else {String::new()};
            DeskRecorder{action,index,discard:result==Exited,name}
        }
        pub fn desk_encoding(path:&str, program:Option<&str>) -> Option<DeskEncoding> {
            let program=program?;
            let input=format!("{path}.in.wav");
            let output=format!("{path}.m4a");
            Some(DeskEncoding{command:desk_encode_command(program,&input,&output),input,output})
        }
        pub fn desk_clip_source(status:i64,bytes:Option<i64>) -> DeskClipSource {
            if status==0 && bytes.is_some_and(|n|n>0) {DeskClipSource::Aac} else {DeskClipSource::Wav}
        }
        pub fn desk_mic_start(ok:bool,denied:bool,seconds:i64,own:Option<i64>) -> DeskMicStart {
            DeskMicStart{seconds:ok.then(||desk_voice_seconds(seconds,own)),denied:!ok && denied}
        }
        pub fn desk_sound_plan(root:&str,name:&str,volume:f64,preview:bool,repeat:bool) -> DeskSoundPlan {
            DeskSoundPlan{bundled:format!("{root}/data/flutter_assets/assets/sounds/{name}.wav"),manage:preview || repeat,repeat,volume:100.0*volume}
        }
        pub fn desk_linux_limit(bytes:i64, encoder:bool) -> DeskRecordingLimit {
            let seconds=if encoder {(bytes.saturating_sub(HEADER)/AAC).clamp(1,3600)} else {PLAIN_SECONDS};
            DeskRecordingLimit{seconds,bytes:seconds*SECOND}
        }
        pub fn desk_voice_limit(carrier: bool, linux: bool, encoder: bool, seconds:Option<i64>, bytes:Option<i64>) -> Option<DeskRecordingLimit> {
            if !carrier {return Some(DeskRecordingLimit{seconds:FILE_SECONDS,bytes:FILE_SECONDS*AAC+HEADER})}
            if linux && !encoder {return None}
            Some(DeskRecordingLimit{seconds:seconds?,bytes:bytes?})
        }
        pub fn desk_voice_seconds(seconds:i64, own:Option<i64>) -> i64 {
            own.filter(|v|*v>0 && *v<seconds).unwrap_or(seconds)
        }
        pub fn desk_voice_level(heard:Option<f64>) -> f64 {
            let heard=heard.unwrap_or_default();
            if heard.is_nan(){1.0}else{heard.clamp(0.,1.)}
        }
        pub fn desk_level_read(bytes:i64,limit:i64) -> Option<DeskLevelRead> {
            let sound=bytes.checked_sub(44)?;
            if sound<=0 {return None}
            let length=sound.min(3_200)&!1;
            Some(DeskLevelRead{start:44+((sound-length)&!1),length,full:sound>=limit})
        }
        pub fn desk_pcm_level(samples:&[u8]) -> f64 {
            let peak=samples.chunks_exact(2).map(|v|i16::from_le_bytes([v[0],v[1]]).unsigned_abs()).max().unwrap_or_default();
            f64::from(peak)/32768.
        }
        pub fn desk_wav_header(bytes:u32) -> Vec<u8> {wav_header(bytes)}
        pub fn desk_is_wav(head:&[u8]) -> bool {wav(head)}
        pub fn desk_wav_sound(bytes:&[u8]) -> Option<DeskWav> {sound(bytes)}
        pub fn desk_recorded_wav(bytes:&[u8],limit:i64) -> Option<Vec<u8>> {
            let data=sound(bytes)?;
            let length=data.length.min(limit);
            if length<SECOND {return None}
            let mut out=wav_header(length as u32);
            out.extend(&bytes[data.start as usize..(data.start+length) as usize]);
            Some(out)
        }
        pub fn desk_voice_clip(bytes:&[u8],at:i64) -> DeskVoiceClip {
            let (suffix,millis)=if wav(bytes){("wav",sound(bytes).map(|data|data.millis))}else{("m4a",movie(bytes))};
            DeskVoiceClip{file:format!("voice-{at}.{suffix}"),millis:millis.unwrap_or_default()}
        }
        pub fn desk_m4a_millis(bytes:&[u8]) -> i64 {movie(bytes).unwrap_or_default()}
        pub fn desk_is_ogg(head:&[u8]) -> bool {head.starts_with(b"OggS")}
        pub fn desk_ogg_millis(bytes:&[u8]) -> i64 {ogg(bytes).unwrap_or_default()}
        /// The Mac can own a native player and an Ogg player. Pause the
        /// active one, but on stop retire Ogg before stopping native playback.
        pub fn desk_voice_controls(media:bool, ogg:i64, halt:bool) -> Vec<DeskVoiceControl> {
            use DeskVoiceControl::*;
            if !halt {return vec![if media || ogg != -1 {PauseMedia} else {PauseNative}]}
            if media {vec![HaltMedia]} else if ogg != -1 {vec![HaltOgg,HaltNative]} else {vec![HaltNative]}
        }
        pub fn desk_playback(system:&str,part:i64,current:i64,opus:Option<bool>) -> DeskPlayback {
            let dart=matches!(system,"windows"|"linux");
            let ogg=system=="macos" && opus.unwrap_or(current==part);
            DeskPlayback {dart,ogg,halt_native:ogg && current == -1,halt_ogg:!dart && !ogg && current != -1}
        }
        pub fn desk_voice_duration(bytes:&[u8],dart:bool) -> Option<i64> {
            if desk_is_ogg(bytes) {Some(desk_ogg_millis(bytes))}
            else if wav(bytes) {Some(sound(bytes).map_or(0,|data|data.millis))}
            else {dart.then(||desk_m4a_millis(bytes))}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_and_recording_limits() {
        assert_eq!(desk_program_paths("ffmpeg", Some(":/one/::/two")), ["/one/ffmpeg", "/two/ffmpeg"]);
        assert_eq!(
            desk_record_command("pw-record", "/x", "space name.wav").unwrap(),
            ["/x", "--rate", "16000", "--channels", "1", "--format", "s16", "space name.wav"]
        );
        assert_eq!(desk_record_command("arecord", "/x", "out").unwrap(), ["/x", "-q", "-t", "wav", "-f", "S16_LE", "-r", "16000", "-c", "1", "out"]);
        assert_eq!(
            desk_encode_command("ffmpeg", "in", "out"),
            ["ffmpeg", "-nostdin", "-loglevel", "error", "-y", "-i", "in", "-vn", "-c:a", "aac", "-b:a", "24k", "out"]
        );
        assert!(desk_record_command("unknown", "/x", "out").is_none());
        assert_eq!([2, 65536, 965536, 16000000].map(|b| desk_linux_limit(b, true).seconds), [1, 1, 300, 3600]);
        assert_eq!(desk_linux_limit(2, false).seconds, 120);
        assert!(desk_voice_limit(true, true, false, Some(4), Some(1)).is_none());
        assert_eq!(desk_voice_seconds(10, Some(0)), 10);
        assert_eq!(desk_voice_seconds(10, Some(4)), 4);
        assert_eq!(desk_level_read(44 + 4137, 4000), Some(DeskLevelRead { start: 980, length: 3200, full: true }));
    }
    #[test]
    fn live_wav_keeps_complete_samples_and_the_original_duration() {
        let mut bytes = wav_header(48_000);
        bytes.resize(44 + 48_000, 0);
        assert_eq!(sound(&bytes), Some(DeskWav { start: 44, length: 48_000, millis: 1500 }));
        assert_eq!(desk_pcm_level(&[0, 128, 0]), 1.);
        assert_eq!(desk_pcm_level(&[0, 64]), 0.5);
        bytes[40..44].fill(255);
        assert_eq!(desk_recorded_wav(&bytes, 32000).unwrap().len(), 32044);
        assert!(desk_recorded_wav(&bytes, 31999).is_none());
        assert!(sound(&bytes[..37]).is_none());
        bytes.push(1);
        assert_eq!(sound(&bytes).unwrap().length, 48_000);
    }
    #[test]
    fn mp4_header_versions_and_ogg_granules() {
        let mut data = vec![0; 28];
        data[4..8].copy_from_slice(b"mvhd");
        data[20..24].copy_from_slice(&16000u32.to_be_bytes());
        data[24..28].copy_from_slice(&120000u32.to_be_bytes());
        assert_eq!(desk_m4a_millis(&data), 7500);
        data.resize(40, 0);
        data[8] = 1;
        data[28..32].copy_from_slice(&1000u32.to_be_bytes());
        data[32..40].copy_from_slice(&65000u64.to_be_bytes());
        assert_eq!(desk_m4a_millis(&data), 65000);
        assert_eq!(desk_m4a_millis(&data[..39]), 0);
        let mut page = vec![0; 200];
        page[..4].copy_from_slice(b"OggS");
        page[26] = 1;
        page[28..36].copy_from_slice(b"OpusHead");
        page[38..40].copy_from_slice(&312u16.to_le_bytes());
        page[90..94].copy_from_slice(b"OggS");
        page[96..104].copy_from_slice(&(48000u64 * 7 + 312).to_le_bytes());
        page[140..144].copy_from_slice(b"OggS");
        page[146..154].fill(255);
        assert_eq!(desk_ogg_millis(&page), 7000);
        page[28..35].copy_from_slice(b"\x01vorbis");
        page[40..44].copy_from_slice(&44100u32.to_le_bytes());
        page[96..104].copy_from_slice(&154350u64.to_le_bytes());
        assert_eq!(desk_ogg_millis(&page), 3500);
        assert_eq!(desk_ogg_millis(&page[..50]), 0);
    }
}

#[cfg(test)]
mod recorder {
    use super::*;

    #[test]
    fn linux_tool_fallback_and_clip_choice_follow_the_old_recordings() {
        use DeskRecorderAction::*;
        use DeskRecorderResult::*;
        let mut rows = include_str!("../../vectors/desktop_recorder_v1.txt").lines();
        for list in ["", "x", "ss", "ese", "sse", "xse", "eex", "xsxx"] {
            let mut plan = desk_recorder(list.len() as u32, 0, Begin, 345);
            let mut trace = vec![];
            loop {
                let i = plan.index;
                match plan.action {
                    Start => trace.push(format!("start{i}")),
                    Keep => {
                        trace.push(format!("using{i}"));
                        break;
                    }
                    Missing => {
                        trace.push("missing".into());
                        break;
                    }
                    Failed => {
                        trace.push("failed".into());
                        break;
                    }
                }
                let outcome = match list.as_bytes()[i as usize] {
                    b'x' => SpawnFailed,
                    b'e' => Exited,
                    _ => Running,
                };
                plan = desk_recorder(list.len() as u32, i, outcome, 345);
                if plan.discard {
                    trace.push(format!("remove{i}"))
                }
            }
            assert_eq!(trace.join(","), rows.next().unwrap());
        }
        for status in [0, 1, -1] {
            for bytes in [None, Some(0), Some(1)] {
                let format = desk_clip_source(status, bytes);
                assert_eq!(format!("{format:?}").to_uppercase(), rows.next().unwrap());
            }
        }
        for ok in [false, true] {
            for denied in [false, true] {
                for own in [None, Some(-1), Some(45), Some(99)] {
                    let start = desk_mic_start(ok, denied, 60, own);
                    let result = match start.seconds {
                        Some(n) => format!("seconds={n}"),
                        None if start.denied => "denied".into(),
                        None => "error".into(),
                    };
                    assert_eq!(result, rows.next().unwrap());
                }
            }
        }
        for preview in [false, true] {
            for repeat in [false, true] {
                let plan = desk_sound_plan("root", "bell", 0.75, preview, repeat);
                assert_eq!(plan.bundled, "root/data/flutter_assets/assets/sounds/bell.wav");
                assert_eq!(format!("{} {} {:.1}", plan.manage, plan.repeat, plan.volume), rows.next().unwrap());
            }
        }
        let config = desk_voice_config();
        let first = desk_recorder(2, 0, Begin, 345);
        assert!(desk_encoding("r", None).is_none());
        let encode = desk_encoding("r", Some("ffmpeg")).unwrap();
        assert_eq!(format!("{}|{}|{}|{}|{}", config.settle, config.interrupt, first.name, encode.input, encode.output), rows.next().unwrap());
        assert!(rows.next().is_none());
    }
}
