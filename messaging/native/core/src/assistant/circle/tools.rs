//! Tools and argument lists for the two kinds of circle jobs.
use crate::{calls, patterns, wire};

const ALLOWED: &[&str] = &[
    "Read",
    "Edit",
    "Write",
    "Glob",
    "Grep",
    "TodoWrite",
    "Bash(flutter test:*)",
    "Bash(flutter analyze:*)",
    "Bash(flutter pub get:*)",
    "Bash(dart:*)",
    "Bash(git status:*)",
    "Bash(git diff:*)",
    "Bash(git log:*)",
    "Bash(git show:*)",
    "Bash(git add:*)",
    "Bash(git commit:*)",
    "Bash(git restore:*)",
    "Bash(git grep:*)",
    "Bash(ls:*)",
    "Bash(grep:*)",
    "Bash(rg:*)",
    "Bash(find:*)",
    "Bash(head:*)",
    "Bash(tail:*)",
    "Bash(wc:*)",
    "Bash(sed -n:*)",
];
const DENIED: &[&str] = &["Bash(git push:*)", "Bash(git checkout main:*)", "Bash(git reset --hard:*)", "Bash(node:*)", "Bash(curl:*)", "WebFetch"];
const EXTRA: &[&str] = &[
    "Bash(git:*)",
    "Bash(flutter:*)",
    "Bash(cd:*)",
    "Bash(cp:*)",
    "Bash(mkdir:*)",
    "Bash(diff:*)",
    "Bash(cmp:*)",
    "Bash(ps:*)",
    "Bash(cat:*)",
    "Bash(shasum:*)",
    "Bash(sleep:*)",
    "Bash(curl -s:*)",
    "Bash(curl -sS:*)",
    "Bash(curl -fsS:*)",
    "Bash(gh workflow run:*)",
    "Bash(gh run:*)",
    "Bash(gh release view:*)",
    "Bash(node tool/release/release.mjs:*)",
    "Bash(node tool/release/release-web.mjs:*)",
    "Bash(node tool/release/release-mac.mjs:*)",
    "Bash(node tool/release/release-linux.mjs:*)",
    "Bash(node tool/release/release-windows.mjs:*)",
    "Bash(node tool/release/release-github.mjs:*)",
    "Bash(node tool/release/publish-source.mjs:*)",
];
const RELEASE_DENIED: &[&str] = &[
    "Bash(git push:*)",
    "Bash(git push --force:*)",
    "Bash(git reset --hard:*)",
    "Bash(git clean:*)",
    "Bash(node tool/deploy-:*)",
    "Bash(rm -rf /:*)",
    "Bash(rm -rf ~:*)",
    "WebFetch",
];

patterns! {
    WORD=r#""[^"]*"|'[^']*'|[^\s"']+"#;
}

wire! {
    pub struct CircleTools {pub allowed:Vec<String>,pub denied:Vec<String>,pub prefixes:Vec<String>,pub limit_ms:i64}
}

fn tools(release: bool) -> CircleTools {
    let allowed: Vec<_> = ALLOWED.iter().chain(if release { EXTRA.iter() } else { [].iter() }).map(|s| s.to_string()).collect();
    let denied = if release { RELEASE_DENIED } else { DENIED }.iter().map(|s| s.to_string()).collect();
    let prefixes = allowed.iter().filter_map(|t| t.strip_prefix("Bash(")?.strip_suffix(":*)").map(str::to_owned)).collect();
    CircleTools { allowed, denied, prefixes, limit_ms: crate::time::HOUR * if release { 3 } else { 1 } }
}

fn arguments(command: &str, release: bool) -> Option<Vec<String>> {
    if command.contains([';', '&', '|', '<', '>', '\n', '\r', '$', '\x60']) {
        return None;
    }
    let args: Vec<_> = WORD
        .all(command)
        .into_iter()
        .map(|range| {
            let w = &command[range];
            if w.starts_with(['\'', '"']) { w[1..w.len() - 1].to_owned() } else { w.to_owned() }
        })
        .collect();
    let first = args.first()?.as_str();
    let words = args.join(" ");
    if !tools(release).prefixes.iter().any(|p| words == *p || words.strip_prefix(p).is_some_and(|s| s.starts_with(' '))) {
        return None;
    }
    if first == "git" && args.iter().any(|s| matches!(s.as_str(), "push" | "clean" | "reset" | "checkout" | "switch")) {
        return None;
    }
    if first == "find" && args.iter().any(|s| s.starts_with("-exec") || s == "-delete") {
        return None;
    }
    Some(args)
}

calls! {
    now {
        pub fn circle_tools(release:bool)->CircleTools{tools(release)}
        pub fn circle_arguments(command:&str,release:bool)->Option<Vec<String>>{arguments(command,release)}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoted_words_are_one_argument() {
        assert_eq!(arguments("git log 'two words'", false).unwrap(), ["git", "log", "two words"]);
        assert!(arguments("git switch branch", true).is_none());
        assert!(arguments("find . -delete", false).is_none());
        assert_ne!(tools(false).limit_ms, tools(true).limit_ms);
    }
}
