//! Silent fallback for Claude Code's limits: read the `sessionKey` cookie from
//! Claude Desktop's Chromium `Cookies` database (`Claude Safe Storage` on macOS).
//!
//! Used only in `Auto` when OAuth, CLI, and any pasted Web key yielded no reading.
//! Every error (missing file, locked DB, Keychain refusal, decryption mismatch, expired
//! cookie) returns `None` silently so the user never sees an error from it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

const SAFE_STORAGE_SERVICE: &str = "Claude Safe Storage";
const SAFE_STORAGE_ACCOUNTS: &[&str] = &["Claude Key", "Claude"];
const DOMAIN_HASH_LEN: usize = 32;
/// Delta in milliseconds between Windows/Chromium epoch (1601-01-01) and Unix epoch (1970-01-01).
const CHROMIUM_EPOCH_DIFF_MS: i64 = 11_644_473_600_000;
const MAX_ENCRYPTED: usize = 8192;

struct CookieRow {
    value: String,
    encrypted: Vec<u8>,
}

struct CookieDb {
    version: Option<u32>,
    rows: Vec<CookieRow>,
}

/// First existing Chromium cookie DB under `desktop_dir` (`Cookies`, then `Network/Cookies`).
pub(crate) fn cookies_db_path(desktop_dir: &Path) -> Option<PathBuf> {
    let direct = desktop_dir.join("Cookies");
    if direct.is_file() {
        return Some(direct);
    }
    let network = desktop_dir.join("Network").join("Cookies");
    network.is_file().then_some(network)
}

/// Chromium's safe-storage key from its Keychain password.
pub(crate) fn derive_key(password: &[u8]) -> [u8; 16] {
    crate::safe_storage::derive_key(password)
}

fn cookie_expired(expires_utc: i64, now_ms: u64) -> bool {
    if expires_utc <= 0 {
        return false;
    }
    let exp_ms = (expires_utc / 1000).saturating_sub(CHROMIUM_EPOCH_DIFF_MS);
    i64::try_from(now_ms).is_ok_and(|now| exp_ms <= now)
}

fn validate_session_slice(slice: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(slice).ok()?.trim();
    text.starts_with("sk-ant-")
        .then(|| super::clean_session_key(text))
        .flatten()
}

fn parse_decrypted_session(plain: &[u8], db_version: Option<u32>) -> Option<String> {
    if db_version.is_some_and(|v| v >= 24) {
        return plain
            .get(DOMAIN_HASH_LEN..)
            .and_then(validate_session_slice);
    }
    validate_session_slice(plain).or_else(|| {
        plain
            .get(DOMAIN_HASH_LEN..)
            .and_then(validate_session_slice)
    })
}

/// Open Chromium `v10` AES-128-CBC cookie ciphertext using `key`.
pub(crate) fn decrypt_cookie(
    encrypted: &[u8],
    key: &[u8; 16],
    db_version: Option<u32>,
) -> Option<String> {
    if encrypted.len() > MAX_ENCRYPTED {
        return None;
    }
    let plain = crate::safe_storage::decrypt_v10(encrypted, key)?;
    parse_decrypted_session(&plain, db_version)
}

fn read_cookies_db(db: &Path, now_ms: u64) -> Option<CookieDb> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(db, flags).ok()?;
    conn.busy_timeout(Duration::from_millis(500)).ok()?;
    conn.pragma_update(None, "query_only", true).ok()?;

    let version: Option<u32> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'version' LIMIT 1",
            [],
            |row| {
                let v: rusqlite::types::Value = row.get(0)?;
                Ok(match v {
                    rusqlite::types::Value::Integer(n) => u32::try_from(n).ok(),
                    rusqlite::types::Value::Text(s) => s.trim().parse::<u32>().ok(),
                    _ => None,
                })
            },
        )
        .ok()
        .flatten();

    let mut stmt = conn
        .prepare(
            "SELECT value, encrypted_value, expires_utc \
             FROM cookies \
             WHERE name = 'sessionKey' AND (host_key = '.claude.ai' OR host_key = 'claude.ai') \
             ORDER BY last_update_utc DESC, last_access_utc DESC \
             LIMIT 8",
        )
        .ok()?;

    let mut rows = Vec::new();
    let mapped = stmt
        .query_map([], |row| {
            let value: String = row.get(0)?;
            let encrypted: Vec<u8> = row.get(1)?;
            let expires_utc: i64 = row.get(2)?;
            Ok((value, encrypted, expires_utc))
        })
        .ok()?;

    for entry in mapped {
        let Ok((value, encrypted, expires_utc)) = entry else {
            continue;
        };
        if cookie_expired(expires_utc, now_ms) {
            continue;
        }
        rows.push(CookieRow { value, encrypted });
    }
    (!rows.is_empty()).then_some(CookieDb { version, rows })
}

/// Extract Claude Desktop's `sessionKey` from its `Cookies` DB, using `cached_key` first
/// and asking `keychain_passwords` only when needed. All errors return `None` silently.
pub(crate) fn extract_session_key(
    desktop_dir: &Path,
    now_ms: u64,
    cached_key: &mut Option<[u8; 16]>,
    keychain_passwords: impl FnOnce() -> Option<Vec<Vec<u8>>>,
) -> Option<String> {
    let db = cookies_db_path(desktop_dir)?;
    let cookies = read_cookies_db(&db, now_ms)?;

    for row in &cookies.rows {
        if let Some(sk) = validate_session_slice(row.value.as_bytes()) {
            return Some(sk);
        }
    }

    if let Some(key) = *cached_key {
        for row in &cookies.rows {
            if let Some(sk) = decrypt_cookie(&row.encrypted, &key, cookies.version) {
                return Some(sk);
            }
        }
        *cached_key = None;
    }

    let passwords = keychain_passwords()?;
    for password in passwords {
        let key = derive_key(&password);
        for row in &cookies.rows {
            if let Some(sk) = decrypt_cookie(&row.encrypted, &key, cookies.version) {
                *cached_key = Some(key);
                return Some(sk);
            }
        }
    }

    None
}

/// Candidate safe-storage passwords from macOS Keychain (`Claude Safe Storage`).
pub(crate) fn safe_storage_passwords(wait: Duration) -> Option<Vec<Vec<u8>>> {
    let found =
        crate::safe_storage::keychain_passwords(SAFE_STORAGE_SERVICE, SAFE_STORAGE_ACCOUNTS, wait);
    (!found.is_empty()).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAKE_KEY: &str = "sk-ant-sid01-ABCDEFGHIJKLMNOPQRSTUVWX";
    const NOW_MS: u64 = 1_796_500_000_000;
    const NOW_MS_I64: i64 = 1_796_500_000_000;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ym-desktop-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seal_cookie(plain: &[u8], password: &[u8]) -> Vec<u8> {
        crate::safe_storage::seal_v10(plain, password)
    }

    fn write_db(db_path: &Path, db_version: u32, rows: &[(&str, &str, &str, &[u8], i64)]) {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let _ = std::fs::remove_file(db_path);
        let conn = Connection::open(db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE meta (key LONGVARCHAR NOT NULL UNIQUE PRIMARY KEY, value LONGVARCHAR);
             CREATE TABLE cookies (
                creation_utc INTEGER NOT NULL,
                host_key TEXT NOT NULL,
                name TEXT NOT NULL,
                value TEXT NOT NULL,
                encrypted_value BLOB NOT NULL,
                expires_utc INTEGER NOT NULL,
                last_access_utc INTEGER NOT NULL,
                last_update_utc INTEGER NOT NULL
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO meta (key, value) VALUES ('version', ?1)",
            [db_version.to_string()],
        )
        .unwrap();
        for (i, (host, name, value, enc, exp)) in rows.iter().enumerate() {
            let idx = i64::try_from(i).unwrap();
            conn.execute(
                "INSERT INTO cookies (creation_utc, host_key, name, value, encrypted_value, expires_utc, last_access_utc, last_update_utc) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                rusqlite::params![idx, host, name, value, enc, exp, idx, idx],
            )
            .unwrap();
        }
    }

    fn chromium_ts(unix_ms: i64) -> i64 {
        (unix_ms + CHROMIUM_EPOCH_DIFF_MS) * 1000
    }

    #[test]
    fn decrypts_v24_cookie_and_caches_derived_key() {
        let dir = temp("v24");
        let mut payload = vec![0xAB; DOMAIN_HASH_LEN];
        payload.extend_from_slice(FAKE_KEY.as_bytes());
        let enc = seal_cookie(&payload, b"desktop-pass");
        let future = chromium_ts(NOW_MS_I64 + 3_600_000);
        write_db(
            &dir.join("Cookies"),
            24,
            &[(".claude.ai", "sessionKey", "", &enc, future)],
        );

        let mut cached = None;
        let got = extract_session_key(&dir, NOW_MS, &mut cached, || {
            Some(vec![b"wrong".to_vec(), b"desktop-pass".to_vec()])
        });
        assert_eq!(got.as_deref(), Some(FAKE_KEY));
        assert!(cached.is_some());

        // Second call uses the cached key without touching the Keychain closure.
        let got2 = extract_session_key(&dir, NOW_MS, &mut cached, || {
            panic!("should not ask keychain")
        });
        assert_eq!(got2.as_deref(), Some(FAKE_KEY));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn decrypts_v23_cookie_without_domain_hash_prefix() {
        let dir = temp("v23");
        let enc = seal_cookie(FAKE_KEY.as_bytes(), b"pass23");
        write_db(
            &dir.join("Cookies"),
            23,
            &[("claude.ai", "sessionKey", "", &enc, 0)],
        );

        let mut cached = None;
        let got = extract_session_key(&dir, NOW_MS, &mut cached, || Some(vec![b"pass23".to_vec()]));
        assert_eq!(got.as_deref(), Some(FAKE_KEY));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn wrong_password_and_expired_cookies_return_none() {
        let dir = temp("wrong-expired");
        let mut payload = vec![0x11; DOMAIN_HASH_LEN];
        payload.extend_from_slice(FAKE_KEY.as_bytes());
        let enc = seal_cookie(&payload, b"good-pass");
        let future = chromium_ts(NOW_MS_I64 + 3_600_000);
        write_db(
            &dir.join("Cookies"),
            24,
            &[(".claude.ai", "sessionKey", "", &enc, future)],
        );

        let mut cached = None;
        assert_eq!(
            extract_session_key(&dir, NOW_MS, &mut cached, || Some(vec![
                b"bad-pass".to_vec()
            ])),
            None
        );
        assert!(cached.is_none());

        // Expired cookie is skipped even with the right password.
        let past = chromium_ts(NOW_MS_I64 - 60_000);
        write_db(
            &dir.join("Cookies"),
            24,
            &[(".claude.ai", "sessionKey", "", &enc, past)],
        );
        assert_eq!(
            extract_session_key(&dir, NOW_MS, &mut cached, || panic!(
                "expired rows filtered before keychain"
            )),
            None
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plaintext_and_network_cookies_and_missing_db_work() {
        let dir = temp("plain-net");
        let mut cached = None;
        assert_eq!(
            extract_session_key(&dir, NOW_MS, &mut cached, || panic!("missing db")),
            None
        );

        write_db(
            &dir.join("Network").join("Cookies"),
            24,
            &[(".claude.ai", "sessionKey", FAKE_KEY, b"", 0)],
        );
        let got = extract_session_key(&dir, NOW_MS, &mut cached, || {
            panic!("plaintext needs no keychain")
        });
        assert_eq!(got.as_deref(), Some(FAKE_KEY));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
