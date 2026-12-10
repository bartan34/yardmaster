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

/// `NAME=value` or `--name=value` whose name reads as a credential: where its `=` is.
fn sensitive_assignment(word: &str) -> Option<usize> {
    let eq = word.find('=')?;
    let name = word[..eq].trim_start_matches('-');
    (!name.is_empty() && key_is_sensitive(name)).then_some(eq)
}

/// Whether `core` (a word without its punctuation) names a header whose whole value is a
/// credential, so the rest of the line is masked (`Cookie: a=1; session=…`).
fn is_secret_header(core: &str) -> bool {
    core.eq_ignore_ascii_case("cookie") || core.eq_ignore_ascii_case("set-cookie")
}

/// Whether `core` names a header whose value is a credential: a cookie, or a name that
/// reads as one (`Authorization`, `Proxy-Authorization`, `X-Api-Key`, `X-Auth-Token`).
fn is_credential_header(core: &str) -> bool {
    is_secret_header(core) || key_is_sensitive(core)
}

/// `Name:value` whose name is a credential header (`Cookie:sid=…`, `X-Api-Key:abc==`):
/// where its colon is. The name holds only header characters, so `--token=a:b` stays an
/// assignment and `https://…` a URL.
fn header_prefix(word: &str) -> Option<usize> {
    let colon = word.find(':')?;
    let name = &word[..colon];
    (!name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && is_credential_header(name))
    .then_some(colon)
}

/// An HTTP authentication scheme, kept in front of the masked credential
/// (`Authorization: Basic ***`).
fn is_auth_scheme(core: &str) -> bool {
    ["bearer", "basic", "digest", "negotiate", "ntlm"]
        .iter()
        .any(|s| core.eq_ignore_ascii_case(s))
}

/// Redact one argument (`KEY=value`, `--flag=value`, `Bearer` tokens, URL credentials).
/// An argument with spaces is a shell string or a header (`sh -c "cd app &&
/// GITHUB_TOKEN=… npm start"`, `Authorization: Bearer …`, `Cookie: …`): each of its
/// words is redacted, and everything after a sensitive `NAME=` is masked, because a
/// quoted value may run over several words. Control characters are always stripped.
#[must_use]
pub fn redact_arg(arg: &str) -> String {
    let cleaned = strip_control(arg);
    if cleaned.contains(char::is_whitespace) {
        return redact_words(&cleaned, true);
    }
    redact_word(&cleaned)
}

/// [`redact_arg`] for a single word (no whitespace).
fn redact_word(cleaned: &str) -> String {
    let inspect = &cleaned[..floor_char_boundary(cleaned, MAX_INSPECT)];
    // A header with no space after its colon (`Cookie:sid=…`, `X-Api-Key:abc==`), before
    // assignments: its value may hold `=` (base64 padding, cookies).
    if let Some(colon) = header_prefix(inspect).filter(|&c| c + 1 < inspect.len()) {
        return format!("{}:{MASK}", &inspect[..colon]);
    }
    if let Some(eq) = sensitive_assignment(inspect) {
        return format!("{}={MASK}", &inspect[..eq]);
    }
    if let Some(redacted) = redact_url_credentials(inspect) {
        return redacted;
    }
    cleaned.to_owned()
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
/// flag or `Bearer` is masked, the rest of a `Cookie:` line is masked, and words in a
/// well-known credential format (`sk-…`, `ghp_…`, `AKIA…`) are masked. Quotes and
/// trailing punctuation around a word are kept. Control characters other than newlines
/// and tabs are removed.
///
/// This is a best-effort filter for sharing, not a guarantee: secrets in unusual
/// shapes pass through.
#[must_use]
pub fn redact_text(text: &str) -> String {
    redact_words(text, false)
}

/// The word loop behind [`redact_text`] and a multi-word [`redact_arg`]. `shell`: the
/// text is one argument, so a sensitive `NAME=` masks everything after it.
fn redact_words(text: &str, shell: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut mask_next = false;
    let mut mask_line = false;
    // The quote a masked header opened with (`-H 'Cookie: …'`): masking ends at its
    // closing twin only, not at a quote inside the value (`a="one"`).
    let mut quote: Option<char> = None;
    let mut rest = text;
    while !rest.is_empty() {
        let ws = rest.len() - rest.trim_start().len();
        for c in rest[..ws].chars() {
            if c == '\n' {
                mask_line = false;
                mask_next = false;
                quote = None;
            }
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
        let masking = mask_next || mask_line;
        if masking && is_auth_scheme(core) {
            // `Authorization: Basic …`: the scheme stays, the credential after it goes.
            out.push_str(core);
        } else if masking && !core.is_empty() {
            out.push_str(MASK);
            mask_next = false;
        } else if let Some(colon) = header_prefix(core) {
            // `Authorization:Basic …`, `Cookie:sid=a;`: the name and its first value share
            // the word, so the header starts here.
            let (name, value) = (&core[..=colon], &core[colon + 1..]);
            out.push_str(name);
            quote = opening_quote(head);
            mask_line = shell || is_secret_header(&name[..colon]);
            if is_auth_scheme(value) {
                out.push_str(value);
                mask_next = true;
            } else if !value.is_empty() {
                out.push_str(MASK);
            } else {
                mask_next = true;
            }
        } else if looks_like_token(core) {
            out.push_str(MASK);
        } else if let Some(eq) = sensitive_assignment(core).filter(|_| shell) {
            // A quoted value may run over several words: nothing after the name stays.
            out.push_str(&core[..eq]);
            out.push('=');
            out.push_str(MASK);
            return out;
        } else {
            let is_flag = core.starts_with('-') && !core.contains('=');
            if (is_flag && key_is_sensitive(core.trim_start_matches('-')))
                || core.eq_ignore_ascii_case("bearer")
            {
                mask_next = true;
            }
            if tail.starts_with(':') && is_credential_header(core) {
                // In a shell string or for a cookie, the whole value goes; in free text
                // (`Token: see the docs`) only the next word, which keeps prose readable.
                if shell || is_secret_header(core) {
                    mask_line = true;
                } else {
                    mask_next = true;
                }
                quote = opening_quote(head);
            }
            out.push_str(&redact_word(core));
        }
        // A quoted header (`-H 'Cookie: a=b' && next`) ends at its closing quote.
        if (masking || mask_line || mask_next) && quote.is_some_and(|q| closes(word, core_end, q)) {
            mask_line = false;
            mask_next = false;
            quote = None;
        }
        out.push_str(&strip_control(tail));
    }
    out
}

/// The quote a word opens with, the innermost one (`"'Cookie:` → `'`).
fn opening_quote(head: &str) -> Option<char> {
    head.chars().rev().find(|c| matches!(c, '"' | '\'' | '`'))
}

/// Whether `word`'s tail (from `tail_start`) holds `quote` not escaped by a backslash.
fn closes(word: &str, tail_start: usize, quote: char) -> bool {
    word[tail_start..]
        .char_indices()
        .any(|(i, c)| c == quote && !word[..tail_start + i].ends_with('\\'))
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
        // Any word of a shell string counts, not only after `export` and friends.
        assert_eq!(redact_arg("make TOKEN=x"), "make TOKEN=***");
        assert_eq!(redact_arg("the token=x story"), "the token=***");
    }

    #[test]
    fn masks_a_header_value_with_padding_inner_quotes_or_no_space() {
        assert_eq!(redact_arg("X-Api-Key:dXNlcjpwYXNz=="), "X-Api-Key:***");
        assert_eq!(
            redact_text("X-Api-Key:dXNlcjpwYXNz== ok"),
            "X-Api-Key:*** ok"
        );
        assert_eq!(
            redact_arg("Authorization:Basic dXNlcjpwYXNz"),
            "Authorization:Basic ***"
        );
        assert_eq!(
            redact_arg("Cookie:sid=first; session=secondsecret"),
            "Cookie:***; ***"
        );
        assert_eq!(
            redact_text("Authorization:Bearer abc then more"),
            "Authorization:Bearer *** then more"
        );
        // A quote inside the value does not end the header; its closing twin does.
        assert_eq!(
            redact_arg("curl -H 'Cookie: a=\"one\"; sid=topsecret' https://example.test"),
            "curl -H 'Cookie: ***\"; ***' https://example.test"
        );
        assert_eq!(
            redact_arg(r#"curl -H "Cookie: a=\"one\"; sid=topsecret" https://example.test"#),
            r#"curl -H "Cookie: ***"; ***" https://example.test"#
        );
        assert_eq!(
            redact_arg("curl -H 'Cookie:sid=x' https://example.test"),
            "curl -H 'Cookie:***' https://example.test"
        );
        // Assignments and URLs keep their own handling.
        assert_eq!(redact_arg("--token=a:b"), "--token=***");
        assert_eq!(
            redact_arg("https://auth.example.com/login"),
            "https://auth.example.com/login"
        );
    }

    #[test]
    fn masks_every_word_of_a_shell_string_or_header() {
        assert_eq!(
            redact_arg("cd app && GITHUB_TOKEN=ghx123 npm start"),
            "cd app && GITHUB_TOKEN=***"
        );
        assert_eq!(
            redact_arg("env API_KEY=abc node server.js"),
            "env API_KEY=***"
        );
        assert_eq!(
            redact_arg("export API_KEY=\"a b c\"; node server.js"),
            "export API_KEY=***"
        );
        // A Bearer token before the assignment does not end the scan.
        assert_eq!(
            redact_arg("curl -H 'Authorization: Bearer abc' && GITHUB_TOKEN=xyz run"),
            "curl -H 'Authorization: Bearer ***' && GITHUB_TOKEN=***"
        );
        assert_eq!(
            redact_arg("GITHUB_TOKEN=xyz curl -H 'Authorization: Bearer abc'"),
            "GITHUB_TOKEN=***"
        );
        // A cookie header is a credential whatever its names are.
        assert_eq!(redact_arg("Cookie: auth_token=secret"), "Cookie: ***");
        assert_eq!(
            redact_arg("cookie: theme=dark; sid=abc123"),
            "cookie: ***; ***"
        );
        let out = redact_cmdline(&args(&["curl", "-H", "Cookie: sid=abc", "https://x.test"]));
        assert_eq!(out, args(&["curl", "-H", "Cookie: ***", "https://x.test"]));
        // Free text masks the rest of a cookie line only, and keeps other assignments' words.
        assert_eq!(
            redact_text("Cookie: sid=abc; a=b\nnext line"),
            "Cookie: ***; ***\nnext line"
        );
        assert_eq!(redact_text("API_KEY=abc and more"), "API_KEY=*** and more");
        // Other credential headers, with or without a space after the colon.
        assert_eq!(
            redact_arg("Authorization: Basic dXNlcjpwYXNz"),
            "Authorization: Basic ***"
        );
        assert_eq!(redact_arg("X-Api-Key: abc123"), "X-Api-Key: ***");
        assert_eq!(
            redact_arg("Proxy-Authorization: Basic dXNlcjpwYXNz"),
            "Proxy-Authorization: Basic ***"
        );
        assert_eq!(redact_arg("Cookie:\nsession=abc"), "Cookie:***");
        assert_eq!(redact_arg("X-Api-Key:abc123"), "X-Api-Key:***");
        assert_eq!(
            redact_text("Authorization: Basic dXNlcjpwYXNz then more"),
            "Authorization: Basic *** then more"
        );
        // URLs are not headers.
        assert_eq!(
            redact_arg("https://auth.example.com/login"),
            "https://auth.example.com/login"
        );
        // Harmless shell strings are untouched.
        assert_eq!(
            redact_arg("npm run dev -- --port 3000"),
            "npm run dev -- --port 3000"
        );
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
