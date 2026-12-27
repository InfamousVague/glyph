//! Link previews. The device supplies the URI library and does I/O via the
//! relay. No step grants permission to visit a link directly.
use crate::json::Json;
use crate::relays::address::escaped;
use crate::text::{format::web_links, is_gap, units};
use crate::{calls, patterns, wire};
use std::collections::HashSet;

wire! {
    pub struct EmbedAddress {
        pub scheme: String,
        pub host: String,
        pub path: String,
        pub segments: Vec<String>,
    }
    pub struct EmbedItem {
        pub kind: String,
        pub slug: String,
    }
    pub struct EmbedLink {
        pub service: Option<String>,
        pub source: String,
        pub picture: bool,
        pub item: Option<EmbedItem>,
        pub allowed: bool,
        pub expect_picture: bool,
        pub expect_image: bool,
        pub expect_author: bool,
    }
    pub struct EmbedData {
        pub site: Option<String>,
        pub title: Option<String>,
        pub author: Option<String>,
        pub image: Option<String>,
        pub relative: bool,
        pub picture: bool,
    }
    pub struct EmbedStep {
        pub phase: String,
        pub request: Option<String>,
        pub card: Option<EmbedData>,
        pub candidates: Vec<String>,
    }
    pub struct EmbedLimits {
        pub connect: u32,
        pub read: u32,
        pub response: u32,
        pub bytes: u32,
        pub redirects: bool,
    }
    pub struct EmbedLinks {
        pub links: Vec<String>,
        pub discard: u32,
    }
}

// First match wins. A subdomain with its own mark precedes its parent.
const SERVICES: &[(&str, &[&str])] = &[
    ("youtubemusic", &["music.youtube.com"]),
    ("youtube", &["youtube.com", "youtu.be"]),
    ("spotify", &["open.spotify.com", "spotify.link"]),
    ("applemusic", &["music.apple.com"]),
    ("applepodcasts", &["podcasts.apple.com"]),
    ("soundcloud", &["soundcloud.com", "on.soundcloud.com"]),
    ("vimeo", &["vimeo.com"]),
    ("tiktok", &["tiktok.com", "vm.tiktok.com"]),
    ("x", &["x.com", "twitter.com"]),
    ("reddit", &["reddit.com", "redd.it"]),
    ("instagram", &["instagram.com"]),
    ("twitch", &["twitch.tv"]),
    ("bandcamp", &["bandcamp.com"]),
    ("pinterest", &["pinterest.com", "pin.it"]),
    ("klipy", &["klipy.com"]),
    ("tenor", &["tenor.com"]),
    ("giphy", &["giphy.com"]),
];

fn service(host: &str) -> Option<&'static str> {
    let host = ["www.", "m.", "mobile."].into_iter().find_map(|p| host.strip_prefix(p)).unwrap_or(host);
    SERVICES
        .iter()
        .find_map(|&(id, hosts)| hosts.iter().any(|&h| host == h || host.strip_suffix(h).is_some_and(|part| part.ends_with('.'))).then_some(id))
}

fn endpoint(id: &str, url: &str) -> Option<String> {
    let base = match id {
        "youtubemusic" | "youtube" => "www.youtube.com/oembed",
        "spotify" => "open.spotify.com/oembed",
        "soundcloud" => "soundcloud.com/oembed",
        "vimeo" => "vimeo.com/api/oembed.json",
        "tiktok" => "www.tiktok.com/oembed",
        "x" => "publish.twitter.com/oembed",
        "reddit" => "www.reddit.com/oembed",
        _ => return None,
    };
    let extra = if id == "x" { "&omit_script=1" } else { "" };
    Some(format!("https://{base}?url={}&format=json{extra}", escaped(url)))
}

fn gifs(id: &str) -> bool {
    matches!(id, "klipy" | "tenor" | "giphy")
}

fn picture(u: &EmbedAddress) -> bool {
    u.scheme == "https"
        && !u.host.is_empty()
        && u.path.rsplit_once('.').is_some_and(|(_, ext)| ["gif", "webp", "png", "jpg", "jpeg"].iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

fn item(u: &EmbedAddress) -> Option<EmbedItem> {
    if u.scheme != "https" || !matches!(u.host.as_str(), "klipy.com" | "www.klipy.com") {
        return None;
    }
    let mut parts = u.segments.iter().filter(|s| !s.is_empty());
    let (kind, slug) = (parts.next()?, parts.next()?);
    if parts.next().is_some()
        || !matches!(kind.as_str(), "gifs" | "stickers" | "clips" | "memes")
        || !(1..=120).contains(&slug.len())
        || !slug.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return None;
    }
    Some(EmbedItem { kind: kind.clone(), slug: slug.clone() })
}

fn clean(text: &str) -> Option<String> {
    let value = text.split(is_gap).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
    let value = units::trim(&value);
    (!value.is_empty()).then(|| value.into())
}

fn unescape(t: &str) -> String {
    t.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

patterns! {
    PARAGRAPH = r"(?s)<p[^>]*>.*?</p>";
    TAG = r"<[^>]+>";
    TITLE = r"(?i)<title[^>]*>[^<]*</title>";
    META = r"(?i)<meta\b[^>]*>";
    KEY = r#"(?i)(?:property|name)\s*=\s*["'][^"']+["']"#;
    CONTENT = r#"(?i)content\s*=\s*["'][^"']*["']"#;
    MOVING = r#"(?i)<meta\b[^>]*property\s*=\s*["']og:image["'][^>]*content\s*=\s*["'][^"']+\.gif["']"#;
}

fn html_words(html: &str) -> Option<String> {
    let text = PARAGRAPH.first(html).and_then(|span| html[span].split_once('>')?.1.strip_suffix("</p>")).unwrap_or(html);
    let mut plain = String::new();
    let mut start = 0;
    for tag in TAG.all(text) {
        plain.push_str(&text[start..tag.start]);
        plain.push(' ');
        start = tag.end;
    }
    plain.push_str(&text[start..]);
    clean(&unescape(&plain))
}

fn page(html: &str, id: &str) -> EmbedData {
    let head = units::cut(html, 200_000);
    let fields = META
        .all(head)
        .into_iter()
        .filter_map(|span| {
            let tag = &head[span];
            let key = tag[KEY.first(tag)?].split(['"', '\'']).nth(1)?;
            let value = units::trim(tag[CONTENT.first(tag)?].split(['"', '\'']).nth(1)?);
            (!value.is_empty()).then_some((key, value))
        })
        .collect::<Vec<_>>();
    let meta = |keys: &[&str]| keys.iter().find_map(|key| fields.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| unescape(v)));
    let title = meta(&["og:title", "twitter:title"]).or_else(|| {
        let (_, text) = head.get(TITLE.first(head)?)?.split_once('>')?;
        Some(unescape(text.split_once('<')?.0))
    });
    let mut image = meta(&["og:image", "og:image:url", "twitter:image", "twitter:image:src"]);
    if gifs(id)
        && let Some(span) = MOVING.first(head)
    {
        image = head[span].rsplit(['"', '\'']).nth(1).map(unescape);
    }
    EmbedData {
        site: meta(&["og:site_name", "application-name"]),
        title: title.as_deref().and_then(clean),
        author: meta(&["music:musician_description", "og:description", "twitter:description"]).as_deref().and_then(clean),
        relative: image.as_ref().is_some_and(|v| !v.starts_with("http")),
        image,
        picture: false,
    }
}

fn photo(image: String, title: Option<String>) -> EmbedData {
    EmbedData { site: None, title, author: None, image: Some(image), relative: false, picture: true }
}

fn ask(phase: &str, request: &str) -> EmbedStep {
    EmbedStep { phase: phase.into(), request: Some(request.into()), card: None, candidates: vec![] }
}

fn done(card: Option<EmbedData>) -> EmbedStep {
    EmbedStep { phase: "done".into(), request: None, card, candidates: vec![] }
}

fn start(url: &str, link: &EmbedLink, key: &str) -> EmbedStep {
    if !link.allowed {
        return done(None);
    }
    if link.picture {
        return done(Some(photo(url.into(), None)));
    }
    if !key.is_empty()
        && let Some(item) = &link.item
    {
        return ask("klipy", &format!("https://api.klipy.com/api/v1/{key}/{}/items?slugs={}", item.kind, item.slug));
    }
    if let Some(address) = link.service.as_deref().and_then(|s| endpoint(s, url)) {
        return ask("oembed", &address);
    }
    ask("page", url)
}

fn oembed(data: &Json) -> Option<EmbedData> {
    let title = match data.maybe_str("title")?.as_deref().and_then(clean) {
        Some(title) => Some(title),
        None => data.maybe_str("html")?.as_deref().and_then(html_words),
    };
    Some(EmbedData {
        site: None,
        title,
        author: data.maybe_str("author_name")?.as_deref().and_then(clean),
        image: data.maybe_str("thumbnail_url")?,
        relative: false,
        picture: false,
    })
}

fn klipy(data: &Json) -> Option<EmbedStep> {
    let first = data.get("data")?.get("data")?.list()?.first()?;
    let file = first.get("file")?;
    let mut candidates = vec![];
    for size in ["md", "hd", "sm", "xs"] {
        for form in ["webp", "gif"] {
            if let Some(url) = file.get(size).and_then(|s| s.get(form)).and_then(|f| f.get_str("url")) {
                candidates.push(url.to_owned());
            }
        }
    }
    if candidates.is_empty() {
        return None;
    }
    // Only cast the title when a picture can actually be drawn. A failed
    // cast used to finish the attempt, just as a malformed JSON answer did.
    let card = first.maybe_str("title").map(|title| photo(String::new(), title.as_deref().and_then(clean)));
    Some(EmbedStep { phase: "choose".into(), request: None, card, candidates })
}

fn read(url: &str, id: &str, phase: &str, status: i64, body: &str) -> EmbedStep {
    if phase == "page" {
        if status != 200 {
            return done(None);
        }
        let card = page(body, id);
        if let Some(image) = &card.image {
            return EmbedStep { phase: "resolve".into(), request: None, candidates: vec![image.clone()], card: Some(card) };
        }
        return done(embed_worth_showing(card.title.as_deref(), None).then_some(card));
    }
    if status == 200 {
        let Some(json) = Json::read(body) else { return done(None) };
        if phase == "klipy" {
            if let Some(next) = klipy(&json) {
                return next;
            }
        } else if phase == "oembed" && json.map().is_some() {
            let Some(card) = oembed(&json) else { return done(None) };
            if embed_worth_showing(card.title.as_deref(), card.image.as_deref()) {
                return done(Some(card));
            }
        }
    }
    ask("page", url)
}

fn embed_worth_showing(title: Option<&str>, image: Option<&str>) -> bool {
    title.is_some_and(|s| !units::trim(s).is_empty()) || image.is_some_and(|s| !s.is_empty())
}

#[cfg(test)]
fn embed_page(html: &str, service: Option<&str>) -> EmbedData {
    page(html, service.unwrap_or(""))
}

calls! {
    now {
        pub fn embed_hosts(id: &str) -> Vec<String> {
            SERVICES.iter().find(|(name, _)| *name == id).map(|(_, hosts)| hosts.iter().map(|s| (*s).to_owned()).collect()).unwrap_or_default()
        }
        pub fn embed_endpoint(id: &str, url: &str) -> Option<String> { endpoint(id, url) }
        pub fn embed_link(address: EmbedAddress, others: bool) -> EmbedLink {
            let id = service(&address.host.to_lowercase());
            let picture = picture(&address);
            EmbedLink {
                service: id.map(Into::into),
                source: address.host.strip_prefix("www.").unwrap_or(&address.host).to_owned(),
                picture,
                item: item(&address),
                allowed: others || id.is_some(),
                expect_picture: picture || id.is_some_and(gifs),
                expect_image: !matches!(id, Some("x" | "reddit")),
                expect_author: id != Some("spotify"),
            }
        }
        pub fn embed_start(url: &str, link: EmbedLink, key: &str) -> EmbedStep { start(url, &link, key) }
        pub fn embed_read(url: &str, service: Option<&str>, phase: &str, status: i64, body: &str) -> EmbedStep {
            read(url, service.unwrap_or(""), phase, status, body)
        }
        pub fn embed_choose(url: &str, service: Option<&str>, step: EmbedStep, resolved: Vec<String>, addresses: Vec<EmbedAddress>) -> EmbedStep {
            if step.phase == "choose" {
                let Some(i) = addresses.iter().position(picture) else { return ask("page", url) };
                return done(step.card.map(|mut card| {
                    card.image = resolved.get(i).cloned();
                    card
                }));
            }
            let Some(mut card) = step.card else { return done(None) };
            card.image = resolved.into_iter().next();
            card.relative = false;
            if service.is_some_and(gifs) && addresses.first().is_some_and(picture) && let Some(image) = &card.image {
                return done(Some(photo(image.clone(), None)));
            }
            done(embed_worth_showing(card.title.as_deref(), card.image.as_deref()).then_some(card))
        }
        pub fn embed_limits() -> EmbedLimits {
            EmbedLimits { connect: 6, read: 8, response: 20, bytes: 512 * 1024, redirects: false }
        }
        pub fn embed_route(picture: bool) -> String {
            if picture { "/peek/picture" } else { "/peek" }.into()
        }
        pub fn embed_links(text: &str, cached: u32) -> EmbedLinks {
            let mut seen = HashSet::new();
            let links = web_links(text).into_iter().map(|l| l.address).filter(|s| seen.insert(s.clone())).collect();
            EmbedLinks { links, discard: cached.saturating_sub(499) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // These examples contain plain host names and paths. Real addresses are
    // supplied by the platform's URI library, including decoded path segments.
    fn parts(url: &str) -> EmbedAddress {
        let (scheme, rest) = url.split_once("://").unwrap();
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let path = path.split(['?', '#']).next().unwrap();
        EmbedAddress { scheme: scheme.into(), host: host.into(), path: format!("/{path}"), segments: path.split('/').map(String::from).collect() }
    }

    fn captured() -> Json {
        Json::read(include_str!("../../vectors/plugin_embeds_v1.json")).unwrap()
    }

    fn fields(card: EmbedData) -> Json {
        Json::List(vec![card.site.into(), card.title.into(), card.author.into(), card.image.into(), card.picture.into()])
    }

    #[test]
    fn service_and_destination_replay() {
        for row in captured().get("links").unwrap().list().unwrap() {
            let [url, id, api, pic, kind, slug] = row.list().unwrap() else { panic!() };
            let url = url.str().unwrap();
            let found = embed_link(parts(url), false);
            assert_eq!(found.service.as_deref(), id.str(), "{url}");
            assert_eq!(found.allowed, id.str().is_some(), "{url}");
            assert_eq!(found.service.as_deref().and_then(|s| endpoint(s, url)).as_deref(), api.str(), "{url}");
            assert_eq!(found.picture, pic.bool().unwrap(), "{url}");
            assert_eq!(found.item.as_ref().map(|it| it.kind.as_str()), kind.str(), "{url}");
            assert_eq!(found.item.as_ref().map(|it| it.slug.as_str()), slug.str(), "{url}");
        }
    }

    #[test]
    fn page_metadata_replays() {
        for row in captured().get("pages").unwrap().list().unwrap() {
            let [html, id, wanted] = row.list().unwrap() else { panic!() };
            let mut got = embed_page(html.str().unwrap(), id.str());
            if got.relative {
                got.image = Some(format!("https://test.example{}", got.image.unwrap()));
            }
            assert_eq!(fields(got), *wanted, "{html:?}");
        }
    }

    #[test]
    fn requests_failures_and_fallbacks_replay() {
        for row in captured().get("calls").unwrap().list().unwrap() {
            let [url, body, html, asked, wanted] = row.list().unwrap() else { panic!() };
            let url = url.str().unwrap();
            let link = embed_link(parts(url), true);
            let id = link.service.as_deref();
            let mut step = start(url, &link, "example");
            let mut calls = vec![];
            for _ in 0..5 {
                if let Some(request) = step.request {
                    let answer = if request == url { html } else { body };
                    calls.push(request);
                    step = embed_read(url, id, &step.phase, 200, answer.str().unwrap());
                } else if !step.candidates.is_empty() {
                    let images = step.candidates.clone();
                    let addresses = images.iter().map(|s| parts(s)).collect();
                    step = embed_choose(url, id, step, images, addresses);
                } else {
                    break;
                }
            }
            assert_eq!(step.phase, "done");
            assert_eq!(Json::from(calls), *asked, "{url}");
            assert_eq!(step.card.map_or(Json::Null, fields), *wanted, "{url}");
        }
    }
}
