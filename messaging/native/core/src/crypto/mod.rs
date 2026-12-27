//! Every key, signature, hash and seal the app uses. Plain functions: bytes in, bytes out, and nothing kept. Random
//! bytes are the system's.
mod boxes;
mod chain;
pub mod curve25519;
#[allow(unsafe_code)]
pub mod kem;
pub mod p256;
pub mod seals;
mod stretch;

pub use boxes::CALLS as BOXES;
pub use boxes::{BOUND, Inbox as BoxTo, box_for, unbox};
pub use chain::CALLS as CHAIN;
pub use chain::{chain_key, chain_public, chain_sign, chain_signer, checksummed};
pub use curve25519::CALLS as TUNNEL;
pub use kem::CALLS as KEM;
pub use kem::{kem_fits, kem_public};
pub use p256::CALLS as P256;
pub use p256::{key_fits, new_key, public_key, sign, verify};
pub use seals::CALLS as SEALS;
pub use seals::{hkdf, hmac, keccak256, seal, seal_at, sha256, unseal};
pub use stretch::CALLS as STRETCH;
pub use stretch::{argon2id, pbkdf2, scrypt, words_seed};
use zeroize::Zeroizing;

/// The name an account or a device goes by: the start of its key's hash, 32 hex digits. None for what can be no key of one.
pub fn name_of(key: &[u8]) -> Option<String> {
    (key.len() == 33).then(|| crate::files::hex(&sha256(key)[..16]))
}

/// Whether a text is a public key as one is written in hex.
pub fn is_key(text: &str) -> bool {
    crate::files::is_hex(text, 66) && (text.starts_with("02") || text.starts_with("03"))
}

/// Whether `signature` is over `words` by the holder of `key`, and `name` is the one that key goes by.
pub fn signed_by(name: &str, key: &[u8], words: &[u8], signature: &[u8]) -> bool {
    name_of(key).as_deref() == Some(name) && verify(key, words, signature)
}

/// Whether two secrets are the same, told in the same time wherever they differ.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && std::hint::black_box(a.iter().zip(b).fold(0, |all, (a, b)| all | (a ^ b))) == 0
}

/// A key for one purpose, named, out of a key that has others. Wiped once it is let go of.
pub fn derive(key: &[u8], purpose: &str) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(hmac(key, format!("ghost-net {purpose}\u{1}").as_bytes()))
}

/// Random bytes that were never anyone else's. A test may say what they are ([`tests::fix`]).
pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    #[cfg(test)]
    if tests::fixed(&mut bytes) {
        return bytes;
    }
    crate::door::random(&mut bytes);
    bytes
}

#[cfg(test)]
pub mod tests {
    use std::cell::RefCell;

    thread_local! {
        static FIXED: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    /// The next random bytes this thread is given, one after another. Past them they are the system's again.
    pub fn fix(bytes: &[u8]) {
        FIXED.with_borrow_mut(|fixed| fixed.extend(bytes));
    }

    pub fn fixed(bytes: &mut [u8]) -> bool {
        FIXED.with_borrow_mut(|fixed| {
            let enough = fixed.len() >= bytes.len();
            if enough {
                fixed.drain(..bytes.len()).zip(bytes).for_each(|(from, to)| *to = from);
            }
            enough
        })
    }
}
