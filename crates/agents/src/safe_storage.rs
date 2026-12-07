//! Chromium safe-storage Keychain lookup, PBKDF2 key derivation, and `v10`
//! AES-128-CBC decryption, shared by Claude Desktop's cookie fallback
//! ([`crate::claude_limits::desktop`]) and Cursor's encrypted sign-in
//! ([`crate::cursor_limits`]).

use std::time::Duration;

const SAFE_STORAGE_SALT: &[u8] = b"saltysalt";
const SAFE_STORAGE_ROUNDS: u32 = 1003;
const SAFE_STORAGE_IV: [u8; 16] = [b' '; 16];
const SEALED_VERSION: &[u8] = b"v10";
#[cfg(target_os = "macos")]
const MAX_PASSWORD: usize = 8192;

/// Chromium's safe-storage key from its Keychain password: PBKDF2-HMAC-SHA1, salt
/// `saltysalt`, 1003 rounds, 16 bytes.
pub(crate) fn derive_key(password: &[u8]) -> [u8; 16] {
    let mut key = [0u8; 16];
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(password, SAFE_STORAGE_SALT, SAFE_STORAGE_ROUNDS, &mut key);
    key
}

/// Decrypt a Chromium `v10` AES-128-CBC (IV of 16 spaces, PKCS#7 padding) payload
/// with `key`. Returns `None` when the prefix, block alignment, or padding is wrong.
pub(crate) fn decrypt_v10(encrypted: &[u8], key: &[u8; 16]) -> Option<Vec<u8>> {
    use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
    let cipher = encrypted.strip_prefix(SEALED_VERSION)?;
    if cipher.is_empty() || cipher.len() % 16 != 0 {
        return None;
    }
    let mut data = cipher.to_vec();
    let plain = cbc::Decryptor::<aes::Aes128>::new(key.into(), &SAFE_STORAGE_IV.into())
        .decrypt_padded_mut::<Pkcs7>(&mut data)
        .ok()?;
    Some(plain.to_vec())
}

/// Candidate safe-storage passwords from macOS Keychain for `service` across
/// `accounts`, newest account first. Returns an empty list off macOS or when
/// macOS refuses access.
#[cfg(target_os = "macos")]
pub(crate) fn keychain_passwords(service: &str, accounts: &[&str], wait: Duration) -> Vec<Vec<u8>> {
    use crate::claude_limits::credentials::{hex_decode, run_security};
    let mut found = Vec::new();
    for account in accounts {
        let args = ["find-generic-password", "-s", service, "-a", account, "-w"];
        let Ok(out) = run_security(&args, wait) else {
            continue;
        };
        let text = String::from_utf8_lossy(&out).trim().to_owned();
        if text.is_empty() || text.len() > MAX_PASSWORD {
            continue;
        }
        if let Some(bytes) = hex_decode(&text) {
            found.push(bytes);
        }
        found.push(text.into_bytes());
    }
    found
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn keychain_passwords(
    _service: &str,
    _accounts: &[&str],
    _wait: Duration,
) -> Vec<Vec<u8>> {
    Vec::new()
}

#[cfg(test)]
pub(crate) fn seal_v10(plain: &[u8], password: &[u8]) -> Vec<u8> {
    use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
    let key = derive_key(password);
    let mut buf = plain.to_vec();
    let len = buf.len();
    buf.resize(len + 16, 0);
    let ct = cbc::Encryptor::<aes::Aes128>::new((&key).into(), &SAFE_STORAGE_IV.into())
        .encrypt_padded_mut::<Pkcs7>(&mut buf, len)
        .unwrap()
        .to_vec();
    let mut out = SEALED_VERSION.to_vec();
    out.extend(ct);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_and_decrypt_round_trip() {
        let sealed = seal_v10(b"hello-world", b"test-password");
        let key = derive_key(b"test-password");
        assert_eq!(
            decrypt_v10(&sealed, &key).as_deref(),
            Some(&b"hello-world"[..])
        );
        assert_eq!(decrypt_v10(&sealed, &derive_key(b"wrong")), None);
        assert_eq!(decrypt_v10(b"v11notv10", &key), None);
    }
}
