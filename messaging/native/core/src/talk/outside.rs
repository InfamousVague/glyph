//! What one call hands to its host, in order. The host never sees an unsealed signalling packet.
use super::session::{Do, Session};
use super::whispers::Act;
use super::{MediaStep, PeerStep, at};
use crate::json::Json;
use crate::running::{self, Core};

pub(super) fn do_all(core: &mut Core, call: u32, out: Vec<Do>) {
    let mut changed = false;
    for what in out {
        let media = |core: &mut Core, step| running::call_media(core, call, step);
        let peer = |core: &mut Core, line, step, words: &str| running::call_peer(core, call, line, step, words);
        match what {
            Do::Media(on) => media(core, if on { MediaStep::Start } else { MediaStep::Stop }),
            Do::Enter => media(core, MediaStep::Enter),
            Do::Exit => media(core, MediaStep::Exit),
            Do::Say(packet) => send(core, call, None, packet),
            Do::SayTo(to, packet) => send(core, call, Some(&to), packet),
            Do::Connect { number, to, relay_only } => peer(core, number, if relay_only { PeerStep::Relay } else { PeerStep::Direct }, &to),
            Do::Offer(line) => peer(core, line, PeerStep::Offer, ""),
            Do::Answer(line, words) => peer(core, line, PeerStep::Answer, &words),
            Do::Take(line, words) => peer(core, line, PeerStep::Take, &words),
            Do::Try(line, way) => peer(core, line, PeerStep::Candidate, &way.to_string()),
            Do::Close(line) => peer(core, line, PeerStep::Close, ""),
            Do::Muted(on) => media(core, if on { MediaStep::Mute } else { MediaStep::Unmute }),
            Do::Deafened(on) => media(core, if on { MediaStep::Deafen } else { MediaStep::Undeafen }),
            Do::Camera(on) => media(core, if on { MediaStep::Camera } else { MediaStep::NoCamera }),
            Do::StopSharing => media(core, MediaStep::StopSharing),
            Do::Play(sound) => running::call_sound(core, call, sound),
            Do::Whisper(act) => whisper(core, call, act),
            Do::Heard(from, packet) => running::call_heard(core, call, &from, &packet.to_string()),
            Do::Over(why) => running::call_over(core, call, why),
            Do::Changed => changed = true,
        }
    }
    if changed && let Some(it) = core.talk.calls.get_mut(&call) {
        it.changed();
    }
}

fn send(core: &mut Core, call: u32, to: Option<&str>, packet: Json) {
    let it = &core.talk.calls[&call];
    match it.channel.seal(core.circles.keys.as_ref(), core.circle_pages.blend_keys().unwrap_or(&it.blends), packet.to_string().as_bytes()) {
        Some(bytes) => running::call_send(core, call, to, &bytes),
        None => missing(core, call),
    }
}

pub(super) fn missing(core: &mut Core, call: u32) {
    let Some(it) = core.talk.calls.get_mut(&call) else { return };
    it.session.key_missing();
    it.changed();
    running::call_media(core, call, MediaStep::Missing);
}

fn whisper(core: &mut Core, call: u32, act: Act) {
    let did = |number| {
        move |core: &mut Core, ok: Option<bool>| {
            at(core, call, |s, now| s.did(number, ok.unwrap_or(false), now));
        }
    };
    match act {
        Act::Sign(words) => running::whisper_sign(core, call, &words, move |core, signature| {
            if let Some(signature) = signature {
                at(core, call, |s, _| s.signed(&signature));
            }
        }),
        Act::Gate(number, gate) => running::whisper_gate(core, call, gate, did(number)),
        Act::Listen(number) => running::whisper_player(core, call, true, did(number)),
        Act::Hush(number) => running::whisper_player(core, call, false, did(number)),
        Act::Read(number) => running::whisper_read(core, call, move |core, pcm| {
            at(core, call, |s, now| s.mic_read(number, pcm, now));
        }),
        Act::Play { whisper, seq, pcm } => {
            let session: &Session = &core.talk.calls[&call].session;
            if let Some(from) = session.whispers.stand().from.map(str::to_owned) {
                running::whisper_play(core, call, &from, &pcm, move |core, ok| {
                    at(core, call, |s, now| s.played(whisper, seq, ok.unwrap_or(false), now));
                });
            }
        }
    }
}

pub(super) fn remote(core: &mut Core, out: Vec<super::elsewhere::Do>) {
    use super::elsewhere::Do;
    for what in out {
        match what {
            Do::Say { body, live } => running::remote_send(core, &body.to_string(), live),
            Do::Turn(command, value) => running::remote_change(core, command, value),
            Do::Changed => {}
        }
    }
}

#[derive(Default)]
pub(super) struct Outgoing {
    pub join: Option<super::names::Channel>,
    pub sends: Vec<super::phones::RingSend>,
}

pub(super) fn rings(core: &mut Core, out: Vec<super::ringing::Do>) -> Outgoing {
    use super::ringing::Do;
    let mut result = Outgoing::default();
    for what in out {
        match what {
            Do::Join(channel, _) => result.join = Some(channel),
            Do::Leave(room) => running::ring_leave(core, &room),
            Do::Send { to, body, rings } => {
                if rings || body.get("t").and_then(Json::str) == Some("ring") {
                    result.sends.push(super::phones::RingSend { to, body: body.to_string() });
                } else {
                    running::ring_send(core, Some(&to), &body.to_string());
                }
            }
            Do::Mine(body) => running::ring_send(core, None, &body.to_string()),
            Do::Loop(tone) => running::ring_play(core, tone == super::Tone::In, true),
            Do::Stop(tone) => running::ring_play(core, tone == super::Tone::In, false),
            Do::Note { friend, line, video } => running::ring_note(core, &friend, line, video),
            Do::Take(channel) => running::ring_take(core, channel),
            Do::Keep(kept) => core.keep("voice_offers", kept.to_string()),
            Do::Unreached(_) | Do::Changed => {}
        }
    }
    result
}
