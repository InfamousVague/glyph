//! A computer shares a batch with its own phones through the kept room.
use super::engine::{current, finish};
use crate::json::Json;
use crate::running::Core;

pub(super) fn send(core: &mut Core, session: u32, body: Json) {
    crate::running::recap_send(core, session, &body.to_string(), move |core, sent| {
        let now = core.now;
        if let Some(it) = current(core, session) {
            it.sent(sent.unwrap_or(false), now);
            finish(core);
        }
    });
}
