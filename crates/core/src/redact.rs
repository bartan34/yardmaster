//! Scrub secrets and control characters from text that leaves the core.
//!
//! Command lines routinely contain `--token=…`, `DATABASE_URL=postgres://u:p@…`, or
//! `Authorization: Bearer …`. Anything the CLI prints or the MCP server returns goes
//! through here first. Process names can also contain `\r` or ANSI escapes that would
//! spoof a table row, so control characters are stripped as well.
//!
//! Patterns adapted from PortNanny's `CommandRedaction.swift` (MIT).

const MASK: &str = "***";
/// Arguments longer than this are only inspected up to the limit (PortNanny found an
/// 800-character argument costing seconds per scan with unbounded regexes).
const MAX_INSPECT: usize = 512;

/// Shell keywords that may sit in front of a `NAME=value` word in a command line.
const KEY_PREFIXES: &[&str] = &["export", "set", "declare", "typeset", "readonly", "local"];

/// The command word in `key` (`export GITHUB_TOKEN` -> `export`; `--api-key` -> ``).
fn key_prefix(key: &str) -> &str {
    key.split_whitespace().next().unwrap_or("")
}

const SENSITIVE_KEY_PARTS: &[&str] = &[
    "token",
    "secret",
    "password",
    "passwd",
    "api_key",
    "apikey",
    "api-key",
    "auth",
    "credential",
    "private_key",
    "private-key",
    "access_key",
    "access-key",
];

/// Remove ASCII control characters and C1 escapes; keeps tabs as spaces.
#[must_use]
pub fn strip_control(text: &str) -> String {
    text.chars()
        .map(|c| if c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect()
}

/// Turn ASCII control characters and C1 escapes into a space each, keeping the text on
/// one line without gluing words together. Use this before scanning for credentials:
/// [`strip_control`] deletes a newline, so `"note\nghp_…"` becomes `"noteghp_…"` and a
/// detector that anchors on a word boundary no longer sees the token. Pass the result to
/// [`strip_control`] once the masking is done.
#[must_use]
pub fn control_to_space(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn key_is_sensitive(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SENSITIVE_KEY_PARTS.iter().any(|part| lower.contains(part))
}

/// Mask `user:password@` inside URLs.
fn redact_url_credentials(arg: &str) -> Option<String> {
    let scheme_end = arg.find("://")?;
    let rest = &arg[scheme_end + 3..];
    // The authority ends at the first `/` and nowhere else: an unencoded `#` or `?`
    // inside a password is still part of it (`postgres://u:pa#ss@host/db`). Masking a
    // query string's `a:b@c.com` on the safe side is the better trade.
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let at = authority.rfind('@')?;
    let userinfo = &authority[..at];
    let colon = userinfo.find(':')?;
    let user = &userinfo[..colon];
    Some(format!(
        "{}://{}:{}@{}",
        &arg[..scheme_end],
        user,
        MASK,
        &rest[at + 1..]
    ))
}

/// Mask `Bearer <token>` (case-insensitive), either at the start of an argument or
/// inside a header such as `Authorization: Bearer <token>`.
fn redact_bearer(arg: &str) -> Option<String> {
    const NEEDLE: &str = "bearer ";
    let lower = arg.to_ascii_lowercase();
    for (pos, _) in lower.match_indices(NEEDLE) {
        let boundary = pos == 0 || matches!(arg.as_bytes()[pos - 1], b' ' | b'\t' | b':');
        if !boundary {
            continue;
        }
        let after = &arg[pos + NEEDLE.len()..];
        if !after.trim().is_empty() {
            return Some(format!("{}{MASK}", &arg[..pos + NEEDLE.len()]));
        }
    }
    None
}

/// Redact one argument in isolation (`KEY=value`, `--flag=value`, `Bearer` tokens,
/// URL credentials). Control characters are always stripped.
#[must_use]
pub fn redact_arg(arg: &str) -> String {
    let cleaned = strip_control(arg);
    let inspect = &cleaned[..floor_char_boundary(&cleaned, MAX_INSPECT)];

    // Bearer first: `Authorization: Bearer abc==` has an `=` in the token, so the
    // `KEY=` branch below would otherwise stop before the mask (`Bearer abc=` -> leak).
    if let Some(redacted) = redact_bearer(inspect) {
        return redacted;
    }
    // A key may contain spaces in a shell string (`export GITHUB_TOKEN=abc && run`),
    // and `export` is part of it; the last word before the `=` is the real name.
    if let Some(eq) = inspect.find('=') {
        let key = inspect[..eq].trim_start_matches('-');
        let name = key.split_whitespace().next_back().unwrap_or(key);
        if !name.is_empty()
            && (name.len() == key.len() || KEY_PREFIXES.contains(&key_prefix(key)))
            && key_is_sensitive(name)
        {
            return format!("{}={MASK}", &inspect[..eq]);
        }
    }
    if let Some(redacted) = redact_url_credentials(inspect) {
        return redacted;
    }
    cleaned
}

/// The largest char boundary in `text` at or below `index`.
pub(crate) fn floor_char_boundary(text: &str, index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    (0..=index)
        .rev()
        .find(|&i| text.is_char_boundary(i))
        .unwrap_or(0)
}

/// Prefixes of well-known credential formats (API keys, personal access tokens).
const TOKEN_PREFIXES: &[&str] = &[
    "sk-",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "AKIA",
    "ASIA",
    "AIza",
    "hf_",
    "npm_",
    "pypi-",
];

/// Shortest token treated as a credential when it starts with a known prefix.
const MIN_TOKEN_LEN: usize = 20;

/// The credential prefixes [`redact_text`] masks (`sk-`, `ghp_`, `AKIA`, …), for
/// scanners that need to find what this module hides.
#[must_use]
pub fn credential_prefixes() -> &'static [&'static str] {
    TOKEN_PREFIXES
}

/// Whether a key or variable name suggests its value is a credential (`token`,
/// `secret`, `password`, `api_key`, `auth`, …; case-insensitive substring match).
#[must_use]
pub fn is_sensitive_key(key: &str) -> bool {
    key_is_sensitive(key)
}

/// Whether `word` has a well-known credential shape (see [`credential_prefixes`]).
#[must_use]
pub fn is_credential_shape(word: &str) -> bool {
    looks_like_token(word)
}

/// True for a word that looks like a credential in a well-known format: a known prefix
/// and at least [`MIN_TOKEN_LEN`] characters of `[A-Za-z0-9_-]`.
fn looks_like_token(word: &str) -> bool {
    word.len() >= MIN_TOKEN_LEN
        && TOKEN_PREFIXES.iter().any(|p| word.starts_with(p))
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Redact free text such as a chat transcript, keeping its layout: every
/// whitespace-separated word goes through [`redact_arg`], the word after a sensitive
/// flag or `Bearer` is masked, and words in a well-known credential format (`sk-…`,
/// `ghp_…`, `AKIA…`) are masked. Quotes and trailing punctuation around a word are
/// kept. Control characters other than newlines and tabs are removed.
///
/// This is a best-effort filter for sharing, not a guarantee: secrets in unusual
/// shapes pass through.
#[must_use]
pub fn redact_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut mask_next = false;
    let mut rest = text;
    while !rest.is_empty() {
        let ws = rest.len() - rest.trim_start().len();
        for c in rest[..ws].chars() {
            if c == '\n' || c == '\t' || c == ' ' || !c.is_control() {
                out.push(c);
            }
        }
        rest = &rest[ws..];
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let word = &rest[..end];
        rest = &rest[end..];
        if word.is_empty() {
            continue;
        }
        let lead = word.len()
            - word
                .trim_start_matches(['"', '\'', '`', '(', '[', '<'])
                .len();
        let core_end = word
            .trim_end_matches(['"', '\'', '`', ')', ']', '>', ',', ';', '.', ':'])
            .len()
            .max(lead);
        let (head, core, tail) = (&word[..lead], &word[lead..core_end], &word[core_end..]);
        out.push_str(&strip_control(head));
        if mask_next && !core.is_empty() {
            out.push_str(MASK);
            mask_next = false;
        } else if looks_like_token(core) {
            out.push_str(MASK);
        } else {
            let is_flag = core.starts_with('-') && !core.contains('=');
            if (is_flag && key_is_sensitive(core.trim_start_matches('-')))
                || core.eq_ignore_ascii_case("bearer")
            {
                mask_next = true;
            }
            out.push_str(&redact_arg(core));
        }
        out.push_str(&strip_control(tail));
    }
    out
}

/// Redact a whole command line, including `--token VALUE` (value in the next argument),
/// `Bearer` tokens (case-insensitive or inside header args), and positional tokens.
#[must_use]
pub fn redact_cmdline(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut mask_next = false;
    for arg in args {
        if mask_next {
            out.push(MASK.to_owned());
            mask_next = false;
            continue;
        }
        let cleaned = strip_control(arg);
        if looks_like_token(&cleaned) {
            out.push(MASK.to_owned());
            continue;
        }
        let is_flag = cleaned.starts_with('-') && !cleaned.contains('=');
        if (is_flag && key_is_sensitive(cleaned.trim_start_matches('-')))
            || cleaned.eq_ignore_ascii_case("bearer")
        {
            mask_next = true;
        }
        out.push(redact_arg(&cleaned));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn masks_env_style_secrets() {
        assert_eq!(
            redact_arg("DATABASE_PASSWORD=hunter2"),
            "DATABASE_PASSWORD=***"
        );
        assert_eq!(redact_arg("API_KEY=abc"), "API_KEY=***");
        assert_eq!(redact_arg("PORT=3000"), "PORT=3000");
    }

    #[test]
    fn masks_flag_values_inline_and_next_arg() {
        assert_eq!(redact_arg("--token=abc"), "--token=***");
        let out = redact_cmdline(&args(&["cli", "--api-key", "abc", "--port", "3000"]));
        assert_eq!(out, args(&["cli", "--api-key", "***", "--port", "3000"]));
    }

    #[test]
    fn masks_url_credentials() {
        assert_eq!(
            redact_arg("postgres://user:pw@localhost:5432/db"),
            "postgres://user:***@localhost:5432/db"
        );
        assert_eq!(
            redact_arg("http://localhost:3000/a@b"),
            "http://localhost:3000/a@b"
        );
    }

    #[test]
    fn masks_bearer_tokens() {
        assert_eq!(redact_arg("Bearer eyJ"), "Bearer ***");
        let out = redact_cmdline(&args(&["curl", "-H", "Bearer", "eyJ"]));
        assert_eq!(out[3], "***");
    }

    #[test]
    fn long_arguments_cut_on_a_char_boundary() {
        let arg = format!("{}ş{}", "a".repeat(511), "b".repeat(10));
        assert_eq!(redact_arg(&arg), arg);
    }

    #[test]
    fn redacts_free_text_and_keeps_layout() {
        let text = "Run it with\n  API_KEY=abc123 and `--token xyz`.\nKey: \"sk-ant-api03-abcdefghijklmnopqrstuv\", then curl -H Bearer eyJhbGci postgres://u:pw@db/x\n\tdone";
        let out = redact_text(text);
        assert_eq!(
            out,
            "Run it with\n  API_KEY=*** and `--token ***`.\nKey: \"***\", then curl -H Bearer *** postgres://u:***@db/x\n\tdone"
        );
        assert_eq!(
            redact_text("plain words, PORT=3000."),
            "plain words, PORT=3000."
        );
        assert_eq!(
            redact_text("şirket için ghp_short"),
            "şirket için ghp_short"
        );
    }

    #[test]
    fn strips_control_characters() {
        assert_eq!(strip_control("evil\r\nname\x1b[31m"), "evilname[31m");
    }

    #[test]
    fn control_to_space_keeps_the_text_on_one_line_without_gluing_it() {
        assert_eq!(
            control_to_space("note\nghp_abcdef\tend\u{9b}"),
            "note ghp_abcdef end "
        );
        // Masking after this conversion sees the token that `strip_control` hid.
        assert_ne!(
            strip_control("note\nghp_x"),
            control_to_space("note\nghp_x")
        );
    }

    #[test]
    fn strips_control_characters_on_all_redact_arg_paths() {
        assert_eq!(redact_arg("API_KEY\x1b[31m=secret\r\n"), "API_KEY[31m=***");
        assert_eq!(
            redact_arg("postgres://user\r:pw@host/db\x1b[31m"),
            "postgres://user:***@host/db[31m"
        );
        assert_eq!(
            redact_arg("Authorization\r: Bearer eyJ\n"),
            "Authorization: Bearer ***"
        );
    }

    #[test]
    fn masks_shell_prefixed_and_header_style_secrets() {
        // From the review table: each of these is masked on main and leaked here.
        assert_eq!(
            redact_arg("export GITHUB_TOKEN=abc123 && run"),
            "export GITHUB_TOKEN=***"
        );
        assert_eq!(
            redact_arg("postgres://u:pa#ss@host/db"),
            "postgres://u:***@host/db"
        );
        assert_eq!(
            redact_arg("postgres://u:pa?ss@host/db"),
            "postgres://u:***@host/db"
        );
        // A Bearer token that ends in `=` keeps its mask.
        assert_eq!(
            redact_arg("Authorization: Bearer abc=="),
            "Authorization: Bearer ***"
        );
        // A URL whose path simply contains `@` is untouched (the false positive fix).
        assert_eq!(
            redact_arg("https://github.com/@org/pkg"),
            "https://github.com/@org/pkg"
        );
        assert_eq!(redact_arg("/@org/pkg"), "/@org/pkg");
        // An uncounted word before `=`, not a shell keyword, is left alone.
        assert_eq!(redact_arg("the token=x story"), "the token=x story");
        assert_eq!(redact_arg("make TOKEN=x"), "make TOKEN=x");
    }

    #[test]
    fn masks_url_passwords_containing_at_and_ignores_query_at() {
        assert_eq!(
            redact_arg("postgres://u:p@ss@host/db"),
            "postgres://u:***@host/db"
        );
        assert_eq!(
            redact_arg("postgres://u:p@ss@host:5432/db?email=a@b.com"),
            "postgres://u:***@host:5432/db?email=a@b.com"
        );
        // A `user:pass@` shape after the host is masked too: the authority runs to the
        // first `/` only, because a raw `#` or `?` in a password must not end it, so
        // these are over-masked on purpose (a query string is not worth a leak).
        assert_eq!(
            redact_arg("https://example.com?email=a:b@c.com"),
            "https://example.com?email=a:***@c.com"
        );
        assert_eq!(
            redact_arg("https://example.com#frag:a@b"),
            "https://example.com#frag:***@b"
        );
    }

    #[test]
    fn masks_case_insensitive_bearer_headers_and_positional_tokens() {
        assert_eq!(redact_arg("bearer eyJabc"), "bearer ***");
        assert_eq!(
            redact_arg("Authorization: Bearer eyJhbGciOi==\n"),
            "Authorization: Bearer ***"
        );
        assert_eq!(
            redact_arg("authorization: bearer eyJ123"),
            "authorization: bearer ***"
        );
        let out = redact_cmdline(&args(&[
            "curl",
            "-H",
            "Authorization: Bearer eyJsecret==",
            "-H",
            "bearer",
            "eyJnext",
            "sk-ant-api03-abcdefghijklmnopqrstuv",
        ]));
        assert_eq!(
            out,
            args(&[
                "curl",
                "-H",
                "Authorization: Bearer ***",
                "-H",
                "bearer",
                "***",
                "***",
            ])
        );
    }
}
