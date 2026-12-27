//! The same track list and preferences on both video players. No file or
//! decoder handles leave the host. Subtitle discovery stops after twenty matches.
use crate::text::{small, units};
use crate::{calls, wire};
use std::collections::HashMap;

const OFF: &str = "off";
const AUDIO: &str = "video_audio_language";
const TITLES: &str = "video_subtitle_language";
const TRIES: u32 = 4;
const SOON: i64 = 500;
const AGAIN: i64 = 2000;

wire! {
    pub struct FilmTrack {
        pub id: String,
        pub language: Option<String>,
    }
    pub struct FilmTitle {
        pub language: Option<String>,
        pub title: Option<String>,
    }
    pub struct FilmPlan {
        pub audio: Option<String>,
        pub subtitle: Option<String>,
        pub subtitles_off: bool,
        pub heard: Option<String>,
        pub shown: Option<String>,
        pub choosable: bool,
    }
    pub struct FilmPreferences {
        pub audio: String,
        pub subtitle: String,
        pub off: String,
    }
    pub struct FilmChoice {
        pub key: String,
        pub value: String,
    }
    pub struct FilmLimits {
        pub local: i64,
        pub streamed: i64,
        pub transition: i64,
        pub release: i64,
        pub sidecars: u32,
        pub tries: u32,
        pub soon: i64,
        pub again: i64,
    }
    pub struct FilmSidecar {
        pub language: Option<String>,
    }
    pub struct FilmRange {
        pub start: i64,
        pub end: i64,
    }
    pub struct FilmSound {
        pub value: f64,
        pub muted: bool,
        pub output: f64,
    }
    pub struct FilmSources {
        pub asked: u32,
        pub update: bool,
        pub wait: i64,
    }
}

fn language(code: &str) -> Option<String> {
    let code = units::trim(code).split(['-', '_']).next()?.chars().map(small).collect::<String>();
    Some(
        match code.as_str() {
            "" | "und" | "unk" | "mis" | "mul" | "zxx" | "qaa" | "auto" => return None,
            "eng" => "en",
            "spa" => "es",
            "fre" => "fr",
            "fra" => "fr",
            "ger" => "de",
            "deu" => "de",
            "ita" => "it",
            "por" => "pt",
            "jpn" => "ja",
            "kor" => "ko",
            "chi" => "zh",
            "zho" => "zh",
            "rus" => "ru",
            "ara" => "ar",
            "hin" => "hi",
            "dut" => "nl",
            "nld" => "nl",
            "swe" => "sv",
            "nor" => "no",
            "nob" => "no",
            "nno" => "no",
            "dan" => "da",
            "fin" => "fi",
            "pol" => "pl",
            "tur" => "tr",
            "gre" => "el",
            "ell" => "el",
            "heb" => "he",
            "tha" => "th",
            "vie" => "vi",
            "ind" => "id",
            "ukr" => "uk",
            "cze" => "cs",
            "ces" => "cs",
            "hun" => "hu",
            "rum" => "ro",
            "ron" => "ro",
            "per" => "fa",
            "fas" => "fa",
            "may" => "ms",
            "msa" => "ms",
            "fil" => "tl",
            "tgl" => "tl",
            "cat" => "ca",
            "hrv" => "hr",
            "srp" => "sr",
            "bul" => "bg",
            "slo" => "sk",
            "slk" => "sk",
            "slv" => "sl",
            "est" => "et",
            "lav" => "lv",
            "lit" => "lt",
            "ice" => "is",
            "isl" => "is",
            "ben" => "bn",
            "tam" => "ta",
            "tel" => "te",
            "urd" => "ur",
            "baq" => "eu",
            "eus" => "eu",
            "glg" => "gl",
            "wel" => "cy",
            "cym" => "cy",
            "gle" => "ga",

            _ => return Some(code),
        }
        .into(),
    )
}
fn known(code: &str) -> bool {
    matches!(
        code,
        "en" | "es"
            | "fr"
            | "de"
            | "it"
            | "pt"
            | "ja"
            | "ko"
            | "zh"
            | "ru"
            | "ar"
            | "hi"
            | "nl"
            | "sv"
            | "no"
            | "da"
            | "fi"
            | "pl"
            | "tr"
            | "el"
            | "he"
            | "th"
            | "vi"
            | "id"
            | "uk"
            | "cs"
            | "hu"
            | "ro"
            | "fa"
            | "ms"
            | "tl"
            | "ca"
            | "hr"
            | "sr"
            | "bg"
            | "sk"
            | "sl"
            | "et"
            | "lv"
            | "lt"
            | "is"
            | "bn"
            | "ta"
            | "te"
            | "ur"
            | "eu"
            | "gl"
            | "cy"
            | "ga"
    )
}
fn real(id: &str) -> bool {
    !matches!(id, "auto" | "no")
}
fn matching(tracks: &[FilmTrack], wanted: &str) -> Option<usize> {
    let name = language(wanted)?;
    tracks.iter().position(|r| r.language.as_deref().and_then(language).as_ref() == Some(&name))
}
fn shown(tracks: &[FilmTrack], on: Option<&str>) -> Option<String> {
    let id = on?;
    tracks.iter().any(|t| t.id == id).then(|| id.to_owned())
}

calls! {
    now {
        pub fn film_limits() -> FilmLimits {
            FilmLimits { local: 12000, streamed: 20000, transition: 600, release: 400, sidecars: 20, tries: TRIES, soon: SOON, again: AGAIN }
        }
        pub fn film_prefs() -> FilmPreferences {
            FilmPreferences { audio: AUDIO.into(), subtitle: TITLES.into(), off: OFF.into() }
        }
        pub fn film_choice(code: Option<&str>, subtitle: bool, off: bool) -> Option<FilmChoice> {
            let value = if subtitle && off { OFF.into() } else { language(code?)? };
            Some(FilmChoice { key: if subtitle { TITLES } else { AUDIO }.into(), value })
        }
        pub fn film_language(code: Option<&str>) -> Option<String> {
            code.and_then(language)
        }
        pub fn film_known(code: Option<&str>) -> bool {
            film_language(code).is_some_and(|c| known(&c))
        }
        pub fn film_match(tracks: Vec<FilmTrack>, wanted: Option<&str>) -> Option<u32> {
            Some(matching(&tracks, wanted?)? as u32)
        }
        pub fn film_plan(
            audio: Vec<FilmTrack>,
            subtitles: Vec<FilmTrack>,
            audio_on: Option<&str>,
            subtitle_on: Option<&str>,
            sound: &str,
            caption: &str,
        ) -> FilmPlan {
            let heard = shown(&audio, audio_on).or_else(|| audio.first().map(|t| t.id.clone()));
            let active = shown(&subtitles, subtitle_on);
            let next =
                if audio.len() > 1 { matching(&audio, sound).map(|i| audio[i].id.clone()).filter(|id| Some(id) != heard.as_ref()) } else { None };
            let subtitle = if caption == OFF {
                None
            } else {
                matching(&subtitles, caption).map(|i| subtitles[i].id.clone()).filter(|id| Some(id.as_str()) != subtitle_on)
            };
            FilmPlan {
                audio: next,
                subtitle,
                subtitles_off: caption == OFF && subtitle_on.is_some(),
                heard,
                shown: active,
                choosable: audio.len() > 1 || !subtitles.is_empty(),
            }
        }
        pub fn film_labels(tracks: Vec<FilmTitle>, fallback: &str) -> Vec<String> {
            let mut counts = HashMap::<String, u32>::new();
            let mut names = vec![];
            for (index, t) in tracks.into_iter().enumerate() {
                let title = t.title.as_deref().map(units::trim).filter(|s| !s.is_empty());
                let name = match (t.language, title) {
                    (Some(lang), Some(text)) if !lang.chars().map(small).eq(text.chars().map(small)) => format!("{lang} · {text}"),
                    (Some(lang), _) => lang,
                    (_, Some(text)) => text.into(),
                    _ => format!("{fallback} {}", index + 1),
                };
                let count = counts.entry(name.clone()).or_default();
                *count += 1;
                names.push((name, *count));
            }
            names.into_iter().map(|(name, n)| if counts[&name] > 1 { format!("{name} {n}") } else { name }).collect()
        }
        pub fn film_sidecar(video: &str, other: &str, extensions: Vec<&str>) -> Option<FilmSidecar> {
            let stem =
                video.rsplit_once('.').filter(|(base, _)| !base.is_empty()).map_or(video, |(base, _)| base).chars().map(small).collect::<String>();
            let other = other.chars().map(small).collect::<String>();
            let (name, end) = other.rsplit_once('.')?;
            if name.is_empty() || !extensions.contains(&end) {
                return None;
            }
            let tail = name.strip_prefix(&stem)?;
            let first = if tail.is_empty() { "" } else { tail.strip_prefix('.')?.split('.').next()? };
            Some(FilmSidecar { language: film_known(Some(first)).then(|| first.into()) })
        }
        pub fn film_order(paths: Vec<&str>) -> Vec<u32> {
            let mut indices: Vec<_> = (0..paths.len() as u32).collect();
            indices.sort_by(|&i, &j| units::order(paths[i as usize], paths[j as usize]));
            indices
        }
        pub fn film_tracks(ids: Vec<&str>) -> Vec<u32> {
            ids.into_iter().enumerate().filter_map(|(i, id)| real(id).then_some(i as u32)).collect()
        }
        pub fn film_selected(ids: Vec<String>, selected: Vec<bool>, mode: Option<&str>) -> Option<String> {
            match mode {
                Some("no") => return None,
                Some("auto") | None => {}
                Some(id) => return Some(id.into()),
            }
            ids.into_iter().zip(selected).find_map(|(id, on)| (on && (mode.is_none() || real(&id))).then_some(id))
        }
        pub fn film_track_index(ids: Vec<&str>, id: &str) -> Option<u32> {
            ids.iter().position(|s| *s == id).map(|i| i as u32)
        }
        pub fn film_address(path: &str) -> bool {
            ["http://", "https://", "blob:"].into_iter().any(|prefix| path.starts_with(prefix))
        }
        pub fn film_vtt(path: &str) -> bool {
            path.get(path.len().saturating_sub(4)..).is_some_and(|s| s.eq_ignore_ascii_case(".vtt"))
        }
        pub fn film_ended(ready: bool, playing: bool, duration: i64, position: i64) -> bool {
            ready && !playing && duration > 0 && position >= duration
        }
        pub fn film_buffered(ranges: Vec<FilmRange>, at: i64) -> i64 {
            ranges.into_iter().filter(|r| r.end >= at && r.start <= at.saturating_add(1_000_000)).map(|r| r.end).max().unwrap_or(0).max(0)
        }
        pub fn film_skip(position: i64, duration: i64, right: bool) -> i64 {
            let next = position.saturating_add(if right { 10_000_000 } else { -10_000_000 });
            if next < 0 { 0 } else { next.min(duration) }
        }
        pub fn film_volume(level: f64, toggle: Option<bool>) -> FilmSound {
            let (value, muted) = if let Some(muted) = toggle {
                (if muted && level == 0.0 { 1.0 } else { level }, !muted)
            } else {
                let volume = if level < 0.03 {
                    0.0
                } else if level > 0.97 {
                    1.0
                } else {
                    level
                };
                (volume, volume == 0.0)
            };
            FilmSound { value, muted, output: if muted { 0.0 } else { value } }
        }
        pub fn film_sources(previous: u32, nonempty: bool, held: bool) -> FilmSources {
            let asked = previous.saturating_add(1);
            let sure = nonempty || asked >= TRIES;
            FilmSources { asked, update: sure && (nonempty || !held), wait: if sure { AGAIN } else { SOON } }
        }
        pub fn film_clip_name(path: &str, separator: &str, most: u32) -> Option<String> {
            let file = path.rsplit(separator).next()?.rsplit('/').next()?;
            let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
            let mut text = String::new();
            let mut gap = false;
            for c in stem.chars() {
                if matches!(c, '_' | '-') {
                    if !gap {
                        text.push(' ');
                    }
                    gap = true;
                } else {
                    gap = false;
                    text.push(c);
                }
            }
            let text = units::trim(&text);
            let c = text.chars().next()?;
            let mut name = if c.len_utf16() == 1 { c.to_uppercase().to_string() } else { c.to_string() };
            name.push_str(&text[c.len_utf8()..]);
            Some(units::trim(&units::start(&name, most as usize)).into())
        }
        pub fn film_clip_allowed(path: &str, extensions: Vec<&str>) -> bool {
            let end = path.rfind('.').map_or("", |i| &path[i..]).to_ascii_lowercase();
            extensions.contains(&end.as_str())
        }
        pub fn film_clip_fits(size: i64, most: i64) -> bool {
            size <= most
        }
    }
}

#[cfg(test)]
mod tests;
