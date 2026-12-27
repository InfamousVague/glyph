//! Curve25519: a secret that two keys share (X25519, RFC 7748), and signatures (Ed25519, RFC 8032). WalletConnect's
//! sessions and the VPN's keys are on it. A private key is any 32 bytes.
use crate::calls;
use curve25519_dalek::MontgomeryPoint;
use ed25519_dalek::{Signer, SigningKey};

calls! {
    now {
        /// The public key of a WireGuard key, as a VPN's server knows this device by. None for what is no key.
        pub fn tunnel_public(own: &[u8]) -> Option<Vec<u8>> {
            Some(shared_public(own.try_into().ok()?).to_vec())
        }
    }
}

/// The public key of a private one, for sharing a secret.
pub fn shared_public(own: &[u8; 32]) -> [u8; 32] {
    MontgomeryPoint::mul_base_clamped(*own).0
}

/// What `own` and the holder of `theirs` alone know. A key that would share the same with everyone shares nothing.
pub fn shared_secret(own: &[u8; 32], theirs: &[u8; 32]) -> Option<[u8; 32]> {
    let secret = MontgomeryPoint(*theirs).mul_clamped(*own).0;
    (secret != [0; 32]).then_some(secret)
}

/// The public key that signatures of `own` are checked against.
pub fn signer_public(own: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(own).verifying_key().to_bytes()
}

pub fn sign(own: &[u8; 32], words: &[u8]) -> [u8; 64] {
    SigningKey::from_bytes(own).sign(words).to_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{hex, unhex};

    fn key(digits: &str) -> [u8; 32] {
        unhex(digits).unwrap().try_into().unwrap()
    }

    /// RFC 7748, 5.2 and 6.1.
    #[test]
    fn two_keys_share_a_secret_as_the_standard_shows() {
        let scalar = key("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4");
        let point = key("e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c");
        assert_eq!(hex(&shared_secret(&scalar, &point).unwrap()), "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552");

        let alice = key("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
        let bob = key("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb");
        assert_eq!(hex(&shared_public(&alice)), "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a");
        assert_eq!(hex(&shared_public(&bob)), "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f");
        let secret = "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742";
        assert_eq!(hex(&shared_secret(&alice, &shared_public(&bob)).unwrap()), secret);
        assert_eq!(hex(&shared_secret(&bob, &shared_public(&alice)).unwrap()), secret);
        // A key of no strength, which would share the same with everyone.
        assert_eq!(shared_secret(&alice, &[0; 32]), None);
    }

    /// RFC 8032, 7.1, tests 1 and 2.
    #[test]
    fn a_signature_is_the_one_the_standard_shows() {
        let own = key("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
        assert_eq!(hex(&signer_public(&own)), "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
        assert_eq!(
            hex(&sign(&own, b"")),
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        );
        let own = key("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb");
        assert_eq!(hex(&signer_public(&own)), "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c");
        assert_eq!(
            hex(&sign(&own, b"\x72")),
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"
        );
    }
}
