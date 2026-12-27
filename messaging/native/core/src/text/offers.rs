//! Quick actions and follow-ups found in a message. Times here use local wall time expressed in milliseconds as if
//! the calendar read UTC. The device converts to its own time zone when it opens a calendar or sets a reminder.
use super::patterns::Pattern;
use super::units;
use crate::strangers::sign_in_code;
use crate::time::{self, DAY, HOUR, MINUTE};
use crate::{calls, names, patterns, wire};

patterns! {
    RELATIVE = r"today|tonight|tomorrow|tmrw|tmr";
    WEEKDAY = r"(?:this |next |on )?(?:mon|tue|wed|thu|fri|sat|sun)[a-z]*\.?";
    MONTH = r"(?:jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.? \d{1,2}(?:st|nd|rd|th)?";
    DATE = r"\d{1,2}/\d{1,2}(?:/\d{2,4})?";
    AM_PM = r"\d{1,2}(?::\d{2})? ?(?:am|pm|a\.m\.|p\.m\.)";
    AT = r"(?:at|@) \d{1,2}(?::\d{2})?";
    CLOCK = r"(?:[01]?\d|2[0-3]):[0-5]\d";
    EVENING = r"tonight|evening|dinner|night|drinks|pm";
    STREET = r"(?:^|[^\w#])\d{1,6} (?:[NSEW]\.? )?(?:[A-Za-z0-9.]+ ){0,4}(?:Street|St|Avenue|Ave|Rd|Road|Drive|Dr|Ln|Lane|Blvd|Boulevard|Ct|Court|Way|Place|Pl|Pkwy|Parkway|Hwy|Highway|Circle|Cir|Terrace|Ter|Trl|Trail)\.?(?:,? (?:(?:Apt|Suite|Ste|Unit|#) ?[\w-]+,? )?[A-Z][a-zA-Z]+(?: [A-Z][a-zA-Z]+)?,? ?(?:[A-Z]{2})?(?: \d{5})?)?(?:$|[^\w])";
    UPS = r"(?i)1Z[0-9A-Z]{16}";
    USPS = r"9[2-5]\d{18,24}";
    FEDEX = r"\d{20}|\d{15}|\d{12}";
    NUMBER = r"(?:\+?1[ .-]?)?\(?\d{3}\)?[ .-]?\d{3}[ .-]\d{4}";
    STARTS = r"^(?:are|is|can|could|will|would|do|does|did|have|has|should|want|wanna)\b";
    ASKS = r"^(?:shall|when|where|what|who|why|how)\b|(?:^|[^a-z])(?:let me know|lmk|get back to me|text me back|call me back|thoughts\b|rsvp)";
    THANKS = r"thanks|thank you|thx|ty|appreciate";
    HOW = r"how (?:are|r) (?:you|u)|how's it going|how have you been|what's up|wyd";
    WHERE = r"where are you|where r u|eta|how long|how far|almost here|you close";
    CALL = r"call me|can you call|give me a call|ring me";
    LOVE = r"love you|miss you|luv u|ily";
    WISH = r"happy birthday|congrats|congratulations";
    SORRY = r"(?:^|[^a-z])(?:sorry|my bad|apologi)";
    WILL = r"i'll|i will|will do|i can|let me|i'm going to|gonna";
    PROMISE = r"(?:^|[^a-z])(?:send|call|text|check|look|get back|email|bring|pay|book|ask|find|share|grab|pick up|drop off)";
    LATER = r"later|soon|in a bit|after work";
}

fn bounded<'a>(text: &'a str, pattern: &Pattern, left: fn(&u8) -> bool, right: fn(&u8) -> bool) -> Option<&'a str> {
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(found) = pattern.first(&text[from..]) {
        let (i, j) = (from + found.start, from + found.end);
        if !bytes[..i].last().is_some_and(left) && !bytes.get(j).is_some_and(right) {
            return text.get(i..j);
        }
        // A rejected match can overlap the next candidate, such as the last digit of a ZIP before
        // a phone number. These expressions all start with a single ASCII character.
        from = i + 1;
    }
    None
}

fn word<'a>(text: &'a str, pattern: &Pattern) -> Option<&'a str> {
    bounded(text, pattern, u8::is_ascii_alphabetic, u8::is_ascii_alphabetic)
}

fn street(text: &str) -> Option<String> {
    // Consume both boundaries in the pattern. A rejected number inside a tracking code must leave the
    // next street number available. A space before the ZIP is not the end of the address.
    let found = STREET.first(text)?;
    let bytes = text.as_bytes();
    let start = found.start + usize::from(!bytes[found.start].is_ascii_digit());
    let end = found.end - usize::from(!bytes[found.end - 1].is_ascii_alphanumeric());
    Some(text.get(start..end)?.trim_end().trim_end_matches([',', '.']).into())
}

fn tracking(text: &str) -> Option<ParcelLink> {
    let (carrier, url) = if let Some(n) = bounded(text, &UPS, u8::is_ascii_alphanumeric, u8::is_ascii_alphanumeric) {
        ("UPS", format!("https://www.ups.com/track?tracknum={}", n.to_ascii_uppercase()))
    } else if let Some(n) = bounded(&text.replace(' ', ""), &USPS, u8::is_ascii_digit, u8::is_ascii_digit) {
        ("USPS", format!("https://tools.usps.com/go/TrackConfirmAction?tLabels={n}"))
    } else if text.to_ascii_lowercase().contains("fedex") {
        let n = bounded(text, &FEDEX, u8::is_ascii_digit, u8::is_ascii_digit)?;
        ("FedEx", format!("https://www.fedex.com/fedextrack/?trknbr={n}"))
    } else {
        return None;
    };
    Some(ParcelLink { carrier: carrier.into(), url })
}

fn number(text: &str) -> Option<String> {
    let end = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'/');
    bounded(text, &NUMBER, end, end).map(Into::into)
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const WEEK: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

fn day(s: &str, today: i64, rel: Option<&str>) -> Option<i64> {
    if let Some(rel) = rel {
        return Some(if matches!(rel, "today" | "tonight") { today } else { today + DAY });
    }
    let slash = |b: &u8| b.is_ascii_digit() || *b == b'/';
    let (m, d, y) = if let Some(it) = bounded(s, &MONTH, u8::is_ascii_alphabetic, u8::is_ascii_digit) {
        let m = MONTHS.iter().position(|m| it.starts_with(*m))? as i64 + 1;
        let d = it.split_once(' ')?.1.trim_end_matches(|c: char| c.is_ascii_alphabetic()).parse().ok()?;
        (m, d, None)
    } else if let Some(it) = bounded(s, &DATE, slash, slash) {
        let mut parts = it.split('/').map(|n| n.parse::<i64>().ok());
        (parts.next()??, parts.next()??, parts.next().flatten().map(|y| 2000 + y % 100))
    } else {
        let it = word(s, &WEEKDAY)?.split(' ').next_back()?;
        let wanted = WEEK.iter().position(|w| it.starts_with(*w))? as i64;
        let weekday = (today / DAY + 3).rem_euclid(7);
        return Some(today + ((wanted - weekday - 1).rem_euclid(7) + 1) * DAY);
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let year = time::day(today).rsplitn(3, '-').nth(2)?.parse().ok()?;
    let at = time::day_number(y.unwrap_or(year), m, d) * DAY;
    Some(if y.is_none() && at < today - 7 * DAY { time::day_number(year + 1, m, d) * DAY } else { at })
}

fn when(s: &str, now: i64) -> Option<MessageTime> {
    let today = now.div_euclid(DAY) * DAY;
    let rel = word(s, &RELATIVE);
    let day = day(s, today, rel);
    let colon = |b: &u8| b.is_ascii_digit() || *b == b':';
    let read = |s: &str| {
        let (h, m) = s.split_once(':').unwrap_or((s, "0"));
        Some((h.parse::<i64>().ok()?, m.parse::<i64>().ok()?))
    };
    let hour = if let Some(t) = bounded(s, &AM_PM, colon, u8::is_ascii_alphabetic) {
        let (h, m) = read(t.trim_end_matches(|c: char| !c.is_ascii_digit()))?;
        Some((h % 12 + if t.contains('p') { 12 } else { 0 }, m))
    } else if let Some(t) = bounded(s, &AT, u8::is_ascii_alphabetic, |c| c.is_ascii_digit() || matches!(c, b':' | b'/')) {
        let (h, m) = read(t.split_once(' ')?.1)?;
        (1..=12).contains(&h).then(|| (if h < 8 || word(s, &EVENING).is_some() { h % 12 + 12 } else { h }, m))
    } else if let Some(t) = bounded(s, &CLOCK, colon, colon).filter(|_| day.is_some()) {
        read(t)
    } else {
        None
    };
    let Some((h, m)) = hour else { return Some(MessageTime { at: day?, all_day: true }) };
    if m > 59 {
        return None;
    }
    let at = day.unwrap_or(today) + h * HOUR + m * MINUTE;
    Some(MessageTime { at: if day.is_none() && at < now { at + DAY } else { at }, all_day: false })
}

names! {
    pub enum SuggestedReplies { Thanks, How, Where, Call, Love, Birthday, Sorry, YesNo, Plan, Question, Date, Other }
    pub enum QuickOffer { Code, Track, Event, Map, Call }
}

wire! {
    pub struct MessageTime {
        pub at: i64,
        pub all_day: bool,
    }
    pub struct ParcelLink {
        pub carrier: String,
        pub url: String,
    }
    pub struct MessageOffers {
        pub code: Option<String>,
        pub tracking: Option<ParcelLink>,
        pub event: Option<MessageTime>,
        pub address: Option<String>,
        pub number: Option<String>,
        pub buttons: Vec<QuickOffer>,
        pub asks: bool,
        pub replies: SuggestedReplies,
        pub remind: Option<i64>,
        pub later: bool,
    }
    pub struct ReplyLine {
        pub mine: bool,
        pub who: String,
        pub text: String,
    }
    pub struct ReplySummary {
        pub text: String,
        pub message: bool,
        pub count: u32,
    }
}

fn replies(s: &str, asks: bool, event: bool) -> SuggestedReplies {
    use SuggestedReplies::*;
    match () {
        _ if word(s, &THANKS).is_some() => Thanks,
        _ if HOW.is_in(s) => How,
        _ if word(s, &WHERE).is_some() => Where,
        _ if word(s, &CALL).is_some() => Call,
        _ if word(s, &LOVE).is_some() => Love,
        _ if word(s, &WISH).is_some() => Birthday,
        _ if SORRY.is_in(s) => Sorry,
        _ if STARTS.is_in(s) => YesNo,
        _ if event && asks => Plan,
        _ if asks => Question,
        _ if event => Date,
        _ => Other,
    }
}

fn offers(text: &str, now: i64) -> MessageOffers {
    let now = now.clamp(-8_000_000_000_000_000, 8_000_000_000_000_000);
    let s = text.to_lowercase();
    let event = when(&s, now);
    let lower = units::trim(&s).replace('’', "'");
    let asks = lower.contains('?') || STARTS.is_in(&lower) || ASKS.is_in(&lower);
    let replies = replies(&lower, asks, event.is_some());
    let mut later = false;
    let mut remind = None;
    if (lower.starts_with("will ") || word(&lower, &WILL).is_some()) && PROMISE.is_in(&lower) {
        if let Some(t) = event.as_ref().filter(|t| t.at > now) {
            let at = if t.all_day { t.at + 9 * HOUR } else { t.at - 15 * MINUTE };
            remind = Some(if at > now { at } else { t.at });
        } else if word(&lower, &LATER).is_some() {
            remind = Some(now + 3 * HOUR);
            later = true;
        }
    }
    let code = sign_in_code(text);
    let tracking = tracking(text);
    let address = street(text);
    let number = number(text);
    let mut buttons = Vec::new();
    if code.is_some() {
        buttons.push(QuickOffer::Code);
    }
    if tracking.is_some() {
        buttons.push(QuickOffer::Track);
    }
    if code.is_none() && event.as_ref().is_some_and(|t| !t.all_day || t.at.div_euclid(DAY) != now.div_euclid(DAY)) {
        buttons.push(QuickOffer::Event);
    }
    if address.is_some() {
        buttons.push(QuickOffer::Map);
    }
    if number.is_some() && code.is_none() && tracking.is_none() {
        buttons.push(QuickOffer::Call);
    }
    MessageOffers { code, tracking, event, address, number, buttons, asks, replies, remind, later }
}

calls! {
    now {
        /// Message actions, suggested replies and the time to follow up on a promise. Local wall time in milliseconds.
        pub fn message_offers(text: &str, now: i64) -> MessageOffers {
            offers(text, now)
        }
        /// An hour from now, this evening or the next, and tomorrow morning.
        pub fn message_reminders(now: i64) -> Vec<i64> {
            let now = now.clamp(-8_000_000_000_000_000, 8_000_000_000_000_000);
            let today = now.div_euclid(DAY) * DAY;
            vec![now + HOUR, today + 18 * HOUR + if now - today < 17 * HOUR { 0 } else { DAY }, today + DAY + 9 * HOUR]
        }
        /// What to read to catch up, after the person's last reply.
        pub fn reply_summary(recent: Vec<ReplyLine>) -> Option<ReplySummary> {
            let run: Vec<_> = recent.iter().rev().take(20).take_while(|it| !it.mine).collect();
            if run.len() < 4 {
                let longest = run.into_iter().rev().max_by_key(|it| units::length(&it.text))?;
                return (units::length(&longest.text) >= 400).then(|| ReplySummary { text: longest.text.clone(), message: true, count: 1 });
            }
            let lines: Vec<_> = run.iter().rev().map(|it| {
                let who = if it.who.is_empty() { "Them" } else { it.who.as_str() };
                format!("{who}: {}", it.text.replace('\n', " "))
            }).collect();
            Some(ReplySummary { text: lines.join("\n"), message: false, count: run.len() as u32 })
        }
    }
}
