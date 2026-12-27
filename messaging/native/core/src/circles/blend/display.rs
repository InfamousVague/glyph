//! Read and write the exact records used by manifests, messages and retained offers.
//! The device needs these values between turns, particularly for the voice player.
use super::{Guest, Host, Invited, MOST_CIRCLES, Place, Roster, Tag};
use crate::circles::{
    Record,
    links::{Invite, Offer},
    sharing::BlendLink,
};
use crate::{calls, json, json::Json, names, wire};

names! {
    pub enum BlendDelivery { Skip, Invite, Send, Keep, Remove }
}

wire! {
    pub struct BlendLimits { pub circles: u32, pub invite: i64, pub grace: i64 }
    pub struct BlendSeat {
        pub secret:String,pub name:String,pub hue:String,pub owner:String,pub joined:i64,pub mods:Vec<String>,pub made:i64,pub to:String,
    }
    pub struct BlendHome {pub epoch:i64,pub key:String,pub circles:Vec<BlendSeat>}
    pub struct BlendVisitor {pub secret:String,pub owner:String,pub name:String,pub hue:String}
    pub struct BlendPlace {pub id:String,pub name:String,pub hue:String,pub mods:Vec<String>,pub joined:i64}
    pub struct BlendBox {pub id:String,pub sealed:String}
    pub struct BlendListRow {
        pub seed:String,pub epoch:i64,pub at:i64,pub version:i64,pub members:Vec<BlendPlace>,pub boxes:Vec<BlendBox>,
        pub raw:String,pub by:Option<String>,pub key:Option<String>,pub grant:Option<String>,pub sig:Option<String>,
    }
    pub struct BlendWaiting {pub link:String,pub invite:BlendLink,pub from:String,pub at:i64,pub later:bool}
}

impl From<Roster> for BlendListRow {
    fn from(r: Roster) -> Self {
        Self {
            seed: r.seed,
            epoch: r.epoch,
            at: r.at,
            version: r.version,
            members: r.places.into_iter().map(Into::into).collect(),
            boxes: r.boxes.into_iter().map(|(id, sealed)| BlendBox { id, sealed }).collect(),
            raw: r.text,
            by: r.by,
            key: r.key,
            grant: r.grant,
            sig: r.signature,
        }
    }
}
impl From<Offer> for BlendWaiting {
    fn from(o: Offer) -> Self {
        Self { link: o.link, invite: o.invite.into(), from: o.from, at: o.at, later: o.later }
    }
}
impl From<Invited> for BlendSeat {
    fn from(i: Invited) -> Self {
        Self { secret: i.secret, name: i.name, hue: i.hue, owner: i.owner, joined: i.joined, mods: i.moderators, made: i.made, to: i.to }
    }
}
impl From<BlendSeat> for Invited {
    fn from(i: BlendSeat) -> Self {
        Self { secret: i.secret, name: i.name, hue: i.hue, owner: i.owner, joined: i.joined, moderators: i.mods, made: i.made, to: i.to }
    }
}
impl From<Place> for BlendPlace {
    fn from(p: Place) -> Self {
        Self { id: p.tag.id, name: p.tag.name, hue: p.tag.hue, mods: p.moderators, joined: p.joined }
    }
}
impl From<Invite> for BlendLink {
    fn from(i: Invite) -> Self {
        Self {
            seed: i.seed,
            secret: i.secret,
            owner: i.owner,
            host_name: i.host_name,
            host_hue: i.host_hue,
            name: i.name,
            kind: i.kind,
            made: i.made,
        }
    }
}
impl From<BlendLink> for Invite {
    fn from(i: BlendLink) -> Self {
        Self {
            seed: i.seed,
            secret: i.secret,
            owner: i.owner,
            host_name: i.host_name,
            host_hue: i.host_hue,
            name: i.name,
            kind: i.kind,
            made: i.made,
        }
    }
}

calls! {
    now{
        pub fn blend_limits() -> BlendLimits {
            BlendLimits {
                circles: MOST_CIRCLES as u32,
                invite: super::INVITE_LASTS,
                grace: crate::circles::keys::GRACE,
            }
        }
        pub fn blend_pending(joined: i64) -> bool { joined == 0 }
        pub fn blend_row(id:&str, rows: Vec<&str>) -> Option<u32> {
            rows.iter().position(|s| *s==id).map(|n|n as u32)
        }
        pub fn blend_seat_at(id:&str, secrets: Vec<&str>) -> Option<u32> {
            secrets.iter().position(|s| super::blend_id(s)==id).map(|n|n as u32)
        }
        pub fn blend_delivery(reachable:bool, made:Option<bool>, sent:Option<bool>) -> BlendDelivery {
            use BlendDelivery::*;
            match (reachable,made,sent) {
                (false,_,_)|(_,Some(false),_) => Skip,
                (_,None,_) => Invite,
                (_,_,None) => Send,
                (_,_,Some(true)) => Keep,
                (_,_,Some(false)) => Remove,
            }
        }
        pub fn blend_notice(kind:&str, notice:Option<&str>, state:Option<&str>) -> bool {
            kind=="voice" && notice==Some("blend-invite") && state==Some("yes")
        }
        pub fn blend_switch_room(blend: bool, speaking: Option<&str>) -> Option<String> {
            speaking.filter(|_|blend).map(str::to_owned)
        }
        /// The invitation recorded in a manifest.
        pub fn blend_seat_read(raw:&str)->Option<BlendSeat>{Some(Invited::read(&Json::read(raw)?)?.into())}
        pub fn blend_seat_write(row:BlendSeat)->String{Invited::from(row).write().to_string()}
        pub fn blend_home_read(raw:&str)->Option<BlendHome>{
            let h=Host::read(&Json::read(raw)?)?;
            Some(BlendHome{epoch:h.epoch,key:h.key,circles:h.circles.into_iter().map(Into::into).collect()})
        }
        pub fn blend_home_write(row:BlendHome)->String{
            Host{epoch:row.epoch,key:row.key,circles:row.circles.into_iter().map(Into::into).collect()}.write().to_string()
        }
        /// Host and pending invitations all consume a seat.
        pub fn blend_room_left(invites:u32)->u32{(MOST_CIRCLES as u32-1).saturating_sub(invites)}
        pub fn blend_seated(circles:Vec<BlendSeat>,waiting:bool)->Vec<BlendSeat>{
            circles.into_iter().map(Invited::from).filter(|c|c.is_waiting()==waiting).map(Into::into).collect()
        }
        pub fn blend_visitor_read(raw:&str,host:Option<&str>)->Option<BlendVisitor>{
            if host.and_then(Json::read).as_ref().and_then(Host::read).is_some(){return None}
            let g=Guest::read(&Json::read(raw)?)?;
            Some(BlendVisitor{secret:g.secret,owner:g.owner,name:g.name,hue:g.hue})
        }
        pub fn blend_visitor_write(g:BlendVisitor)->String{
            Guest{secret:g.secret,owner:g.owner,name:g.name,hue:g.hue}.write().to_string()
        }
        pub fn blend_place_read(raw:&str)->Option<BlendPlace>{Some(Place::read(&Json::read(raw)?)?.into())}
        pub fn blend_place_write(p:BlendPlace)->String{
            Place{tag:Tag{id:p.id,name:p.name,hue:p.hue},moderators:p.mods,joined:p.joined}.write().to_string()
        }
        /// Preserve the original signed text, including spaces and unknown fields.
        pub fn blend_roster_read(raw:&str)->Option<BlendListRow>{
            Roster::read(&Json::read(raw)?).map(Into::into)
        }
        pub fn blend_roster_write(raw:&str,by:Option<&str>,key:Option<&str>,grant:Option<&str>,sig:Option<&str>)->String{
            super::roster_envelope(raw,by,key,grant,sig).to_string()
        }
        pub fn blend_waiting_read(raw:&str)->Option<BlendWaiting>{
            Offer::read(&Json::read(raw)?).map(Into::into)
        }
        pub fn blend_waiting_write(offer: BlendWaiting) -> String {
            Offer { link: offer.link, invite: offer.invite.into(), from: offer.from, at: offer.at, later: offer.later }.write().to_string()
        }
        pub fn blend_invite_again(record:&str,seed:&str,id:&str)->Option<BlendLink>{
            let r=Record::read(&Json::read(record)?)?;
            let space=r.space(seed)?;
            Some(space.host()?.invite(&r,space,id)?.into())
        }
        pub fn blend_speaker_tag(record:&str,seed:&str)->Option<BlendPlace>{
            let r=Record::read(&Json::read(record)?)?;
            Some(Place{tag:r.space(seed)?.tag(&r)?,moderators:vec![],joined:0}.into())
        }
        pub fn blend_send_body(link:&str,by:&str)->String{
            let name=if by.is_empty(){"Someone"}else{by};
            json!({"t":"blend-invite","l":link,"by":name}).to_string()
        }
    }
}

#[cfg(test)]
mod second_pass_blends {
    use super::*;
    #[test]
    fn circle_phone_invites_check_the_envelope_and_withdraw_only_an_unsent_invite() {
        let old = Json::read(include_str!("../../../vectors/blend_choices_v3.json")).unwrap();
        for (mask, row) in old.get("state").unwrap().list().unwrap().iter().enumerate() {
            let answer = blend_delivery(mask & 3 != 0, Some(mask & 4 != 0), Some(mask & 8 != 0));
            assert_eq!(format!("{answer:?}").to_lowercase(), row.str().unwrap());
        }
        let offsets = old.get("offsets").unwrap().list().unwrap();
        for (id, val) in ["a", "b", "c"].iter().zip(offsets) {
            assert_eq!(blend_row(id, vec!["a", "b", "a"]).map(i64::from), val.int());
        }
        let mut got = vec![];
        for kind in ["voice", "text"] {
            for t in ["blend-invite", "blend"] {
                for state in ["yes", "no"] {
                    got.push(blend_notice(kind, Some(t), Some(state)))
                }
            }
        }
        assert_eq!(got, old.get("incoming").unwrap().list().unwrap().iter().map(|v| v.bool().unwrap()).collect::<Vec<_>>());
    }
    #[test]
    fn manifest_and_roster_records_match_dart() {
        let old = Json::read(include_str!("../../../vectors/blends_old_dart.json")).unwrap();
        for row in old.get("blends").unwrap().list().unwrap() {
            let raw = row.get("in").unwrap().to_string();
            let check = |key: &str, text: Option<String>| {
                assert_eq!(row.get(key), Some(&text.as_deref().and_then(Json::read).unwrap_or_default()), "{key} {raw}")
            };
            check("circle", blend_seat_read(&raw).map(blend_seat_write));
            check("host", blend_home_read(&raw).map(blend_home_write));
            check("guest", blend_visitor_read(&raw, None).map(blend_visitor_write));
            check("member", blend_place_read(&raw).map(blend_place_write));
            check("tag", blend_place_read(&raw).map(|p| blend_place_write(BlendPlace { joined: 0, mods: vec![], ..p })));
            check(
                "roster",
                blend_roster_read(&raw).map(|r| blend_roster_write(&r.raw, r.by.as_deref(), r.key.as_deref(), r.grant.as_deref(), r.sig.as_deref())),
            );
        }
    }
}
