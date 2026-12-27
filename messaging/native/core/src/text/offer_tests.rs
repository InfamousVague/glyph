use super::{companies::*, offers::*, translate::*};
use crate::json::Json;
use crate::time::{HOUR, MINUTE};

#[test]
fn offers_replay_the_messages_and_their_dates() {
    let data = Json::read(include_str!("../../vectors/plugin_offers_v1.json")).unwrap();
    let now = data.get("now").unwrap().int().unwrap();
    let mut wrong = Vec::new();
    for row in data.get("cases").unwrap().list().unwrap() {
        let [words, at, all_day, address, carrier, link, number, asks, promise, translate] = row.list().unwrap() else { panic!() };
        let text = words.str().unwrap();
        let got = message_offers(text, now);
        if got.event.as_ref().map(|t| t.at) != at.int()
            || got.event.as_ref().map(|t| t.all_day) != all_day.bool()
            || got.address.as_deref() != address.str()
            || got.tracking.as_ref().map(|t| t.carrier.as_str()) != carrier.str()
            || got.tracking.as_ref().map(|t| t.url.as_str()) != link.str()
            || got.number.as_deref() != number.str()
            || Some(got.asks) != asks.bool()
            || got.remind != promise.int()
            || Some(translation_worth(text)) != translate.bool()
        {
            wrong.push((row, got, translation_worth(text)));
        }
    }
    assert!(wrong.is_empty(), "{} differences: {:?}", wrong.len(), &wrong[..wrong.len().min(8)]);
}

#[test]
fn sender_names_and_known_hosts_match_the_recording() {
    let data = Json::read(include_str!("../../vectors/plugin_offers_v1.json")).unwrap();
    let companies = code_companies();
    for row in data.get("companies").unwrap().list().unwrap() {
        let [words, name, sender] = row.list().unwrap() else { panic!() };
        let text = words.str().unwrap();
        assert_eq!(code_company(text).map(|n| companies[n as usize].name.as_str()), name.str(), "{text}");
        assert_eq!(code_sender(text).as_deref(), sender.str(), "{text}");
    }
    assert_eq!(code_company("https://coinbase.com.example.net"), None);
    assert_eq!(code_sender("Use this code for Harbor & Vine.").as_deref(), Some("Harbor & Vine"));
    assert_eq!(code_sender("Your code is 482913. - Northfield Bank").as_deref(), Some("Northfield Bank"));
}

#[test]
fn choices_of_actions_and_reminders() {
    let now = 13 * HOUR;
    assert_eq!(message_offers("Your code is 482913 tomorrow", now).buttons, [QuickOffer::Code]);
    assert_eq!(message_offers("Call me back at 7", now).replies, SuggestedReplies::Call);
    assert_eq!(message_offers("Can you do tomorrow?", now).replies, SuggestedReplies::YesNo);
    assert_eq!(message_offers("I'll call you at 2pm", now).remind, Some(14 * HOUR - 15 * MINUTE));
    assert_eq!(message_offers("tonight", now).buttons, []);
    assert_eq!(message_reminders(17 * HOUR), [18 * HOUR, 42 * HOUR, 33 * HOUR]);
    let them = ReplyLine { mine: false, who: String::new(), text: "two\nlines".into() };
    assert!(reply_summary(vec![them.clone(); 3]).is_none());
    let got = reply_summary(vec![them; 4]).unwrap();
    assert_eq!(got.count, 4);
    assert_eq!(got.text.lines().next(), Some("Them: two lines"));
}

#[test]
fn translation_uses_the_available_models_and_distinguishes_a_retry() {
    assert_eq!(translation_tag("Français", true).as_deref(), Some("fr"));
    assert_eq!(translation_target(Some("unknown"), Some("nb-NO")), "no");
    assert_eq!(translation_target(None, Some("fil")), "tl");
    assert_eq!(translation_languages().len(), 59);
    assert!(translation_view("hola", "done", Some(" hola "), false).is_none());
    assert!(translation_view("hola", "same", None, false).is_none());
    assert_eq!(translation_view("hola", "offline", None, false).unwrap().again, Some(20_000));
    assert_eq!(translation_view("hola", "waiting-wifi", None, true).unwrap().again, Some(30_000));
    assert_eq!(translation_view("hola", "fetching", None, true).unwrap().again, Some(4_000));
    let request = |asked| {
        translation_decision(TranslationInput {
            text: "Your verification code is 482913",
            outgoing: Some(false),
            has_id: true,
            can_translate: true,
            auto: true,
            asked,
            held: false,
            translated: false,
            flipped: false,
        })
        .request
    };
    assert!(!request(false));
    assert!(request(true));
}
