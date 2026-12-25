//! Encryption of a message for one browser: RFC 8291, with the content coding
//! `aes128gcm` of RFC 8188.

use anyhow::{Result, anyhow, ensure};
use aws_lc_rs::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::agreement::{ECDH_P256, PrivateKey, UnparsedPublicKey, agree};
use aws_lc_rs::hkdf::{HKDF_SHA256, KeyType, Prk, Salt};

/// Uncompressed point of P-256.
pub const PUBLIC_KEY_BYTES: usize = 65;
pub const AUTH_BYTES: usize = 16;

/// The push services take at least 4,096 bytes: header, mark of the end and tag out.
const MOST_TEXT: usize = 4_096 - HEADER_BYTES - 1 - 16;
const HEADER_BYTES: usize = 16 + 4 + 1 + PUBLIC_KEY_BYTES;
const RECORD_BYTES: u32 = 4_096;
/// Short messages are filled up to this: their length says nothing of what they say.
const PADDED_TEXT: usize = 1_024;

struct Length(usize);

impl KeyType for Length {
    fn len(&self) -> usize {
        self.0
    }
}

fn derive<const N: usize>(key: &Prk, info: &[&[u8]]) -> Result<[u8; N]> {
    let mut out = [0; N];
    let filled = key.expand(info, Length(N)).and_then(|okm| okm.fill(&mut out));
    filled.map_err(|_| anyhow!("key not derived"))?;
    Ok(out)
}

/// A body that only the browser with this public key and this secret can read.
pub fn encrypt(text: &[u8], browser_key: &[u8], auth: &[u8]) -> Result<Vec<u8>> {
    let own = PrivateKey::generate(&ECDH_P256).map_err(|_| anyhow!("no key"))?;
    let mut salt = [0; 16];
    getrandom::fill(&mut salt).map_err(|error| anyhow!("no randomness: {error}"))?;
    let padding = PADDED_TEXT.saturating_sub(text.len());
    encrypt_with(&own, &salt, text, padding, browser_key, auth)
}

fn encrypt_with(
    own: &PrivateKey,
    salt: &[u8; 16],
    text: &[u8],
    padding: usize,
    browser_key: &[u8],
    auth: &[u8],
) -> Result<Vec<u8>> {
    ensure!(text.len() + padding <= MOST_TEXT, "the message is too long");
    let public = own.compute_public_key().map_err(|_| anyhow!("no public key"))?;
    let public = public.as_ref();
    let peer = UnparsedPublicKey::new(&ECDH_P256, browser_key);
    // Fails for a key that is not a point of the curve.
    let input = agree(own, peer, anyhow!("invalid key of the browser"), |shared| {
        let info: [&[u8]; 3] = [b"WebPush: info\0", browser_key, public];
        derive::<32>(&Salt::new(HKDF_SHA256, auth).extract(shared), &info)
    })?;
    let secret = Salt::new(HKDF_SHA256, salt).extract(&input);
    let key: [u8; 16] = derive(&secret, &[b"Content-Encoding: aes128gcm\0"])?;
    let nonce: [u8; 12] = derive(&secret, &[b"Content-Encoding: nonce\0"])?;

    // One record: the text, 2 for "the last one", then the filling.
    let mut sealed = Vec::with_capacity(text.len() + padding + 17);
    sealed.extend_from_slice(text);
    sealed.push(2);
    sealed.resize(text.len() + 1 + padding, 0);
    let key = UnboundKey::new(&AES_128_GCM, &key).map_err(|_| anyhow!("no content key"))?;
    LessSafeKey::new(key)
        .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut sealed)
        .map_err(|_| anyhow!("not encrypted"))?;

    let mut body = Vec::with_capacity(HEADER_BYTES + sealed.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_BYTES.to_be_bytes());
    body.push(PUBLIC_KEY_BYTES as u8);
    body.extend_from_slice(public);
    body.extend_from_slice(&sealed);
    Ok(body)
}

/// What a browser does, for the tests.
#[cfg(test)]
pub fn decrypt(body: &[u8], browser: &PrivateKey, auth: &[u8]) -> Vec<u8> {
    let (salt, rest) = body.split_at(16);
    let (public, sealed) = rest[5..].split_at(PUBLIC_KEY_BYTES);
    let own = browser.compute_public_key().unwrap();
    let peer = UnparsedPublicKey::new(&ECDH_P256, public);
    let input = agree(browser, peer, anyhow!("key"), |shared| {
        let info: [&[u8]; 3] = [b"WebPush: info\0", own.as_ref(), public];
        derive::<32>(&Salt::new(HKDF_SHA256, auth).extract(shared), &info)
    })
    .unwrap();
    let secret = Salt::new(HKDF_SHA256, salt).extract(&input);
    let key: [u8; 16] = derive(&secret, &[b"Content-Encoding: aes128gcm\0"]).unwrap();
    let nonce: [u8; 12] = derive(&secret, &[b"Content-Encoding: nonce\0"]).unwrap();
    let mut open = sealed.to_vec();
    let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key).unwrap());
    let nonce = Nonce::assume_unique_for_key(nonce);
    let text = key.open_in_place(nonce, Aad::empty(), &mut open).unwrap();
    let end = text.iter().rposition(|b| *b != 0).unwrap();
    assert_eq!(text[end], 2);
    text[..end].to_vec()
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::prelude::BASE64_URL_SAFE_NO_PAD;

    use super::*;

    fn bytes(text: &str) -> Vec<u8> {
        BASE64_URL_SAFE_NO_PAD.decode(text).unwrap()
    }

    /// The published example of RFC 8291, section 5 and appendix A. These keys are in
    /// the standard and protect nothing.
    #[test]
    fn the_example_of_the_standard_is_reproduced() {
        let own = bytes("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw");
        let own = PrivateKey::from_private_key(&ECDH_P256, &own).unwrap();
        let salt: [u8; 16] = bytes("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap();
        let browser = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
        let auth = bytes("BTBZMqHH6r4Tts7J_aSIgg");
        let text = b"When I grow up, I want to be a watermelon";
        let body = encrypt_with(&own, &salt, text, 0, &bytes(browser), &auth).unwrap();
        let expected = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml\
             mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPT\
             pK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";
        assert_eq!(BASE64_URL_SAFE_NO_PAD.encode(&body), expected);
        let secret = bytes("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94");
        let browser = PrivateKey::from_private_key(&ECDH_P256, &secret).unwrap();
        assert_eq!(decrypt(&body, &browser, &auth), text);
    }

    #[test]
    fn messages_are_different_each_time_and_of_one_length() {
        let browser = PrivateKey::generate(&ECDH_P256).unwrap();
        let public = browser.compute_public_key().unwrap();
        let auth = [7; AUTH_BYTES];
        let [short, again, long] = [&b"a"[..], b"a", &[b'x'; 900]]
            .map(|text| encrypt(text, public.as_ref(), &auth).unwrap());
        assert_ne!(short, again);
        assert_eq!(short.len(), long.len());
        assert_eq!(decrypt(&short, &browser, &auth), b"a");
        assert!(encrypt(&[b'x'; 3_993], public.as_ref(), &auth).unwrap().len() <= 4_096);
        assert!(encrypt(&[b'x'; 4_000], public.as_ref(), &auth).is_err());
        assert!(encrypt(b"a", &[4; PUBLIC_KEY_BYTES], &auth).is_err(), "not on the curve");
    }
}
