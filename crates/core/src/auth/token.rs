use base64ct::{Base64UrlUnpadded, Encoding};
use sha2::{Digest, Sha256};
use std::fmt;
use zeroize::Zeroizing;

/// Random bytes in a token: 256 bits, far above OWASP's 64-bit minimum for session IDs.
const TOKEN_BYTES: usize = 32;

/// A bearer secret the server hands out: the value of a session cookie, or the token in an
/// emailed link.
///
/// The server stores only its [`TokenHash`], so a leaked table cannot be used to sign in or to
/// follow a link. The bytes are wiped when the token is dropped, and `Debug` never shows them.
pub struct SecretToken(Zeroizing<[u8; TOKEN_BYTES]>);

impl SecretToken {
    /// Draws a new token from the operating system's random number generator.
    ///
    /// # Errors
    ///
    /// Returns an error if the operating system's random number generator fails.
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut bytes = Zeroizing::new([0_u8; TOKEN_BYTES]);
        getrandom::fill(bytes.as_mut_slice())?;
        Ok(Self(bytes))
    }

    /// Reads a token in its text form. Anything but 32 bytes of unpadded base64url is `None`.
    #[must_use]
    pub fn parse(encoded: &str) -> Option<Self> {
        let mut bytes = Zeroizing::new([0_u8; TOKEN_BYTES]);
        let decoded_len = Base64UrlUnpadded::decode(encoded, bytes.as_mut_slice())
            .ok()?
            .len();
        (decoded_len == TOKEN_BYTES).then_some(Self(bytes))
    }

    /// The text form, for a cookie or a URL: 43 characters of unpadded base64url.
    #[must_use]
    pub fn encode(&self) -> String {
        Base64UrlUnpadded::encode_string(self.0.as_slice())
    }

    #[must_use]
    pub fn hash(&self) -> TokenHash {
        TokenHash(Sha256::digest(self.0.as_slice()).into())
    }
}

// Written by hand: the token is a bearer secret (M-PUBLIC-DEBUG).
impl fmt::Debug for SecretToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretToken(<redacted>)")
    }
}

/// SHA-256 of a [`SecretToken`]: the key it is stored under. A plain hash is enough because the
/// token is random, not chosen by a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TokenHash(pub [u8; 32]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_round_trips_through_its_text_form() {
        let token = SecretToken::generate().unwrap();
        let encoded = token.encode();

        assert_eq!(encoded.len(), 43);
        let parsed = SecretToken::parse(&encoded).unwrap();
        assert_eq!(parsed.hash(), token.hash());
    }

    #[test]
    fn two_tokens_differ() {
        let first = SecretToken::generate().unwrap();
        let second = SecretToken::generate().unwrap();

        assert_ne!(first.hash(), second.hash());
    }

    #[test]
    fn malformed_tokens_are_rejected() {
        let too_short = Base64UrlUnpadded::encode_string(&[7_u8; 31]);
        let too_long = Base64UrlUnpadded::encode_string(&[7_u8; 33]);

        for input in ["", "not base64!", too_short.as_str(), too_long.as_str()] {
            assert!(SecretToken::parse(input).is_none(), "{input}");
        }
    }

    #[test]
    fn hash_is_sha256_of_the_token_bytes() {
        let token = SecretToken::parse(&Base64UrlUnpadded::encode_string(&[0_u8; 32])).unwrap();

        // SHA-256 of 32 zero bytes.
        assert_eq!(
            token.hash().0[..4],
            [0x66, 0x68, 0x7a, 0xad],
            "{:?}",
            token.hash()
        );
    }

    #[test]
    fn debug_hides_the_token() {
        let token = SecretToken::generate().unwrap();

        let debug = format!("{token:?}");

        assert!(!debug.contains(&token.encode()), "leaked: {debug}");
    }
}
