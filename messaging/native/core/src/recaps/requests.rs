//! The inputs that identify an answer across a person's devices.
use super::asked::{self, Kind};
use super::sections;
use crate::text::units;
use crate::{calls, wire};

wire! {
    pub struct RecapSource<'a> {
        pub who: &'a str,
        pub mine: bool,
        pub text: &'a str,
    }
    pub struct RecapPerson<'a> {
        pub address: &'a str,
        pub name: &'a str,
    }
    pub struct RecapSection {
        pub text: String,
        pub worth: bool,
    }
    pub struct RecapBatch {
        pub first: u32,
        pub last: u32,
        /// How much of a message to show where it spans several requests, in UTF-16.
        pub letters: u32,
        pub offset: u32,
        pub text: String,
        pub worth: bool,
    }
}

calls! {
    now {
        /// The instructions for the model chosen on this device.
        pub fn recap_prompt(kind: &str, text: &str, code: &str, language: &str) -> Option<String> {
            let target = (!code.is_empty()).then_some((code, language));
            asked::instructions(Kind::of(kind)?, text, target)
        }
        pub fn recap_short_prompt(code: &str, language: &str) -> String {
            asked::in_brief((!code.is_empty()).then_some((code, language)))
        }
        pub fn recap_name(kind: &str, text: &str, code: &str) -> String {
            Kind::of(kind).map(|kind| asked::name(kind, text, code)).unwrap_or_default()
        }
        pub fn recap_allowed(text: &str, recap: bool) -> bool {
            !units::trim(text).is_empty() && (!recap || asked::has_content(text))
        }
        pub fn recap_clean(answer: &str) -> Option<String> {
            asked::clean(answer)
        }
        pub fn recap_checked(answer: &str, transcript: &str) -> Option<String> {
            sections::check(answer, transcript)
        }
        pub fn recap_label(answer: &str) -> Option<String> {
            sections::brief(answer.trim())
        }
        /// An unread conversation, newest messages first, with addresses for the speakers.
        pub fn recap_unread(lines: Vec<RecapSource>, people: Vec<RecapPerson>) -> Option<String> {
            let texts: Vec<_> = lines.iter().take(asked::MOST)
                .map(|it| asked::Text { from: it.who, mine: it.mine, body: it.text }).collect();
            let names: Vec<_> = people.iter().map(|it| (it.address, it.name)).collect();
            asked::unread(&texts, &names)
        }
        pub fn recap_transcript(lines: Vec<RecapSource>) -> String {
            lines.iter().map(|it| asked::line(it.mine, it.who, it.text)).collect::<Vec<_>>().join("\n")
        }
        /// The recent sections of the open chat in order, with hidden and empty messages already omitted.
        pub fn recap_sections(groups: Vec<Vec<RecapSource>>) -> Vec<RecapSection> {
            groups.iter().enumerate().filter_map(|(i, group)| {
                let lines = group.iter().map(|it| (it.mine, it.who, it.text)).collect::<Vec<_>>();
                sections::prompt(i, &lines).map(|it| RecapSection { text: it.text, worth: it.worth })
            }).collect()
        }
        /// The whole week is split in one pass. The device recognizes its translated attachment labels.
        pub fn recap_week_inputs(lines: Vec<RecapSource>, media: Vec<&str>)->Vec<RecapBatch>{
            let labels:std::collections::HashSet<_>=media.into_iter().collect();
            let files=lines.iter().map(|it|labels.contains(units::trim(it.text))).collect();
            recap_week(lines,files)
        }
        pub fn recap_week(lines: Vec<RecapSource>, files: Vec<bool>) -> Vec<RecapBatch> {
            if lines.len() != files.len() {
                return Vec::new();
            }
            let said: Vec<_> = lines.iter().zip(files).map(|(it, file)| asked::Line {
                who: it.who, mine: it.mine, text: it.text, file,
            }).collect();
            let mut previous=None;
            let mut offset=0;
            asked::week(&said).into_iter().map(|it| {
                if previous!=Some(it.first) { offset=0; }
                let batch=RecapBatch {
                    first: it.first as u32, last: it.last as u32, letters: it.letters, offset, text: it.text, worth: it.worth,
                };
                previous=Some(it.first);
                offset+=it.letters;
                batch
            }).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(text: &str) -> RecapSource<'_> {
        RecapSource { who: "A", mine: false, text }
    }

    #[test]
    fn week_tracks_source_offsets_even_when_spaces_are_tidied() {
        let text = "🎨   a\n".repeat(850);
        let batches = recap_week_inputs(vec![message(&text), message("Picture")], vec!["Picture", "Image"]);
        assert_eq!(batches, recap_week(vec![message(&text), message("Picture")], vec![false, true]));
        let mut cursor = 0;
        for piece in &batches {
            assert_eq!(piece.offset, if piece.letters == 0 { 0 } else { cursor });
            cursor += piece.letters;
        }
        let (last, pieces) = batches.split_last().unwrap();
        assert!(pieces.len() > 1);
        assert_eq!((last.first, last.last, last.letters, last.worth), (1, 1, 0, false));
        let mut rest = text.as_str();
        for piece in pieces {
            assert_eq!((piece.first, piece.last), (0, 0));
            assert!(piece.letters > 0 && piece.text.len() <= 1400);
            let raw = units::cut(rest, piece.letters as usize);
            assert_eq!(units::length(raw), piece.letters as usize);
            assert_eq!(piece.text, asked::line(false, "A", raw));
            rest = &rest[raw.len()..];
        }
        assert!(rest.is_empty());
        assert!(recap_week(vec![message("words")], vec![]).is_empty());
    }

    #[test]
    fn sections_and_unread_runs_keep_their_order() {
        let sections = recap_sections(vec![vec![message("first")], vec![], vec![message("second")]]);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].text, "A: first");
        assert_eq!(sections[1].text, "A: second");
        assert!(!sections[0].worth);
        let own = RecapSource { who: "B", mine: true, text: "stop" };
        let people = vec![RecapPerson { address: "A", name: "Alice" }];
        let lines = vec![message("third"), message("second"), message("first"), own, message("earlier")];
        assert_eq!(recap_unread(lines, people).as_deref(), Some("Alice: first\nAlice: second\nAlice: third"));
        assert!(!recap_allowed(" \n ", false));
        assert!(!recap_allowed("A: 🎨", true));
        assert!(recap_allowed("A: 🎨", false));
    }
}
