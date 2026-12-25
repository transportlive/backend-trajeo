//! Tells the push services who sends: RFC 8292. The owner makes the key once, with
//! `bus-backend new-web-push-key`; every subscription is tied to it.

use anyhow::{Context, Result, anyhow, ensure};
use aws_lc_rs::agreement::{ECDH_P256, PrivateKey};
use aws_lc_rs::encoding::{AsBigEndian, EcPrivateKeyBin};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use serde::Serialize;

/// The standard allows 24 hours at most.
const TOKEN_SECONDS: i64 = 12 * 3_600;

#[derive(Serialize)]
struct Claims<'a> {
    aud: &'a str,
    exp: i64,
    sub: &'a str,
}

pub struct Vapid {
    pair: EcdsaKeyPair,
    /// As a browser takes it.
    public: String,
    /// How a push service reaches the owner, `mailto:` or `https:`.
    contact: String,
}

/// A new private key, as the setting takes it.
pub fn new_key() -> Result<String> {
    let key = PrivateKey::generate(&ECDH_P256).map_err(|_| anyhow!("no key"))?;
    let bytes: EcPrivateKeyBin = key.as_be_bytes().map_err(|_| anyhow!("no key"))?;
    Ok(BASE64_URL_SAFE_NO_PAD.encode(bytes.as_ref()))
}

impl Vapid {
    pub fn new(private: &str, contact: &str) -> Result<Self> {
        // The value stays out of the message: it is a secret.
        let wrong = "WEB_PUSH_PRIVATE_KEY is not a key made by `bus-backend new-web-push-key`";
        let private = BASE64_URL_SAFE_NO_PAD.decode(private).ok().context(wrong)?;
        ensure!(private.len() == 32, wrong);
        let key = PrivateKey::from_private_key(&ECDH_P256, &private).ok().context(wrong)?;
        let public = key.compute_public_key().map_err(|_| anyhow!(wrong))?;
        let algorithm = &ECDSA_P256_SHA256_FIXED_SIGNING;
        let pair =
            EcdsaKeyPair::from_private_key_and_public_key(algorithm, &private, public.as_ref());
        Ok(Self {
            pair: pair.ok().context(wrong)?,
            public: BASE64_URL_SAFE_NO_PAD.encode(public.as_ref()),
            contact: contact.to_owned(),
        })
    }

    pub fn public(&self) -> &str {
        &self.public
    }

    /// Value of `Authorization` for the push service at `origin`.
    pub fn authorization(&self, origin: &str, now: i64) -> Result<String> {
        let claims = Claims { aud: origin, exp: now + TOKEN_SECONDS, sub: &self.contact };
        let header = BASE64_URL_SAFE_NO_PAD.encode(r#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = BASE64_URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims)?);
        let signed = format!("{header}.{claims}");
        let signature = self.pair.sign(&SystemRandom::new(), signed.as_bytes());
        let signature = signature.map_err(|_| anyhow!("not signed"))?;
        let signature = BASE64_URL_SAFE_NO_PAD.encode(signature.as_ref());
        Ok(format!("vapid t={signed}.{signature}, k={}", self.public))
    }
}

#[cfg(test)]
mod tests {
    use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};

    use super::*;

    #[test]
    fn the_token_is_signed_for_one_service() {
        let vapid = Vapid::new(&new_key().unwrap(), "mailto:owner@example.org").unwrap();
        let value = vapid.authorization("https://push.example", 1_000).unwrap();
        let (token, key) = value.strip_prefix("vapid t=").unwrap().split_once(", k=").unwrap();
        assert_eq!(key, vapid.public());
        let decode = |text: &str| BASE64_URL_SAFE_NO_PAD.decode(text).unwrap();
        let (signed, signature) = token.rsplit_once('.').unwrap();
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, decode(key))
            .verify(signed.as_bytes(), &decode(signature))
            .unwrap();
        let claims: serde_json::Value =
            serde_json::from_slice(&decode(signed.split_once('.').unwrap().1)).unwrap();
        assert_eq!(claims["aud"], "https://push.example");
        assert_eq!(claims["exp"], 44_200);
        assert_eq!(claims["sub"], "mailto:owner@example.org");
    }

    #[test]
    fn a_wrong_key_is_refused_without_repeating_it() {
        for wrong in ["", "secret-value", &BASE64_URL_SAFE_NO_PAD.encode([0; 32])] {
            let error = Vapid::new(wrong, "mailto:a@example.org").err().unwrap().to_string();
            assert!(error.contains("WEB_PUSH_PRIVATE_KEY") && !error.contains("secret-value"));
        }
    }
}
