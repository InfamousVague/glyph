//! Tests of a model at work: what is asked, what is run, what is told.
use super::run::*;
use super::setup::Setup;
use super::talk::*;
use super::tests::{Dice, recorded};
use super::turns::{blocks, is_type, text, user};
use super::*;
use crate::json;
use crate::json::Json;

pub(super) fn setup(assistant: Assistant, budget: f64) -> Setup {
    Setup { budget, ..Setup::read(assistant, &Json::Null) }
}

#[test]
fn a_question_is_as_it_was_and_asks_to_be_answered_word_for_word() {
    let turns = recorded("talk").rows().to_vec();
    for row in recorded("requests").rows() {
        let assistant = if row.word_at(0) == "codex" { Assistant::Codex } else { Assistant::Claude };
        let setup = Setup { effort: "medium".into(), ..setup(assistant, 20.0) };
        let talk = Talk::new(&setup, row.word_at(1), row.word_at(2), "Be \"brief\".\n".into(), row.nth(3).rows().to_vec());
        let ask = talk.ask(&turns);
        let headers: Vec<_> = ask.headers.iter().map(|(name, value)| ((*name).to_owned(), Json::from(*value))).collect();
        assert_eq!((ask.url, sorted(headers)), (row.word_at(4), sorted(row.nth(5).members().to_vec())));
        let whole = row.word_at(6).strip_suffix('}').unwrap();
        assert_eq!(ask.body, format!("{whole},\"stream\":true}}"));
    }
    let talk = Talk { model: "gpt-5.4".into(), effort: "low".into(), ..Talk::new(&setup(Assistant::Codex, 1.0), "", "", "s".into(), Vec::new()) };
    let turn = json!({"role": "user", "content": "x"});
    assert_eq!(openai::request(&talk, &[turn], 8000, false), recorded("request small").str().unwrap());
}

fn sorted(mut all: Vec<(String, Json)>) -> Vec<(String, Json)> {
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

#[test]
fn an_answer_costs_what_it_did() {
    for row in recorded("costs").rows() {
        let turn = Turn { content: Vec::new(), stop: Stop::Said, usage: row.nth(1).clone(), model: Some(row.word_at(0).into()) };
        assert_eq!(Talk::new(&setup(Assistant::Claude, 1.0), "", "", String::new(), Vec::new()).cost(&turn), row.nth(2).real().unwrap(), "{row}");
    }
    for row in recorded("costs openai").rows() {
        assert_eq!(openai::cost(row.word_at(0), row.nth(1)), row.nth(2).real().unwrap(), "{row}");
    }
}

#[test]
fn an_answer_of_openais_is_read_as_it_was() {
    for row in recorded("answers openai").rows() {
        let read = openai::turn(row.nth(0)).map(|it| {
            let stop = match it.stop {
                Stop::TooLong => "max_tokens",
                Stop::Declined => "refusal",
                Stop::Said if it.calls().next().is_some() => "tool_use",
                Stop::Said => "end_turn",
            };
            json!({"content": it.content, "stop_reason": stop, "usage": it.usage, "model": it.model})
        });
        assert_eq!(Json::from(read), *row.nth(1), "{row}");
    }
}

/// How the app says an end, and whether it is a failure, a limit, or a refusal.
fn words(end: &End) -> (String, bool, bool, bool) {
    let after = |said: &str, more: &str| if said.is_empty() { more.to_owned() } else { format!("{said}\n\n{more}") };
    match end {
        End::Said(it) => (it.clone(), false, false, false),
        End::Stopped => (String::new(), false, false, false),
        End::AtBudget(it) => (after(it, "I stopped at the $B limit for one reply (Settings › Claude). Carry on?"), false, true, false),
        End::AtSteps(it) => (after(it, "I stopped after 9 steps. Carry on?"), false, true, false),
        End::Declined => ("Anthropic declined to carry on with this task.".into(), false, false, true),
        End::KeyRefused => {
            let words = "Anthropic refused the API key on this computer. Give it a new one in Settings › Claude, then reply here to try again.";
            (words.into(), true, false, false)
        }
        End::NoCredit => {
            ("The Anthropic account is out of credit. Top it up at console.anthropic.com, then reply here to try again.".into(), true, false, false)
        }
        End::Unreadable => ("I couldn't read Anthropic's answer. Reply to try again.".into(), true, false, false),
        End::Unreached => {
            ("I couldn't reach Anthropic from this computer, after trying for a few minutes. Reply to try again.".into(), true, false, false)
        }
        End::Refused(status, why) => (format!("Anthropic answered {status}: {why}. Reply to try again."), true, false, false),
        other => panic!("{other:?}"),
    }
}

/// Runs what the Dart ran, with all that came from outside then, and compares what it did with that.
#[test]
fn a_task_is_worked_on_as_it_was() {
    for row in recorded("loops").rows() {
        let budget = row.part("budget").real().unwrap();
        let mut setup = setup(Assistant::Claude, budget);
        setup.push = row.part("push") == &Json::Bool(true);
        let talk = Talk::new(&setup, "", "", "S".into(), tools::tools(false, true));
        let mut run = Run::new(row.part("before").rows().to_vec(), talk, setup, "/nowhere", false);
        (run.rounds, run.tries) = (9, 3);
        let mut now = 1_000_000;
        run.wake(now);
        let mut events = row.part("events").rows().iter().peekable();
        let mut done = std::collections::VecDeque::from(std::mem::take(&mut run.dos));
        let mut end = None;
        while end.is_none() {
            // What it does is compared with what comes out of the recording.
            while let Some(it) = done.pop_front() {
                let expected = match &it {
                    Do::Doing(words) => json!(["doing", words.as_str()]),
                    Do::Ask(ask) => {
                        let body = Json::read(&ask.body).unwrap();
                        let names = body.part("tools").rows().iter().map(|it| it.get_str("name").or(it.get_str("type")).unwrap().to_owned());
                        json!(["ask", body.part("messages").rows().len() as i64, names.collect::<Vec<_>>()])
                    }
                    Do::Save => json!(["saved"]),
                    Do::Said(words) => json!(["said", words.as_str()]),
                    Do::Run(command) => json!(["run", command.as_str()]),
                    Do::Restart => json!(["restart"]),
                    Do::Interrupt => json!(["interrupt"]),
                    Do::Browse(name, input) => json!(["browse", name.as_str(), input.clone()]),
                    Do::Edit(input) => {
                        assert_eq!(input.get_str("path"), Some("/etc/hosts"));
                        let words = "That path is outside /nowhere, the folder of the code. Only files in it can be read or changed here.";
                        run.used(words.into(), true);
                        done.extend(std::mem::take(&mut run.dos));
                        continue;
                    }
                    Do::Hear | Do::LetGo => continue,
                    Do::SendFiles(..) => panic!("nothing can be sent"),
                    Do::Over(it) => {
                        end = Some(it.clone());
                        continue;
                    }
                };
                assert_eq!(Some(&expected), events.next(), "{row}");
                if it == Do::Restart {
                    run.restarted();
                    done.extend(std::mem::take(&mut run.dos));
                }
            }
            if end.is_some() {
                break;
            }
            match events.peek().map(|it| it.word_at(0)) {
                it if run.next().is_some() && !matches!(it, Some("poke" | "stop")) => {
                    now = run.next().unwrap();
                    run.wake(now);
                }
                Some("answer") => {
                    let it = events.next().unwrap();
                    run.answered(u16::try_from(it.nth(1).int().unwrap()).unwrap());
                    // It comes in pieces of any size.
                    it.word_at(2).as_bytes().chunks(7).for_each(|piece| run.read(piece));
                    run.ended(false, now);
                }
                Some("lost") => {
                    events.next();
                    run.ended(true, now);
                }
                Some("ran") => {
                    let it = events.next().unwrap();
                    run.ran(it.nth(1).int().unwrap(), it.word_at(2));
                }
                Some("browsed") => {
                    let it = events.next().unwrap();
                    let words = it.nth(1).rows().iter().filter_map(|it| it.get_text("text")).collect::<Vec<_>>().join("\n");
                    let content = if it.is_at(2) { words.into() } else { it.nth(1).clone() };
                    run.used(content, it.is_at(2));
                }
                Some("told") => {
                    let it = events.next().unwrap();
                    let words: Vec<_> = it.nth(1).rows().iter().map(|it| it.str().unwrap().to_owned()).collect();
                    run.told(&words, Vec::new());
                }
                Some("poke") => {
                    events.next();
                    run.poke();
                }
                Some("stop") => {
                    events.next();
                    run.stop();
                }
                it => panic!("nothing goes on before {it:?}: {row}"),
            }
            done.extend(std::mem::take(&mut run.dos));
        }
        // What a service says that is no error of its own is not repeated.
        let over = Json::read(&row.part("over").to_string().replace(&"x".repeat(200), "")).unwrap();
        let (said, error, limit, refused) = words(&end.unwrap());
        let said = said.replace("$B", &format!("${budget:.0}"));
        assert_eq!(json!([said, run.cost, error, limit, refused]), over);
        assert_eq!(Json::from(run.turns.clone()), *row.part("after"));
    }
}

/// A run that was asked "Do it", and has asked the service.
fn begun(setup: &Setup, can_send: bool) -> Run {
    let talk = Talk::new(setup, "", "", "S".into(), tools::tools(false, true));
    let mut run = Run::new(vec![user(vec![text("Do it")])], talk, setup.clone(), "/code", can_send);
    run.wake(0);
    run
}
fn call(name: &str, input: Json) -> Json {
    json!({"type": "tool_use", "id": "1", "name": name, "input": input})
}
fn answer(run: &mut Run, stop: &str, content: Vec<Json>) -> Vec<Do> {
    run.dos.clear();
    run.answered(200);
    run.read(json!({"content": content, "stop_reason": stop, "usage": json!({"output_tokens": 100_000})}).to_string().as_bytes());
    run.ended(false, 0);
    std::mem::take(&mut run.dos)
}
/// What the model is told of its calls.
fn told(run: &Run) -> Vec<String> {
    let last = blocks(run.turns.last().unwrap());
    last.iter().filter_map(|it| it.get_text("content").or(it.get_text("text"))).collect()
}

#[test]
fn nothing_is_run_but_what_there_is_a_tool_for() {
    let mut off = setup(Assistant::Claude, 20.0);
    off.push = false;
    let mut in_browser = call("evaluate", json!({"script": "x"})).into_map();
    in_browser.set("toolset_name", "browser");
    let mut run = begun(&off, true);
    let dos = answer(
        &mut run,
        "tool_use",
        vec![
            call("bash", json!({"command": "git push origin main"})),
            call("bash", json!({"command": " "})),
            call("bash", json!({"command": 7})),
            call("python", json!({"code": "x"})),
            call("navigate", json!({"url": "https://a.com"})),
            in_browser.into(),
            call("send_files", json!({"paths": Vec::<Json>::new()})),
        ],
    );
    assert!(dos.iter().all(|it| matches!(it, Do::Save | Do::Doing(_) | Do::Hear)), "{dos:?}");
    run.told(&[], Vec::new());
    let told = told(&run);
    assert!(told[0].starts_with("Refused: the person turned off pushing in Settings › Claude"));
    assert_eq!(told[1..3], ["No command was given.", "No command was given."]);
    assert_eq!(told[3..5], ["There is no tool called python here.", "There is no tool called navigate here."]);
    assert_eq!(told[5..], ["Error: evaluate is not enabled in this environment.", "paths is empty: give the files to send."]);
}

#[test]
fn a_call_of_an_answer_that_was_cut_off_is_not_run() {
    let mut run = begun(&setup(Assistant::Claude, 20.0), false);
    let dos = answer(&mut run, "max_tokens", vec![call("bash", json!({"command": "rm -rf build"}))]);
    assert!(!dos.iter().any(|it| matches!(it, Do::Run(_))));
    run.told(&[], Vec::new());
    assert!(told(&run)[0].starts_with("Not run: your reply was cut off"));
}

#[test]
fn a_model_that_takes_no_browser_goes_on_without_one_unless_it_had_one() {
    let mut run = begun(&setup(Assistant::Claude, 20.0), false);
    let no = |run: &mut Run| {
        run.dos.clear();
        run.answered(400);
        run.read(b"browser_toolset_20260801 is not known");
        run.ended(false, 0);
        std::mem::take(&mut run.dos)
    };
    let dos = no(&mut run);
    assert!(matches!(&dos[..], [Do::Doing(_), Do::Ask(it)] if !it.body.contains("browser_toolset")));
    assert_eq!(no(&mut run), [Do::Over(End::Refused(400, String::new()))]);
    let mut run = begun(&setup(Assistant::Claude, 20.0), false);
    let mut page = call("navigate", json!({"url": "https://a.com"})).into_map();
    page.set("toolset_name", "browser");
    answer(&mut run, "tool_use", vec![page.into()]);
    run.used("Opened".into(), false);
    run.told(&[], Vec::new());
    assert_eq!(no(&mut run), [Do::Over(End::Refused(400, String::new()))]);
}

#[test]
fn a_service_that_is_not_reached_is_asked_again_ever_later_and_then_given_up() {
    let mut run = begun(&setup(Assistant::Claude, 20.0), false);
    let mut waits = Vec::new();
    let mut now = 0;
    loop {
        run.dos.clear();
        run.ended(true, now);
        let Some(at) = run.next() else { break };
        waits.push((at - now) / 1000);
        now = at;
        run.wake(now - 1);
        assert_eq!(run.next(), Some(at));
        run.wake(now);
        // It hears what the person wrote before it asks again.
        run.told(&[], Vec::new());
    }
    assert_eq!(waits, [5, 10, 20, 40, 60, 60, 60]);
    assert_eq!(run.dos, [Do::Over(End::Unreached)]);
    // Words end the wait, and so does a stop.
    let mut run = begun(&setup(Assistant::Claude, 20.0), false);
    run.ended(true, 0);
    run.dos.clear();
    run.poke();
    assert_eq!(run.dos, [Do::Hear]);
    let mut run = begun(&setup(Assistant::Claude, 20.0), false);
    run.ended(true, 0);
    run.dos.clear();
    run.stop();
    assert_eq!((run.dos.as_slice(), run.next()), (&[Do::Over(End::Stopped)][..], None));
}

#[test]
fn a_command_that_finished_before_the_interrupt_keeps_its_result() {
    let mut run = begun(&setup(Assistant::Claude, 20.0), false);
    let dos = answer(&mut run, "tool_use", vec![call("bash", json!({"command": "ls"}))]);
    assert!(matches!(dos.last(), Some(Do::Run(_))));
    run.poke();
    run.shell_result(0, "finished", false);
    run.told(&["another question".into()], Vec::new());
    assert_eq!(told(&run), ["finished", "The person wrote in the thread while you worked:\n\nanother question"]);
}

#[test]
fn a_reply_costs_no_more_than_the_person_allowed() {
    // An answer of so many tokens is dearer than a dollar.
    let mut run = begun(&setup(Assistant::Claude, 1.0), false);
    let dos = answer(&mut run, "tool_use", vec![text("On it"), call("bash", json!({"command": "ls"}))]);
    assert!(matches!(dos.last(), Some(Do::Run(_))));
    run.ran(0, "a");
    run.dos.clear();
    run.told(&[], Vec::new());
    assert_eq!(run.dos, [Do::Save, Do::Over(End::AtBudget(String::new()))]);
    assert_eq!(told(&run), ["a"], "what was run is told, so that it can go on from there");
    // With OpenAI's, what an answer over the limit asks for is not run any more.
    let mut run = begun(&setup(Assistant::Codex, 1.0), false);
    run.dos.clear();
    run.answered(200);
    let output = vec![json!({"type": "function_call", "call_id": "1", "name": "bash", "arguments": "{\"command\":\"ls\"}"})];
    let usage = json!({"output_tokens": 1_000_000});
    run.read(json!({"status": "completed", "output": output, "usage": usage}).to_string().as_bytes());
    run.ended(false, 0);
    assert!(run.dos.contains(&Do::Doing("Running ls".into())) && !run.dos.iter().any(|it| matches!(it, Do::Run(_))), "{:?}", run.dos);
    run.told(&[], Vec::new());
    assert_eq!(told(&run), ["Not run. This reply reached its spending limit."]);
}

/// Whatever a service answers, in whatever order things come: nothing breaks, the conversation only grows, each call in it
/// is answered in the next turn, and no key could be in what is asked.
#[test]
fn a_run_holds_whatever_comes() {
    let words =
        ["type", "text", "tool_use", "bash", "name", "input", "command", "id", "content", "ls", "path", "", "browser", "toolset_name", "thinking"];
    let names = ["bash", "str_replace_based_edit_tool", "send_files", "navigate", "none"];
    let mut dice = Dice(11);
    for round in 0..400 {
        let assistant = if round % 4 == 0 { Assistant::Codex } else { Assistant::Claude };
        let mut run = begun(&setup(assistant, 5.0), true);
        run.rounds = 12;
        let mut before: Vec<Json> = Vec::new();
        for step in 0..200 {
            for it in std::mem::take(&mut run.dos) {
                match it {
                    Do::Ask(it) => assert!(Json::read(&it.body).is_some() && !it.body.contains("made-up")),
                    Do::Hear if dice.roll(3) == 0 => run.told(&["words".into()], vec![text("p")]),
                    Do::Hear => run.told(&[], Vec::new()),
                    _ => {}
                }
            }
            assert!(run.turns.len() >= before.len());
            // The last turn may be added to, and those before it stay.
            let same = before.len().saturating_sub(1);
            assert_eq!(run.turns[..same], before[..same]);
            before.clone_from(&run.turns);
            match dice.roll(9) {
                0 => run.poke(),
                1 if dice.roll(8) == 0 => run.stop(),
                1 | 2 => run.wake(step * 100_000),
                3 => run.used(dice.json(&words, 2), dice.roll(2) == 0),
                4 => run.ran(dice.roll(3) as i64, "out"),
                5 => run.ended(true, 0),
                6 => {
                    run.answered([200, 401, 429, 404][dice.roll(4)]);
                    run.read(dice.json(&words, 3).to_string().as_bytes());
                    run.ended(false, 0);
                }
                _ => {
                    let blocks = (0..dice.roll(4)).map(|_| {
                        let mut it = call(names[dice.roll(5)], dice.json(&words, 2)).into_map();
                        it.set("id", step);
                        if dice.roll(3) == 0 { dice.json(&words, 2) } else { it.into() }
                    });
                    let content = blocks.collect::<Vec<_>>();
                    run.answered(200);
                    let stop = ["end_turn", "max_tokens", "refusal", "tool_use"][dice.roll(4)];
                    run.read(json!({"content": content, "stop_reason": stop, "usage": dice.json(&words, 1)}).to_string().as_bytes());
                    run.ended(false, 0);
                }
            }
        }
        for (at, turn) in run.turns.iter().enumerate().filter(|it| it.1.get_str("role") == Some("assistant")) {
            let calls = blocks(turn).iter().filter(|it| is_type(it, "tool_use")).count();
            if let Some(next) = run.turns.get(at + 1) {
                assert_eq!(next.get_str("role"), Some("user"));
                assert_eq!(blocks(next).iter().filter(|it| is_type(it, "tool_result")).count(), calls);
            }
        }
        assert!(run.cost.is_finite() && run.cost >= 0.0);
    }
}

#[test]
fn bytes_that_are_no_answer_are_refused_without_harm() {
    let mut dice = Dice(5);
    let words =
        ["type", "message_start", "content_block_start", "content_block_delta", "index", "delta", "content_block", "partial_json", "message_stop"];
    for round in 0..3000 {
        let assistant = if round % 2 == 0 { Assistant::Codex } else { Assistant::Claude };
        let mut answer = Answer::new(assistant, 200);
        for _ in 0..dice.roll(6) {
            let mut it = json!({"type": words[dice.roll(9)], "index": dice.roll(3) as i64, "delta": dice.json(&words, 2)}).into_map();
            it.set("content_block", dice.json(&words, 2));
            let mut bytes = format!("data: {}\n\n", Json::from(it)).into_bytes();
            if dice.roll(4) == 0 {
                let at = dice.roll(bytes.len());
                bytes[at] = dice.roll(256) as u8;
            }
            answer.read(&bytes);
        }
        answer.so_far();
        drop(answer.end());
    }
    let words = ["status", "completed", "incomplete", "output", "type", "message", "content", "function_call", "arguments", "{}", "call_id", "name"];
    for _ in 0..3000 {
        let output = (0..dice.roll(4)).map(|_| dice.json(&words, 2)).collect::<Vec<_>>();
        let mut all = dice.json(&words, 1).into_map();
        all.set("output", output);
        let turn = openai::turn(&all.into());
        assert!(turn.is_none_or(|it| it.calls().all(|it| it.get_text("id").is_some() && it.part("input").map().is_some())));
    }
}
