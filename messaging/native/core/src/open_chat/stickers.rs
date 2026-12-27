//! Old messages retain the given pack and number even after a pack leaves the picker.
use crate::text::units::order;
use crate::{calls, wire};
use std::collections::HashMap;

wire! {
    pub struct ChatSticker {
        pub name: String,
        pub asset: String,
    }
    pub struct ChatStickerPack {
        pub id: String,
        pub name: String,
        pub stickers: Vec<String>,
    }
    pub struct StickerCatalogue {
        pub assets: Vec<ChatSticker>,
        pub packs: Vec<ChatStickerPack>,
    }
}

#[cfg(test)]
fn reaction_bare(emoji: &str) -> String {
    crate::linked::bare(emoji)
}

calls! {
    now {
        pub fn sticker_name(asset: &str) -> String {
            let mut parts = asset.rsplit('/');
            let number = parts.next().unwrap_or_default().replace(".webp", "").replace(".png", "");
            let pack = parts.next().unwrap_or_default();
            format!("{pack}-{number}")
        }
        pub fn sticker_catalogue(manifest: Vec<String>) -> StickerCatalogue {
            let mut assets: Vec<ChatSticker> = vec![];
            let mut known = HashMap::new();
            for asset in manifest {
                if !(asset.starts_with("assets/stickers/") || asset.starts_with("assets/legacy/ghost/"))
                    || !(asset.ends_with(".webp") || asset.ends_with(".png"))
                {
                    continue;
                }
                let name = sticker_name(&asset);
                let i = *known.entry(name.clone()).or_insert(assets.len());
                if i < assets.len() {
                    assets[i].asset = asset;
                } else {
                    assets.push(ChatSticker { name, asset });
                }
            }
            let mut packs = vec![];
            let mut stickers: Vec<_> = assets.iter().filter(|s| s.asset.starts_with("assets/stickers/uplink/")).map(|s| s.asset.clone()).collect();
            if !stickers.is_empty() {
                stickers.sort_by(|l, r| order(l, r));
                packs.push(ChatStickerPack { id: "uplink".into(), name: "Uplink".into(), stickers });
            }
            StickerCatalogue { assets, packs }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn names_and_picker() {
        let old = Json::read(include_str!("../../vectors/chat_decisions_v1.json")).unwrap();
        for (asset, name) in old.get("names").unwrap().members() {
            assert_eq!(name.str(), Some(sticker_name(asset).as_str()));
        }
        let all = sticker_catalogue(
            [
                "assets/legacy/ghost/01.webp",
                "assets/stickers/love/03.png",
                "assets/stickers/uplink/02.png",
                "assets/stickers/uplink/01.webp",
                "assets/stickers/uplink/01.png",
                "assets/stickers/uplink/01.svg",
                "assets/other/01.webp",
            ]
            .map(String::from)
            .to_vec(),
        );
        assert_eq!(all.assets.len(), 4);
        assert_eq!(all.packs.len(), 1);
        assert_eq!(all.packs[0].stickers, ["assets/stickers/uplink/01.png", "assets/stickers/uplink/02.png"]);
        assert_eq!(reaction_bare("❤️"), "❤");
    }
}
