//! The fields that survive from a service's post. The app draws the translated edit count beside the place.
use super::*;

struct Field {
    name: String,
    value: String,
    tone: Option<&'static str>,
}

struct Item<'a> {
    link: Link<'a>,
    title: String,
    place: String,
    words: String,
    owner: Option<String>,
    edits: usize,
    fields: Vec<Field>,
    state: Option<(String, &'static str)>,
    ownable: bool,
    translated: bool,
    needs: bool,
    picture: Option<&'a str>,
    at: Option<i64>,
}

fn item<'a>(card: &'a LinkedCard, said: &str, at: Option<i64>) -> Option<Item<'a>> {
    let link = subject(card)?;
    let more = card.fields.iter().filter(|f| f.title.is_empty()).map(|f| f.value.as_str());
    let mut lines: Vec<_> = card.text.split('\n').chain(more).map(units::trim).filter(|l| !l.is_empty()).collect();
    let mut edits = 0;
    lines.retain(|line| {
        let plain = clean(line);
        if units::length(&plain) <= 40
            && let Some(found) = EDITS.first(&plain)
        {
            edits = plain[found].split_ascii_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
            return false;
        }
        true
    });
    let title = title(card, &link, &mut lines)?;
    let mut fields = vec![];
    let (mut status, mut priority, mut owner) = (None, None, None);
    let mut assignable = false;
    for field in &card.fields {
        let mut name = clean(&field.title);
        if name.ends_with(':') {
            name.pop();
        }
        let value = clean(&field.value.replace('\n', ", "));
        if name.is_empty() || value.is_empty() || FILES.is_in(&name) {
            continue;
        }
        let nobody = matches!(value.to_ascii_lowercase().as_str(), "none" | "nobody" | "unassigned" | "-" | "—");
        let important = importance(&value);
        let tone = if PRIORITY.is_in(&name) {
            priority.get_or_insert_with(|| (value.clone(), important));
            Some(important)
        } else if STAGE.is_in(units::trim(&name)) {
            let tone = stage(&value);
            status.get_or_insert_with(|| (value.clone(), tone));
            Some(tone)
        } else if OWNER.is_in(&name) {
            assignable = true;
            if !nobody {
                owner.get_or_insert_with(|| value.clone());
            }
            None
        } else if !nobody && units::length(&value) < 16 && (important != "quiet" || LOW.is_in(&value)) {
            priority.get_or_insert_with(|| (value.clone(), important));
            Some(important)
        } else {
            None
        };
        if fields.len() < 8 {
            fields.push(Field { name, value: short(&value, 120, false), tone });
        }
    }
    let loud = priority.as_ref().is_some_and(|p| p.1 != "quiet") && status.as_ref().is_none_or(|s| s.1 != "good");
    let mut translated = false;
    if status.is_none() && !matches!(link.service, "notion" | "figma" | "linear") {
        let words = [clean(&card.title), clean(said), clean(&card.pretext)].join("\n");
        status = went(&words).map(|(state, tone)| (state.into(), tone));
        translated = status.is_some();
    }
    let state = status.or(priority);
    let needs = owner.is_none() && (loud || state.as_ref().is_some_and(|s| s.1 == "bad"));
    let open = format!("Open in {}", link.service);
    let words = lines.into_iter().map(clean).filter(|s| !s.is_empty() && s != &title && !s.eq_ignore_ascii_case(&open)).collect::<Vec<_>>().join(" ");
    let picture = card.images.first().filter(|_| link.service == "figma").map(|img| img.url.as_str());
    Some(Item {
        place: place(card, said, &link),
        link,
        title,
        words: short(&words, 280, true),
        owner,
        edits,
        fields,
        state,
        translated,
        ownable: assignable || loud,
        needs,
        picture,
        at: card.at.or(at),
    })
}

pub(in crate::work) fn show(card: &LinkedCard, said: &str, at: Option<i64>) -> Option<crate::work::api::WorkPost> {
    use crate::work::api::{WorkDetail, WorkPost};
    let it = item(card, said, at)?;
    Some(WorkPost {
        link: it.link.give(),
        title: it.title,
        place: it.place,
        words: it.words,
        owner: it.owner,
        edits: it.edits as u32,
        ownable: it.ownable,
        needs: it.needs,
        translated: it.translated,
        state: it.state.as_ref().map(|(name, _)| name.clone()),
        tone: it.state.map(|(_, tone)| tone.into()),
        fields: it.fields.into_iter().map(|f| WorkDetail { name: f.name, value: f.value, tone: f.tone.map(str::to_owned) }).collect(),
        picture: it.picture.map(str::to_owned),
        at: it.at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;
    use crate::json::Json;
    use crate::linked::LinkedField;

    fn read(r: &Json) -> LinkedCard {
        let get = |key| r.get_str(key).unwrap_or_default().to_owned();
        let fields = r
            .get("fields")
            .and_then(Json::list)
            .unwrap_or_default()
            .iter()
            .map(|f| LinkedField {
                title: f.get_str("title").unwrap_or_default().into(),
                value: f.get_str("value").unwrap_or_default().into(),
                short: false,
            })
            .collect();
        LinkedCard {
            title: get("title"),
            pretext: get("pretext"),
            footer: get("footer"),
            text: get("text"),
            author: get("author"),
            fields,
            link: r.get_text("link"),
            source: r.get_text("source"),
            images: vec![],
            buttons: vec![],
            color: None,
            at: None,
        }
    }

    #[test]
    fn a_card_about_one_thing() {
        let cases = Json::read(include_str!("../../../vectors/work_cards_v1.json")).unwrap();
        for (i, row) in cases.list().unwrap().iter().enumerate() {
            let row = row.list().unwrap();
            let card = read(&row[0]);
            let got = item(&card, "", Some(42)).map(|it| {
                assert_eq!(it.at, Some(42));
                assert!(it.picture.is_none());
                if i == 0 {
                    assert_eq!(it.edits, 5);
                    assert_eq!(it.fields[1].value, "High");
                    assert_eq!(it.fields[1].tone, Some("attention"));
                }
                json!([
                    it.link.key(),
                    it.title,
                    it.place,
                    it.words,
                    it.state.map(|s| s.1),
                    it.owner,
                    it.ownable,
                    it.needs,
                    it.fields.into_iter().map(|f| f.name).collect::<Vec<_>>()
                ])
            });
            assert_eq!(Json::from(got), row[1], "card {i}");
        }
    }
}
