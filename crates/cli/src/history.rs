//! `yardmaster search` and `yardmaster export`: find a past conversation and take it with you.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{bail, Context};
use yardmaster_agents::export::ExportOptions;
use yardmaster_agents::hygiene::mask_secrets;
use yardmaster_agents::transcript::{self, Entry};
use yardmaster_agents::{search as search_sessions, SearchOptions, Session, Snippet, Speaker};
use yardmaster_core::redact::{control_to_space, redact_text, strip_control};

use super::{human_bytes, human_uptime, plural, reclaim::resolve_ids, truncate, ui, CliAgent};

fn clean_secret(text: &str) -> String {
    // Control characters become spaces before masking: deleting them glues a token on
    // its own line to the previous word, and the detector no longer sees it.
    strip_control(&mask_secrets(&control_to_space(text)))
}

/// A snippet with every credential masked. Its three parts are masked apart, which keeps
/// the match highlighted. A search query that lands inside a credential (`"sk-ant"`,
/// `"qrst"`) splits it across `before`, `matched`, and `after`: no part alone may look
/// like one, or one part may and its mask hides the prefix the rest needs, and the
/// whole text may see what the parts miss or miss what they see. So the original text
/// is masked whole as well, and the parts are kept only when both agree. Otherwise the
/// snippet comes back whole in `before`, without a highlight, with every word that
/// crosses a part boundary masked too.
fn redact_snippet(s: &Snippet) -> Snippet {
    let before = clean_secret(&s.before);
    let matched = clean_secret(&s.matched);
    let after = clean_secret(&s.after);
    let original = format!("{}{}{}", s.before, s.matched, s.after);
    if clean_secret(&original) == format!("{before}{matched}{after}") {
        return Snippet {
            speaker: s.speaker,
            at: s.at.clone(),
            before,
            matched,
            after,
        };
    }
    let cuts = [s.before.len(), s.before.len() + s.matched.len()];
    Snippet {
        speaker: s.speaker,
        at: s.at.clone(),
        before: clean_secret(&mask_words_across(&original, &cuts)),
        matched: String::new(),
        after: String::new(),
    }
}

/// `text` with every whitespace-separated word that has a byte offset from `cuts`
/// strictly inside it replaced by `***`.
fn mask_words_across(text: &str, cuts: &[usize]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut start = None;
    let flush = |out: &mut String, from: usize, to: usize| {
        if cuts.iter().any(|&c| from < c && c < to) {
            out.push_str("***");
        } else {
            out.push_str(&text[from..to]);
        }
    };
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            if let Some(from) = start.take() {
                flush(&mut out, from, i);
            }
            out.push(c);
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(from) = start {
        flush(&mut out, from, text.len());
    }
    out
}

pub(crate) fn search(
    json: bool,
    query: &[String],
    agent: Option<CliAgent>,
    limit: usize,
) -> anyhow::Result<()> {
    let query = query.join(" ");
    if query.trim().chars().count() < 2 {
        bail!("give at least 2 characters to search for");
    }
    let mut scan = yardmaster_agents::scan_all();
    if let Some(filter) = agent {
        scan.sessions.retain(|s| filter.matches(&s.agent));
    }
    let started = Instant::now();
    let result = search_sessions(&scan.sessions, &query, SearchOptions { limit, snippets: 3 });
    let elapsed = started.elapsed();

    if json {
        let hits: Vec<serde_json::Value> = result
            .hits
            .iter()
            .map(|h| {
                let s = &scan.sessions[h.index];
                let snippets: Vec<Snippet> = h.snippets.iter().map(redact_snippet).collect();
                serde_json::json!({
                    "agent": s.agent,
                    "id": s.id,
                    "title": s.title.as_deref().map(clean_secret),
                    "first_prompt": s.first_prompt.as_deref().map(clean_secret),
                    "cwd": s.cwd,
                    "modified_ms": s.modified_ms,
                    "matches": h.matches,
                    "snippets": snippets,
                })
            })
            .collect();
        let out = serde_json::json!({
            "query": query,
            "total": result.total,
            "bytes_searched": result.bytes,
            "unreadable": result.unreadable,
            "hits": hits,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    let searched = format!(
        "searched {} in {:.2} s",
        human_bytes(result.bytes),
        elapsed.as_secs_f64()
    );
    if result.total == 0 {
        println!(
            "No conversation mentions \"{}\" ({searched}).",
            strip_control(&query)
        );
    } else {
        println!(
            "{} {} \"{}\" ({searched}){}",
            plural(result.total, "session", "sessions"),
            if result.total == 1 {
                "mentions"
            } else {
                "mention"
            },
            strip_control(&query),
            if result.hits.len() < result.total {
                format!(", newest {} shown", result.hits.len())
            } else {
                String::new()
            }
        );
        let bold = ui::color_enabled();
        for hit in &result.hits {
            let s = &scan.sessions[hit.index];
            println!();
            println!("{}", heading(s, hit.matches));
            for snippet in &hit.snippets {
                println!("  {}", snippet_line(s, &redact_snippet(snippet), bold));
            }
        }
        println!();
        println!("Open one with `yardmaster export <id>`.");
    }
    if result.unreadable > 0 {
        eprintln!(
            "note: {} could not be read",
            plural(result.unreadable, "transcript", "transcripts")
        );
    }
    Ok(())
}

/// `Claude Code · yardmaster · Health endpoint · 3 days ago · 4 matches · 1a2b3c4d`
fn heading(s: &Session, matches: u32) -> String {
    let mut parts = vec![s.agent.label()];
    if let Some(project) = s.cwd.as_deref().and_then(std::path::Path::file_name) {
        parts.push(project.to_string_lossy().into_owned());
    }
    let title = s
        .title
        .as_deref()
        .map(clean_secret)
        .or_else(|| {
            s.first_prompt
                .as_deref()
                .map(|p| format!("\"{}\"", clean_secret(p)))
        })
        .unwrap_or_else(|| "Untitled".to_owned());
    parts.push(truncate(&title, 60));
    if let Some(ms) = s.modified_ms {
        parts.push(format!("{} ago", human_uptime(ms / 1000)));
    }
    parts.push(plural(matches as usize, "match", "matches"));
    parts.push(s.id.chars().take(8).collect());
    parts.join(" · ")
}

fn snippet_line(s: &Session, snippet: &Snippet, bold: bool) -> String {
    let who = match snippet.speaker {
        Speaker::User => "You".to_owned(),
        Speaker::Assistant => s.agent.label(),
    };
    let matched = strip_control(&snippet.matched);
    let matched = if matched.is_empty() {
        String::new()
    } else if bold {
        ui::paint(ui::Tone::Bold, &matched)
    } else {
        format!("[{matched}]")
    };
    format!(
        "{who}: {}{matched}{}",
        strip_control(&snippet.before),
        strip_control(&snippet.after)
    )
}

fn export_json_value(
    session: &Session,
    mut entries: Vec<Entry>,
    redact: bool,
) -> serde_json::Value {
    let mut session = session.clone();
    if redact {
        session.title = session.title.as_deref().map(clean_secret);
        session.first_prompt = session.first_prompt.as_deref().map(clean_secret);
        for entry in &mut entries {
            match entry {
                Entry::Message { text, .. } => *text = mask_secrets(&redact_text(text)),
                Entry::Tool { detail, .. } => {
                    *detail = detail.as_deref().map(|d| mask_secrets(&redact_text(d)));
                }
            }
        }
    }
    serde_json::json!({
        "session": session,
        "redacted": redact,
        "entries": entries,
    })
}

pub(crate) fn export(
    json: bool,
    session: &str,
    output: Option<PathBuf>,
    no_redact: bool,
) -> anyhow::Result<()> {
    let scan = yardmaster_agents::scan_all();
    let ids = resolve_ids(&scan.sessions, &[session.to_owned()])?;
    let Some(session) = scan.sessions.iter().find(|s| Some(&s.id) == ids.first()) else {
        bail!("no stored session matches '{session}'");
    };
    let options = ExportOptions { redact: !no_redact };
    let text = if json {
        let entries = transcript::read(session)?;
        let mut out =
            serde_json::to_string_pretty(&export_json_value(session, entries, options.redact))?;
        out.push('\n');
        out
    } else {
        yardmaster_agents::session_markdown(session, options)?
    };

    match output {
        None => {
            std::io::stdout().write_all(text.as_bytes())?;
        }
        Some(path) => {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .with_context(|| {
                    format!("cannot create {} (it is never overwritten)", path.display())
                })?;
            file.write_all(text.as_bytes())?;
            eprintln!(
                "Wrote {} to {}{}",
                human_bytes(text.len() as u64),
                path.display(),
                if options.redact {
                    ". Secrets in common formats are masked; check before sharing."
                } else {
                    ". Not redacted: it may contain secrets."
                }
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use yardmaster_core::Agent;

    use super::*;

    #[test]
    fn redact_snippet_masks_boundary_split_credentials() {
        let split = Snippet {
            speaker: Speaker::User,
            at: None,
            before: "use key ".into(),
            matched: "ghp_".into(),
            after: "abcdefghijklmnopqrstuvwxyz0123456789\u{1b}[31m now".into(),
        };
        let clean = redact_snippet(&split);
        let combined = format!("{}{}{}", clean.before, clean.matched, clean.after);
        assert!(!combined.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
        assert!(!combined.contains("abcdefghijklmnopqrstuvwxyz0123456789"));
        assert!(!combined.contains('\u{1b}'));

        let intact = Snippet {
            speaker: Speaker::Assistant,
            at: None,
            before: "check ".into(),
            matched: "database".into(),
            after: " settings".into(),
        };
        let kept = redact_snippet(&intact);
        assert_eq!(kept.before, "check ");
        assert_eq!(kept.matched, "database");
        assert_eq!(kept.after, " settings");
    }

    #[test]
    fn redact_snippet_masks_a_split_credential_even_when_the_parts_mask_more() {
        // The match masks a second credential on its own (`sk-…` glued to `é` is not one
        // in the joined text), so counting masks would pick the parts and leak `ghp_…`.
        let token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
        let snippet = Snippet {
            speaker: Speaker::User,
            at: None,
            before: "use ghp_abcdefghij".into(),
            matched: "klmnopqrstuvwxyz0123456789 sk-ant-api03-abcdefghijklmnopqrstuv".into(),
            after: "\u{e9} now".into(),
        };
        let clean = redact_snippet(&snippet);
        let combined = format!("{}{}{}", clean.before, clean.matched, clean.after);
        assert!(!combined.contains(token));
        assert!(!combined.contains("klmnopqrstuvwxyz0123456789"));
        assert!(!combined.contains("sk-ant-api03-abcdefghijklmnopqrstuv"));
    }

    #[test]
    fn redact_snippet_masks_a_credential_whose_prefix_the_parts_hide() {
        // Searching `qrst` inside a token: `before` masks on its own (`ghp_abc…`), which
        // hides the prefix, and `after` alone does not look like a credential.
        let snippet = Snippet {
            speaker: Speaker::User,
            at: None,
            before: "use ghp_abcdefghijklmnop".into(),
            matched: "qrst".into(),
            after: "uvwxyz0123456789 now".into(),
        };
        let clean = redact_snippet(&snippet);
        let combined = format!("{}{}{}", clean.before, clean.matched, clean.after);
        assert!(!combined.contains("uvwxyz0123456789"));
        assert!(!combined.contains("qrst"));
        assert!(combined.starts_with("use "));
    }

    #[test]
    fn heading_and_export_json_redact_title_and_first_prompt() {
        let token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
        let mut s = Session::new(Agent::Codex, "sess-12345678".into(), PathBuf::from("/t"));
        s.title = Some(format!("debug {token}\u{1b}[31m"));
        s.first_prompt = Some(format!("use {token}"));

        let head = heading(&s, 2);
        assert!(!head.contains(token), "{head}");
        assert!(!head.contains('\u{1b}'));

        let redacted = export_json_value(&s, Vec::new(), true);
        let json_str = serde_json::to_string(&redacted).unwrap();
        assert!(!json_str.contains(token), "{json_str}");
        assert!(!json_str.contains('\u{1b}'));

        let unredacted = export_json_value(&s, Vec::new(), false);
        assert!(unredacted["session"]["title"]
            .as_str()
            .unwrap()
            .contains(token));
    }

    fn session() -> Session {
        let mut s = Session::new(
            Agent::ClaudeCode,
            "1a2b3c4d5e6f".into(),
            PathBuf::from("/tmp/transcript.jsonl"),
        );
        s.cwd = Some(PathBuf::from("/home/example/yardmaster"));
        s
    }

    #[test]
    fn heading_joins_agent_project_title_and_match_count() {
        let mut s = session();
        s.title = Some("Health endpoint".into());
        assert_eq!(
            heading(&s, 4),
            "Claude Code \u{b7} yardmaster \u{b7} Health endpoint \u{b7} 4 matches \u{b7} 1a2b3c4d"
        );
        assert!(heading(&s, 1).contains("1 match \u{b7}"));
    }

    #[test]
    fn heading_falls_back_to_quoted_first_prompt_then_untitled() {
        let mut s = session();
        s.first_prompt = Some("fix the build".into());
        assert!(
            heading(&s, 2).contains("\"fix the build\""),
            "{}",
            heading(&s, 2)
        );

        s.first_prompt = None;
        assert!(heading(&s, 2).contains("Untitled"), "{}", heading(&s, 2));
    }

    #[test]
    fn heading_shortens_long_titles() {
        let mut s = session();
        s.title = Some("a".repeat(100));
        let head = heading(&s, 1);
        assert!(
            head.contains(&format!("{} \u{2026}", "a".repeat(59))) || head.contains('\u{2026}'),
            "{head}"
        );
        assert!(!head.contains(&"a".repeat(61)), "{head}");
    }

    #[test]
    fn snippet_line_brackets_match_when_not_bold_and_strips_controls() {
        let s = session();
        let snippet = Snippet {
            speaker: Speaker::User,
            at: None,
            before: "the \u{1b}[31mquick ".into(),
            matched: "brown\u{7}".into(),
            after: " fox".into(),
        };
        let line = snippet_line(&s, &snippet, false);
        assert_eq!(line, "You: the [31mquick [brown] fox");
        assert!(!line.contains('\u{1b}'));
        assert!(!line.contains('\u{7}'));

        let assistant = Snippet {
            speaker: Speaker::Assistant,
            ..snippet
        };
        assert!(snippet_line(&s, &assistant, false).starts_with("Claude Code: "));
    }

    #[test]
    fn redact_snippet_masks_a_credential_in_each_part() {
        // Hand-written fake credential-shaped values only.
        let fake = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
        for snippet in [
            Snippet {
                speaker: Speaker::User,
                at: None,
                before: format!("key {fake} "),
                matched: "here".into(),
                after: " now".into(),
            },
            Snippet {
                speaker: Speaker::User,
                at: None,
                before: "key ".into(),
                matched: fake.into(),
                after: " now".into(),
            },
            Snippet {
                speaker: Speaker::User,
                at: None,
                before: "key ".into(),
                matched: "here".into(),
                after: format!(" {fake} now"),
            },
        ] {
            let clean = redact_snippet(&snippet);
            let combined = format!("{}{}{}", clean.before, clean.matched, clean.after);
            assert!(!combined.contains(fake), "{combined}");
            assert!(
                !combined.contains("abcdefghijklmnopqrstuvwxyz0123456789"),
                "{combined}"
            );
        }
    }
}
