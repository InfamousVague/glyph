//! The custom property subset accepted by the editor. The actual token readers run with the renderer.
use crate::text::{is_gap, units};
use crate::{calls, patterns, wire};

pub(super) const LIMIT: usize = 20_000;
const RULES: usize = 400;
patterns! {
    COMMENT=r"(?s)/\*.*?\*/";
    SELECTOR=r#"^(?:\s+|:root|:not\(\[data-[\w-]+(?:=['"]?[^'"\]]*['"]?)?\]\)|\[data-[\w-]+(?:=['"]?[^'"\]]*['"]?)?\]|\.[A-Za-z_][\w-]*)+$"#;
    VARIABLE=r"^--[A-Za-z0-9_-]+$";
}

wire! {
    pub struct LookCssEntry {pub selector:String,pub name:String,pub value:String}
    pub struct LookCssIssue {pub kind:String,pub text:String}
    pub struct LookCss {pub issues:Vec<LookCssIssue>,pub entries:Vec<LookCssEntry>}
}

fn split(text: &str, sep: char) -> impl Iterator<Item = &str> {
    let mut depth = 0;
    text.split(move |ch| {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        depth == 0 && ch == sep
    })
    .map(units::trim)
    .filter(|s| !s.is_empty())
}

fn spaces(text: &str) -> String {
    text.split(is_gap).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

impl LookCss {
    fn issue(&mut self, kind: &str, text: &str) {
        let mut text = spaces(text);
        if kind != "empty" && units::length(&text) > 60 {
            text = units::start(&text, 57) + "...";
        }
        self.issues.push(LookCssIssue { kind: kind.into(), text });
    }

    fn rule(&mut self, head: &str, body: &str) {
        if head.starts_with('@') {
            return self.issue("at", head);
        }
        if body.contains('{') {
            return self.issue("nested", head);
        }
        let mut selectors = vec![];
        for s in split(head, ',') {
            if SELECTOR.is_in(&s.replace(is_gap, " ")) {
                selectors.push(s);
            } else {
                self.issue("selector", s);
            }
        }
        if selectors.is_empty() {
            return;
        }
        for part in split(body, ';') {
            let (key, value) = part.split_once(':').unwrap_or((part, ""));
            let key = units::trim(key);
            let value = spaces(units::trim(value));
            let value = value.strip_suffix("!important").unwrap_or(&value).trim_end();
            if !VARIABLE.is_in(key) {
                self.issue("property", part);
            } else if value.is_empty() || value.contains(['{', '}']) {
                self.issue("empty", key);
            } else {
                for &selector in selectors.iter().take((RULES + 1).saturating_sub(self.entries.len())) {
                    self.entries.push(LookCssEntry { selector: selector.into(), name: key.into(), value: value.into() });
                }
            }
        }
    }
}

calls! {
    now {
        /// As much CSS as the editor saves, measured in UTF-16.
        pub fn look_css_text(text:&str)->String { units::start(text,LIMIT) }
        /// Declarations in order, including the expansion of selector lists.
        pub fn look_css(text:&str)->LookCss {
            let mut sheet=LookCss{issues:vec![],entries:vec![]};
            let limited=look_css_text(text);
            if limited.len()!=text.len() || limited!=text {sheet.issue("length","");}
            let mut clean=String::new();
            let mut start=0;
            for range in COMMENT.all(&limited) {
                clean.push_str(&limited[start..range.start]);
                start=range.end;
            }
            clean.push_str(&limited[start..]);
            let mut rest=clean.as_str();
            while let Some((head,tail))=rest.split_once('{') {
                let mut depth=1;
                let end=tail.find(|ch| {
                    match ch {'{'=>depth+=1,'}'=>depth-=1,_=>{}}
                    depth==0
                });
                let (body,next)=if let Some(at)=end {(&tail[..at],&tail[at+1..])} else {
                    sheet.issue("close","");
                    (tail,"")
                };
                sheet.rule(units::trim(head),body);
                rest=next;
            }
            if !units::trim(rest).is_empty(){sheet.issue("stray",rest);}
            if sheet.entries.len()>RULES {sheet.issue("count","");sheet.entries.truncate(RULES);}
            sheet
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selectors_and_nested_values() {
        let css = look_css(r#":root[data-theme='dark'],.a:not([data-x]) { --a: f(1; 2) !important; /* } */ color:red } @media {x{}} tail"#);
        assert_eq!(css.entries.len(), 2);
        assert_eq!(css.entries[1].value, "f(1; 2)");
        assert_eq!(css.issues.iter().map(|i| i.kind.as_str()).collect::<Vec<_>>(), ["property", "at", "stray"]);
        let many = look_css(&format!("{}:root{{{}}}", ".x,".repeat(500), "--a:b;".repeat(500)));
        assert_eq!(many.entries.len(), 400);
        assert_eq!(many.issues[0].kind, "count");
        assert_eq!(units::length(&look_css_text(&"🎈".repeat(11000))), LIMIT);
    }
}
