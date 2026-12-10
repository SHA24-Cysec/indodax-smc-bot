use std::fmt;

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Sha256, Sha512};
use zeroize::{Zeroize, ZeroizeOnDrop};

pub fn hmac_sha256_hex(secret: &[u8], payload: &[u8]) -> String {
    let mut mac = match Hmac::<Sha256>::new_from_slice(secret) {
        Ok(value) => value,
        Err(_) => return String::new(),
    };
    mac.update(payload);
    hex::encode(mac.finalize().into_bytes())
}

pub fn hmac_sha512_hex(secret: &[u8], payload: &[u8]) -> String {
    let mut mac = match Hmac::<Sha512>::new_from_slice(secret) {
        Ok(value) => value,
        Err(_) => return String::new(),
    };
    mac.update(payload);
    hex::encode(mac.finalize().into_bytes())
}

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Secret(value.into())
    }

    pub fn from_env(name: &str) -> Option<Self> {
        std::env::var(name).ok().filter(|value| !value.is_empty()).map(Secret::new)
    }

    pub fn expose(&self) -> &[u8] {
        self.0.as_bytes()
    }

    pub fn hmac_sha256_hex(&self, payload: &[u8]) -> String {
        hmac_sha256_hex(self.expose(), payload)
    }

    pub fn hmac_sha512_hex(&self, payload: &[u8]) -> String {
        hmac_sha512_hex(self.expose(), payload)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Secret(***)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC_API_KEY: &str = "AEDHIGAT-QATEGWOX-OPCSCPQX-2E00B1L7-VJBXXKMA";
    const DOC_SECRET: &str = "f60617a68fcce028f0a90bc9eb765d17379eb548cc935c01a7ee3186eecf870e9b68f27a31bcfe8d";

    #[test]
    fn signature_matches_official_documentation_vector() {
        let payload = "symbol=btcidr&limit=100&timestamp=1578304294000&recvWindow=5000";
        let signature = hmac_sha256_hex(DOC_SECRET.as_bytes(), payload.as_bytes());
        assert_eq!(signature, "58b503019a8f2754af7097b4d981913a8dca9e5cb2b408061cbd48736a940558");
        assert_eq!(signature.len(), 64);
        assert!(signature.chars().all(|value| value.is_ascii_hexdigit()));
    }

    #[test]
    fn api_key_shape_from_documentation_is_accepted() {
        assert_eq!(DOC_API_KEY.len(), 44);
        assert!(DOC_API_KEY.contains('-'));
    }

    #[test]
    fn secret_debug_never_leaks_value() {
        let secret = Secret::new("abc123");
        assert_eq!(format!("{secret:?}"), "Secret(***)");
    }

    #[test]
    fn signing_over_body_with_query_prefix() {
        let secret = Secret::new("rahasia");
        let query = "symbol=btcidr";
        let body = "side=BUY&type=LIMIT&price=1000&quantity=1&timestamp=1700000000000";
        let payload = format!("{query}{body}");
        let signature = secret.hmac_sha256_hex(payload.as_bytes());
        assert_eq!(signature, hmac_sha256_hex(b"rahasia", payload.as_bytes()));
    }

    #[test]
    fn sha512_signature_for_private_token_endpoint() {
        let secret = Secret::new("rahasia");
        let body = "client=tapi&tapi_key=ABC";
        let signature = secret.hmac_sha512_hex(body.as_bytes());
        assert_eq!(signature.len(), 128);
    }

    #[test]
    fn empty_secret_does_not_panic() {
        assert_eq!(hmac_sha256_hex(b"", b"payload").len(), 64);
    }
}
