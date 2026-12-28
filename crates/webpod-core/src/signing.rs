//! Ed25519 verification, compatible with Sparkle's `sign_update` output, so the
//! app update key (`SUPublicEDKey`) also signs service configuration updates.

use crate::{err, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};

pub fn verify(public_key_b64: &str, signature_b64: &str, data: &[u8]) -> Result<()> {
    let key: [u8; 32] = match STANDARD.decode(public_key_b64.trim()).map(TryInto::try_into) {
        Ok(Ok(key)) => key,
        _ => return err("update key is missing or malformed"),
    };
    let sig: [u8; 64] = match STANDARD.decode(signature_b64.trim()).map(TryInto::try_into) {
        Ok(Ok(sig)) => sig,
        _ => return err("signature is malformed"),
    };
    let key = VerifyingKey::from_bytes(&key).or_else(|_| err("update key is not a valid Ed25519 key"))?;
    key.verify_strict(data, &Signature::from_bytes(&sig)).or_else(|_| err("signature does not match"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    pub fn keypair() -> (SigningKey, String) {
        let key = SigningKey::from_bytes(&[7u8; 32]);
        let public = STANDARD.encode(key.verifying_key().as_bytes());
        (key, public)
    }

    pub fn sign(key: &SigningKey, data: &[u8]) -> String {
        STANDARD.encode(key.sign(data).to_bytes())
    }

    /// A signature made by Sparkle's own `sign_update -p` (2.11.1) with a throwaway key:
    /// the release tooling and this verifier must agree on the format.
    #[test]
    fn verifies_signatures_made_by_sparkle_sign_update() {
        let public = "dxnyxL8fxluWRKQmuw4zAy7149GXXfMKqgpTyxFMfMw=";
        let signature = "6jMQvBH6dHR3P2o+1/a9BJLs9PCD7wdcTIG2y4wwlElUXr4Nr/UJxKPKE8il3GQQIWT8HJ292PLVxCAqjWg9Aw==";
        assert!(verify(public, signature, b"webpod services fixture v1\n").is_ok());
        assert!(verify(public, signature, b"webpod services fixture v2\n").is_err());
    }

    #[test]
    fn accepts_good_rejects_bad() {
        let (key, public) = keypair();
        let sig = sign(&key, b"hello");
        assert!(verify(&public, &sig, b"hello").is_ok());
        assert!(verify(&public, &sig, b"hellO").is_err());
        assert!(verify("", &sig, b"hello").is_err());
        assert!(verify(&public, "not base64!", b"hello").is_err());
        let (_, other) = (0, STANDARD.encode(SigningKey::from_bytes(&[8u8; 32]).verifying_key().as_bytes()));
        assert!(verify(&other, &sig, b"hello").is_err());
    }
}
