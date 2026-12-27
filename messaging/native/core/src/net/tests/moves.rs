//! The moves a device keeps, against what the Dart did (`vectors/account_afresh_v1.json`).
use crate::files::hex;
use crate::json::Json;
use crate::net::moves::{MoveTook, Moves};
use crate::signed::Move;

#[test]
fn moves_are_kept_as_they_were() {
    let recorded = Json::read(include_str!("../../../vectors/account_afresh_v1.json").trim()).unwrap();
    let read = |it: &str| Moves::read(Json::read(it).as_ref());
    for run in recorded.get("moves").unwrap().list().unwrap() {
        let mut moves = Moves::default();
        for step in run.list().unwrap() {
            let [now, did, people] = step.list().unwrap() else { panic!() };
            let (now, did) = (now.int().unwrap(), did.list().unwrap());
            let word = |at: usize| did[at].str().unwrap();
            match word(0) {
                "take" => {
                    let took = Move::check(&did[1], now, None).map_or(MoveTook::Refused, |it| moves.heard(now, it));
                    let was = match word(2) {
                        "first" => MoveTook::First,
                        "repeat" => MoveTook::Repeat,
                        "contested" => MoveTook::Contested,
                        _ => MoveTook::Refused,
                    };
                    assert_eq!(took, was);
                }
                "choose" => assert!(moves.choose(word(1), word(2))),
                _ => {
                    // What this version keeps and what that one did are read alike.
                    let ours = Json::read(&read(&moves.kept()).kept()).unwrap().sorted();
                    moves = read(word(1));
                    let theirs = Json::read(&moves.kept()).unwrap().sorted();
                    assert_eq!((theirs.get("first"), theirs.get("chosen")), (ours.get("first"), ours.get("chosen")));
                }
            }
            for one in people.list().unwrap() {
                let [id, retired, contested, next, current, key, _, heard_at, contested_at, _] = one.list().unwrap() else { panic!() };
                let id = id.str().unwrap();
                let (it, last) = (moves.of(id), moves.last(id));
                assert_eq!((it.is_some(), it.is_some_and(|it| it.next().is_none())), (retired.bool().unwrap(), contested.bool().unwrap()));
                assert_eq!(it.and_then(|it| it.next()).map(|it| it.new.as_str()), next.str());
                let now = if it.is_none() { Some(id) } else { last.map(|it| it.new.as_str()) };
                assert_eq!((now, last.map(|it| hex(&it.new_key)).as_deref()), (current.str(), key.str()), "{step}");
                let at = it.map(|it| (it.heard_at, Some(it.contested_at).filter(|at| *at != 0)));
                assert_eq!(at.map_or((None, None), |it| (Some(it.0), it.1)), (heard_at.int(), contested_at.int()));
            }
        }
    }
}
