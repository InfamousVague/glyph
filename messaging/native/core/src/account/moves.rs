//! How an account that started over says that it goes on under new keys. Who did is kept by [`crate::net::moves`].
use crate::files::hex;
use crate::json;
use crate::json::Json;
use crate::signed::Move;

/// What a friend is told of it. It may come through anybody, as the signatures are what counts.
pub(super) fn say_to_friend(it: &Move) -> Json {
    json!({"m": it.to_json()})
}

/// Says it in a circle: with the old key's own signature beside the statement, for versions that only know that.
pub(super) fn say_in_circle(it: &Move, signature: &[u8]) -> Json {
    json!({"t": "was", "mv": it.to_json(), "k": hex(&it.old_key), "sig": hex(signature)})
}
