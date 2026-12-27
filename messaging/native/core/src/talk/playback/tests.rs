use super::*;
use serde_json::{Value, json};

fn dart() -> Value {
    serde_json::from_str(include_str!("../../../vectors/film_tracks_v1.json")).unwrap()
}

#[test]
fn preferred_audio_and_subtitles() {
    let dart = dart();
    for row in dart["language"].as_array().unwrap() {
        assert_eq!(row[1].as_str(), film_language(row[0].as_str()).as_deref());
        assert_eq!(row[2], film_known(row[0].as_str()));
    }
    let track = |id: &str| FilmTrack { id: id.into(), language: Some(id.into()) };
    for row in dart["plan"].as_array().unwrap() {
        let plan = film_plan(
            ["en", "spa", "Japanese", "en", "und"].map(track).into(),
            ["de", "eng", "fra"].map(track).into(),
            None,
            row[2].as_str(),
            row[0].as_str().unwrap(),
            row[1].as_str().unwrap(),
        );
        assert_eq!(row[3].as_str(), plan.audio.as_deref());
        assert_eq!(row[4].as_str(), plan.subtitle.as_deref());
        assert_eq!(row[5], plan.subtitles_off);
        assert_eq!(row[6].as_str(), plan.heard.as_deref());
        assert_eq!(row[7].as_str(), plan.shown.as_deref());
    }
    let names = ["English", "Spanish", "JAPANESE", "English", ""].map(|s| FilmTitle { language: (!s.is_empty()).then(|| s.into()), title: None });
    assert_eq!(dart["labels"], json!(film_labels(names.into(), "Track")));
    assert_eq!(film_choice(None, true, true).unwrap().value, "off");
    assert!(film_choice(Some("und"), true, false).is_none());
}

#[test]
fn sidecars_and_clip_names() {
    let dart = dart();
    let names = ["film.srt", "Film.eng.forced.vtt", "FILM.ZH-Hans.ass", "film2.vtt", "film.ssa", "film.abc.srt", "film.jpg", "some.srt"];
    let rows: Vec<_> = film_order(names.to_vec())
        .into_iter()
        .filter_map(|index| {
            let name = names[index as usize];
            let item = film_sidecar("film.MOV", name, vec!["srt", "vtt", "ass", "ssa"])?;
            Some(json!([name, item.language]))
        })
        .collect();
    assert_eq!(dart["beside"], json!(rows));
    for row in dart["sound"].as_array().unwrap() {
        assert_eq!(row[1], film_clip_name(row[0].as_str().unwrap(), "/", 32).unwrap_or_else(|| "Sound".into()));
    }
    assert_eq!(film_limits().sidecars, 20);
}

#[test]
fn queue_and_player_limits() {
    for row in dart()["poll"].as_array().unwrap() {
        let plan = film_sources(row[0].as_u64().unwrap() as u32 - 1, row[1].as_bool().unwrap(), row[2].as_bool().unwrap());
        assert_eq!(row[3], plan.update);
        assert_eq!(row[4], plan.wait);
    }
    assert_eq!(film_volume(0.0, Some(true)).output, 1.0);
    assert_eq!(film_volume(0.029, None).value, 0.0);
    assert_eq!(film_volume(0.03, None).value, 0.03);
    assert_eq!(film_volume(0.97, None).value, 0.97);
    assert_eq!(film_skip(3, 100, true), 100);
    assert_eq!(film_skip(95, 100, false), 0);
    assert_eq!(film_buffered(vec![FilmRange { start: 1_000_000, end: 1_000_100 }, FilmRange { start: 1_000_001, end: 1_000_200 }], 0), 1_000_100);
    assert_eq!(film_tracks(vec!["auto", "no", "no2", "ok"]), [2, 3]);
    assert_eq!(film_selected(["auto", "no", "en"].map(String::from).into(), vec![true, true, true], Some("auto")).as_deref(), Some("en"));
    assert!(film_ended(true, false, 100, 100));
}
