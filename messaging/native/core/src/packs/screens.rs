//! Host choices for the catalog and submission pages. Preserve each live object's
//! position: two displayed entries can be installations of the same package.
use super::{
    author::{AuthorIssue, field},
    browse::plugin_tabs,
    names::listed,
};
use crate::{calls, circles::pages::CircleSection, names, text::units, wire};

names! {
    pub enum AuthorStart { None, Given, Broken, Device, Kept }
}

wire! {
    pub struct PluginPageFacts {
        pub updates: bool,
        pub current: Option<String>,
        pub store_allowed: bool,
        pub dev_mode: bool,
        pub dev_allowed: bool,
        pub admin: bool,
        pub signer: bool,
        pub requested: Option<String>,
    }
    pub struct PluginPages {
        pub all: Vec<String>,
        pub tabs: Vec<String>,
        pub author: Vec<String>,
        pub submit: bool,
        pub review: bool,
        pub offered: bool,
    }
    pub struct PluginTools {
        pub any: bool,
        pub drop: bool,
        pub pin: bool,
        pub vault: bool,
    }
    pub struct PluginShelfFacts {
        pub every: Vec<u32>,
        pub featured: Vec<u32>,
        pub found: bool,
        pub selected: Option<String>,
        pub allowed: bool,
        pub loading: bool,
        pub market: bool,
        pub stores: bool,
        pub searching: bool,
    }
    pub struct PluginShelfPlan {
        pub band: Vec<u32>,
        pub loading: bool,
        pub placeholders: Vec<u32>,
        pub show_store: bool,
        pub store_empty: bool,
    }
    pub struct AuthorProblem {
        pub field: String,
        pub detail: Option<String>,
    }
    pub struct AuthorIssues {
        pub plugin: Vec<u32>,
        pub listed: Vec<u32>,
        pub version: Vec<u32>,
        pub shots: Vec<u32>,
    }
    pub struct AuthorChooser {
        pub file: bool,
        pub picture: bool,
        pub paste: bool,
    }
    pub struct AuthorInputs {
        pub loaded: bool,
        pub checking: bool,
        pub refused: bool,
        pub offline: bool,
        pub sending: bool,
        pub busy: bool,
        pub listed: bool,
        pub unlisted: bool,
    }
    pub struct AuthorControls {
        pub retry: bool,
        pub disabled: bool,
        pub listed: bool,
        pub fixed: bool,
    }
}

fn promoted(every: &[u32], featured: &[u32]) -> Vec<u32> {
    featured.iter().chain(every.iter().filter(|i| !featured.contains(i))).copied().collect()
}

calls! {
    now {
        pub fn market_catalog_pages(facts:PluginPageFacts)->PluginPages{
            let all=plugin_tabs(facts.updates,facts.current.as_deref()==Some("updates"),facts.store_allowed,facts.dev_mode,facts.dev_allowed,facts.admin,facts.signer);
            let has=|id:&str|all.iter().any(|s|s==id);
            PluginPages{
                tabs:all.iter().filter(|s|matches!(s.as_str(),"discover"|"added"|"updates")).cloned().collect(),
                author:all.iter().filter(|s|matches!(s.as_str(),"mine"|"submit"|"dev")).cloned().collect(),
                submit:has("submit"),review:has("review"),offered:facts.requested.as_deref().is_some_and(has),all,
            }
        }
        pub fn plugin_tools(iphone:bool,images:bool,drop:bool,pin:bool,vault:bool)->PluginTools{
            PluginTools{any:!iphone&&(images||drop||pin||vault),drop:!iphone&&drop,pin:!iphone&&pin,vault:!iphone&&vault}
        }
        pub fn plugin_shelf_plan(facts:PluginShelfFacts)->PluginShelfPlan{
            let selected=facts.selected.as_deref();
            let loading=!facts.found&&selected!=Some("added")&&facts.allowed&&facts.loading;
            PluginShelfPlan{
                band:promoted(&facts.every,&facts.featured),
                loading,placeholders:if loading{facts.every.into_iter().take(6).collect()}else{vec![]},
                show_store:facts.allowed&&(facts.market||facts.stores),
                store_empty:!facts.found&&selected==Some("store")&&!facts.searching,
            }
        }
        /// Recheck the selected circle with a fresh list before opening it.
        pub fn plugin_managed(sections:Vec<Vec<CircleSection>>)->Vec<u32>{
            sections.iter().enumerate().filter_map(|(i,row)|row.contains(&CircleSection::Plugins).then_some(i as u32)).collect()
        }
        pub fn plugin_screen_index(keys:Vec<&str>,id:Option<&str>)->Option<u32>{
            keys.iter().position(|s|Some(*s)==id).map(|i|i as u32)
        }
        pub fn plugin_draft_index(ids:Vec<&str>,sources:Vec<&str>,pack:&str)->Option<u32>{
            let key=listed(pack);
            ids.into_iter().zip(sources).position(|(id,source)|source=="dev"&&id==key).map(|i|i as u32)
        }
        /// Use the original label when saving. Only the empty check trims whitespace.
        pub fn plugin_connection_label(label:&str)->Option<String>{
            (!units::trim(label).is_empty()).then(||label.to_owned())
        }
        pub fn author_issue_text(path:&str,code:&str,message:&str)->AuthorProblem{
            let detail=if path=="icon"&&code=="missing"{None}
              else if path.is_empty(){Some(message)}
              else{Some(message.strip_prefix(path).and_then(|s|s.strip_prefix(": ")).unwrap_or(message))};
            AuthorProblem{field:field(path).into(),detail:detail.map(str::to_owned)}
        }
        pub fn author_issue_groups(errors:Vec<&str>,issues:Vec<AuthorIssue>)->AuthorIssues{
            let sections=issues.iter().map(|i|(i.path.as_str(),i.section.as_str())).collect::<std::collections::HashMap<_,_>>();
            let mut shown=AuthorIssues{plugin:vec![],listed:vec![],version:vec![],shots:vec![]};
            for (i,path) in errors.into_iter().enumerate(){
                let group=match sections.get(path).copied().unwrap_or("plugin"){
                    "plugin"=>&mut shown.plugin,"listed"=>&mut shown.listed,"version"=>&mut shown.version,"shots"=>&mut shown.shots,
                    _=>continue,
                };
                group.push(i as u32);
            }
            shown
        }
        /// An explicit platform simulates the older picker matrix. The actual host
        /// reports the file panel and clipboard capabilities it has installed.
        pub fn author_chooser(platform:&str,simulated:bool,files:bool,computer:bool)->AuthorChooser{
            AuthorChooser{
                file:if simulated{matches!(platform,"android"|"macos")}else{files},
                picture:platform!="windows",
                paste:if simulated{matches!(platform,"macos"|"linux"|"windows")}else{computer},
            }
        }
        pub fn author_controls(input:AuthorInputs)->AuthorControls{
            AuthorControls{
                retry:input.loaded&&!input.checking&&(input.refused||input.offline),
                disabled:input.sending||input.busy,listed:input.listed&&!input.unlisted,fixed:input.sending||input.unlisted,
            }
        }
        /// Never substitute a remembered plugin for a broken copy chosen by the author.
        pub fn author_start(given:bool,broken:bool,kept:bool,device:bool)->AuthorStart{
            if given{AuthorStart::Given}else if broken{AuthorStart::Broken}else if !kept{AuthorStart::None}
            else if device{AuthorStart::Device}else{AuthorStart::Kept}
        }
        pub fn author_replacing(before:Option<&str>,next:&str)->bool{before.is_some_and(|id|id!=next)}
        pub fn author_listing_choice(status:Option<&str>,by:Option<&str>)->Option<bool>{
            match (status,by){(Some("listed"),_)=>Some(false),(Some("unlisted"),Some("owner"))=>Some(true),_=>None}
        }
        pub fn author_replaced(plugins:Vec<&str>,id:&str)->Vec<u32>{
            plugins.iter().enumerate().filter_map(|(i,&key)|(key==id).then_some(i as u32)).collect()
        }
        pub fn author_sample(seen:bool,section:Option<&str>)->bool{seen&&section.is_some()}
        pub fn author_available(identity:bool,other:bool)->bool{identity&&!other}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json, json::Json};

    #[test]
    fn screens_match_pre_switch_dart() {
        let cases = Json::read(include_str!("../../vectors/pack_screens_v1.json")).unwrap();
        let indices = |v: Vec<u32>| v.into_iter().map(i64::from).collect::<Vec<_>>();
        for case in cases.list().unwrap() {
            let row = case.list().unwrap();
            let bit = |n: i64| row[1].int().unwrap() & n != 0;
            let got = match row[0].str().unwrap() {
                "pages" => {
                    let p = market_catalog_pages(PluginPageFacts {
                        updates: bit(1),
                        current: bit(2).then(|| "updates".into()),
                        store_allowed: bit(4),
                        dev_mode: bit(8),
                        dev_allowed: bit(16),
                        admin: bit(32),
                        signer: bit(64),
                        requested: Some("dev".into()),
                    });
                    json!([p.all, p.tabs, p.author, p.review, p.submit, p.offered])
                }
                "images" => {
                    let p = plugin_tools(bit(1), bit(2), bit(4), bit(8), bit(16));
                    json!([p.any, p.drop, p.pin, p.vault])
                }
                "author" => {
                    let p = author_controls(AuthorInputs {
                        loaded: bit(1),
                        checking: bit(2),
                        refused: bit(4),
                        offline: bit(8),
                        sending: bit(16),
                        busy: bit(32),
                        listed: bit(1),
                        unlisted: bit(64),
                    });
                    json!([p.retry, p.disabled, p.listed, p.fixed])
                }
                "start" => Json::from(match author_start(bit(1), bit(2), bit(4), bit(8)) {
                    AuthorStart::Given => "given",
                    AuthorStart::Broken => "broken",
                    AuthorStart::Kept => "kept",
                    AuthorStart::Device => "device",
                    AuthorStart::None => "none",
                }),
                "catalog" => {
                    let p = plugin_shelf_plan(PluginShelfFacts {
                        every: (0..12).collect(),
                        featured: vec![4, 1],
                        found: !bit(1),
                        selected: Some(if bit(2) { "added" } else { "store" }.into()),
                        allowed: !bit(4),
                        loading: bit(8),
                        market: bit(16),
                        stores: bit(32),
                        searching: bit(64),
                    });
                    assert_eq!(p.placeholders.len(), if p.loading { 6 } else { 0 });
                    json!([p.loading, p.show_store, p.store_empty])
                }
                "circles" => {
                    let sections = [1, 2, 4]
                        .map(|mask| if bit(mask) { vec![CircleSection::Overview, CircleSection::Plugins] } else { vec![CircleSection::Overview] });
                    Json::from(indices(plugin_managed(sections.into())))
                }
                "index" => Json::from(plugin_screen_index(vec!["a", "b", "a"], row[1].str()).map(i64::from)),
                "issue" => {
                    let p = author_issue_text(row[1].str().unwrap(), "missing", row[2].str().unwrap());
                    json!([p.field, p.detail])
                }
                "picker" => {
                    let mask = row[2].int().unwrap();
                    let p = author_chooser(row[1].str().unwrap(), mask & 1 != 0, mask & 2 != 0, mask & 4 != 0);
                    json!([p.file, p.picture, p.paste])
                }
                "band" => {
                    let ids = |i: usize| row[i].list().unwrap().iter().map(|n| n.int().unwrap() as u32).collect::<Vec<_>>();
                    Json::from(indices(promoted(&ids(1), &ids(2))))
                }
                "sync" => json!([super::super::sync::plugin_sync_enabled(row[1].str()), plugin_connection_label(row[2].str().unwrap())]),
                "listing" => json!([author_replacing(row[1].str(), "a"), author_listing_choice(row[2].str(), row[3].str())]),
                "groups" => {
                    let issues = [("name", "listed"), ("shots", "shots"), ("a", "version"), ("b", "send"), ("icon", "listed")]
                        .map(|(path, section)| AuthorIssue { path: path.into(), section: section.into(), code: "bad".into() });
                    let p = author_issue_groups(row[1].list().unwrap().iter().map(|s| s.str().unwrap()).collect(), issues.into());
                    json!([indices(p.plugin), indices(p.listed), indices(p.version), indices(p.shots)])
                }
                "records" => {
                    let ids = [1, 2, 4, 8].map(|n| if bit(n) { "a" } else { "b" });
                    let replaced = author_replaced(ids.into(), "a");
                    json!([indices(replaced), author_sample(bit(1), bit(2).then_some("kind")), author_available(bit(4), !bit(8))])
                }
                _ => panic!("unrecorded screen case {case}"),
            };
            assert_eq!(&got, row.last().unwrap(), "{case}");
        }
    }

    #[test]
    fn same_id_from_another_source_does_not_open_a_draft() {
        assert_eq!(plugin_draft_index(vec!["xsample", "xsample"], vec!["reviewed", "dev"], "sample"), Some(1));
        assert_eq!(plugin_draft_index(vec!["xsample"], vec!["reviewed"], "sample"), None);
        assert_eq!(author_issue_text("icon", "invalid", "icon: damaged").detail.as_deref(), Some("damaged"));
        assert!(plugin_managed(vec![]).is_empty());
    }
}
