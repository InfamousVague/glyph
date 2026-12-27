//! Desktop side effects for pairing. The host gives identity and liveness of
//! handles at the instant an asynchronous socket or store operation completes.
use super::PairSave;
use super::desktop::{PairPeer, pair_mode};
use super::outside::{mode, pair_length};
use crate::json::Json;
use crate::linked::said;
use crate::look::host::{desk_account_record, desk_secret_file};
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum DeskChannelTarget { Native, Browser }
    pub enum DeskWebTarget { Rejected, System, Desktop }
    pub enum DeskErase { Done, Verify, Failed }
    pub enum PairStoreReason { Metadata, Key, Pairing, Mode, LocalClear, PeerClear }
    pub enum PairStoreAction { Skip, Save, Clear }
    pub enum PairReleaseOp { Cancel, DropOffer, Close, Notify, Look, TellPhone, ReleaseRelay, DrainSession }
    pub enum PairRemoval { Ignore, Look, Refuse, Forget, SayGoodbye }
    /// Ordered effects on the currently selected session and its UI.
    pub enum PairLinkOp {
        Digits, Remember, Announce, Clean, Persist, Connected, Notify, Offer, Cancelled, Close, Forget, Forward, Look, DeferMode,
        ClearCode, Retry, Committed, Track, SwitchChannel
    }
    pub enum PairGesture { Digits, Confirm, Confirmed, Lost, Expired, Failed, Saved }
    pub enum PairNotice { Pass, Ignore, Prompt, Confirmed, Cancel, OfferMode, ChangeMode, Forget }
    pub enum PairCommit { Close, Forget, Acknowledge, Material, Proceed }
    pub enum PairDelivery { Skip, Refused, Ready, Success, Failure, Event }
}

wire! {
    pub struct DeskSystem {
        pub word: String,
        pub title: String,
        pub vault: bool,
        pub player: bool,
    }
    pub struct DeskShortcut {
        pub target: DeskChannelTarget,
        pub url: String,
    }
    pub struct DeskOpener {
        pub program: String,
        pub args: Vec<String>,
        pub check_exit: bool,
    }
    pub struct DeskOwnSecret {
        pub file: String,
        pub slot: String,
        pub remove: bool,
    }
    pub struct DeskAccountWrite {
        pub clear: bool,
        pub text: Option<String>,
    }
    pub struct DeskOwnIdentity {
        pub calls: Vec<String>,
        pub clear: Vec<String>,
        pub digits: u32,
    }
    pub struct PairStorePlan {
        pub action: PairStoreAction,
        pub propagate: bool,
    }
    pub struct PairRemovalOrder {
        pub close_first: bool,
        pub reason: PairStoreReason,
        pub goodbye: Vec<PairReleaseOp>,
    }
    pub struct PairRemovalState {
        pub disposed: bool,
        pub started: bool,
        pub current: bool,
        pub same_phone: bool,
    }
    pub struct PairPrompt {
        pub phase: String,
        pub mine: bool,
        pub theirs: bool,
    }
    pub struct PairClient {
        pub pairing: bool,
        pub comparing: bool,
        pub finished: bool,
        pub ping: bool,
        pub request: bool,
        pub look: bool,
        pub dial: bool,
        pub online: bool,
    }
    pub struct PairPendingDial {
        pub disposed: bool,
        pub unpairing: bool,
        pub current: bool,
        pub started_pairing: bool,
        pub pairing: bool,
        pub same_phone: bool,
    }
    pub struct PairAdmission {
        pub connected: bool,
        pub adopt: bool,
        pub refused: bool,
    }
    pub struct PairLinkUpdate {
        pub effects: Vec<PairLinkOp>,
        pub prompt: Option<PairPrompt>,
        pub name: Option<String>,
        pub mode: Option<String>,
    }
    pub struct PairWelcome {
        pub name: Option<String>,
        pub mode: Option<String>,
        pub announce: bool,
    }
    pub struct PairStepEffect {
        pub confirmed: bool,
        pub commit: PairCommit,
    }
    pub struct PairRelayAction {
        pub dial: bool,
        pub close: bool,
        pub delete: Option<String>,
    }
}

fn pairing(phase: Option<&str>) -> bool {
    matches!(phase, Some("showing" | "code"))
}

fn comparing(phase: Option<&str>) -> bool {
    phase == Some("code")
}

impl PairLinkUpdate {
    fn new(effects: Vec<PairLinkOp>) -> Self {
        Self { effects, prompt: None, name: None, mode: None }
    }

    fn advance(&mut self, prompt: Option<PairPrompt>, gesture: PairGesture) {
        self.prompt = prompt.and_then(|p| pair_prompt(&p.phase, p.mine, p.theirs, gesture));
    }
}

calls! {
    now {
        pub fn desk_system(system:&str,browser:bool,web:bool) -> DeskSystem {
            let (word,title)=if browser {("browser","a browser")} else {match system {
                "windows"=>("PC","Windows"), "ios"=>("iPhone","the iPhone"),
                "linux"=>("computer","Linux"), _=>("Mac","the Mac"),
            }};
            let player=matches!(system,"windows"|"linux");
            DeskSystem{word:word.into(),title:title.into(),vault:!web && player,player}
        }
        /// Only a numeric channel shortcut can request a native app.
        /// The general web path rejects custom schemes even on a desktop.
        pub fn desk_channel_shortcut(guild:&str,channel:&str,system:&str) -> Vec<DeskShortcut> {
            use DeskChannelTarget::*;
            let id=|s:&str|(1..=20).contains(&s.len()) && !s.starts_with('0') && s.bytes().all(|c|c.is_ascii_digit());
            if !id(guild)||!id(channel) {return vec![]}
            let path=format!("/channels/{guild}/{channel}");
            let mut attempts=vec![];
            if matches!(system,"macos"|"windows"|"linux") {
                attempts.push(DeskShortcut{target:Native,url:format!("discord://-{path}")});
            }
            attempts.push(DeskShortcut{target:Browser,url:format!("https://discord.com{path}")});
            attempts
        }
        pub fn desk_web_target(url:&str,scheme:&str,host:&str,system:&str) -> DeskWebTarget {
            use DeskWebTarget::*;
            if !crate::start::browser::page_open_link(url,scheme,host) {Rejected}
            else if system=="ios" {System}
            else {Desktop}
        }
        pub fn desk_link_opener(url:&str,windows:bool,mac:bool) -> DeskOpener {
            if windows {
                DeskOpener{program:"rundll32".into(),args:vec!["url.dll,FileProtocolHandler".into(),url.into()],check_exit:false}
            } else {
                DeskOpener{program:if mac {"open"} else {"xdg-open"}.into(),args:vec![url.into()],check_exit:true}
            }
        }
        pub fn desk_computer_name(name:Option<&str>,host:Option<&str>) -> Option<String> {
            if let Some(name)=name.map(units::trim).filter(|n|!n.is_empty()){return Some(name.into())}
            let host=host?;
            Some(host.strip_suffix(".local.").or_else(||host.strip_suffix(".local")).unwrap_or(host).replace('-', " "))
        }
        pub fn desk_paste_png(path:&str) -> Option<String> {
            let (name,ext)=path.rsplit_once('.')?;
            ext.eq_ignore_ascii_case("bmp").then(||format!("{name}.png"))
        }
        pub fn desk_erase(vault:bool,removed:bool,remaining:Option<bool>) -> DeskErase {
            use DeskErase::*;
            if removed {return Done}
            if vault {return Failed}
            match remaining {None=>Verify,Some(true)=>Failed,Some(false)=>Done}
        }
        /// Numeric IPv4 addresses precede IPv6 within each service. A link-local
        /// address without an interface name cannot be used for the connection.
        pub fn desk_bonjour(reply:&str) -> Option<Vec<PairPeer>> {
            let records=Json::read(reply)?;
            if records.is_null(){return Some(vec![])}
            let mut peers=Vec::new();
            for record in records.list()? {
                record.map()?;
                let port=match record.get("port") {
                    None|Some(Json::Null)=>0,
                    Some(value)=>value.whole()?,
                };
                let Some(addresses)=record.get("addresses").filter(|v|!v.is_null()) else {continue};
                let mut rows=addresses.list()?.iter().map(said).collect::<Vec<_>>();
                rows.sort_by_key(|host|host.contains(':'));
                if port>0 {
                    peers.extend(rows.into_iter().filter(|s|!s.starts_with("fe80")).map(|host|PairPeer{host,port:port as u32}));
                }
            }
            Some(peers)
        }
        pub fn desk_own_identity() -> DeskOwnIdentity {
            DeskOwnIdentity {
                calls:["identityExport","identityImport","identityForget","secretKeep","secretRead","restartApp"].map(String::from).to_vec(),
                clear:["identity.key","identity.key.new","adopted.json"].map(String::from).to_vec(),
                digits:64,
            }
        }
        /// Only the length is relevant for deciding to delete a local secret.
        pub fn desk_own_secret(name:&str, length:Option<i64>) -> DeskOwnSecret {
            DeskOwnSecret {file:desk_secret_file(name),slot:format!("desk-own-secret-{name}"),remove:length==Some(0)}
        }
        pub fn desk_account_write(record: Option<&str>, previous: Option<&str>) -> DeskAccountWrite {
            let text=record.and_then(desk_account_record);
            DeskAccountWrite {clear:record.is_some() && text.is_none(),text:text.filter(|s|Some(s.as_str())!=previous)}
        }
        /// A pending code may briefly lose its socket. Only a showing QR code can expire.
        pub fn pair_prompt(phase: &str, mine: bool, theirs: bool, action: PairGesture) -> Option<PairPrompt> {
            use PairGesture::*;
            let (phase,mine,theirs)=match action {
                Digits if matches!(phase,"showing"|"code")=>("code",false,false),
                Confirm if phase=="code" && !mine=>(phase,true,theirs),
                Confirmed if phase=="code"=>(phase,mine,true),
                Lost if phase=="code"=>("showing",false,false),
                Expired if phase=="showing"=>("failed",mine,theirs),
                Failed=>("failed",mine,theirs),
                Saved=>("done",mine,true),
                _=>return None,
            };
            Some(PairPrompt {phase:phase.into(),mine,theirs})
        }
        pub fn pair_client(phase: Option<&str>, live: bool, phone: bool, unpairing: bool, shown: bool) -> PairClient {
            let pairing=pairing(phase);
            let ping=live && !pairing;
            PairClient {
                pairing, comparing:comparing(phase), finished:matches!(phase,Some("done"|"failed")),
                ping, request:ping && phone, look:pairing || !unpairing, dial:pairing || phone,
                online:(live || shown) && phase.is_none(),
            }
        }
        /// A completed handshake for a new pairing can replace a phone. Before
        /// the handshake, the original destination must still be current.
        pub fn pair_admission(pending: PairPendingDial, refusal: Option<&str>, refused: bool) -> PairAdmission {
            let active=!pending.disposed && pending.current && pending.started_pairing==pending.pairing;
            let adopt=active && (pending.pairing || (!pending.unpairing && pending.same_phone));
            PairAdmission {
                connected:active && pending.same_phone, adopt,
                refused:adopt && !pending.pairing && !refused && refusal==Some("unknown"),
            }
        }
        pub fn pair_welcome(ready: &str, pairing: bool, dirty: bool) -> PairWelcome {
            let row=Json::read(ready).unwrap_or_default();
            let announce=!pairing && dirty;
            let name=if pairing {
                Some(row.get("name").filter(|v|!v.is_null()).map(said).unwrap_or_else(||"Your phone".into()))
            } else {
                row.get_text("name").filter(|s|!s.is_empty())
            };
            PairWelcome{name,mode:row.get_text("mode").filter(|how|!announce && mode(how)),announce}
        }
        pub fn pair_notice(comparing: bool, event: &str, how: Option<&str>, phone: bool, unpairing: bool) -> PairNotice {
            use PairNotice::*;
            match (comparing,event) {
                (true,"confirmed")=>Confirmed,
                (true,"cancel")=>Cancel,
                (true,"mode") if how.is_some_and(mode)=>OfferMode,
                (true,_)=>Prompt,
                (false,"unpaired") if phone && !unpairing=>Forget,
                (false,"mode") if phone && !unpairing && how.is_some_and(mode)=>ChangeMode,
                (false,"mode"|"unpaired")=>Ignore,
                _=>Pass,
            }
        }
        /// A pending mode chosen locally wins over an old phone greeting.
        /// Announce it before saving metadata or admitting queued work.
        pub fn pair_link_ready(ready: &str, prompt: Option<PairPrompt>, dirty: bool) -> PairLinkUpdate {
            use PairLinkOp::*;
            let is_pairing = pairing(prompt.as_ref().map(|p|p.phase.as_str()));
            let welcome = pair_welcome(ready, is_pairing, dirty);
            let mut out = PairLinkUpdate::new(vec![]);
            out.name = welcome.name;
            out.mode = welcome.mode;
            if is_pairing {
                out.advance(prompt, PairGesture::Digits);
                out.effects.push(Digits);
            } else {
                out.effects.push(Remember);
                if welcome.announce { out.effects.extend([Announce, Clean]); }
                out.effects.extend([Persist, Connected]);
            }
            out.effects.push(Notify);
            out
        }
        /// While comparing digits, even an unrecognized event is only a
        /// prompt refresh. A paired mode change must be kept before retrying.
        pub fn pair_link_notice(prompt: Option<PairPrompt>, event: &str, how: Option<&str>, phone: bool, unpairing: bool) -> PairLinkUpdate {
            use PairLinkOp::*;
            let comparing = comparing(prompt.as_ref().map(|p|p.phase.as_str()));
            let mut out = PairLinkUpdate::new(vec![]);
            match pair_notice(comparing,event,how,phone,unpairing) {
                PairNotice::Prompt => out.effects.push(Notify),
                PairNotice::OfferMode => {
                    out.mode=how.map(str::to_owned);
                    out.effects.extend([Offer, Notify]);
                }
                PairNotice::Confirmed => {
                    out.advance(prompt, PairGesture::Confirmed);
                    out.effects.push(Notify);
                }
                PairNotice::Cancel => {
                    out.advance(prompt, PairGesture::Failed);
                    out.effects.extend([Cancelled, Close, Notify]);
                }
                PairNotice::Forget => out.effects.push(Forget),
                PairNotice::ChangeMode => {
                    out.mode=how.map(str::to_owned);
                    out.effects.extend([Remember, Persist, Notify, Look]);
                }
                PairNotice::Pass => out.effects.push(Forward),
                PairNotice::Ignore => {}
            }
            out
        }
        /// A lost comparison returns to the same offer. Other phases,
        /// including the completed prompt, retain their displayed state.
        pub fn pair_link_lost(prompt: Option<PairPrompt>) -> PairLinkUpdate {
            use PairLinkOp::*;
            let mut out = PairLinkUpdate::new(vec![]);
            out.advance(prompt, PairGesture::Lost);
            if out.prompt.is_some() { out.effects.push(ClearCode); }
            out.effects.extend([Notify, Retry]);
            out
        }
        /// After the identity store commits, only a local connection
        /// permitted by the chosen mode survives pairing.
        pub fn pair_link_paired(prompt: PairPrompt, via: &str, how: &str) -> PairLinkUpdate {
            use PairLinkOp::*;
            let mut out = PairLinkUpdate::new(vec![Committed, Notify, Track]);
            out.advance(Some(prompt), PairGesture::Saved);
            if pair_resume(via, how) {
                out.effects.extend([Connected, Look]);
            } else {
                out.effects.push(SwitchChannel);
            }
            out
        }
        /// The transport is observed after the mode write finishes. Tell
        /// the phone before dropping a transport disallowed by that write.
        pub fn pair_link_mode(how: &str, via: Option<&str>) -> PairLinkUpdate {
            use PairLinkOp::*;
            let mut out = PairLinkUpdate::new(vec![if via.is_some() { Announce } else { DeferMode }]);
            out.mode = Some(how.to_owned());
            if pair_mode(how, None, via).disconnect { out.effects.push(Close); }
            out.effects.extend([Notify, Look]);
            out
        }
        /// Recheck at the head of the store queue. A clear addresses the whole
        /// generation, a save also has to refer to the very same phone.
        pub fn pair_persist(reason: PairStoreReason, current: bool, same_phone: bool) -> PairStorePlan {
            use PairStoreReason::*;
            let action = match reason {
                _ if !current => PairStoreAction::Skip,
                LocalClear | PeerClear => PairStoreAction::Clear,
                _ if same_phone => PairStoreAction::Save,
                _ => PairStoreAction::Skip,
            };
            PairStorePlan { action, propagate: matches!(reason, Key | Pairing | Mode | LocalClear) }
        }
        /// A QR offer has no active comparison to cancel on the phone.
        /// During comparison the cancel is queued before releasing the offer.
        pub fn pair_cancel_order(phase: &str) -> Vec<PairReleaseOp> {
            use PairReleaseOp::*;
            let mut steps = Vec::new();
            if comparing(Some(phase)) { steps.push(Cancel); }
            steps.extend([DropOffer, Close, Notify, Look]);
            steps
        }
        /// A peer that has already forgotten us must be disconnected immediately.
        /// Local removal can still fail, so keep that connection until the key is gone.
        pub fn pair_removal_order(peer: bool) -> PairRemovalOrder {
            use PairReleaseOp::*;
            PairRemovalOrder {
                close_first: peer,
                // The phone's goodbye travels over the channel being deleted.
                // Start draining the session alongside the relay close.
                goodbye: if peer { vec![] } else { vec![TellPhone, ReleaseRelay, DrainSession] },
                reason: if peer { PairStoreReason::PeerClear } else { PairStoreReason::LocalClear },
            }
        }
        pub fn pair_removed(peer: bool, cleared: bool, state: PairRemovalState) -> PairRemoval {
            use PairRemoval::*;
            if state.disposed || !state.same_phone { return Ignore }
            if !peer && !cleared {
                return if state.started { Look } else { Ignore }
            }
            if !state.current { return Ignore }
            match (peer, cleared) {
                (true, false) => Refuse,
                (true, true) => Forget,
                (false, _) => SayGoodbye,
            }
        }
        /// Temporary relay channels are disconnected after the confirmation.
        pub fn pair_resume(via: &str, how: &str) -> bool {
            via=="local" && how!="relay"
        }
        /// A full response can contain a media transfer. Only its envelope is
        /// needed for delivery, and the host hands the body straight to its future.
        pub fn pair_delivery(kind: Option<&str>, error: bool, opened: bool, success: bool) -> PairDelivery {
            use PairDelivery::*;
            if error && !opened {return Refused}
            match kind {
                Some("ready")=>Ready,
                Some("res") if success=>Success,
                Some("res")=>Failure,
                Some("ev")=>Event,
                _=>Skip,
            }
        }
        pub fn pair_step_effect(save: Option<PairSave>, mine: bool, theirs: bool, confirmed: bool) -> PairStepEffect {
            use PairCommit::*;
            let commit=match save {
                None=>Close,
                Some(PairSave::Forget) if mine=>Acknowledge,
                Some(PairSave::Forget)=>Forget,
                Some(PairSave::None)=>Proceed,
                Some(_)=>Material,
            };
            PairStepEffect {confirmed:theirs && !confirmed,commit}
        }
        /// No frame payload is copied for the length check. Zero is a
        /// broken connection. None means the payload has not all arrived.
        pub fn pair_frame_size(head: &[u8], available: i64) -> Option<u32> {
            let size=pair_length(head);
            (size==0 || i64::from(size)<=available).then_some(size)
        }
        pub fn pair_relay_action(closed: bool, dialing: bool, connected: bool, forgetting: bool, sent: bool) -> PairRelayAction {
            PairRelayAction {
                dial:!closed && !dialing && !connected,
                close:forgetting && !connected && !dialing,
                delete:(!closed && connected && forgetting && !sent).then(||r#"{"delete":true}"#.into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_pairing_writes_and_the_two_removal_orders() {
        use PairRemoval::*;
        use PairStoreAction::*;
        use PairStoreReason::*;
        for reason in [Metadata, Key, Pairing, Mode, LocalClear, PeerClear] {
            let clear = matches!(reason, LocalClear | PeerClear);
            assert_eq!(pair_persist(reason, false, true).action, Skip);
            assert_eq!(pair_persist(reason, true, false).action, if clear { Clear } else { Skip });
            let plan = pair_persist(reason, true, true);
            assert_eq!(plan.action, if clear { Clear } else { Save });
            assert_eq!(plan.propagate, !matches!(reason, Metadata | PeerClear));
        }
        assert_eq!(pair_removal_order(true), PairRemovalOrder { close_first: true, reason: PeerClear, goodbye: vec![] });
        assert_eq!(
            pair_removal_order(false),
            PairRemovalOrder {
                close_first: false,
                reason: LocalClear,
                goodbye: vec![PairReleaseOp::TellPhone, PairReleaseOp::ReleaseRelay, PairReleaseOp::DrainSession]
            }
        );
        let live = || PairRemovalState { disposed: false, started: true, current: true, same_phone: true };
        assert_eq!(pair_removed(false, true, live()), SayGoodbye);
        assert_eq!(pair_removed(false, false, live()), Look);
        assert_eq!(pair_removed(false, false, PairRemovalState { current: false, ..live() }), Look);
        assert_eq!(pair_removed(false, false, PairRemovalState { started: false, ..live() }), Ignore);
        assert_eq!(pair_removed(true, false, live()), Refuse);
        assert_eq!(pair_removed(true, true, live()), Forget);
        for peer in [false, true] {
            assert_eq!(pair_removed(peer, true, PairRemovalState { current: false, ..live() }), Ignore);
            assert_eq!(pair_removed(peer, false, PairRemovalState { disposed: true, ..live() }), Ignore);
            assert_eq!(pair_removed(peer, true, PairRemovalState { same_phone: false, ..live() }), Ignore);
        }
    }

    #[test]
    fn system_and_link_choices() {
        assert_eq!(desk_system("ios", false, false).word, "iPhone");
        assert_eq!(desk_system("windows", true, true).title, "a browser");
        assert!(desk_system("linux", false, false).vault);
        let link = desk_channel_shortcut("123", "456", "windows");
        assert_eq!(link.len(), 2);
        assert_eq!(link[0].target, DeskChannelTarget::Native);
        assert_eq!(link[0].url, "discord://-/channels/123/456");
        assert_eq!(link[1].target, DeskChannelTarget::Browser);
        assert_eq!(link[1].url, "https://discord.com/channels/123/456");
        for id in ["0", "01", "123?go", "1\n", "@me"] {
            assert!(desk_channel_shortcut(id, "456", "windows").is_empty());
            assert!(desk_channel_shortcut("123", id, "windows").is_empty());
        }
        assert_eq!(desk_link_opener("a&b", true, false).args, ["url.dll,FileProtocolHandler", "a&b"]);
        assert_eq!(desk_computer_name(Some(" "), Some("desk-1.local.")).as_deref(), Some("desk 1"));
        assert_eq!(desk_paste_png("a.BMP").as_deref(), Some("a.png"));
        let peers = desk_bonjour(r#"[{"port":1,"addresses":["fe80::1","127.0.0.1","::1","FE80::1","127.0.0.2","fe80x"]}]"#).unwrap();
        assert_eq!(peers.iter().map(|p| p.host.as_str()).collect::<Vec<_>>(), ["127.0.0.1", "127.0.0.2", "::1", "FE80::1"]);
    }

    #[test]
    fn vault_and_identity_writes_keep_the_old_boundaries() {
        assert_eq!(desk_erase(true, false, Some(false)), DeskErase::Failed);
        assert_eq!(desk_erase(false, false, None), DeskErase::Verify);
        assert_eq!(desk_erase(false, false, Some(false)), DeskErase::Done);
        let slot = desk_own_secret("../token", Some(0));
        assert!(slot.remove && slot.file == "secret-token.key" && slot.slot == "desk-own-secret-../token");
        assert!(!desk_account_write(None, Some("old")).clear);
        assert!(desk_account_write(Some("{}"), Some("old")).clear);
        let row = r#"{"a":"t","u":"j"}"#;
        assert_eq!(desk_account_write(Some(row), None).text.as_deref(), Some(row));
        assert_eq!(desk_account_write(Some(row), Some(row)).text, None);
    }

    #[test]
    fn pairing_is_confirmed_only_once_and_can_recover_before_the_deadline() {
        use PairGesture::*;
        let digits = pair_prompt("showing", false, false, Digits).unwrap();
        assert_eq!(digits.phase, "code");
        assert!(pair_prompt("code", false, false, Expired).is_none());
        assert!(pair_prompt("code", false, true, Confirm).unwrap().mine);
        assert!(pair_prompt("code", true, true, Confirm).is_none());
        let retry = pair_prompt("code", true, true, Lost).unwrap();
        assert!(retry.phase == "showing" && !retry.mine && !retry.theirs);
        assert_eq!(pair_prompt("showing", false, false, Expired).unwrap().phase, "failed");
        assert!(!pair_client(Some("done"), true, true, false, false).online);
        assert!(pair_client(None, true, true, false, false).request);
        assert!(pair_resume("local", "both") && !pair_resume("local", "relay") && !pair_resume("relay", "both"));
    }

    #[test]
    fn replaced_or_stale_connections_cannot_refuse_or_adopt() {
        let check = |started_pairing, pairing, unpairing, same_phone, current| {
            let p =
                pair_admission(PairPendingDial { disposed: false, unpairing, current, started_pairing, pairing, same_phone }, Some("unknown"), false);
            (p.connected, p.adopt, p.refused)
        };
        assert_eq!(check(true, true, true, false, true), (false, true, false));
        assert_eq!(check(false, false, true, true, true), (true, false, false));
        assert_eq!(check(false, false, false, true, true), (true, true, true));
        assert_eq!(check(true, false, false, true, true), (false, false, false));
        assert_eq!(check(false, false, false, true, false), (false, false, false));
        let local = pair_welcome(r#"{"name":"","mode":"relay"}"#, false, true);
        assert!(local.announce && local.mode.is_none() && local.name.is_none());
        assert_eq!(pair_welcome("{}", true, false).name.as_deref(), Some("Your phone"));
        assert_eq!(pair_notice(false, "mode", Some("bad"), true, false), PairNotice::Ignore);
        assert_eq!(pair_notice(true, "changed", None, true, false), PairNotice::Prompt);
        assert_eq!(pair_notice(false, "unpaired", None, true, true), PairNotice::Ignore);
        assert_eq!(pair_notice(false, "unpaired", None, false, false), PairNotice::Ignore);
        assert_eq!(pair_notice(false, "unpaired", None, true, false), PairNotice::Forget);
    }

    #[test]
    fn envelope_and_storage_order() {
        assert_eq!(pair_delivery(Some("res"), true, false, true), PairDelivery::Refused);
        assert_eq!(pair_delivery(Some("res"), true, true, false), PairDelivery::Failure);
        let effect = |save, mine| pair_step_effect(Some(save), mine, true, false).commit;
        assert_eq!(effect(PairSave::Forget, false), PairCommit::Forget);
        assert_eq!(effect(PairSave::Forget, true), PairCommit::Acknowledge);
        assert_eq!(effect(PairSave::Paired, true), PairCommit::Material);
        assert_eq!(effect(PairSave::Link, false), PairCommit::Material);
        assert_eq!(effect(PairSave::None, false), PairCommit::Proceed);
        assert_eq!(pair_frame_size(&[0, 0, 0, 4], 3), None);
        assert_eq!(pair_frame_size(&[0, 0, 0, 4], 4), Some(4));
        assert_eq!(pair_frame_size(&[255; 4], 0), Some(0));
        assert!(!pair_relay_action(false, true, false, true, false).close);
        assert!(pair_relay_action(false, false, false, true, false).close);
        assert_eq!(pair_relay_action(false, true, true, true, false).delete.as_deref(), Some(r#"{"delete":true}"#));
        assert!(pair_relay_action(false, true, true, true, true).delete.is_none());
    }
}

#[cfg(test)]
mod channel_routes {
    use super::*;

    #[test]
    fn only_an_approved_shortcut_can_open_an_app_before_the_browser() {
        let mut rows = include_str!("../../vectors/desktop_settlement_v1.txt").lines().take(30);
        for system in ["macos", "linux", "windows", "ios", "android"] {
            for valid in [false, true] {
                for opens in [false, true] {
                    let attempts = desk_channel_shortcut(if valid { "123" } else { "@me" }, "456", system);
                    let mut trace = vec![];
                    for next in attempts {
                        trace.push(format!("{:?}={}", next.target, next.url));
                        if next.target == DeskChannelTarget::Native && opens {
                            break;
                        }
                    }
                    let result = if trace.is_empty() { "-".into() } else { trace.join(",") };
                    assert_eq!(result, rows.next().unwrap());
                }
                let url = if valid { "https://example.org" } else { " https://example.org" };
                let target = desk_web_target(url, "https", "example.org", system);
                assert_eq!(format!("{target:?}"), rows.next().unwrap());
                assert_eq!(desk_web_target("discord://-/channels/123/456", "discord", "-", system), DeskWebTarget::Rejected);
            }
        }
        assert!(rows.next().is_none());
    }

    #[test]
    fn handoffs_match_the_desktop_effect_order_and_prompt_transitions() {
        let book = Json::read(include_str!("../../vectors/phone_link_handoffs.json")).unwrap();
        let cases = book.get("handoffs").unwrap().list().unwrap();
        assert_eq!(cases.len(), 80);
        for row in cases {
            let prompt = row.get_text("phase").map(|phase| PairPrompt { phase, mine: true, theirs: false });
            let flag = |key| row.get(key).and_then(Json::bool).unwrap();
            let text = |key| row.get_str(key).unwrap();
            let update = match text("event") {
                "ready" => pair_link_ready(&row.get("ready").unwrap().to_string(), prompt, flag("dirty")),
                "notice" => pair_link_notice(prompt, text("eventName"), row.get_str("how"), flag("phone"), flag("unpairing")),
                "lost" => pair_link_lost(prompt),
                "paired" => pair_link_paired(prompt.unwrap(), text("via"), text("how")),
                "mode" => pair_link_mode(text("how"), row.get_str("via")),
                other => panic!("unknown recorded event {other}"),
            };
            let expected: Vec<_> = row.get("effects").unwrap().list().unwrap().iter().map(|v| PairLinkOp::named(v.str().unwrap()).unwrap()).collect();
            assert_eq!(update.effects, expected, "{row}");
            assert_eq!(update.prompt.as_ref().map(|p| p.phase.as_str()), row.get_str("next"), "{row}");
            assert_eq!(update.mode.as_deref(), row.get_str("mode"), "{row}");
            assert_eq!(update.name.as_deref(), row.get_str("name"), "{row}");
            if let Some(p) = update.prompt {
                match (text("event"), row.get_str("eventName")) {
                    ("ready" | "lost", _) => assert!(!p.mine && !p.theirs),
                    ("notice", Some("confirmed")) | ("paired", _) => assert!(p.mine && p.theirs),
                    _ => assert!(p.mine && !p.theirs),
                }
            }
        }
    }

    #[test]
    fn cancellation_and_local_goodbye_precede_their_respective_channel_closures() {
        let book = Json::read(include_str!("../../vectors/phone_link_handoffs.json")).unwrap();
        let cases = book.get("release").unwrap().list().unwrap();
        assert_eq!(cases.len(), 8);
        for row in cases {
            let data = row.list().unwrap();
            let expected: Vec<_> = data.last().unwrap().list().unwrap().iter().map(|v| v.str().unwrap()).collect();
            let mut actions = Vec::<String>::new();
            if data[0].str() == Some("cancel") {
                actions.extend(pair_cancel_order(data[1].str().unwrap()).iter().map(|action| format!("{action:?}")));
            } else {
                let peer = data[1].bool().unwrap();
                let cleared = data[2].bool().unwrap();
                let order = pair_removal_order(peer);
                if order.close_first {
                    actions.extend(["detach", "notify", "close"].map(String::from));
                }
                actions.push("clear".into());
                let state = PairRemovalState { disposed: false, started: true, current: true, same_phone: true };
                match pair_removed(peer, cleared, state) {
                    PairRemoval::Refuse => actions.push("refuse".into()),
                    PairRemoval::Look => actions.push("look".into()),
                    PairRemoval::Forget => actions.push("discard".into()),
                    PairRemoval::SayGoodbye => {
                        actions.extend(["detach", "discard"].map(String::from));
                        actions.extend(order.goodbye.iter().map(|action| format!("{action:?}")));
                    }
                    PairRemoval::Ignore => {}
                }
            }
            assert_eq!(actions, expected, "{row}");
        }
    }
}
