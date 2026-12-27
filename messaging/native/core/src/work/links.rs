//! Each service's names and what they identify. See lib/work/work_link.dart, lib/github/link.dart and lib/notion/notion.dart.
use super::{Address, Link};
use crate::patterns;

patterns! {
    SLUG = r"^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$";
    ISSUE = r"^(?:[0-9]{1,20}|[A-Z0-9][A-Z0-9_-]{0,60}-[A-Z0-9]{1,12})$";
    DEPLOYMENT = r"^[A-Za-z0-9]{20,40}$";
    PREVIEW = r"^[a-z0-9-]{1,63}\.vercel\.app$";
    LINEAR = r"^[A-Za-z][A-Za-z0-9]{0,9}-[0-9]{1,7}$";
    PROJECT = r"[0-9a-f]{12}$";
    FILE = r"^[A-Za-z0-9]{10,64}$";
    FRAME = r"^[0-9]{1,12}:[0-9]{1,12}$";
    NOTION = r"^(?:[a-z0-9-]+\.)?notion\.(?:so|site|com)$";
    PLAIN = r"[0-9a-f]{32}$";
    DASHED = r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$";
    OWNER = r"^[a-zA-Z0-9][a-zA-Z0-9-]{0,38}$";
    REPO = r"^[a-zA-Z0-9._-]{1,100}$";
    NUMBER = r"^[1-9][0-9]{0,9}$";
    SHA = r"^[a-fA-F0-9]{7,40}$";
}

const SENTRY: &[&str] =
    &["www", "docs", "blog", "status", "help", "us", "de", "develop", "forum", "changelog", "sandbox", "try", "cookbook", "vanguard"];

const VERCEL: &[&str] = &[
    "docs",
    "blog",
    "changelog",
    "templates",
    "pricing",
    "contact",
    "account",
    "dashboard",
    "login",
    "signup",
    "new",
    "legal",
    "guides",
    "integrations",
    "marketplace",
    "solutions",
    "help",
    "security",
    "about",
    "careers",
    "customers",
    "enterprise",
    "home",
    "kb",
    "oauth",
    "import",
    "teams",
    "support",
    "academy",
    "events",
    "partners",
    "products",
    "design",
    "font",
    "ai",
    "api",
    "abuse",
    "geist",
];

const GITHUB: &[&str] = &[
    "account",
    "apps",
    "business",
    "collections",
    "contact",
    "dashboard",
    "enterprises",
    "events",
    "explore",
    "features",
    "issues",
    "login",
    "marketplace",
    "new",
    "notifications",
    "orgs",
    "organizations",
    "pricing",
    "pulls",
    "search",
    "security",
    "settings",
    "site",
    "sponsors",
    "topics",
    "trending",
    "users",
];

pub(super) fn identify<'a>(url: &'a str, address: &Address<'_>) -> Option<Link<'a>> {
    let host = address.host.as_str();
    if matches!(host, "github.com" | "www.github.com") {
        return github(url, address);
    }
    let path: Vec<&str> = address.path.iter().map(|s| s.as_ref()).filter(|s: &&str| !s.is_empty()).collect();
    let at = |i: usize| path.get(i).copied().unwrap_or("");
    match host {
        "sentry.io" => sentry(url, "", &path),
        h if h.ends_with(".sentry.io") => sentry(url, h.strip_suffix(".sentry.io")?, &path),
        "vercel.com" | "www.vercel.com" => {
            let team = at(0).to_ascii_lowercase();
            if !SLUG.is_in(&team) || !SLUG.is_in(at(1)) || VERCEL.contains(&team.as_str()) {
                return None;
            }
            if DEPLOYMENT.is_in(at(2)) {
                return Some(Link::new(url, "vercel", "deployment", format!("dpl_{}", at(2)), &team, at(1)));
            }
            (path.len() == 2).then(|| Link::new(url, "vercel", "project", format!("{team}/{}", at(1)), &team, at(1)))
        }
        h if PREVIEW.is_in(h) => Some(Link { unsure: true, ..Link::new(url, "vercel", "deployment", h, "", "") }),
        "expo.dev" | "www.expo.dev" => {
            if at(0) != "accounts" || at(2) != "projects" || !SLUG.is_in(at(1)) || !SLUG.is_in(at(3)) {
                return None;
            }
            let kind = match at(4) {
                "builds" => "build",
                "updates" => "update",
                "submissions" => "submission",
                _ => return None,
            };
            let id = at(5).to_ascii_lowercase();
            (id.len() == 36 && DASHED.is_in(&id)).then(|| Link::new(url, "expo", kind, id, at(1), at(3)))
        }
        "linear.app" if SLUG.is_in(at(0)) => {
            let id = at(2);
            match at(1) {
                "issue" if LINEAR.is_in(id) => Some(Link::new(url, "linear", "issue", id.to_ascii_uppercase(), at(0), "")),
                "project" => Some(Link::new(url, "linear", "project", &id[PROJECT.first(id)?], at(0), "")),
                _ => None,
            }
        }
        "www.figma.com" | "figma.com" => {
            if !matches!(at(0), "file" | "design" | "board" | "slides" | "proto" | "deck") || !FILE.is_in(at(1)) {
                return None;
            }
            let node = address.param("node-id").unwrap_or_default().replace('-', ":");
            Some(Link::new(url, "figma", "file", at(1), "", if FRAME.is_in(&node) { &node } else { "" }))
        }
        h if NOTION.is_in(h) => notion(url, address, &path),
        _ => None,
    }
}

fn sentry<'a>(url: &'a str, org: &str, path: &[&str]) -> Option<Link<'a>> {
    let (org, rest) = match path {
        ["organizations", who, tail @ ..] if org.is_empty() => (who.to_ascii_lowercase(), tail),
        _ => (org.into(), path),
    };
    let ["issues", id, ..] = rest else { return None };
    if org.contains('.') || !SLUG.is_in(&org) || SENTRY.contains(&org.as_str()) || !ISSUE.is_in(id) {
        return None;
    }
    Some(Link::new(url, "sentry", "issue", *id, &org, ""))
}

fn github<'a>(url: &'a str, address: &Address<'_>) -> Option<Link<'a>> {
    let path = &address.path;
    let owner: &str = path.first()?;
    let name = path.get(1)?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    if !OWNER.is_in(owner) || GITHUB.contains(&owner.to_ascii_lowercase().as_str()) || !REPO.is_in(name) || matches!(name, "." | "..") {
        return None;
    }
    let repo = format!("/repos/{owner}/{name}");
    if let [_, _, kind, id, ..] = path.as_slice() {
        let item = match kind.as_ref() {
            "issues" if NUMBER.is_in(id) => Some(("issue", "issues")),
            "pull" if NUMBER.is_in(id) => Some(("pull", "pulls")),
            "commit" if SHA.is_in(id) => Some(("commit", "commits")),
            _ => None,
        };
        if let Some((kind, group)) = item {
            return Some(Link::new(url, "github", kind, format!("{repo}/{group}/{id}"), owner, ""));
        }
    }
    Some(Link::new(url, "github", "repository", repo, owner, ""))
}

fn page_id(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    if let Some(range) = PLAIN.first(&lower) {
        let s = &lower[range];
        return Some(format!("{}-{}-{}-{}-{}", &s[..8], &s[8..12], &s[12..16], &s[16..20], &s[20..]));
    }
    Some(lower[DASHED.first(&lower)?].into())
}

fn notion<'a>(url: &'a str, address: &Address<'_>, path: &[&str]) -> Option<Link<'a>> {
    if path.first() == Some(&"ds")
        && let Some(db) = address.param("db")
        && db.len() == 32
        && let Some(id) = page_id(&db)
    {
        return Some(Link::new(url, "notion", "board", id, "", ""));
    }
    let (id, kind) = if let Some(row) = address.param("p").and_then(|peek| page_id(&peek)) {
        (row, "page")
    } else {
        (page_id(path.last()?)?, if address.param("v").is_some() { "board" } else { "page" })
    };
    let names = path.strip_prefix(&["p"]).unwrap_or(path);
    let first = if names.len() > 1 { names[0] } else { address.host.strip_suffix(".notion.site").unwrap_or("") };
    Some(Link::new(url, "notion", kind, id, if SLUG.is_in(first) { first } else { "" }, ""))
}
