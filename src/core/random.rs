//! Randomness from the operating system.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// # Panics
/// When the system has no entropy source: nothing safe can run without it.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    #[expect(clippy::expect_used, reason = "without it, no secret would be safe")]
    getrandom::fill(&mut bytes).expect("the system random source is unavailable");
    bytes
}

pub fn random_u32() -> u32 {
    u32::from_le_bytes(random_bytes())
}

/// Unguessable identifier or token, 32 bytes in URL-safe base64.
pub fn random_token() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

/// Shorter public identifier (16 bytes) for photos and notices.
pub fn random_id() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes::<16>())
}
