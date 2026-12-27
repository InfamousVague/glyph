//! What the other devices of this account are told.
use super::Assistant;
use super::dm::{Send, TaskWay};
use super::engine::room;
use crate::running::{Core, assistant_send};

pub(super) fn send(core: &mut Core, who: Assistant, generation: u32, sends: Vec<Send>) {
    let mut sends = sends.into_iter().peekable();
    while let Some(Send { ticket, kind, body, way }) = sends.next() {
        // Sends run concurrently. Only the message paired with this status needs to wait.
        let after = body
            .get("s")
            .and_then(|it| it.get_str("k"))
            .filter(|_| way == TaskWay::Now)
            .and_then(|task| sends.next_if(|it| it.way == TaskWay::Now && it.body.get("m").and_then(|m| m.get_str("i")) == Some(task)));
        assistant_send(core, who, &kind, &body.to_string(), way, move |core, went| {
            let Some(it) = room(core, who).filter(|it| it.generation == generation) else { return };
            if let Some(message) = after
                && went == Some(true)
                && message.body.get("m").and_then(|m| m.get_str("i")).is_some_and(|id| it.chat.message(id).is_some())
            {
                send(core, who, generation, vec![message]);
            } else if ticket != 0 {
                it.chat.sent(ticket, went.unwrap_or(false));
                let more = std::mem::take(&mut it.chat.sends);
                send(core, who, generation, more);
            }
        });
    }
}
