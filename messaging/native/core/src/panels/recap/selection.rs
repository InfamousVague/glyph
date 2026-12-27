//! Dashboard filters and the selected thread are a single snapshot. Changing
//! a source or accepting an edit must not leave an unreachable row selected.
use crate::{
    calls, names,
    recaps::dashboard::{retain_filters, view::DashboardSelection},
};

names! {
    pub enum TileAction {Source,Browse,Conversation,Filter,Layout,Pick,Mentions}
}

calls! {
    now {
        pub fn tile_select(
            selection: DashboardSelection,
            action: TileAction,
            source: Option<String>,
            picked: Option<String>,
            missed: Option<bool>,
            unread: bool,
            parts: Vec<&str>,
        ) -> DashboardSelection {
            let mut next = selection;
            match action {
                TileAction::Source => {
                    next.source = source;
                    next.picked = None;
                    next.browse_mentions = true;
                }
                TileAction::Browse => {
                    next.unread_only = false;
                    if next.source.take().is_some() {
                        next.picked = None;
                    } else if picked.is_some() {
                        next.picked = picked;
                        next.missed = missed.unwrap_or_default();
                    }
                }
                TileAction::Conversation => {
                    if next.source != source {
                        next.source = None;
                    }
                    if missed == Some(false) {
                        next.unread_only = false;
                    }
                }
                TileAction::Filter => {
                    next.unread_only = unread;
                    if unread && missed == Some(false) {
                        next.picked = None;
                    }
                }
                TileAction::Layout => retain_filters(&mut next.source, &mut next.unread_only, parts.into_iter()),
                TileAction::Pick => {
                    next.picked = picked;
                    next.missed = missed.unwrap_or_default();
                }
                TileAction::Mentions => next.browse_mentions = !next.browse_mentions,
            }
            if next.picked.is_none() {
                next.missed = false;
            }
            next
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    #[test]
    fn dashboard_transitions_match_dart() {
        use TileAction::*;
        let old: Value = serde_json::from_str(include_str!("../../../vectors/tldr_selection_v1.json")).unwrap();
        let mut answers = vec![];
        for original in [None, Some("dm")] {
            for missed in [false, true] {
                for action in [Source, Browse, Conversation, Filter, Layout, Pick, Mentions] {
                    let selection = DashboardSelection {
                        source: original.map(str::to_owned),
                        unread_only: true,
                        picked: Some("old".into()),
                        missed: true,
                        browse_mentions: false,
                    };
                    let next = tile_select(selection, action, Some("chat".into()), Some("row".into()), Some(missed), true, vec![]);
                    answers.push(json!([next.source, next.picked, next.missed, next.unread_only, next.browse_mentions]));
                }
            }
        }
        assert_eq!(json!(answers), old);
    }
}
