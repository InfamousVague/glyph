use super::super::groups::*;
use super::*;

/// The same throws each time.
pub struct Dice(pub u64);
impl Dice {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }
    pub fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())]
    }
}

const KINDS: &[&str] = &[
    "text",
    "friend",
    "typing",
    "group",
    "mine",
    "mine-read",
    "mine-ask",
    "mine-past",
    "mine-got",
    "mine-since",
    "mine-more",
    "mine-end",
    "mine-here",
    "nothing",
];
const KEYS: &[&str] = &[
    "a", "admins", "at", "b", "by", "c", "cs", "d", "do", "e", "g", "here", "i", "k", "members", "n", "name", "o", "on", "p", "r", "ra", "s", "s0",
    "t", "to", "u", "v", "@sam", "s:x", "phone",
];
const GROUP: &str = "0123456789abcdef0123456789abcdef";

/// Anything at all, often of the kind something else is meant to be.
fn any(dice: &mut Dice, names: &[String], deep: usize) -> Json {
    match dice.below(if deep > 3 { 6 } else { 9 }) {
        0 => Json::Null,
        1 => Json::Bool(dice.below(2) == 0),
        2 => Json::Int(dice.of(&[0, 1, 2, -1, 39, 40, i64::MAX, i64::MIN, T0, T0 + 5000, T0 - DAY, 1 << 53])),
        3 => Json::Real(dice.of(&[0.5, -1e300, 1e300, 1.8e12, 1.0, 2.0])),
        4 => dice
            .of(&["", "@sam", "@SAM", "@nobody", "x", "state", "text", "leave", "typing", "ask", "yes", "no", "end", "mac", "phone", GROUP, "a,b|c"])
            .into(),
        5 => names[dice.below(names.len())].as_str().into(),
        6 | 7 => {
            let n = dice.below(6);
            Json::List((0..n).map(|_| any(dice, names, deep + 1)).collect())
        }
        _ => body(dice, names, deep + 1).into(),
    }
}
fn body(dice: &mut Dice, names: &[String], deep: usize) -> Map {
    let mut it = Map::default();
    for _ in 0..dice.below(12) {
        let key = dice.of(KEYS);
        // Half of what is asked for by name is what it should be.
        let right = match (dice.below(2), key) {
            (0, "g") => Some(GROUP.into()),
            (0, "a" | "@sam") => Some("@sam".into()),
            (0, "d") => Some(dice.of(&["mac", "tablet"]).into()),
            (0, "do") => Some(dice.of(&["state", "text", "leave", "typing"]).into()),
            (0, "n" | "i") => Some(names[dice.below(names.len())].as_str().into()),
            (0, "s" | "s0" | "u" | "at" | "ra") => Some(Json::Int(T0 - dice.below(1 << 30) as i64)),
            (0, "k" | "c" | "e" | "v" | "p" | "o") => Some(Json::Int(dice.below(4) as i64)),
            _ => None,
        };
        it.set(key, right.unwrap_or_else(|| any(dice, names, deep)));
    }
    it
}

/// Everything a device kept that has a size of its own choosing.
fn how_much(world: &World, node: usize) -> usize {
    [
        "friends_out",
        "copies_out",
        "since_asks",
        "since_done",
        "since_by",
        "history_answered",
        "history_empty",
        "groups_owed",
        "friends_in",
        "read_out",
    ]
    .iter()
    .map(|it| world.kept(node, it).len())
    .sum()
}

#[test]
fn whatever_comes_it_goes_on_and_grows_no_more_than_it_may() {
    for seed in 0..12 {
        let mut dice = Dice(seed);
        let (mut world, maya, mac, _) = World::of_three();
        world.all[maya].phone = true;
        world.open(maya);
        world.wait(5000);
        world.turn(maya, |core| hold(core, "@sam", &[("one", T0 - HOUR, false), ("two", T0 - 1000, true)]));
        for n in 0..1500 {
            // Names that mean something here.
            let mut names: Vec<_> =
                world.said(maya, since::ASK).iter().map(|it| text_of(it.1, "n")).chain([world.kept(maya, "history_n").to_owned()]).collect();
            names.push(format!("other{}", dice.below(40)));
            let mut said = envelope(world.core(maya), dice.of(KINDS), body(&mut dice, &names, 0).into());
            said.at = dice.of(&[world.now, 0, i64::MAX, i64::MIN, T0 + 40 * DAY]);
            let (from, mine) = dice.of(&[("maya", true), ("maya", true), ("sam", false), ("stranger", false)]);
            let device = dice.of(&[Some("hub-maya-mac"), Some("hub-maya-mac"), Some("hub-other"), None]);
            let via = dice.of(&[Some("hub"), Some("own"), Some("own-live"), None]);
            let mut bytes = said.write();
            if dice.below(20) == 0 {
                bytes.truncate(dice.below(bytes.len()));
            }
            world.turn(maya, |core| friends_heard(core, from, mine, device, via, &bytes));
            match n % 50 {
                10 => world.go(maya, dice.below(3) > 0),
                20 => drop(world.write(maya, "@sam", "in between")),
                30 => world.open(maya),
                _ => {}
            }
            let ms = dice.of(&[0, 0, 100, 3000, 60_000]);
            world.wait(ms);
        }
        let much = how_much(&world, maya);
        assert!(much < 150_000, "{much}");
        // Nothing of it stops the two from coming level.
        world.go(maya, true);
        world.write(maya, "@sam", "after all that");
        world.wait(15 * MINUTE);
        assert_eq!(world.words(mac, "@sam").iter().filter(|it| it.0 == "after all that").count(), 1);
    }
}

fn text_of(it: &Envelope, key: &str) -> String {
    says(&it.body, key).unwrap_or_default().into_owned()
}

#[test]
fn what_was_kept_and_is_damaged_is_passed_over() {
    let good: [(&str, &str); 7] = [
        ("friends_out", r#"[{"i":"a","a":"@sam","d":"sam","w":"hi","r":3,"f":1800000000000,"n":1800000020000,"t":1}]"#),
        ("copies_out", r#"[{"e":"b","b":{"a":"@sam","t":"hi","i":"a","at":1800000000000,"o":true},"f":1800000000000,"n":1,"x":1800000020000}]"#),
        ("since_asks", r#"[{"n":"c","e":"d","at":1800000000000,"s":0,"by":{"mac":5},"r":"wss://one.test","st":"got"}]"#),
        ("history_answered", r#"{"mac":{"n":"e","h":"hub-maya-mac","at":1800000000000}}"#),
        ("since_by", r#"{"mac":1800000000000}"#),
        ("read_out", r#"{"@sam":1800000000000}"#),
        ("groups_owed", r#"[{"g":"0123456789abcdef0123456789abcdef","to":"sam","i":"f","at":1800000000000,"t":"x"}]"#),
    ];
    for (name, value) in good {
        let bad = ["1e999", "[1]", "{}", "[[]]", "[{}]", "null", "\"", "-", "[{\"i\":1}]", "{\"mac\":[]}"];
        let cut = (0..value.len()).step_by(3).map(|n| value[..n].to_owned());
        let zeroed = (1..value.len()).step_by(5).map(|n| format!("{}0{}", &value[..n], &value[n + 1..]));
        for value in bad.iter().map(|it| (*it).to_owned()).chain(cut).chain(zeroed) {
            let (mut world, maya, _, sam) = World::of_three();
            world.all[maya].phone = true;
            world.all[maya].device.know(name, &value);
            world.open(maya);
            world.wait(MINUTE);
            world.write(maya, "@sam", "all is well");
            world.wait(1000);
            assert_eq!(world.shown(sam, "@maya").last().unwrap(), "< all is well", "{name}: {value}");
        }
    }
}

#[test]
fn an_answer_that_never_comes_holds_nothing_up() {
    let (mut world, maya, _, sam) = World::of_three();
    world.all[maya].phone = true;
    world.open(maya);
    world.wait(MINUTE);
    // The routes, the list and the phone say nothing of anything for a while: each is given up on.
    let mut dice = Dice(7);
    for n in 0..300 {
        let node = &mut world.all[maya];
        node.device.now += 1000;
        let now = node.device.now;
        node.device.turn(|core| match n % 6 {
            0 => friend_send(core, 1000 + n, "@sam", "unheard", None),
            1 => friends_routes(core, Routes { up: true, relay: "wss://one.test".into(), device: Some("phone".into()) }),
            2 => friends_read(core, "@sam", now),
            3 => contact_add(core, 1000 + n, "5557778888"),
            4 => group_make(core, 1000 + n, "x", vec!["5550002222"]),
            _ => {
                let said = envelope(core, since::ASK, json!({"n": format!("n{n}"), "d": "mac", "s": 0, "v": 2, "s0": 0})).write();
                friends_heard(core, "maya", true, Some("hub-maya-mac"), Some("hub"), &said);
            }
        });
        node.device.wait(dice.of(&[0, 500, 20_000]), |device| {
            // Some of it is answered with nonsense.
            for asked in std::mem::take(&mut device.asked) {
                if asked.ticket % 3 == 0 && asked.ticket != 0 {
                    device.answer(asked.ticket, Some(&[7, 1, 2]));
                }
            }
        });
    }
    world.now = world.all[maya].device.now;
    world.wait(2 * MINUTE);
    world.all[maya].device.asked.clear();
    world.open(maya);
    world.wait(10 * MINUTE);
    world.write(maya, "@sam", "heard");
    world.wait(1000);
    assert_eq!(world.shown(sam, "@maya").last().unwrap(), "< heard");
}
