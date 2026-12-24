//! Random secrets, and the hashes that are kept in place of them.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub fn encode(bytes: impl AsRef<[u8]>) -> String {
    BASE64.encode(bytes)
}

pub fn decode(text: &str) -> Option<Vec<u8>> {
    BASE64.decode(text).ok()
}

/// `bytes` random bytes in letters that fit an address. 32 of them can't be guessed.
pub fn random(bytes: usize) -> String {
    let mut buffer = vec![0; bytes];
    getrandom::fill(&mut buffer).expect("the system gives random bytes");
    encode(buffer)
}

/// What the database keeps of a secret, so that no one can use what is read from there. A plain
/// hash is enough for these: they are random, unlike passwords (passwords.rs).
pub fn hash(secret: &str) -> [u8; 32] {
    hash_of(secret.as_bytes())
}

pub fn hash_of(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Compares in the same time wherever the two differ.
pub fn same(a: impl AsRef<[u8]>, b: impl AsRef<[u8]>) -> bool {
    a.as_ref().ct_eq(b.as_ref()).into()
}

/// A mark that only this service can make, for what it hands out and takes back.
pub fn seal(key: &[u8], message: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("a key of any length will do");
    mac.update(message.as_bytes());
    encode(mac.finalize().into_bytes())
}
