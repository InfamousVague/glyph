//! What a palette panel asks for and the actions that may be shown with it.
use super::query::{Field, Filter, SearchField, SearchFilter, SearchKind, folded};
use super::{SavedSearch, SearchTrigger};
use crate::{calls, names, text::units, wire};
use std::collections::HashSet;

const CONTACTS: usize = 8;

names! {
    pub enum PaletteSavedAction { Undo, Load, Manage, Reminders, Digest, Empty }
}

wire! {
    pub struct PaletteSection {
        pub label: String,
        pub inside: bool,
        pub listed: bool,
        pub here: bool,
    }
    pub struct PaletteContactQuery {
        pub text: String,
        pub changed: bool,
        pub delay: Option<u32>,
    }
    pub struct PaletteFileKey {
        pub seed: String,
        pub id: String,
    }
    pub struct PaletteGroups {
        pub people: bool,
        pub spaces: bool,
        pub plugins: bool,
        pub actions: bool,
    }
    pub struct PaletteSavedItem { pub action:PaletteSavedAction, pub index:u32 }
    pub struct PaletteMenu { pub blocked:bool, pub unfiltered:bool }

    pub struct PaletteLimits {
        pub recent: u32,
        pub people: u32,
        pub messages: u32,
        pub letters: u32,
        pub contacts: u32,
        pub wait: u32,
    }
    pub struct PalettePeople {
        pub friends: Vec<u32>,
        pub contacts: Vec<u32>,
    }

    pub struct PalettePanel<'a> {
        pub panel: &'a str,
        pub scoped: bool,
        pub local: bool,
        pub filters: bool,
        pub collection: bool,
        pub advanced: bool,
        pub all: bool,
        pub typed: bool,
    }
    pub struct PaletteQuestion {
        pub ask: bool,
        pub rows: bool,
        pub trying: bool,
        pub picking: bool,
    }
    pub struct PaletteControls {
        pub fields: Vec<SearchField>,
        pub save: bool,
        pub counts: bool,
        pub library: bool,
        pub searches: u32,
    }
    pub struct PalettePicker {
        pub selected: Vec<bool>,
        pub empty_tags: bool,
        pub check_in: SearchKind,
    }
    pub struct PaletteTag {
        pub label: String,
        pub selected: bool,
        pub create: bool,
    }
    pub struct PaletteRule {
        pub manual_only: bool,
        pub preview: bool,
        pub switchable: bool,
    }
    pub struct PaletteTrial {
        pub loading: bool,
        pub apply: bool,
        pub disabled: bool,
        pub enable: bool,
    }
}

pub(super) fn manual_only(scoped: bool, deep: bool) -> bool {
    scoped || deep
}

fn tags(labels: Vec<String>, selected: Vec<String>, typed: &str) -> Vec<PaletteTag> {
    let name = units::trim(typed);
    let mut seen = HashSet::new();
    let chosen = selected.iter().map(|label| folded(label)).collect::<HashSet<_>>();
    let mut rows = vec![];
    for label in std::iter::once("Review".to_owned()).chain(labels) {
        if seen.insert(label.clone()) {
            rows.push(PaletteTag { selected: chosen.contains(&folded(&label)), label, create: false });
        }
    }
    if !name.is_empty() && units::length(name) <= 48 && !seen.iter().any(|label| folded(label) == folded(name)) {
        rows.insert(0, PaletteTag { label: name.to_owned(), selected: false, create: true });
    }
    rows
}

fn needle<'a>(original: Option<&'a str>, typed: &'a str) -> &'a str {
    match original {
        Some(text) => text.rsplit(':').next().unwrap_or_default(),
        None => units::trim(typed),
    }
}

calls! {
    now {
        pub fn palette_groups(kind:SearchKind)->PaletteGroups{
            let include = |k| kind==SearchKind::All || kind==k;
            PaletteGroups{people:include(SearchKind::People),spaces:include(SearchKind::Spaces),plugins:include(SearchKind::Plugins),actions:include(SearchKind::Actions)}
        }
        pub fn palette_matches(kind:SearchKind,rows:Vec<SearchKind>)->Vec<u32>{
            rows.into_iter().enumerate().filter_map(|(i,k)|(kind==SearchKind::All || kind==k).then_some(i as u32)).collect()
        }
        pub fn palette_contact_query(typed:&str,previous:&str,contacts:bool,looking:bool)->PaletteContactQuery{
            let text=units::trim(typed);
            let limits=palette_limits();
            let delay=(contacts && units::length(text)>=limits.letters as usize).then_some(limits.wait);
            PaletteContactQuery{text:text.into(),changed:text!=previous||contacts!=looking,delay}
        }
        pub fn palette_contact_reply(asked:i64,latest:i64,open:bool,query:&str,current:&str,looking:bool)->bool{
            asked==latest && open && query==current && looking
        }
        pub fn palette_file_key(key:&str)->Option<PaletteFileKey>{
            let (_,path)=key.split_once(':')?;
            let (seed,id)=path.split_once(':').unwrap_or((path,""));
            Some(PaletteFileKey{seed:seed.into(),id:id.into()})
        }
        pub fn palette_settings(rows:Vec<PaletteSection>,reserved:Vec<String>)->Vec<u32>{
            let mut seen:HashSet<_>=reserved.iter().collect();
            let mut out=vec![];
            for inside in [false,true]{
                for (i,row) in rows.iter().enumerate(){
                    if row.here && row.inside==inside && (row.listed||inside) && seen.insert(&row.label){
                        out.push(i as u32);
                    }
                }
            }
            out
        }
        /// Host rows are commands, then destinations, then current-search and files if present.
        pub fn palette_actions(commands:u32,places:Vec<&str>,current:bool,files:bool)->Vec<u32>{
            let mut order=vec![];
            if commands>0 {order.push(0);}
            let settings=places.iter().position(|&s|s=="go:settings");
            if let Some(i)=settings {order.push(commands+i as u32);}
            let tail=commands+places.len() as u32;
            if current{order.push(tail);}
            order.extend(1..commands);
            order.extend((0..places.len()).filter(|&i|Some(i)!=settings).map(|i|commands+i as u32));
            if files {order.push(tail+u32::from(current));}
            order
        }
        pub fn palette_limits() -> PaletteLimits {
            PaletteLimits { recent: 7, people: 60, messages: 5, letters: 2, contacts: CONTACTS as u32, wait: 150 }
        }
        /// Classic matches a contact by username or phone number and takes eight
        /// new people. The preview examines the first eight exact addresses.
        pub fn palette_people(written: Vec<String>, friends: Vec<String>, contacts: Vec<String>, preview: bool) -> PalettePeople {
            let key = |s: &str| {
                if preview { s.to_owned() } else if s.starts_with('@') { s.to_lowercase() } else { super::people::last_ten(s) }
            };
            let mut taken: HashSet<_> = written.iter().map(|s| key(s)).collect();
            let mut add = |(i, s): (usize, &String)| (!s.is_empty() && taken.insert(key(s))).then_some(i as u32);
            let friends = friends.iter().enumerate().filter_map(&mut add).collect();
            let count = if preview { CONTACTS } else { contacts.len() };
            let contacts = contacts.iter().enumerate().take(count).filter_map(add).take(CONTACTS).collect();
            PalettePeople { friends, contacts }
        }

        pub fn palette_menu(panel:&str,readable:bool,typed:bool)->PaletteMenu{
            PaletteMenu{blocked:!readable&&panel!="filters",unfiltered:panel=="save"||!typed}
        }
        /// Undo is separate from the saved items. It can appear together
        /// with the empty-library explanation after the last deletion.
        pub fn palette_saved_items(undo:bool,count:u32,reminders:u32,digest:u32)->Vec<PaletteSavedItem>{
            use PaletteSavedAction::*;
            let mut items=vec![];
            let mut add=|action,index|items.push(PaletteSavedItem{action,index});
            if undo {add(Undo,0)}
            for i in 0..count {add(Load,i);add(Manage,i)}
            if reminders>0 {add(Reminders,0)}
            if digest>0 {add(Digest,0)}
            if count==0 && digest==0 && reminders==0 {add(Empty,0)}
            items
        }
        pub fn palette_prefixes() -> Vec<String> {
            Field::TYPED.iter().map(|(_, name)| (*name).into()).collect()
        }
        pub fn palette_back(panel: &str) -> String {
            match panel {
                "rule" => "saved",
                "trigger" | "effect" | "preview" | "enable" | "delete" => "rule",
                _ => "",
            }
            .into()
        }
        pub fn palette_question(state: PalettePanel) -> PaletteQuestion {
            let PalettePanel { panel, scoped, local, filters, collection, advanced, all, typed } = state;
            let trying = matches!(panel, "preview" | "enable");
            let picking = panel == "picker";
            let narrowed = !panel.is_empty() || scoped || filters || collection;
            let ask = if panel.is_empty() { advanced && (narrowed || !all || typed) } else { !local && (trying || picking) };
            PaletteQuestion { ask, rows: ask && !narrowed && all, trying, picking }
        }
        pub fn palette_controls(
            kind: SearchKind,
            scoped: bool,
            filters: Vec<SearchField>,
            collection: bool,
            home: bool,
            typed: bool,
            saved: u32,
        ) -> PaletteControls {
            use SearchField::*;
            let fields = [From, Place, Tag, Has, When].into_iter().filter(|&field| !(filters.contains(&field) || scoped && field == Place)).collect();
            let counts = !home && !collection;
            let show = matches!(kind, SearchKind::All | SearchKind::Actions) && !scoped && filters.is_empty() && !collection;
            PaletteControls {
                fields,
                counts,
                save: counts && (typed || !filters.is_empty() || scoped || kind != SearchKind::All),
                library: show && kind == SearchKind::Actions,
                searches: if !show {
                    0
                } else if home {
                    saved.min(4)
                } else {
                    saved
                },
            }
        }
        pub fn palette_picker(
            field: SearchField, kind: SearchKind, original: Option<&str>, typed: &str,
            chosen: Vec<SearchFilter>, values: Vec<SearchFilter>,
        ) -> PalettePicker {
            PalettePicker {
                selected: values.iter().map(|v| chosen.iter().any(|it| it.is(v))).collect(),
                empty_tags: field == SearchField::Tag && values.is_empty() && needle(original, typed).is_empty(),
                check_in: if kind == SearchKind::Files { kind } else { SearchKind::Messages },
            }
        }
        /// A missing scope must never silently broaden a saved search.
        pub fn palette_restore(scoped: bool, available: bool, manage: bool, panel: bool) -> String {
            match (scoped && !available, manage, panel) {
                (false, _, _) => "open",
                (true, true, _) => "delete",
                (true, false, false) => "saved",
                (true, false, true) => "unavailable",
            }.into()
        }
        pub fn palette_toggle(chosen: Vec<SearchFilter>, filter: SearchFilter) -> Vec<SearchFilter> {
            let mut next = chosen;
            let before = next.len();
            next.retain(|it| !it.is(&filter));
            if before == next.len() {
                next.push(filter);
            }
            next
        }
        pub fn palette_tags(labels: Vec<String>, selected: Vec<String>, typed: &str) -> Vec<PaletteTag> {
            tags(labels, selected, typed)
        }
        pub fn palette_tag_filter(label: &str) -> SearchFilter {
            Filter::own_tag(label)
        }
        pub fn palette_rule(rule: SavedSearch) -> PaletteRule {
            let preview = rule.effect.is_some();
            PaletteRule {
                manual_only: manual_only(rule.spec.scope.is_some(), rule.spec.deep),
                preview,
                switchable: preview && rule.trigger != SearchTrigger::Manual,
            }
        }
        pub fn palette_trial(panel: &str, whole: bool, typed: &str, total: u32) -> PaletteTrial {
            let enable = panel == "enable";
            PaletteTrial { loading: !whole, apply: whole && units::trim(typed).is_empty(), disabled: !enable && total == 0, enable }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn saved_items_and_filter_panels_follow_the_library() {
        let rows = include_str!("../../vectors/palette_menu_v1.txt");
        assert_eq!(rows.lines().count(), 128);
        for (mask, line) in rows.lines().enumerate() {
            let row: Vec<_> = line.split('|').collect();
            let n = mask as u32;
            let items = palette_saved_items(n & 1 != 0, n >> 3 & 3, n >> 1 & 1, n >> 2 & 1);
            let names = items.iter().map(|it| format!("{:?}{}", it.action, it.index).to_lowercase()).collect::<Vec<_>>();
            assert_eq!(names.join(","), row[0]);
            let menu = palette_menu(["save", "filters", "preview", "saved"][mask >> 5], n & 1 != 0, n & 2 != 0);
            assert_eq!(menu.blocked, row[1] == "true");
            assert_eq!(menu.unfiltered, row[2] == "true");
        }
    }
    #[test]
    fn phone_contacts_and_friends_match_each_palette() {
        let data = Json::read(include_str!("../../vectors/plugin_mount_v1.json")).unwrap();
        for row in data.get("addresses").unwrap().list().unwrap() {
            let [written, friends, contacts, offered, shown, preview] = row.list().unwrap() else { panic!() };
            let texts = |it: &Json| it.list().unwrap().iter().map(|v| v.str().unwrap().to_owned()).collect::<Vec<_>>();
            let select = |it: &Json, indices: Vec<u32>| {
                let words = texts(it);
                indices.into_iter().map(|i| words[i as usize].clone()).collect::<Vec<_>>()
            };
            let classic = palette_people(texts(written), texts(friends), texts(contacts), false);
            assert_eq!(select(friends, classic.friends), texts(offered));
            assert_eq!(select(contacts, classic.contacts), texts(shown));
            let panel = palette_people(texts(written), vec![], texts(contacts), true);
            assert_eq!(select(contacts, panel.contacts), texts(preview));
        }
    }

    #[test]
    fn saved_scopes_and_picker_text_replay() {
        let data = Json::read(include_str!("../../vectors/plugin_ui_v1.json")).unwrap();
        let cases = ["", "tag:", "tag: ", "tag:review", "from:m tag:", "tag:🪴:"];
        for (i, expected) in data.get("typed").unwrap().list().unwrap().iter().enumerate() {
            let typed = cases[i / 2];
            let original = (i % 2 == 0).then_some(typed);
            assert_eq!(Some(needle(original, typed)), expected.str());
            let picker = palette_picker(SearchField::Tag, SearchKind::All, original, typed, vec![], vec![]);
            assert_eq!(picker.empty_tags, expected.str().unwrap().is_empty());
            assert_eq!(picker.check_in, SearchKind::Messages);
        }
        for (i, expected) in data.get("restore").unwrap().list().unwrap().iter().enumerate() {
            assert_eq!(palette_restore(i & 1 != 0, i & 2 != 0, i & 4 != 0, i & 8 != 0), expected.str().unwrap());
        }
    }
    #[test]
    fn panel_questions_match_the_palette() {
        let data = Json::read(include_str!("../../vectors/plugin_device_v1.json")).unwrap();
        for row in data.get("questions").unwrap().list().unwrap() {
            let [name, recorded] = row.list().unwrap() else { panic!() };
            for (i, expected) in recorded.str().unwrap().chars().enumerate() {
                let panel = name.str().unwrap();
                let plan = palette_question(PalettePanel {
                    panel,
                    scoped: i & 1 != 0,
                    local: i & 3 == 3,
                    filters: i & 4 != 0,
                    collection: i & 8 != 0,
                    advanced: i & 16 != 0,
                    all: i & 32 == 0,
                    typed: i & 64 != 0,
                });
                let actual = if !plan.ask {
                    '-'
                } else if plan.rows {
                    'a'
                } else if plan.trying {
                    't'
                } else if plan.picking {
                    'p'
                } else {
                    'f'
                };
                assert_eq!(actual, expected, "{panel} {i}");
            }
        }
    }

    #[test]
    fn a_tag_is_unique_by_what_it_reads_as_and_a_filter_by_id() {
        let t = tags(vec!["Review".into(), "Mine".into()], vec!["mine".into()], " REVIEW ");
        assert_eq!(t.len(), 2);
        assert!(t[1].selected);
        assert!(!tags(vec![], vec![], &"🙂".repeat(25))[0].create);
        let picked = palette_toggle(vec![Filter::own_tag("Review")], Filter::own_tag("review"));
        assert!(picked.is_empty());
        let c = palette_controls(SearchKind::All, true, vec![Field::Tag], false, false, false, 12);
        assert_eq!(c.fields, [Field::From, Field::Has, Field::When]);
        assert!(c.save && !c.library);
        assert_eq!(c.searches, 0);
    }
}
