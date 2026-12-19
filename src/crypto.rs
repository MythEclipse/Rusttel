use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use sha2::{Digest, Sha256};

const PREFIX: &str = "enc:v1:";

fn key() -> [u8; 32] {
    let secret = std::env::var("APP_KEY").unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(secret.as_bytes());
    hasher.update(b"rusttel-secret-encryption-v1");
    hasher.finalize().into()
}

fn keystream(nonce: &[u8; 16], length: usize) -> Vec<u8> {
    let key = key();
    let mut out = Vec::with_capacity(length);
    let mut counter = 0u64;
    while out.len() < length {
        let mut hasher = Sha256::new();
        hasher.update(key);
        hasher.update(nonce);
        hasher.update(counter.to_be_bytes());
        out.extend_from_slice(&hasher.finalize());
        counter += 1;
    }
    out.truncate(length);
    out
}

/// Encrypt a secret with a random nonce and an APP_KEY-derived stream, then
/// authenticate it with a keyed SHA-256 tag (encrypt-then-MAC).
pub fn encrypt(plaintext: &str) -> String {
    let nonce: [u8; 16] = uuid::Uuid::new_v4().into_bytes();
    let bytes = plaintext.as_bytes();
    let stream = keystream(&nonce, bytes.len());
    let ciphertext: Vec<u8> = bytes.iter().zip(stream).map(|(byte, mask)| byte ^ mask).collect();
    let tag = tag(&nonce, &ciphertext);
    let mut packed = Vec::with_capacity(16 + 32 + ciphertext.len());
    packed.extend_from_slice(&nonce);
    packed.extend_from_slice(&tag);
    packed.extend_from_slice(&ciphertext);
    format!("{PREFIX}{}", BASE64.encode(packed))
}

/// Decrypt a value produced by [`encrypt`]. Returns `None` when the value is
/// malformed or fails authentication.
pub fn decrypt(encoded: &str) -> Option<String> {
    let payload = encoded.strip_prefix(PREFIX)?;
    let packed = BASE64.decode(payload).ok()?;
    if packed.len() < 48 {
        return None;
    }
    let nonce: [u8; 16] = packed[..16].try_into().ok()?;
    let tag_bytes = &packed[16..48];
    let ciphertext = &packed[48..];
    if tag(&nonce, ciphertext) != tag_bytes {
        return None;
    }
    let stream = keystream(&nonce, ciphertext.len());
    let plaintext: Vec<u8> = ciphertext.iter().zip(stream).map(|(byte, mask)| byte ^ mask).collect();
    String::from_utf8(plaintext).ok()
}

fn tag(nonce: &[u8; 16], ciphertext: &[u8]) -> [u8; 32] {
    let key = key();
    let mut hasher = Sha256::new();
    hasher.update(key);
    hasher.update(b"mac");
    hasher.update(nonce);
    hasher.update(ciphertext);
    hasher.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_tamper_detection() {
        let encrypted = encrypt("s3cr3t-token");
        assert!(encrypted.starts_with(PREFIX));
        assert!(!encrypted.contains("s3cr3t-token"));
        assert_eq!(decrypt(&encrypted).as_deref(), Some("s3cr3t-token"));
        let mut tampered = encrypted.clone().into_bytes();
        let last = tampered.len() - 2;
        tampered[last] = if tampered[last] == b'A' { b'B' } else { b'A' };
        let tampered = String::from_utf8(tampered).unwrap();
        assert!(decrypt(&tampered).is_none());
        assert!(decrypt("plain").is_none());
    }
}
