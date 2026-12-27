//! What a computer is set to do for an assistant's tasks, and which commands it refuses for that. A command is refused by
//! what it says: this keeps the model to what the person allowed, and is no wall around it.
use super::Assistant;
use crate::json::{Json, Map};
use crate::text::is_gap;
use regex_automata::hybrid::regex::Regex;
use regex_automata::util::syntax;

/// Kept on the computer alone, as `claude_desk` or `codex_desk`.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub assistant: Assistant,
    /// Whether tasks are taken up here.
    pub runs_here: bool,
    /// Where the person's code is; empty where none was chosen.
    pub folder: String,
    pub model: String,
    pub effort: String,
    /// The most one answer may cost, in US dollars.
    pub budget: f64,
    /// The most tasks at once.
    pub most: usize,
    /// What it may do besides reading, writing and running commands.
    pub push: bool,
    pub prs: bool,
    pub merge: bool,
    pub release: bool,
    /// What a newer version keeps with it.
    pub(super) more: Map,
}

const FIELDS: [&str; 10] = ["run", "folder", "model", "effort", "budget", "most", "push", "prs", "merge", "release"];

impl Setup {
    /// What was kept, with each thing that makes no sense as it is where nothing was chosen.
    pub fn read(assistant: Assistant, from: &Json) -> Self {
        let is_on = |key| from.get(key) != Some(&Json::Bool(false));
        let one_of = |key, all: &[&str], or: &str| from.get_str(key).filter(|it| all.contains(it)).unwrap_or(or).to_owned();
        Self {
            assistant,
            runs_here: is_on("run"),
            folder: from.get_text("folder").unwrap_or_default(),
            model: one_of("model", assistant.models(), assistant.default_model()),
            effort: one_of("effort", assistant.efforts(), "high"),
            budget: from.get("budget").and_then(Json::real).unwrap_or(20.0),
            most: from.get("most").and_then(Json::int).unwrap_or(3).clamp(1, 8) as usize,
            push: is_on("push"),
            prs: is_on("prs"),
            merge: is_on("merge"),
            release: is_on("release"),
            more: from.rest(&FIELDS),
        }
    }

    pub fn json(&self) -> Json {
        let texts = [self.folder.as_str(), &self.model, &self.effort].map(Json::from);
        let [folder, model, effort] = texts;
        let [push, prs, merge, release] = [self.push, self.prs, self.merge, self.release].map(Json::from);
        let all = [self.runs_here.into(), folder, model, effort, self.budget.into(), (self.most as i64).into(), push, prs, merge, release];
        let mut out = Map(FIELDS.map(Into::into).into_iter().zip(all).collect());
        out.0.extend(self.more.0.iter().cloned());
        out.into()
    }

    /// What the model is told instead of the command being run, where the person turned off what it does. None where it may
    /// run.
    pub fn refusal(&self, command: &str) -> Option<String> {
        let mut command = command.to_owned();
        if command.contains(is_gap) {
            // One space for any gap, and none where there was none.
            let words = command.split(is_gap).enumerate().filter(|(at, word)| *at == 0 || !word.is_empty());
            let joined = words.map(|it| it.1).collect::<Vec<_>>().join(" ");
            command = if command.ends_with(is_gap) { joined + " " } else { joined };
        }
        let rules = [(self.push, "pushing", PUSH), (self.prs, "opening pull requests", OPEN), (self.merge, "merging pull requests", MERGE)];
        let mut rules = rules.into_iter().chain([(self.release, "releasing", RELEASE)]);
        let (_, what, _) = rules.find(|(may, _, does)| !may && says(does, &command))?;
        let label = self.assistant.label();
        Some(format!(
            "Refused: the person turned off {what} in Settings › {label} on this computer. Do not try another way; tell them what is \
             ready and how they can do it themselves."
        ))
    }
}

const PUSH: &str = r"\bgit\b[^;&|]*\bpush\b|\bgh repo sync\b";
const OPEN: &str = r"\bgh pr create\b|\bhub pull-request\b";
const MERGE: &str = r"\bgh pr merge\b|\bgh api\b[^;&|]*/merge\b";
const RELEASE: &str = concat!(
    r"\bgh release (create|upload|edit)\b|\brelease[\w-]*\.(mjs|js|sh|py|ts)\b",
    r"|\b(npm|pnpm|yarn) publish\b|\b(flutter|dart) pub publish\b|\bcargo publish\b",
);

/// Whether a pattern is found in a command, where only the letters of ASCII are letters.
fn says(pattern: &str, command: &str) -> bool {
    let syntax = syntax::Config::new().unicode(false).utf8(false);
    let it = Regex::builder().syntax(syntax).build(pattern).expect("it is a pattern");
    it.is_match(&mut it.create_cache(), command)
}

#[cfg(test)]
mod tests {
    use super::super::tests::recorded;
    use super::*;
    use crate::json;

    fn with(assistant: Assistant, off: &str) -> Setup {
        Setup::read(assistant, &Json::from(Map(vec![(off.into(), false.into())])))
    }

    #[test]
    fn what_the_person_turned_off_is_refused_as_it_was() {
        let off = |key| with(Assistant::Claude, key);
        let none = Setup { push: false, prs: false, merge: false, release: false, ..off("") };
        let setups = [off("push"), off("prs"), off("merge"), off("release"), none, off("")];
        for row in recorded("refusals").rows() {
            for (at, setup) in setups.iter().enumerate() {
                assert_eq!(setup.refusal(row.word_at(0)).as_deref(), row.nth(at + 1).str(), "{row}");
            }
        }
        assert_eq!(with(Assistant::Codex, "push").refusal("git push").as_deref(), recorded("refusal codex").str());
    }

    #[test]
    fn a_setup_is_read_and_kept_as_it_was() {
        for row in recorded("setups").rows() {
            let assistant = if row.word_at(0) == "codex" { Assistant::Codex } else { Assistant::Claude };
            assert_eq!(Setup::read(assistant, row.nth(1)).json(), *row.nth(2), "{row}");
        }
        let newer = json!({"later": "x"});
        assert_eq!(Setup::read(Assistant::Claude, &newer).json().get_str("later"), Some("x"));
    }
}
