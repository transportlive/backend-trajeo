//! Passwords, access tokens and refresh tokens.

use anyhow::{Result, anyhow};
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};
use hmac::{Hmac, KeyInit, Mac};
use jsonwebtoken::{DecodingKey, EncodingKey, Header, Validation, decode, encode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const ACCESS_SECONDS: i64 = 900;
pub const REFRESH_SECONDS: i64 = 30 * 86_400;
const ISSUER: &str = "bus-backend";

/// OWASP minimum for Argon2id: 19 MiB, 2 passes, 1 lane.
fn argon2() -> Result<Argon2<'static>> {
    let params = Params::new(19_456, 2, 1, None).map_err(|e| anyhow!("{e}"))?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

/// Takes tens of milliseconds and 19 MiB: run it off the async threads.
pub fn hash_password(password: &str) -> Result<String> {
    let hash = argon2()?.hash_password(password.as_bytes()).map_err(|e| anyhow!("{e}"))?;
    Ok(hash.to_string())
}

/// With `None` (no such account) the same work is done on a dummy hash, so that
/// the answer time does not tell which addresses have an account.
pub fn verify_password(password: &str, hash: Option<&str>) -> bool {
    static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let dummy = || DUMMY.get_or_init(|| hash_password("unused").unwrap_or_default()).as_str();
    let Ok(argon2) = argon2() else { return false };
    let valid = argon2.verify_password(password.as_bytes(), hash.unwrap_or_else(dummy)).is_ok();
    valid && hash.is_some()
}

#[derive(Serialize, Deserialize)]
pub struct Claims {
    iss: String,
    /// User id.
    pub sub: String,
    /// Session: the token dies with it, before its own expiry.
    pub sid: String,
    iat: i64,
    exp: i64,
}

pub struct Tokens {
    encoding: EncodingKey,
    decoding: DecodingKey,
    validation: Validation,
    /// Keys the hashes of device ids, so that they mean nothing elsewhere.
    device_key: [u8; 32],
}

impl Tokens {
    pub fn new(secret: &str) -> Result<Self> {
        let mut validation = Validation::new(jsonwebtoken::Algorithm::HS256);
        validation.set_issuer(&[ISSUER]);
        validation.set_required_spec_claims(&["exp", "sub", "iss"]);
        validation.leeway = 5;
        Ok(Self {
            encoding: EncodingKey::from_secret(secret.as_bytes())?,
            decoding: DecodingKey::from_secret(secret.as_bytes())?,
            validation,
            device_key: Sha256::digest(format!("device:{secret}")).into(),
        })
    }

    pub fn access(&self, user_id: &str, session: &str, now: i64) -> Result<String> {
        let claims = Claims {
            iss: ISSUER.into(),
            sub: user_id.into(),
            sid: session.into(),
            iat: now,
            exp: now + ACCESS_SECONDS,
        };
        Ok(encode(&Header::default(), &claims, &self.encoding)?)
    }

    /// Contents of a token with a valid signature and date. The session must
    /// still be looked up.
    pub fn verify(&self, token: &str) -> Option<Claims> {
        decode::<Claims>(token, &self.decoding, &self.validation).ok().map(|t| t.claims)
    }

    /// Opaque voter, different for each trip: votes of one rider on several
    /// trips cannot be linked.
    pub fn voter(&self, who: &str, trip_id: &str, day: i32) -> [u8; 16] {
        self.pseudonym(&[&day.to_string(), trip_id, who])
    }

    /// Keyed hash: means nothing without the secret of this server.
    #[expect(clippy::expect_used, reason = "a key of any length is valid")]
    pub fn pseudonym(&self, parts: &[&str]) -> [u8; 16] {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.device_key).expect("any key length");
        for part in parts {
            mac.update(part.as_bytes());
            mac.update(&[0]);
        }
        let digest: [u8; 32] = mac.finalize().into_bytes().into();
        let mut voter = [0u8; 16];
        voter.copy_from_slice(&digest[..16]);
        voter
    }
}

/// Refresh tokens are random, so a plain hash is enough to store them.
pub fn token_hash(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::clock::real_now;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn passwords() {
        let hash = hash_password("correct horse").unwrap();
        assert!(hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{hash}");
        assert_ne!(hash, hash_password("correct horse").unwrap(), "salted");
        assert!(verify_password("correct horse", Some(&hash)));
        assert!(!verify_password("wrong horse", Some(&hash)));
        assert!(!verify_password("unused", None), "the dummy hash opens nothing");
    }

    #[test]
    fn access_tokens() {
        let tokens = Tokens::new(SECRET).unwrap();
        let token = tokens.access("u1", "s1", real_now()).unwrap();
        let claims = tokens.verify(&token).unwrap();
        assert_eq!((claims.sub.as_str(), claims.sid.as_str()), ("u1", "s1"));
        let expired = tokens.access("u1", "s1", real_now() - ACCESS_SECONDS - 60).unwrap();
        assert!(tokens.verify(&expired).is_none());
        let other = Tokens::new(&SECRET.replace('0', "9")).unwrap();
        assert!(other.verify(&token).is_none());
        assert!(tokens.verify("a.b.c").is_none());
    }

    #[test]
    fn unsigned_tokens_are_refused() {
        use base64::Engine;
        let part = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s);
        let claims = format!(
            r#"{{"iss":"{ISSUER}","sub":"u1","sid":"s1","iat":0,"exp":{}}}"#,
            real_now() + 60
        );
        let token = format!("{}.{}.", part(r#"{"alg":"none","typ":"JWT"}"#), part(&claims));
        assert!(Tokens::new(SECRET).unwrap().verify(&token).is_none());
    }

    #[test]
    fn votes_cannot_be_linked_across_trips() {
        let tokens = Tokens::new(SECRET).unwrap();
        assert_eq!(tokens.voter("d", "1-A", 1), tokens.voter("d", "1-A", 1));
        assert_ne!(tokens.voter("d", "1-A", 1), tokens.voter("d", "2-A", 1));
    }
}
