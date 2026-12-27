//! The synchronous snapshot used by the room and player before the next turn.
//! Storage, rollover, replacements and the stale window use the same BlendKeys
//! as the circles engine. Never pass unrelated spaces' keys to the player.
use super::{BlendKeys, Json, Map};
use crate::{calls, names, wire};

names! {
    pub enum BlendEdit { Take, Forget, Settled, Show, Load }
}
wire! {
    pub struct BlendKeyEdit<'a> {
        pub kept: &'a str,
        pub learned: Vec<BlendLearned>,
        pub edit: BlendEdit,
        pub seed: &'a str,
        pub epoch: i64,
        pub key: &'a [u8],
        pub settle: bool,
        pub now: i64,
        pub incoming: Option<&'a str>,
    }
    pub struct BlendLearned {pub seed:String,pub at:i64}
    pub struct BlendRing {
        pub seed:String,pub newest:u32,pub newest_at:i64,pub epochs:Vec<u32>,pub keys:Vec<Vec<u8>>,pub text:String,
    }
    pub struct BlendUpdated {
        pub text:String,pub rows:Vec<BlendRing>,pub taken:Vec<String>,pub replaced:Vec<String>,pub changed:bool,pub settled:bool,
    }
}

fn row(keys: &BlendKeys, seed: &str, json: &Json) -> BlendRing {
    let held = &keys.0[seed];
    let text = Map(vec![(seed.into(), json.clone())]);
    BlendRing {
        seed: seed.into(),
        newest: keys.newest(seed),
        newest_at: held.newest_at,
        epochs: held.keys.keys().copied().collect(),
        keys: held.keys.values().map(|k| k.to_vec()).collect(),
        text: Json::Map(text).to_string(),
    }
}

calls! {
    now{
        /// The host swaps the snapshot before notifying anyone of the two kinds of changes.
        pub fn blend_edit_keys(input: BlendKeyEdit) -> BlendUpdated {
            let BlendKeyEdit { kept, learned, edit, seed, epoch, key, settle, now, incoming } = input;
            let mut keys=BlendKeys::read(&Json::read(kept).unwrap_or_default());
            let mut taken=vec![];
            let mut replaced=vec![];
            let mut changed=false;
            let incoming=||BlendKeys::read(&incoming.and_then(Json::read).unwrap_or_default());
            if edit==BlendEdit::Show{
                let next=incoming();
                for (seed,new) in &next.0{
                    let old=keys.0.get(seed);
                    let had=|e:&u32|old.and_then(|b|b.keys.get(e));
                    if new.keys.iter().any(|(e,k)|had(e)!=Some(k)){taken.push(seed.clone());}
                    if new.keys.iter().any(|(e,k)|had(e).is_some_and(|h|h!=k)){replaced.push(seed.clone());}
                }
                keys=next;
            }
            for row in learned{keys.learned(&row.seed,row.at)}
            match edit{
                BlendEdit::Show=>{}
                BlendEdit::Load=>{
                    for (name,b) in incoming().0{
                        let dest=keys.0.entry(name).or_default();
                        dest.keys.extend(b.keys);
                        dest.settled|=b.settled;
                    }
                }
                BlendEdit::Take=>{
                    let had=keys.0.get(seed).is_some_and(|b|b.keys.contains_key(&(epoch as u32)));
                    changed=keys.take(seed,epoch,key,settle,now);
                    if changed{
                        taken.push(seed.into());
                        if had{replaced.push(seed.into());}
                    }
                }
                BlendEdit::Forget=>{
                    changed=keys.0.contains_key(seed);
                    keys.forget(seed);
                }
                BlendEdit::Settled=>changed=keys.settled(seed),
            }
            let saved=keys.json();
            let rows=saved.members().iter().filter(|(name,_)|name!="settled").map(|(name,v)|row(&keys,name,v)).collect();
            BlendUpdated{text:saved.to_string(),rows,taken,replaced,changed,settled:changed&&edit==BlendEdit::Settled}
        }
        /// A socket sees only its own space.
        pub fn blend_epoch_stale(kept:&str,seed:&str,epoch:i64,now:i64,newest_at:i64)->bool{
            let mut keys=BlendKeys::read(&Json::read(kept).unwrap_or_default());
            keys.learned(seed,newest_at);
            keys.stale(seed,epoch.clamp(0,u32::MAX as i64) as u32,now)
        }
    }
}

#[cfg(test)]
mod second_pass_blends {
    use super::*;
    #[test]
    fn rollover_replacement_and_grace_match_dart() {
        let old = Json::read(include_str!("../../../vectors/blends_old_dart.json")).unwrap();
        let seed = "ab".repeat(32);
        let mut raw = "{}".to_string();
        let mut learned = vec![];
        let mut changes = vec![];
        for i in [0, 1, 2, 2, 3, 4, 5, 6, 7, 8] {
            let next = blend_edit_keys(BlendKeyEdit {
                kept: &raw,
                learned,
                edit: BlendEdit::Take,
                seed: &seed,
                epoch: i.min(7),
                key: &[i as u8; 32],
                settle: i == 8,
                now: 20,
                incoming: None,
            });
            if i == 8 {
                assert_eq!(next.replaced, std::slice::from_ref(&seed));
            }
            learned = next.rows.iter().map(|r| BlendLearned { seed: r.seed.clone(), at: r.newest_at }).collect();
            raw = next.text;
            changes.push(Json::Bool(next.changed));
        }
        assert_eq!(old.get("steps"), Some(&Json::List(changes)));
        assert_eq!(old.get("kept"), Json::read(&raw).as_ref());
        for (now, name) in [(120020, "stale"), (120021, "older")] {
            assert_eq!(Some(blend_epoch_stale(&raw, &seed, 6, now, learned[0].at)), old.get(name).and_then(Json::bool));
        }
        for item in old.get("settled").unwrap().list().unwrap() {
            let next = blend_edit_keys(BlendKeyEdit {
                kept: &raw,
                learned: vec![],
                edit: BlendEdit::Settled,
                seed: &seed,
                epoch: 0,
                key: &[],
                settle: false,
                now: 0,
                incoming: None,
            });
            assert_eq!(item.bool(), Some(next.changed));
            raw = next.text;
        }
    }
}
