//! A core that is running: what it knows, from one turn to the next. Everything that happens to it is a turn, one after
//! another: a tap, a packet, an answer it waited for, a time it asked to be woken at. A turn is given the time, touches
//! nothing outside, and ends in a [`Parcel`] of what it changed. So the same turns come to the same end each time, and a
//! face, a test and a command line run it alike.
//!
//! A turn that fails takes its core with it, half changed as it may be. Whoever runs it opens another from what was
//! kept, which has everything but that turn.
use crate::account::outside::{AccountHere, OwnWordsAt, RecordHere, RecordLines, RelayWords};
use crate::account::{self, Account, KeptNot};
use crate::agents::Agents;
use crate::assistant::{Assistant, Assistants, TaskWay};
use crate::blocks::Block;
use crate::calls::Outcome;
use crate::chats::{ChatState, Chats};
use crate::circles::{CircleDid, Circles};
#[cfg(not(target_family = "wasm"))]
use crate::database::Database;
use crate::friends::Friends;
use crate::friends::groups::Groups;
#[cfg(test)]
use crate::friends::outside::NetSent;
use crate::friends::outside::{FriendRecords, GroupMember, GroupRecord, SpaceRead, Stands};
use crate::helpers::LinkedAnswer;
use crate::linked::{Linked, LinkedEnd, LinkedService};
use crate::locks::Locks;
use crate::money::Money;
use crate::money::holders::{NameHolder, NameStands};
use crate::money::outside::{MoneyRelay, WebHeader, WebSaid};
use crate::money::vpn::{Vpn, VpnResponse, VpnSigned};
use crate::money::wallet::{MoneyNo, PaymentAsked};
use crate::net::board::{Logged, NetCame, NetWent, RouteBy, RouteTo, RouteTook};
use crate::net::fallback::CircleHop;
use crate::net::lan::LanBeacon;
use crate::net::links::{LinkSent, RoomNews};
use crate::net::outside::{CirclesReach, MayMove};
#[cfg(test)]
use crate::net::own::OwnHow;
use crate::net::using::{RelayNotAdded, RelayUse};
use crate::net::visits::{RelayMet, RelayWhy};
use crate::net::{self, Net};
use crate::open_chat::later::{Later, ScheduledMessage};
use crate::open_chat::{self, OpenChats};
use crate::people::outside::{FriendNews, WhoHere};
#[cfg(test)]
use crate::people::outside::{Way, Went, WhoIs};
use crate::people::{Did, NameChange, People};
use crate::rail;
use crate::search::{self, Search, SearchMessage};
use crate::shared_files::book::{FileAnswer, FileFailure, FileRequest};
use crate::shared_files::receive::DownloadJob;
use crate::shared_files::send::{UploadPiece, UploadView};
use crate::sign_ins::Elsewhere;
use crate::sign_ins::turns::{NetworksHere, SwitchesHere};
use crate::spaces::room::{RoomKey, RoomMessage, RoomSent, RoomWay, Rooms};
use crate::talk::{Gate, MediaStep, PeerStep, Sound, Talk, Why};
use crate::wire::{In, Out, Put, Take};
use crate::{calls, wire};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ops::{Deref, DerefMut};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

wire! {
    /// Something kept from one run of the app to the next.
    pub struct Kept {
        pub name: String,
        pub value: String,
    }
    /// What a watch has to show, as the call that began it answers.
    pub struct Seen {
        pub watch: u32,
        pub what: Vec<u8>,
    }
    /// A question for whoever runs the core, by its place in [`QUESTIONS`]. Nobody waits for an answer to ticket 0.
    pub struct Asked {
        pub ticket: u32,
        pub question: u32,
        pub given: Vec<u8>,
    }
    /// What a turn changed, in the order it is to be taken in. It follows the turn's own answer, and dart/lib/src/running.dart
    /// reads it.
    pub struct Parcel {
        pub kept: Vec<Kept>,
        /// The same for what is kept in blocks, where there is no database.
        pub blocks: Vec<Block>,
        pub seen: Vec<Seen>,
        pub asked: Vec<Asked>,
        /// When the next turn is wanted, if nothing happens before.
        pub wake: Option<i64>,
    }
}

calls! {
    turn {
        /// Begins, with nothing in it yet.
        pub fn _begin(core: &mut Core) {
            *core = Core { open: true, now: core.now, ..Core::default() };
        }
        /// What was kept by a part of it that begins next.
        pub fn _know(core: &mut Core, kept: Vec<Kept>, blocks: Vec<Block>) {
            // A read mark can also arrive while the part is open.
            for one in kept {
                if !Assistants::read_changed(core, &one.name, &one.value) {
                    core.kept.insert(one.name, one.value);
                }
            }
            core.blocks = blocks;
        }
        /// Ends, and lets go of the files it had open. The next that comes for it is a new beginning.
        pub fn _end(core: &mut Core) {
            *core = Core { open: true, ..Core::default() };
        }
        /// Fails, for a test of what comes after.
        pub fn _fail(core: &mut Core) {
            core.open = false;
        }
        /// Nothing but the time.
        pub fn _wake(_core: &mut Core) {}
        /// The answer to a question; none where it could not be done.
        pub fn _said(core: &mut Core, ticket: u32, said: Option<&[u8]>) {
            if let Some(waiting) = core.waiting.remove(&ticket) {
                (waiting.then)(core, said);
            }
        }
        /// A watch nobody looks at any more.
        pub fn _unwatch(core: &mut Core, watch: u32) {
            core.watches.retain(|it| it.id != watch);
        }
        /// Whose account is signed in to.
        pub fn signed_in(core: &mut Core, me: &str) {
            if core.me != me {
                core.notices.forget_replies();
                crate::start::account_changed(core);
            }
            core.me = me.into();
            crate::agents::circles_ready(core);
        }
    }
}

/// How long an answer is waited for, in milliseconds.
const PATIENCE: i64 = 60_000;

/// What is asked of whoever runs the core. Each is asked as a function, whose `then` has the answer in a later turn, or
/// none where it could not be done or was too long in coming. One that gives nothing back is only told.
macro_rules! questions {
    ($( $(#[doc = $doc:literal])* $(#[cfg($when:meta)])? pub fn $name:ident($($arg:ident: $t:ty),*) $(-> $r:ty)?; )*) => {
        $( $(#[cfg($when)])? questions!(@ask [$($doc)*] $name($($arg: $t),*) $(-> $r)?); )*
        pub static QUESTIONS: &[Question] = &[$( $(#[cfg($when)])? Question {
            name: stringify!($name),
            doc: concat!($($doc, "\n"),*),
            of_a_test: questions!(@when $($when)?),
            shape: |book| (vec![$( (stringify!($arg), <$t as wire::Shaped>::shape(book)) ),*], questions!(@shape book $($r)?)),
        } ),*];
    };
    (@ask [$($doc:literal)*] $name:ident($($arg:ident: $t:ty),*) -> $r:ty) => {
        $(#[doc = $doc])*
        pub fn $name(core: &mut Core, $($arg: $t,)* then: impl FnOnce(&mut Core, Option<$r>) + Send + 'static) {
            #[allow(unused_mut)] // where nothing is given
            let mut given = Out::default();
            $( $arg.put(&mut given); )*
            let then: Then = Box::new(|core, said| then(core, said.and_then(|said| Take::take(&mut In::new(said)))));
            core.ask(stringify!($name), given.0, Some(then));
        }
    };
    (@ask [$($doc:literal)*] $name:ident($($arg:ident: $t:ty),*)) => {
        $(#[doc = $doc])*
        #[allow(unused_mut)] // where nothing is given
        pub fn $name(core: &mut Core, $($arg: $t),*) {
            #[allow(unused_mut)] // where nothing is given
            let mut given = Out::default();
            $( $arg.put(&mut given); )*
            core.ask(stringify!($name), given.0, None);
        }
    };
    (@when) => { false };
    (@when $when:meta) => { true };
    (@shape $book:ident) => { { let _ = $book; None } };
    (@shape $book:ident $r:ty) => { Some(<$r as wire::Shaped>::shape($book)) };
}

/// The questions of the list, but for those that only a test of the core is asked.
pub fn questions() -> impl Iterator<Item = &'static Question> {
    QUESTIONS.iter().filter(|it| !it.of_a_test)
}

/// A question as it looks from outside.
pub struct Question {
    pub name: &'static str,
    pub doc: &'static str,
    of_a_test: bool,
    /// What is given, and what is given back.
    pub shape: fn(&mut wire::Book) -> (calls::Given, Option<wire::Shape>),
}

questions! {
    /// Run a local summary model and return the result by ticket.
    pub fn recap_model(job: crate::recaps::engine::RecapJob);
    pub fn recap_stop(session: u32, ticket: i64);
    pub fn recap_result(session: u32, id: u32, answer: Option<&str>);
    pub fn recap_send(session: u32, body: &str) -> bool;
    /// Write one lock record, in order. Report a settings change with lock_changed after it was kept.
    pub fn lock_write(text: &str, change: bool);
    /// Write the slot, then the key store record. Tell vault_saved once the record has been read back.
    pub fn vault_write(slot: u8, sealed: &[u8], record: &str);
    pub fn vault_delete_file(slot: u8);
    /// A vault message for a verified friend.
    pub fn vault_send(to: &str, kind: &str, body: &str) -> bool;
    pub fn vault_done(number: i64, went: bool, made: Option<&str>);
    pub fn vault_shut(why: &str);
    pub fn agent_forget(agent: &str);
    pub fn agent_tell(notice: &str);

    /// A Discord helper or file operation. Its number comes back in clone_result.
    pub fn clone_job(run: u32, task: crate::clone::CloneTask);
    /// A task for a local model. None ends the pending request.
    pub fn assistant_local(number: u32, body: Option<&str>);
    /// Work for a task on this computer. A command's answer carries its number, even where it took minutes.
    pub fn assistant_job(who: Assistant, job: crate::assistant::jobs::TaskJob);
    /// A sealed message for the other devices of this account.
    pub fn assistant_send(who: Assistant, kind: &str, body: &str, way: TaskWay) -> bool;
    /// A request to the relay of a space, or the signature of the next entry in its log.
    pub fn file_request(space: u32, request: FileRequest) -> FileAnswer;
    pub fn file_sign(space: u32, words: &[u8]) -> Vec<u8>;
    /// A change or a reading is over.
    pub fn file_done(space: u32, task: u32, failure: Option<FileFailure>);
    /// The people in the space should read on.
    pub fn file_tell(space: u32, seq: i64);
    /// A circle key is missing.
    pub fn file_locked(space: u32);
    /// Local uploads, by the handles of their queue and file.
    pub fn download_do(handle: u32, job: DownloadJob);
    pub fn upload_show(queue: u32, changed: Vec<UploadView>, gone: Vec<u32>);
    pub fn upload_look(queue: u32, handle: u32);
    pub fn upload_hash(queue: u32, handle: u32, check: bool);
    pub fn upload_draw(queue: u32, handle: u32);
    pub fn upload_keep(queue: u32, number: i64, text: &str);
    pub fn upload_seal(queue: u32, piece: UploadPiece);
    pub fn upload_send(queue: u32, space: u32, number: i64, request: FileRequest, piece: Option<i64>);
    pub fn upload_forget(queue: u32, number: i64);
    pub fn upload_release(queue: u32, path: &str);
    pub fn upload_up(queue: u32, handle: u32, file: &str, author: &str, at: i64);
    /// An offer was answered, cancelled or expired.
    pub fn drop_finished(wire: u32, id: &str, taken: bool);

    /// A change to a call's microphone, camera or relay connection.
    pub fn call_media(call: u32, step: MediaStep);
    pub fn remote_send(packet: &str, live: bool);
    pub fn remote_change(command: crate::talk::Command, value: i64);
    pub fn ring_leave(room: &str);
    pub fn ring_send(to: Option<&str>, body: &str);
    pub fn ring_play(incoming: bool, on: bool);
    pub fn ring_note(friend: &str, line: crate::talk::Line, video: bool);
    pub fn ring_take(channel: crate::talk::Channel);
    pub fn call_sound(call: u32, sound: Sound);
    pub fn call_over(call: u32, why: Why);
    /// Commands for a connection run one after another, including closing it before making the next one.
    pub fn call_peer(call: u32, line: u32, step: PeerStep, words: &str);
    pub fn call_send(call: u32, to: Option<&str>, sealed: &[u8]);
    pub fn call_heard(call: u32, from: &str, packet: &str);
    pub fn whisper_sign(call: u32, words: &[u8]) -> Vec<u8>;
    pub fn whisper_gate(call: u32, gate: Gate) -> bool;
    pub fn whisper_player(call: u32, listen: bool) -> bool;
    pub fn whisper_read(call: u32) -> Vec<u8>;
    pub fn whisper_play(call: u32, from: &str, pcm: &[u8]) -> bool;

    /// What a change of packs asks of the device, in order.
    pub fn pack_write(path: &str, bytes: &[u8]);
    pub fn pack_delete(folder: &str);
    pub fn pack_keep(name: &str, value: &str);
    pub fn pack_clear(prefix: &str, only_on: bool);
    pub fn pack_switch(id: &str, on: bool);
    pub fn pack_tell(what: &str, id: &str);
    pub fn pack_sort();
    pub fn market_due();

    /// The local VPN service and the vault of this device.
    pub fn vpn_prepare() -> String;
    pub fn vpn_up(config: &str) -> bool;
    pub fn vpn_down() -> bool;
    pub fn vpn_save(value: &str) -> bool;
    pub fn vpn_sign(words: &[u8]) -> Vec<u8>;
    pub fn vpn_http(url: &str, body: Option<&str>, time: i64, signature: &[u8]) -> VpnResponse;
    pub fn vpn_wallet() -> VpnSigned;
    /// A wallet can wait for the person. The reply comes through vpn_signed.
    pub fn vpn_wallet_sign(ticket: u32, words: &str);
    pub fn vpn_stop_waiting();
    /// vpn_spent says how it ended, under the same id.
    pub fn vpn_spend(gb: i64, price: i64, id: &str);
    pub fn vpn_balance(left: Option<i64>);
    pub fn vpn_done(number: u32, ok: bool);

    /// Has `words` signed in a space's room by whoever goes by the id `by`: the room's own person, or by a key they had
    /// before. None where they can't, or the person let ten seconds go by.
    pub fn room_sign(room: u32, by: &str, words: &[u8]) -> Vec<u8>;
    /// Seals `packet`, in JSON, with the key named, and sends it to the room, or to one person there. What is to be kept has
    /// gone once the relay says it has it, or where it never says so.
    pub fn room_send(room: u32, packet: &str, key: RoomKey, to: Option<&str>, way: RoomWay) -> RoomSent;
    /// Goes into the room on the relay, or asks in again: with `all` to be handed everything it keeps, and else what came since
    /// the last mark ([`room_kept`]). Who is there. None where it can't be reached: once it can, the turn `room_joined` says so.
    pub fn room_join(room: u32, all: bool) -> Vec<String>;
    pub fn room_leave(room: u32);
    /// Which of these messages may stand by the circle: whether an agent has its person's word for it, whether a plugin's card
    /// is by one who may post it, whether it was paid for. `past`: they were said a while ago.
    pub fn room_admits(room: u32, messages: Vec<RoomMessage>, past: bool) -> Vec<bool>;
    /// Someone said something in the room that is for another part of the app, in JSON: that they are typing, their picture or
    /// that they ask for one, what a blend's circles tell one another, that an agent may write for nobody any more. `sync?` is
    /// said where this device hands over what they missed, and may tell them which agents those are.
    pub fn room_pass(room: u32, from: &str, packet: &str);
    /// Whether all that the relay handed over up to `mark` is kept, and need not be asked for again.
    pub fn room_kept(room: u32, mark: i64, all: bool);
    /// Whether what a turn began with this `task` was done.
    pub fn room_done(room: u32, task: u32, went: bool);
    /// Signs `words` with the key of the account `by`: the one that is signed in to, or the one it goes on from.
    pub fn sign(by: &str, words: &[u8]) -> Vec<u8>;
    /// Keeps the circles' keys in the system's key store.
    pub fn keep_circle_keys(text: &str);
    /// Goes into a circle's room on the relay, which `token` lets into. What happens there is told by `circle_room_in` and
    /// the turns beside it, also of a room that was open already.
    pub fn circle_room_open(seed: &str, room: &str, token: &str);
    pub fn circle_room_close(seed: &str);
    /// Sends to everyone in a circle's room; `keep`: the relay keeps it for who is not there.
    pub fn circle_room_send(seed: &str, sealed: &[u8], keep: bool);
    /// Has everything that the relay keeps of a circle's room come once more, and then goes in again.
    pub fn circle_room_again(seed: &str);
    /// A key of a circle came: what of its spaces could not be opened before may be now.
    pub fn circle_key(seed: &str);
    /// Tells the computer or phone this one is paired with, where there is one: a JSON object with its `op`.
    pub fn tell_pair(what: &str);
    /// Asks any relay about an invite word. Both ways a JSON object.
    pub fn ask_invite_word(ask: &str) -> String;
    /// Someone came into a circle just now, and the person may be told.
    pub fn circle_joined(seed: &str, id: &str, name: &str);
    /// The person was put out of the circle of this name.
    pub fn circle_put_out(name: &str);
    /// How something came out that was asked for as `work`. `said`: what was made of it, where the call says so.
    pub fn circle_done(work: u32, did: CircleDid, said: &str);

    /// Dials the relay at `url` for a link, as the connection with this number. `link_opened` or `link_closed` says how it went.
    pub fn link_dial(link: u32, line: u32, url: &str);
    pub fn link_say(link: u32, line: u32, words: &str);
    pub fn link_say_bytes(link: u32, line: u32, bytes: &[u8]);
    /// Closes a connection. What still comes on it until it ends is told all the same.
    pub fn link_close(link: u32, line: u32);
    /// How long a dial to a relay, and then its answer, is given where that would be `within` with nothing in between.
    pub fn link_given(url: &str, within: i64) -> i64;
    /// Signs this with the key of the account whose link it is.
    pub fn link_sign(link: u32, message: &[u8]) -> Vec<u8>;
    /// A packet came on a link that is no route.
    pub fn link_packet(link: u32, from: &str, device: Option<&str>, packet: &[u8]);
    /// What became of a packet, by the number it was sent under (`link_send`).
    pub fn link_sent(number: u32, how: LinkSent);
    /// The answer to `link_ask` and `link_room_keep`.
    pub fn link_yes(number: u32, yes: bool);
    /// What the relay said of names and accounts: as it said it, for whoever asked.
    pub fn link_names(link: u32, said: &str);
    pub fn link_room_news(link: u32, room: &str, news: RoomNews);
    pub fn link_room_packet(link: u32, room: &str, from: &str, reaction: bool, packet: &[u8]);
    /// Who is in a room that is only looked at.
    pub fn link_looked(link: u32, room: &str, members: Vec<String>);

    /// Measures how far these relays of Uplink's are, by their hubs: `relays_measured` says it of each.
    pub fn relays_measure(hubs: Vec<String>);
    /// What came of `relay_add`; with `NoAnswer` why nothing answered, and why it was not reached in the words of the way
    /// there.
    pub fn relay_added(number: u32, no: Option<RelayNotAdded>, why: Option<RelayWhy>, said: Option<&str>);
    pub fn may_move() -> MayMove;
    /// Moves to this relay; `circle` is the name of the one whose relay it is. Whether the app is on it now.
    pub fn relay_use(hub: &str, why: RelayUse, circle: &str) -> bool;
    /// The circles of the account that have relays.
    pub fn circle_relays() -> CirclesReach;
    /// Asks the person whether whoever keeps the relays of the circle with this name may see this device's address:
    /// `fallback_said` answers.
    pub fn circle_ask(circle: &str);
    /// The one address that is dialled over another relay from now on; none for no address any more.
    pub fn circle_hop(hop: Option<CircleHop>);
    /// What became of a talk with a relay, over the link it was begun with (`relay_visit`).
    pub fn relay_met(link: u32, how: RelayMet);
    /// What was asked for under this number is seen to (`homes_ensure`, `homes_move`).
    pub fn homes_done(number: u32);

    pub fn network_apply();
    pub fn pair_result(number: u32,link: Option<&str>);
    pub fn pair_came(number: u32);
    /// Writes these network files outside backups, in order with other writes on this device.
    pub fn net_write(files: Vec<Kept>);
    /// Starts the node, or stops it without freeing it. Stream numbers are unique within the running core.
    pub fn direct_start(generation: u32,secret: &[u8],helpers: Vec<String>,helpers_only: bool) -> bool;
    pub fn direct_stop();
    pub fn direct_sent(number: u32,passed: bool);
    pub fn direct_network();
    pub fn direct_allow(node: &str,allow: bool);
    /// Opens a packet stream. Answers with the stream number, or zero if it failed.
    pub fn direct_dial(generation: u32,node: &str,hint: Option<&str>,within: i64) -> u32;
    pub fn direct_listen(line: u32);
    pub fn direct_put(line: u32,frame: &[u8]) -> bool;
    pub fn direct_close(line: u32);

    /// Which of the routes that are not a link's reach someone.
    pub fn route_reaches(who: &str) -> Vec<RouteTo>;
    /// Has such a route carry a packet to someone; `line` is the connection to answer by.
    pub fn route_send(route: &str, to: &str, packet: &[u8], by: RouteBy, line: u32) -> RouteTook;

    /// Opens the local network listener. Its TCP port, or zero on failure.
    pub fn lan_listen(session: u32, port: u32) -> u32;
    pub fn lan_interfaces(session: u32) -> Vec<String>;
    pub fn lan_announce(session: u32, beacons: Vec<LanBeacon>) -> bool;
    pub fn lan_connect(session: u32, line: u32, address: &str, port: u32, within: i64) -> bool;
    pub fn lan_write(session: u32, line: u32, bytes: &[u8]);
    /// Closes one connection, or the listener and all connections for line zero.
    pub fn lan_close(session: u32, line: u32);

    /// The Meshtastic board's byte stream.
    pub fn radio_open(session: u32) -> bool;
    pub fn radio_write(session: u32, bytes: &[u8]) -> bool;
    pub fn radio_close(session: u32);

    /// Keeps something in the system's store for secrets. Whether it is there.
    pub fn keep_secret(name: &str, value: &str) -> bool;
    /// What became of an envelope, by the number it was sent under (`net_send`).
    pub fn net_sent(number: u32, how: NetWent);
    /// What the switchboard saw of an envelope that is to be answered, while someone keeps a ledger of it ([`net_log`]).
    /// [`net_log`]: crate::net::net_log
    pub fn net_logged(what: Logged, who: &str, id: &str, route: &str);
    /// Something came that is new, of a kind that no part of the core takes.
    pub fn net_came(it: NetCame);
    /// Has the key of `who` told (`net_keys`), who was not known a moment ago or is this account itself: something is to be
    /// sealed for them. Whether there is one.
    pub fn net_key(who: &str) -> bool;
    /// Who has the username `name` in the directory of this account's own relay.
    pub fn whois_here(name: &str) -> WhoHere;
    /// What the relay has as the hash of this account's username; empty where it has none.
    pub fn held_name() -> String;
    /// A part of the person's own profile, as its other devices are told of it: in pieces, JSON objects, that each fit in a
    /// packet.
    pub fn my_part(part: &str) -> Vec<String>;
    /// Another device changed a part of the profile at `at`; `said` has what its pieces said.
    pub fn take_my_part(part: &str, at: i64, said: &str);
    /// It is time to look whether the words of the profile are the same in the account's sealed copy.
    pub fn my_words_due();
    /// Something happened between this account and another: `what` has the payment, or what they play.
    pub fn friend_news(id: &str, news: FriendNews, what: &str);
    /// Something is wrong with this account's username, which the person is to be told.
    pub fn name_notice(change: NameChange);
    /// What the person did came out so. `number` is the one it was begun with.
    pub fn friend_did(number: u32, did: Did);
    /// One more friend was told of a move. Without an id, these are the final counts for the attempt.
    pub fn friend_move_progress(number: u32, id: Option<&str>, told: u32, of: u32);

    /// Everyone encryption is on or meant to be on with, and the list of friends by username.
    pub fn friend_records() -> FriendRecords;
    /// Keeps where this device stands with someone.
    pub fn friend_set(address: &str, stands: Stands);
    /// Sends this phone's key to a number by text, which turns encryption on or asks for it. Whether it went.
    pub fn friend_offer_keys(address: &str) -> bool;
    /// Looks whether a relay answers where the app would look for one.
    pub fn relay_answers() -> bool;
    /// One text with nothing in it to the number of an install, whose app is closed and has something waiting.
    pub fn friend_wake(id: &str, address: &str);
    /// The name on the account's list of the device with this number, where the relay calls that device `hub`.
    pub fn device_vouch(device: &str, hub: &str) -> Option<String>;
    /// The numbers of the devices on the account's list; none where this one can't read it.
    pub fn devices_listed() -> Option<Vec<String>>;
    /// The account's conversations were handed to its device of that name just now, which the person is to be able to see.
    pub fn history_sent(name: &str);
    /// How far the spaces have been read here, and that one was read up to `at` on another device: whether that is news.
    pub fn spaces_read_marks() -> Vec<SpaceRead>;
    pub fn space_read(seed: &str, at: i64) -> bool;

    /// What is written to a friend by number is kept with the phone's messages: the row it is, what became of it, and
    /// that no way would take it.
    pub fn phone_text_out(address: &str, words: &str, at: i64, id: &str) -> i64;
    pub fn phone_text_state(row: i64, state: ChatState);
    pub fn phone_text_drop(row: i64);
    /// Something a friend by number wrote, kept with the phone's messages once, whatever its time says. Whether it is.
    pub fn phone_text_in(address: &str, words: &str, at: i64, id: &str, tune: Option<&str>) -> bool;

    /// A friend by username wrote, in the conversation `thread`; and that conversation has been read elsewhere.
    pub fn friend_notice(thread: i64, words: &str, tune: Option<&str>);
    pub fn friend_notice_gone(thread: i64);
    /// Something about being friends is news.
    pub fn friend_sound();
    /// A friend is typing or has stopped, and whether they have the conversation open, where they say.
    pub fn friend_typing(address: &str, id: &str, on: bool, here: Option<bool>, at: i64);
    /// What a person did is done, by the ticket it was given: whether it went, why not, or which group it made.
    pub fn friends_did(ticket: u32, went: bool, said: Option<&str>);

    /// How the account stands on this device now.
    pub fn account_here() -> AccountHere;
    /// Asks the relay something of what it keeps for the account, a JSON object, and gives its answer; it has `within`
    /// milliseconds for that.
    pub fn relay_ask(ask: &str, within: i64) -> RelayWords;
    /// Keeps the key of the lists, with the one before it. `good`: it is known to open them. `taken`: it is another device's, and
    /// they may be read at last.
    pub fn lists_key(own: &str, before: &str, good: bool, taken: bool);
    /// Whether the relay has nothing for the account where this device has seen something: then nothing is written there.
    pub fn kept_lost(lost: bool);
    /// How the parts of a record that the app keeps itself stand now; or, `carried`, the one part of what is carried in it for
    /// whoever asks for that.
    pub fn record_here(slot: u8, carried: bool) -> RecordHere;
    /// Puts the account's lines where the parts are, unless anything in them is not as that look at them found it; and how
    /// they stand then.
    pub fn record_put(slot: u8, carried: bool, look: u32, parts: Vec<RecordLines>) -> RecordHere;
    /// Joins a satellite's copy of the lists, a JSON object, with the lists. Whether that went.
    pub fn lists_recover(copy: &str) -> bool;
    pub fn own_words_at() -> OwnWordsAt;
    /// What came of what was asked as `work`: what it gave, or why it could not be done.
    pub fn account_said(work: u32, said: Option<&str>, not: Option<KeptNot>);

    /// How the plugins stand here.
    pub fn switches_here() -> SwitchesHere;
    /// Switches a plugin, as the person did on another device; `plugin_done` says when it is. A network that has yet to fetch
    /// what it runs on is left off: a sign-in that comes for it has it fetched.
    pub fn plugin_turn(id: &str, on: bool);
    /// Fetches a pack from the marketplace at this version or a newer one and switches it on; `plugin_done` says when.
    pub fn pack_fetch(id: &str, version: Option<&str>);
    /// How the networks stand here.
    pub fn networks_here() -> NetworksHere;
    /// Whether this relay announces changes to the account's linked chats.
    pub fn link_announcements() -> bool;
    pub fn read_chat_links();
    /// Tells the phone this computer follows of the sign-ins here, by the network, and gives those there.
    pub fn phone_ask(held: &str) -> Option<String>;
    /// Switches a network on, fetches what it runs on where it isn't here and starts it; `network_started` says when.
    pub fn network_start(id: &str);
    /// The network has all it needs but its passcode, which its screen asks the person for.
    pub fn passcode_ask(id: &str);
    /// Signs in to a network with this sign-in, a JSON object; `network_signed_in` says whether that went.
    pub fn network_sign_in(id: &str, sign_in: &str);

    /// A line for the helper of an account at another app.
    pub fn linked_say(network: LinkedService, line: &str);
    /// A line of that helper that the app has a part in: a call in a voice channel, or a server that is being copied.
    pub fn linked_said(network: LinkedService, ev: &str, line: &str);
    /// The account's connection to its service came, or went.
    pub fn linked_up(network: LinkedService, up: bool);
    /// What the helper says of its service, under the number that was given to [`linked_ping`]. None where it said nothing.
    pub fn linked_pinged(network: LinkedService, number: u32, answer: Option<LinkedAnswer>);
    /// Someone was blocked at the network itself by any of the account's devices, or no longer is.
    pub fn linked_blocks(network: LinkedService, who: &str, name: &str, on: bool);
    /// The answer to what the app asked it by a number, as JSON. None where there is none: `words` has the helper's own for
    /// why not, or nothing where it ended.
    pub fn linked_answered(network: LinkedService, number: i64, said: Option<&str>, words: &str);
    /// What came of something a person did in such an account.
    pub fn linked_did(network: LinkedService, end: LinkedEnd);

    /// The groups the phone keeps.
    pub fn groups_kept() -> Vec<GroupRecord>;
    /// A group of the person's making, with them as its admin, and a friend as a member of one.
    pub fn group_draft(id: &str, name: &str, addresses: Vec<&str>) -> GroupRecord;
    pub fn group_member(address: &str) -> GroupMember;
    /// Keeps a group. Its members can be sent to from then on, and are what they are called here in the answer.
    pub fn group_save(group: GroupRecord) -> GroupRecord;
    /// What is written in a group is kept with the phone's messages: the person's, with what became of it, a member's, and
    /// a line about the group itself. What goes is kept once by its name, however often it is asked for.
    pub fn group_text_out(group: &str, words: &str, id: &str) -> i64;
    pub fn group_text_state(row: i64, state: ChatState);
    pub fn group_text_in(group: &str, from: &str, words: &str, at: i64);
    pub fn group_note(group: &str, words: &str);
    pub fn group_typing(group: &str, id: &str, on: bool, at: i64);

    /// Posts a question to a chain's server: `straight` from this device, or through the relay, which the server then sees
    /// in its place.
    pub fn chain_ask(server: &str, straight: bool, body: &str) -> WebSaid;
    /// The relay that keeps the account's Stardust.
    pub fn money_relay() -> MoneyRelay;
    /// A directory request and its answer, as JSON, through the current hub.
    pub fn money_directory(frame: &str, reply: &str) -> String;
    /// A directory frame with no reply.
    pub fn money_say(frame: &str);
    /// Asks a relay over https: posts `body` where there is one, and else only reads.
    pub fn web_ask(url: &str, headers: Vec<WebHeader>, body: Option<&str>) -> WebSaid;
    /// Signs a hash with the key of the account's own wallet, which has this address.
    pub fn wallet_sign(address: &str, hash: &[u8]) -> Vec<u8>;
    /// Shows the person what their own wallet will sign: `wallet_agreed` has what they say to it.
    pub fn wallet_agree(number: u32, asked: PaymentAsked);
    /// What came of what was asked for under this number: what there is to say of it, or why it didn't happen.
    pub fn money_did(number: u32, no: Option<MoneyNo>, said: &str);
    /// The reply and its original account, even if the wallet selection has since changed.
    pub fn wallet_message_result(number: u32, chain: i64, address: &str, signature: &str);
    /// Dials WalletConnect's relay, as the line with this number. `wallet_opened` or `wallet_closed` says how it went.
    pub fn wallet_dial(line: u32, url: &str);
    pub fn wallet_say(line: u32, words: &str);
    pub fn wallet_hang_up(line: u32);
    /// Puts a payment's card in a chat. Whether it is there.
    pub fn wallet_write(chat: &str, card: &str) -> bool;
    /// The account's Stardust isn't as the relay last said: it is to be asked for.
    pub fn stardust_due();
    /// This device's wallet is the account's: since then or, in milliseconds, from when on Stardust may leave the app for
    /// it; and how much moved to it at once.
    pub fn stardust_linked(number: u32, ready: i64, moved: i64);
    /// Whether the chain has what was paid for a circle, once `money_did` said that it went.
    pub fn pass_confirmed(number: u32, there: bool);
    /// What goes with a post that is paid for, as JSON (`pass_stamp`); none where it may not be posted.
    pub fn pass_receipt(number: u32, receipt: Option<&str>);
    /// Whether a post was paid for (`pass_check`).
    pub fn post_paid(number: u32, paid: bool);
    pub fn name_compared(number: u32, stands: NameStands, holder: Option<NameHolder>);
    /// The hash of the name that an identity holds on the chain, and how many acts its key signed there.
    pub fn name_holding_said(number: u32, name: Option<&str>, nonce: i64);
    /// Who holds a name on the chain, if anyone does, and the transaction by which they claimed it, where that was found.
    pub fn name_proved(number: u32, holder: Option<NameHolder>, claim: Option<&str>);

    /// The time of a message has come that was to go later: it is sent, and the core told how that went
    /// ([`crate::open_chat::later::schedule_went`]).
    pub fn planned_due(message: ScheduledMessage);
    /// A chat that was put away is back, or the message `id` of it with its words. The person is told.
    pub fn snooze_over(chat: &str, id: Option<&str>, title: &str, words: &str);

    /// Someone searches, or a saved search runs. The app tells its places if they are others now (`search_places`), hands over
    /// the last messages of those chats that the core does not have (`search_hand`), with `anew` all and else what is another than
    /// it was, and asks again what is asked with its rows as they are now. With `deep` it hands over more of each chat, as it does
    /// of the one at `scope`, and with `files` the person's own files too. Whether its list of chats is whole.
    pub fn search_fill(anew: bool, deep: bool, scope: Option<&str>, files: bool) -> bool;
    /// All messages of a chat that the core does not have. `near`: only those that are on this device already.
    pub fn search_thread(place: &str, near: bool) -> Vec<SearchMessage>;
    /// So many reminders have come due.
    pub fn search_due(count: u32);

    // A test of friends, of people or of the rail alone stands for the network itself (`net::is_played`), and is asked these.
    /// To a friend, by their name.
    #[cfg(test)]
    pub fn net_send(to: &str, envelope: &[u8], metered: bool) -> NetSent;
    /// To one who is there now.
    #[cfg(test)]
    pub fn net_send_now(to: &str, envelope: &[u8]);
    /// To the account's other devices.
    #[cfg(test)]
    pub fn net_send_own(envelope: &[u8], hub: bool, room: Option<OwnHow>, relay: bool) -> NetSent;
    /// To them for people and the rail, kept for those that are away too or not.
    #[cfg(test)]
    pub fn send_mine(kind: &str, body: &str, keep: bool) -> bool;
    /// To an account, for people.
    #[cfg(test)]
    pub fn say(to: &str, kind: &str, body: &str, way: Way) -> Went;
    /// Who has a username.
    #[cfg(test)]
    pub fn who_is(name: &str, host: &str, dial: bool) -> WhoIs;
    /// Which of these accounts are there now.
    #[cfg(test)]
    pub fn friends_here(ids: Vec<String>) -> Vec<String>;
}

/// What is asked of an engine at the end of a turn that changed it.
pub trait Engine {
    /// Has what changed kept: in the database, or in the blocks it gives.
    fn commit(&mut self) -> Vec<Block> {
        Vec::new()
    }
    /// Its watches have seen what changed.
    fn settle(&mut self) {}
}

macro_rules! engines {
    ($( $(#[doc = $doc:literal])* $name:ident: $engine:ty, )*) => {
        /// One core, with every engine it has as a field.
        #[derive(Default)]
        pub struct Core {
            /// When this turn is, in milliseconds since 1970, by the clock of whoever runs the core.
            pub now: i64,
            /// Whose account is signed in to; empty where that is not known yet.
            pub me: String,
            $( $(#[doc = $doc])* pub $name: Part<$engine>, )*
            /// What was kept in blocks, each engine's until it begins with them.
            pub blocks: Vec<Block>,
            /// The device's database, once the first engine that has something in it opened it.
            #[cfg(not(target_family = "wasm"))]
            pub database: Option<Database>,
            open: bool,
            kept: HashMap<String, String>,
            pub(crate) copies_hidden: bool,
            timers: BTreeMap<&'static str, (i64, Due)>,
            soon: VecDeque<Next>,
            questions: u32,
            waiting: BTreeMap<u32, Waiting>,
            watches: Vec<Watch>,
            /// What this turn has for its parcel so far.
            to_keep: Vec<Kept>,
            to_ask: Vec<Asked>,
        }

        const PARTS: usize = [$(stringify!($name)),*].len();

        impl Core {
            fn marks(&self) -> [&Mark; PARTS] {
                [$( &self.$name.mark ),*]
            }
            fn commit(&mut self) -> Vec<Block> {
                let mut blocks = Vec::new();
                $( if self.$name.mark.changed.get() { blocks.extend(self.$name.commit()); } )*
                blocks
            }
            fn settle(&mut self) {
                $( if self.$name.mark.changed.get() { self.$name.settle(); } )*
                self.marks().iter().for_each(|mark| mark.changed.set(false));
            }
        }
    };
}

engines! {
    standalone: crate::settings::standalone::Store,
    clones: crate::clone::Copies,
    /// The chats with assistants and the tasks taken here.
    assistants: Assistants,
    /// The files of spaces, and what nearby devices exchange.
    files: crate::shared_files::engine::SharedFiles,
    /// Reviewed plugins and those in development.
    packs: crate::packs::turns::Packs,
    recaps: crate::recaps::engine::Recaps,
    /// The device's lock and the open vault.
    locks: Locks,
    /// The agents made here and the revocations heard.
    agents: Agents,
    /// The lists of chats that are being looked at.
    lists: crate::list::Lists,
    /// The connected work accounts and card refreshes on this device.
    work: crate::work::accounts::WorkSeats,
    start: crate::start::Start,
    /// Choices on this device.
    settings: crate::settings::Settings,
    /// The order of the rail.
    rail: rail::Order,
    /// A linked account’s saved references and single-use plugin grants.
    workspace: crate::linked::workspace::Workspaces,
    cleaner: crate::strangers::cleaner::Cleaner,
    shown: crate::text::shown::Shown,
    /// Conversations with friends.
    chats: Chats,
    /// The step being shown while making or opening an account.
    entry_page: crate::account::screens::Entry,
    /// Signing in by comparing a code with another device.
    transfer: crate::account::transfer::Transfer,
    notices: crate::notices::Notices,
    /// The rooms of spaces.
    space_list: crate::spaces::list::List,
    text_spaces: crate::spaces::texts::Texts,
    rooms: Rooms,
    /// Calls on this device.
    talk: Talk,
    rings: crate::talk::Rings,
    /// The circles.
    circles: Circles,
    circle_pages: crate::circles::pages::Pages,
    /// The links to relays, and the switchboard.
    net: Net,
    /// The VPN lease on this device.
    vpn: Vpn,
    /// The profile, usernames and linked accounts.
    own_profile: crate::me::Me,
    /// Friends by username.
    people: People,
    /// Friends, and their messages on their way.
    friends: Friends,
    /// Invites left for this phone number.
    invites: crate::account::invites::turns::Pending,
    /// Groups of friends.
    groups: Groups,
    /// What the account's devices keep the same.
    account: Account,
    /// What it is signed in to and has switched on.
    elsewhere: Elsewhere,
    /// Wallets, Stardust, circles that cost something, and names on the chain.
    money: Money,
    /// A phone and the computers that borrow its texts.
    pair: crate::pair::Pair,
    /// Accounts at other apps.
    linked: Linked,
    office: crate::office::Offices,
    helper_files: crate::helpers::store::Store,
    /// The chats that are open in front of the person.
    open_chats: OpenChats,
    /// Messages that go later, and what is put away until then.
    waits: Later,
    /// What is found of all of it, and the searches that were saved.
    search: Search,
    /// The local API and its sealed remote link.
    api: crate::api::Api,
}

/// One engine of the core. It notes that it was read and that it was changed, so a watch is worked out again only when
/// something it was worked out from has changed.
#[derive(Default)]
pub struct Part<T> {
    it: T,
    mark: Mark,
}

#[derive(Default)]
struct Mark {
    read: Cell<bool>,
    changed: Cell<bool>,
}

impl<T> Deref for Part<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.mark.read.set(true);
        &self.it
    }
}

impl<T> DerefMut for Part<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.mark.changed.set(true);
        &mut self.it
    }
}

/// What a core does when the time comes, and with the answer to a question: none where it could not be done.
type Due = fn(&mut Core);
type Then = Box<dyn FnOnce(&mut Core, Option<&[u8]>) + Send>;

/// What is done once something else is.
pub type Next = Box<dyn FnOnce(&mut Core) + Send>;

/// A question that was asked, and what its answer is for.
struct Waiting {
    until: i64,
    then: Then,
}

/// What a watch has to show, and whether it is asked for the first time.
type Show = fn(&Core, bool, &mut In<'_>, &mut Out) -> Outcome;

struct Watch {
    id: u32,
    /// It says what changed, or nothing. Until it has said all there is, it is asked for that.
    feed: bool,
    show: Show,
    given: Vec<u8>,
    shown: Option<Vec<u8>>,
    /// Which parts that was worked out from.
    read: [bool; PARTS],
}

impl Core {
    /// What is kept under a name; empty where nothing is.
    pub fn kept(&self, name: &str) -> &str {
        self.kept.get(name).map_or("", String::as_str)
    }

    /// What is kept under each name that begins so.
    pub fn kept_under(&self, name: &str) -> impl Iterator<Item = (&str, &str)> {
        self.kept.iter().filter(move |(it, _)| it.starts_with(name)).map(|(name, value)| (name.as_str(), value.as_str()))
    }

    pub fn keep(&mut self, name: &str, value: String) {
        if self.kept(name) != value {
            self.kept.insert(name.into(), value.clone());
            self.to_keep.push(Kept { name: name.into(), value });
        }
    }

    /// Does `then` in `ms`, in place of what was to be done under that name.
    pub fn later(&mut self, name: &'static str, ms: i64, then: fn(&mut Core)) {
        self.timers.insert(name, (self.now + ms, then));
    }

    pub fn not_later(&mut self, name: &str) {
        self.timers.remove(name);
    }

    /// Nothing under a name that begins so is done any more.
    pub fn none_later(&mut self, under: &str) {
        self.timers.retain(|name, _| !name.starts_with(under));
    }

    pub fn is_later(&self, name: &str) -> bool {
        self.timers.contains_key(name)
    }

    /// Does `then` once what is being done now is done, still in this turn.
    pub fn soon(&mut self, then: impl FnOnce(&mut Core) + Send + 'static) {
        self.soon.push_back(Box::new(then));
    }

    /// The host can still report a late reply, but the work must go on once the shorter deadline passes.
    pub(crate) fn ask_within(&mut self, ms: u32, ask: impl FnOnce(&mut Core)) {
        let first = self.questions.saturating_add(1);
        ask(self);
        let until = self.now.saturating_add(i64::from(ms));
        for (_, reply) in self.waiting.range_mut(first..) {
            reply.until = reply.until.min(until);
        }
    }

    fn ask(&mut self, question: &str, given: Vec<u8>, then: Option<Then>) {
        let question = QUESTIONS.iter().position(|it| it.name == question).expect("a question of the list") as u32;
        let mut ticket = 0;
        if let Some(then) = then {
            self.questions += 1;
            ticket = self.questions;
            self.waiting.insert(ticket, Waiting { until: self.now + PATIENCE, then });
        }
        self.to_ask.push(Asked { ticket, question, given });
    }

    /// Does what is due, and gives up on answers that were too long in coming.
    fn catch_up(&mut self) {
        let now = self.now;
        while let Some((&name, &(_, then))) = self.timers.iter().filter(|(_, (at, _))| *at <= now).min_by_key(|(_, (at, _))| *at) {
            self.timers.remove(name);
            then(self);
        }
        for (_, waiting) in self.waiting.extract_if(.., |_, waiting| waiting.until <= now).collect::<Vec<_>>() {
            (waiting.then)(self, None);
        }
    }

    /// Does what was put off to the end of the turn, and what the network has to do by then.
    fn finish(&mut self) {
        loop {
            while let Some(next) = self.soon.pop_front() {
                next(self);
            }
            net::kinds::go_on(self);
            if self.net.mark.changed.get() {
                net::run(self);
            }
            if self.soon.is_empty() {
                return;
            }
        }
    }

    /// What this turn changed. A watch that was worked out from any of it is worked out again, and sent where it is another
    /// than it was.
    fn hand_over(&mut self) -> Parcel {
        if self.files.mark.changed.get() || self.rooms.mark.changed.get() || self.circles.mark.changed.get() || self.circle_pages.mark.changed.get() {
            crate::circles::pages::follow(self);
        }
        // What the core itself has of the records that the account's devices share.
        if [&self.rail.mark, &self.people.mark, &self.circles.mark].iter().any(|mark| mark.changed.get()) {
            account::touched(self);
        }
        self.finish();
        open_chat::follow(self);
        search::follow(self);
        if self.chats.mark.changed.get() || self.linked.mark.changed.get() || self.copies_hidden {
            crate::chats::copies::schedule(self);
        }
        let blocks = self.commit();
        let mut seen = Vec::new();
        let mut watches = std::mem::take(&mut self.watches);
        for watch in &mut watches {
            let same = watch.shown.is_some() && !self.marks().iter().zip(watch.read).any(|(mark, read)| read && mark.changed.get());
            if same && !cfg!(debug_assertions) {
                continue;
            }
            self.marks().iter().for_each(|mark| mark.read.set(false));
            let mut now = Out::default();
            assert_eq!((watch.show)(self, watch.shown.is_none(), &mut In::new(&watch.given), &mut now), Outcome::Done, "a watch that can be read");
            watch.read = self.marks().map(|mark| mark.read.get());
            let silent = watch.feed && now.0.is_empty();
            if !silent && watch.shown.as_ref() != Some(&now.0) {
                assert!(!same, "a watch is worked out from the parts of a core and nothing else");
                watch.shown = Some(if watch.feed { Vec::new() } else { now.0.clone() });
                seen.push(Seen { watch: watch.id, what: now.0 });
            }
        }
        self.settle();
        self.watches = watches;
        let wake = self.timers.values().map(|(at, _)| *at).chain(self.waiting.values().map(|it| it.until)).min();
        Parcel { kept: std::mem::take(&mut self.to_keep), blocks, seen, asked: std::mem::take(&mut self.to_ask), wake }
    }
}

fn cores() -> MutexGuard<'static, HashMap<u32, Core>> {
    static CORES: LazyLock<Mutex<HashMap<u32, Core>>> = LazyLock::new(Default::default);
    CORES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs one turn. It begins with which core it is for and what time it is, and its parcel follows its answer.
pub fn turn(from: &mut In<'_>, out: &mut Out, what: impl FnOnce(&mut Core, &mut In<'_>, &mut Out) -> Outcome) -> Outcome {
    let (Some(id), Some(now)) = (u32::take(from), i64::take(from)) else { return Outcome::Unread };
    // Out of the table while it works, and back in it only if it comes to its end.
    let mut core = cores().remove(&id).unwrap_or_default();
    core.now = now;
    core.catch_up();
    let went = what(&mut core, from, out);
    assert!(core.open, "a turn of a core that was opened");
    if went != Outcome::Unread {
        core.hand_over().put(out);
        cores().insert(id, core);
    }
    went
}

/// Begins a watch, a turn that goes on with the watch's number and then what `show` is given.
pub fn watch(from: &mut In<'_>, out: &mut Out, feed: bool, show: Show) -> Outcome {
    turn(from, out, |core, from, _| {
        let Some(id) = u32::take(from) else { return Outcome::Unread };
        core.watches.push(Watch { id, feed, show, given: from.rest().to_vec(), shown: None, read: [false; PARTS] });
        Outcome::Done
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::calls::{HEAD, all, answer};

    /// Someone who runs a core: keeps what it says, and notes what it asks.
    pub struct Device {
        pub core: Core,
        pub now: i64,
        pub wake: Option<i64>,
        /// Questions not answered yet: the ticket, which it is, and what was given.
        pub asked: Vec<Asked>,
        /// The names of all that was kept, in the order in which it was.
        pub written: Vec<String>,
        /// What the feeds had to show ([`Device::feed`]).
        pub seen: Vec<Seen>,
        pub kept: HashMap<String, String>,
        blocks: BTreeMap<String, Vec<u8>>,
        /// The database it keeps things in; none where it does as a browser.
        pub file: Option<String>,
    }

    impl Device {
        pub fn new<'a>(kept: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
            let kept = kept.into_iter().map(|(name, value)| (name.to_owned(), value.to_owned())).collect();
            let (core, blocks) = (Core::default(), BTreeMap::new());
            let mut device = Self { core, now: 0, wake: None, asked: vec![], written: vec![], seen: vec![], kept, blocks, file: None };
            device.open_again();
            device
        }

        pub fn open_again(&mut self) {
            self.asked.clear();
            let kept = self.kept.iter().map(|(name, value)| Kept { name: name.clone(), value: value.clone() }).collect();
            let blocks = self.blocks();
            self.turn(_begin);
            self.turn(|core| _know(core, kept, blocks));
            self.turn(crate::rail::rail_begin);
            let file = self.file.clone();
            self.turn(|core| crate::chats::chats_begin(core, file.as_deref(), None, 0, None, None, false)).unwrap();
            self.turn(|core| crate::settings::settings_begin(core, None));
            self.turn(|core| crate::spaces::room::rooms_begin(core, None)).unwrap();
            self.turn(|core| crate::spaces::room::rooms_names(core, vec![], vec![], "Member {id}"));
        }

        pub fn turn<T>(&mut self, what: impl FnOnce(&mut Core) -> T) -> T {
            self.core.now = self.now;
            self.core.catch_up();
            let said = what(&mut self.core);
            let parcel = self.core.hand_over();
            self.written.extend(parcel.kept.iter().map(|one| one.name.clone()));
            self.kept.extend(parcel.kept.into_iter().map(|one| (one.name, one.value)));
            for block in parcel.blocks {
                match block.bytes {
                    Some(bytes) => self.blocks.insert(block.name, bytes),
                    None => self.blocks.remove(&block.name),
                };
            }
            self.asked.extend(parcel.asked);
            self.seen.extend(parcel.seen);
            self.wake = parcel.wake;
            said
        }

        /// Begins a feed, as [`watch`] does for one that asks through the table.
        pub fn feed(&mut self, id: u32, show: Show) {
            self.turn(|core| core.watches.push(Watch { id, feed: true, show, given: vec![], shown: None, read: [false; PARTS] }));
        }

        pub fn answer(&mut self, ticket: u32, said: Option<&[u8]>) {
            self.turn(|core| _said(core, ticket, said));
        }

        pub fn kept(&self, name: &str) -> &str {
            self.kept.get(name).map_or("", String::as_str)
        }

        /// Has it keep something else than it did, as another version of the app would.
        pub fn know(&mut self, name: &str, value: &str) {
            self.kept.insert(name.into(), value.into());
        }

        pub fn blocks(&self) -> Vec<Block> {
            self.blocks.iter().map(|(name, bytes)| Block { name: name.clone(), bytes: Some(bytes.clone()) }).collect()
        }

        /// Lets time go by, waking the core whenever it wants to be.
        pub fn wait(&mut self, ms: i64, mut each: impl FnMut(&mut Self)) {
            let until = self.now + ms;
            while let Some(at) = self.wake.filter(|at| *at <= until) {
                self.now = self.now.max(at);
                self.turn(_wake);
                each(self);
            }
            self.now = until;
        }
    }

    /// Asks as a face does, through the table: how it went, and what follows.
    fn ask(core: u32, now: i64, name: &str, given: impl FnOnce(&mut Out)) -> (u8, Vec<u8>) {
        let mut request = Out::default();
        core.put(&mut request);
        now.put(&mut request);
        given(&mut request);
        let said = answer(all().position(|call| call.name == name).unwrap() as u32, &request.0);
        (said[0], said[HEAD..].to_vec())
    }

    fn parcel(said: &[u8]) -> Parcel {
        let mut from = In::new(said);
        let parcel = Parcel::take(&mut from).unwrap();
        assert!(from.finished());
        parcel
    }

    fn seen(parcel: &Parcel) -> Vec<(u32, String)> {
        parcel.seen.iter().map(|seen| (seen.watch, String::take(&mut In::new(&seen.what)).unwrap())).collect()
    }

    const DONE: u8 = Outcome::Done as u8;
    const FAILED: u8 = Outcome::Failed as u8;
    const ORDER: &str = r#"["c:a","c:b"]"#;

    fn begin(core: u32) {
        let kept = vec![Kept { name: "rail_order".into(), value: ORDER.into() }];
        assert_eq!(ask(core, 5, "_begin", |_| {}).0, DONE);
        assert_eq!(ask(core, 5, "_know", |out| (kept.put(out), Vec::<Block>::new().put(out)).1).0, DONE);
        assert_eq!(ask(core, 5, "rail_begin", |_| {}).0, DONE);
    }

    #[test]
    fn a_turn_hands_over_what_it_changed_and_no_more() {
        begin(1);
        let (_, said) = ask(1, 6, "rail", |out| 9u32.put(out));
        assert_eq!(seen(&parcel(&said)), [(9, ORDER.into())]);
        assert_eq!(parcel(&ask(1, 7, "_wake", |_| {}).1), Parcel { kept: vec![], blocks: vec![], seen: vec![], asked: vec![], wake: None });

        let (went, said) = ask(1, 8, "rail_move", |out| (vec!["c:a", "c:b"].put(out), "c:b".put(out), (-1i32).put(out)).2);
        let (moved, parcel) = (r#"["c:b","c:a"]"#, parcel(&said));
        assert_eq!((went, seen(&parcel)), (DONE, vec![(9, moved.into())]));
        assert_eq!(parcel.kept[0], Kept { name: "rail_order".into(), value: moved.into() });

        ask(1, 9, "_unwatch", |out| 9u32.put(out));
        let (_, said) = ask(1, 9, "rail_move", |out| (vec!["c:a", "c:b"].put(out), "c:b".put(out), 1i32.put(out)).2);
        assert_eq!(seen(&super::tests::parcel(&said)), []);
    }

    #[test]
    fn a_feed_says_everything_once_and_then_what_changed() {
        begin(4);
        let mut request = Out::default();
        4u32.put(&mut request);
        6i64.put(&mut request);
        9u32.put(&mut request);
        let mut said = Out::default();
        watch(&mut In::new(&request.0), &mut said, true, |core, first, _, out| {
            let order = rail::rail(core);
            match (first, core.now) {
                (true, 6) => {}
                (true, _) => order.put(out),
                (false, 9) => "changed".put(out),
                _ => {}
            }
            Outcome::Done
        });
        let heard = |said: &[u8]| parcel(said).seen.iter().map(|it| String::take(&mut In::new(&it.what)).unwrap()).collect::<Vec<_>>();
        let moved = |now, by: i32| ask(4, now, "rail_move", |out| (vec!["c:a", "c:b"].put(out), "c:b".put(out), by.put(out)).2).1;
        assert_eq!(heard(&said.0), [""; 0]);
        assert_eq!(heard(&ask(4, 7, "_wake", |_| {}).1), [ORDER]);
        assert_eq!(heard(&moved(8, -1)), [""; 0]);
        assert_eq!(heard(&moved(9, 1)), ["changed"]);
        assert_eq!(heard(&ask(4, 10, "_wake", |_| {}).1), [""; 0]);
    }

    #[test]
    fn a_core_that_failed_is_gone_until_it_is_begun_again_and_the_others_go_on() {
        begin(2);
        begin(3);
        let mut request = Out::default();
        2u32.put(&mut request);
        6i64.put(&mut request);
        let failed = || turn(&mut In::new(&request.0), &mut Out::default(), |_, _, _| panic!("asked to"));
        assert!(std::panic::catch_unwind(failed).is_err());
        assert_eq!(ask(2, 7, "_wake", |_| {}).0, FAILED);
        assert_eq!(ask(3, 7, "_wake", |_| {}).0, DONE);
        begin(2);
        assert_eq!(ask(2, 8, "_wake", |_| {}).0, DONE);
    }

    #[test]
    fn an_answer_too_long_in_coming_is_none() {
        let mut device = Device::new([]);
        let said = |device: &mut Device, ms: i64| {
            device.turn(|core| send_mine(core, "kind", "{}", false, |core, went| core.keep("went", format!("{went:?} {}", core.now))));
            device.wait(ms, |_| {});
            device.kept("went").to_owned()
        };
        assert_eq!(said(&mut device, PATIENCE - 1), "");
        assert_eq!(device.wake, Some(PATIENCE));
        device.answer(1, Some(&[1]));
        assert_eq!((device.kept("went"), device.wake), ("Some(true) 59999", None));
        assert_eq!(said(&mut device, PATIENCE), "None 119999");
        // It comes after all, and nobody waits for it.
        device.answer(2, Some(&[1]));
        assert_eq!(device.kept("went"), "None 119999");
    }

    #[test]
    fn what_is_due_is_done_in_the_order_it_was_for() {
        let mut device = Device::new([]);
        fn note(core: &mut Core, what: &str) {
            let so_far = format!("{}{what}@{} ", core.kept("done"), core.now);
            core.keep("done", so_far);
        }
        device.turn(|core| {
            core.later("a", 300, |core| note(core, "a"));
            core.later("b", 200, |core| {
                note(core, "b");
                core.later("c", 50, |core| note(core, "c"));
            });
            core.later("a", 220, |core| note(core, "a"));
        });
        device.wait(1000, |_| {});
        assert_eq!(device.kept("done"), "b@200 a@220 c@250 ");
        // A computer that slept: all that is overdue is done as soon as anything happens.
        device.turn(|core| (core.later("a", 30, |core| note(core, "a")), core.later("b", 20, |core| note(core, "b"))).0);
        device.now += 500;
        device.turn(|_| {});
        assert_eq!(device.kept("done"), "b@200 a@220 c@250 b@1500 a@1500 ");
    }
}
