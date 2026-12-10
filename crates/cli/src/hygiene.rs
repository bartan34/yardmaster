//! `yardmaster hygiene` and `yardmaster audit`: credentials agents left behind, and what
//! one session did.

use std::time::Instant;

use anyhow::bail;
use clap::{Subcommand, ValueEnum};
use comfy_table::{Cell, CellAlignment};
use yardmaster_agents::hygiene::{
    audit as audit_session, risk_feed_for, scan_secrets, Audit, Confidence, RiskFeed, RiskOptions,
    SecretGroup, SecretOptions, SecretReport,
};
use yardmaster_agents::usage::local_format;

use super::ui::{self, Tone};
use super::{config::tilde, plural, reclaim::resolve_ids, truncate, CliAgent};

mod since_last;
use since_last::SinceLast;

/// What `yardmaster hygiene` scans.
#[derive(Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum Scope {
    /// Sessions and the agents' config files.
    #[default]
    All,
    /// Only the stored sessions.
    SessionsOnly,
    /// Only the config files.
    ConfigOnly,
}

impl Scope {
    pub(crate) fn from_flags(sessions_only: bool, config_only: bool) -> Self {
        if sessions_only {
            Self::SessionsOnly
        } else if config_only {
            Self::ConfigOnly
        } else {
            Self::All
        }
    }
}

pub(crate) fn secrets(
    json: bool,
    agent: Option<CliAgent>,
    what: Scope,
    limit: usize,
    all: bool,
    since_last: bool,
) -> anyhow::Result<()> {
    let mut scan = yardmaster_agents::scan_all();
    if let Some(filter) = agent {
        scan.sessions.retain(|s| filter.matches(&s.agent));
    }
    let files = if what == Scope::SessionsOnly {
        Vec::new()
    } else {
        yardmaster_agents::inventory_for(&scan.sessions)
            .map(|inv| inv.sources.iter().map(|s| s.path.clone()).collect())
            .unwrap_or_default()
    };
    let sessions: &[_] = if what == Scope::ConfigOnly {
        &[]
    } else {
        &scan.sessions
    };
    let started = Instant::now();
    let report = scan_secrets(
        sessions,
        &SecretOptions {
            files,
            ..SecretOptions::default()
        },
    );
    let elapsed = started.elapsed();
    // Read only: this scan is never recorded, so the app's baseline stays put.
    let since = since_last.then(|| SinceLast::load(&report));
    let found_high = report.groups.iter().enumerate().any(|(i, g)| {
        g.confidence == Confidence::High && since.as_ref().is_none_or(|s| s.counts(i))
    });

    if json {
        let value = match &since {
            Some(since) => since.json(&report)?,
            None => serde_json::to_value(&report)?,
        };
        println!("{}", serde_json::to_string_pretty(&value)?);
    } else {
        print_report(&report, elapsed.as_secs_f64(), limit, all, since.as_ref());
        for note in scan.notes.iter().chain(&report.notes) {
            eprintln!("note: {note}");
        }
    }
    if found_high {
        std::process::exit(2);
    }
    Ok(())
}

/// `yardmaster hygiene <action>`.
#[derive(Subcommand)]
pub(crate) enum HygieneAction {
    /// Risky actions across every agent and session: deletes, root, pipes to a shell,
    /// force pushes, secrets files, work outside the project
    ///
    /// Read from the same audit as `yardmaster audit`, newest first; the same action
    /// in one session is listed once with a count. Commands are masked.
    Risks {
        /// The window in days (0: every session on disk)
        #[arg(long, default_value_t = 7)]
        days: u32,
        /// Only this agent's sessions
        #[arg(long, value_enum)]
        agent: Option<CliAgent>,
        /// Show at most this many rows (0 shows all)
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
}

pub(crate) fn risks(
    json: bool,
    days: u32,
    agent: Option<CliAgent>,
    limit: usize,
) -> anyhow::Result<()> {
    let mut scan = yardmaster_agents::scan_all();
    if let Some(filter) = agent {
        scan.sessions.retain(|s| filter.matches(&s.agent));
    }
    let now = super::usage::now_ms();
    let since_ms = (days > 0).then(|| now.saturating_sub(u64::from(days) * 86_400_000));
    let started = Instant::now();
    let feed = risk_feed_for(
        &scan.sessions,
        &RiskOptions {
            since_ms,
            limit,
            ..RiskOptions::default()
        },
    );
    if json {
        let rows: Vec<serde_json::Value> = feed
            .rows
            .iter()
            .filter_map(|r| {
                let s = scan.sessions.get(r.session)?;
                Some(serde_json::json!({
                    "agent": r.agent,
                    "session_id": s.id,
                    "cwd": r.cwd,
                    "index": r.index,
                    "at_ms": r.at_ms,
                    "timed": r.timed,
                    "kind": r.kind,
                    "tool": r.tool,
                    "detail": r.detail,
                    "risks": r.risks,
                    "count": r.count,
                }))
            })
            .collect();
        let out = serde_json::json!({
            "days": days,
            "total": feed.total,
            "actions": feed.actions,
            "sessions": feed.sessions,
            "scanned": feed.scanned,
            "unreadable": feed.unreadable,
            "by_risk": feed.by_risk,
            "by_agent": feed.by_agent,
            "by_project": feed.by_project,
            "rows": rows,
            "notes": feed.notes,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    print_risks(&feed, &scan.sessions, days, started.elapsed().as_secs_f64());
    for note in scan.notes.iter().chain(&feed.notes) {
        eprintln!("note: {note}");
    }
    Ok(())
}

fn print_risks(feed: &RiskFeed, sessions: &[yardmaster_agents::Session], days: u32, seconds: f64) {
    let window = match days {
        0 => "on disk".to_owned(),
        1 => "in the last day".to_owned(),
        n => format!("in the last {n} days"),
    };
    println!(
        "{} in {} {window} · {} read · {seconds:.1} s",
        plural(feed.actions as usize, "risky action", "risky actions"),
        plural(feed.sessions, "session", "sessions"),
        plural(feed.scanned + feed.unreadable, "session", "sessions"),
    );
    if feed.rows.is_empty() {
        println!("Nothing in this window was flagged.");
        return;
    }
    let by_risk = feed
        .by_risk
        .iter()
        .map(|c| format!("{} {}", c.risk.label(), c.count))
        .collect::<Vec<_>>()
        .join(" · ");
    println!("{by_risk}");
    let home = yardmaster_agents::paths::home();
    let home = home.as_deref();
    let mut table = ui::table();
    table.set_header(["WHEN", "AGENT", "PROJECT", "WHY", "ACTION", "SESSION"]);
    for r in &feed.rows {
        let when = match r.at_ms {
            Some(ms) if r.timed => local_format(ms, "%a %-d %b %H:%M"),
            Some(ms) => local_format(ms, "%a %-d %b"),
            None => String::new(),
        };
        let project = r
            .cwd
            .as_deref()
            .map_or_else(String::new, |c| truncate(&tilde(c, home), 30));
        let why = r
            .risks
            .iter()
            .map(|k| k.label())
            .collect::<Vec<_>>()
            .join(", ");
        let detail = yardmaster_core::redact::strip_control(r.detail.as_deref().unwrap_or(&r.tool));
        let action = if r.count > 1 {
            format!("{}× {detail}", r.count)
        } else {
            detail
        };
        let session = sessions.get(r.session).map_or_else(String::new, |s| {
            format!("{}#{}", truncate(&s.id, 12), r.index)
        });
        table.add_row(vec![
            Cell::new(when),
            Cell::new(r.agent.label()),
            Cell::new(project),
            ui::cell(&why, Some(Tone::Warn)),
            Cell::new(truncate(&action, 70)),
            Cell::new(session),
        ]);
    }
    println!("{table}");
    if feed.total > feed.rows.len() {
        println!(
            "{}",
            ui::more(
                feed.total - feed.rows.len(),
                "",
                "--limit 0 shows every one"
            )
        );
    }
    println!("\n`yardmaster audit <session>` shows one session in full.");
}

fn print_report(
    report: &SecretReport,
    seconds: f64,
    limit: usize,
    all: bool,
    since: Option<&SinceLast>,
) {
    let home = yardmaster_agents::paths::home();
    let home = home.as_deref();
    println!(
        "{} in {} · {} in {} · {seconds:.1} s",
        plural(report.groups.len(), "credential", "credentials"),
        plural(report.hit_count(), "place", "places"),
        super::human_bytes(report.bytes),
        plural(report.files_scanned, "file", "files"),
    );
    if let Some(since) = since {
        println!("{}", since.sentence());
    }
    if report.groups.is_empty() {
        println!("Nothing that looks like a credential was found.");
        return;
    }
    let mut table = ui::table();
    let mut header = vec![
        "KIND",
        "WHAT",
        "SURE",
        "PLACES",
        "SESSIONS",
        "FILES",
        "FIRST SEEN",
    ];
    if since.is_some() {
        header.insert(0, "NEW");
    }
    table.set_header(header);
    for (i, g) in report.groups.iter().enumerate() {
        let first = g.hits.first().map_or_else(String::new, |h| {
            truncate(
                &format!(
                    "{} · {}:{}",
                    h.location.r#where.label(),
                    tilde(&h.location.file, home),
                    h.location.line
                ),
                60,
            )
        });
        let mut row = Vec::with_capacity(8);
        if let Some(since) = since {
            row.push(if since.is_new(i) {
                ui::cell("new", Some(Tone::Bold))
            } else {
                Cell::new("")
            });
        }
        row.extend([
            Cell::new(g.kind.label()),
            Cell::new(truncate(&what_label(g), 40)),
            ui::cell(
                confidence_label(g.confidence),
                Some(confidence_tone(g.confidence)),
            ),
            Cell::new(g.hits.len()).set_alignment(CellAlignment::Right),
            Cell::new(g.sessions).set_alignment(CellAlignment::Right),
            Cell::new(g.files).set_alignment(CellAlignment::Right),
            Cell::new(first),
        ]);
        table.add_row(row);
    }
    println!("{table}");

    let shown = if all || limit == 0 {
        report.groups.len()
    } else {
        limit
    };
    for (i, g) in report.groups.iter().enumerate().take(shown) {
        println!();
        if since.is_some_and(|s| s.is_new(i)) {
            println!("{} (new)", g.label);
        } else {
            println!("{}", g.label);
        }
        for h in g.hits.iter().take(5) {
            println!(
                "  {}  {}:{}  {}",
                h.location.r#where.label(),
                tilde(&h.location.file, home),
                h.location.line,
                truncate(&h.preview, 100)
            );
        }
        if g.hits.len() > 5 {
            println!("  {}", ui::more(g.hits.len() - 5, "", ""));
        }
    }
    if report.groups.len() > shown {
        println!(
            "\n{}",
            ui::more(report.groups.len() - shown, "", "--all shows every one")
        );
    }
    println!("\nPreviews mask the credential; nothing here is the value itself.");
}

fn what_label(g: &SecretGroup) -> String {
    match &g.key {
        Some(key) if *key != g.label => format!("{} ({key})", g.label),
        _ => g.label.clone(),
    }
}

fn confidence_tone(c: Confidence) -> Tone {
    match c {
        Confidence::High => Tone::Bad,
        Confidence::Medium => Tone::Warn,
    }
}

fn confidence_label(c: Confidence) -> &'static str {
    match c {
        Confidence::High => "high",
        Confidence::Medium => "medium",
    }
}

fn mask_clean(text: &str) -> String {
    // Control characters become spaces before masking: deleting them glues a token on
    // its own line to the previous word, and the detector no longer sees it.
    let spaced = yardmaster_core::redact::control_to_space(text);
    yardmaster_core::redact::strip_control(&yardmaster_agents::hygiene::mask_secrets(&spaced))
}

fn mask_clean_segments(text: &str) -> String {
    let masked = mask_clean(text);
    masked
        .split('/')
        .map(mask_clean)
        .collect::<Vec<_>>()
        .join("/")
}

fn sanitize_audit(audit: &mut Audit, risky_only: bool) {
    for action in &mut audit.actions {
        if let Some(detail) = &mut action.detail {
            // Per path segment as well as whole, so a credential inside a written file
            // name is masked in `target` like it is in `files_written`.
            *detail = mask_clean_segments(detail);
        }
    }
    for cmd in &mut audit.commands {
        cmd.text = mask_clean(&cmd.text);
    }
    for url in &mut audit.urls {
        *url = mask_clean_segments(url);
    }
    for path in &mut audit.files_written {
        *path = mask_clean_segments(path);
    }
    for path in &mut audit.files_read {
        *path = mask_clean_segments(path);
    }
    if risky_only {
        audit.actions.retain(|a| !a.risks.is_empty());
        // `Audit::risky` names positions in `actions`, which the retain moved; each
        // action's `index` stays its place in the session, as `audit.rs` documents.
        audit.risky = (0..audit.actions.len()).collect();
        audit.commands.clear();
        audit.files_written.clear();
        audit.files_read.clear();
        audit.urls.clear();
    }
}

pub(crate) fn audit(json: bool, session: &str, risky_only: bool) -> anyhow::Result<()> {
    let scan = yardmaster_agents::scan_all();
    let ids = resolve_ids(&scan.sessions, &[session.to_owned()])?;
    let Some(found) = scan.sessions.iter().find(|s| Some(&s.id) == ids.first()) else {
        bail!("no stored session matches '{session}'");
    };
    let mut audit = audit_session(found)?;
    sanitize_audit(&mut audit, risky_only);
    if json {
        println!("{}", serde_json::to_string_pretty(&audit)?);
        return Ok(());
    }
    let home = yardmaster_agents::paths::home();
    let home = home.as_deref();

    let mut header = vec![found.agent.label()];
    if let Some(cwd) = &found.cwd {
        header.push(tilde(cwd, home));
    }
    if let Some(text) = found.title.as_ref().or(found.first_prompt.as_ref()) {
        let text = mask_clean(text)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !text.is_empty() {
            header.push(format!("\"{}\"", truncate(&text, 60)));
        }
    }
    header.push(plural(audit.turns as usize, "turn", "turns"));
    println!("{}", header.join(" · "));
    println!("{}", counts_line(&audit));
    if let Some(resume) = yardmaster_agents::resume_command(found) {
        println!(
            "resume: {}",
            yardmaster_core::redact::strip_control(&resume)
        );
    }

    let risky: Vec<_> = audit
        .risky
        .iter()
        .filter_map(|&i| audit.actions.get(i))
        .collect();
    if !risky.is_empty() {
        println!("\nWORTH A LOOK");
        for a in risky {
            let why = a
                .risks
                .iter()
                .map(|r| r.label())
                .collect::<Vec<_>>()
                .join(", ");
            println!(
                "  #{}  {}  {}  — {why}",
                a.index,
                a.kind.label(),
                truncate(a.detail.as_deref().unwrap_or(&a.tool), 80)
            );
        }
    }
    if risky_only {
        return Ok(());
    }

    if !audit.commands.is_empty() {
        println!("\nCOMMANDS");
        let mut table = ui::table();
        table.set_header(["COUNT", "COMMAND"]);
        for c in &audit.commands {
            table.add_row(vec![
                Cell::new(c.count).set_alignment(CellAlignment::Right),
                Cell::new(truncate(&c.text, 90)),
            ]);
        }
        println!("{table}");
    }
    list("FILES WRITTEN", &audit.files_written);
    list("FILES READ", &audit.files_read);
    list("URLS", &audit.urls);

    if !audit.actions.is_empty() {
        println!("\nALL ACTIONS");
        for a in &audit.actions {
            let line = format!(
                "#{}  {}  {}  {}  {}",
                a.index,
                a.at.as_deref().and_then(clock).unwrap_or_default(),
                a.kind.label(),
                a.tool,
                a.detail.as_deref().unwrap_or("")
            );
            println!("{}", truncate(line.trim_end(), 100));
        }
    }
    for note in &scan.notes {
        eprintln!("note: {note}");
    }
    Ok(())
}

fn counts_line(audit: &Audit) -> String {
    let c = &audit.counts;
    [
        plural(c.commands as usize, "command", "commands"),
        plural(c.writes as usize, "write", "writes"),
        plural(c.reads as usize, "read", "reads"),
        plural(c.fetches as usize, "fetch", "fetches"),
        plural(c.searches as usize, "search", "searches"),
        format!("{} other", c.other),
        format!("{} risky", c.risky),
    ]
    .join(" · ")
}

fn list(title: &str, items: &[String]) {
    if items.is_empty() {
        return;
    }
    println!("\n{title}");
    for item in items {
        println!("  {item}");
    }
}

/// `HH:MM` from an RFC 3339 timestamp (as written, no time zone conversion).
fn clock(at: &str) -> Option<String> {
    let time = at.split(['T', ' ']).nth(1)?;
    let hm = time.get(..5)?;
    let bytes = hm.as_bytes();
    (bytes[2] == b':' && bytes[..2].iter().chain(&bytes[3..]).all(u8::is_ascii_digit))
        .then(|| hm.to_owned())
}

#[cfg(test)]
mod tests {
    use yardmaster_agents::hygiene::{Action, ActionKind, Audit, Counted, Counts, Risk};

    use super::{clock, sanitize_audit};

    #[test]
    fn clock_reads_rfc3339() {
        assert_eq!(clock("2026-10-10T14:05:09Z").as_deref(), Some("14:05"));
        assert_eq!(clock("nonsense"), None);
        assert_eq!(clock("2026-10-10T1"), None);
    }

    #[test]
    fn a_token_on_its_own_line_is_still_masked() {
        let token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
        let mut audit = Audit {
            actions: vec![Action {
                index: 0,
                at: None,
                kind: ActionKind::Command,
                tool: "Bash".into(),
                detail: Some(format!("line one.\n{token}")),
                risks: vec![Risk::Network],
            }],
            commands: Vec::new(),
            files_written: Vec::new(),
            files_read: Vec::new(),
            urls: Vec::new(),
            counts: Counts::default(),
            turns: 0,
            risky: Vec::new(),
        };
        sanitize_audit(&mut audit, false);
        let detail = audit.actions[0].detail.as_deref().unwrap_or_default();
        assert!(!detail.contains(token), "{detail}");
        assert!(!detail.contains("ghp_"), "{detail}");
    }

    #[test]
    fn sanitize_audit_masks_secrets_and_honors_risky_only() {
        let token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
        let mut audit = Audit {
            actions: vec![
                Action {
                    index: 0,
                    at: None,
                    kind: ActionKind::Command,
                    tool: "Bash".into(),
                    detail: Some(format!("curl -H 'Authorization: Bearer {token}'\u{1b}[31m")),
                    risks: vec![Risk::Network],
                },
                Action {
                    index: 1,
                    at: None,
                    kind: ActionKind::Read,
                    tool: "Read".into(),
                    detail: Some("/tmp/readme.md".into()),
                    risks: Vec::new(),
                },
            ],
            commands: vec![Counted {
                text: format!("export GITHUB_TOKEN={token}\u{1b}[0m"),
                count: 1,
            }],
            urls: vec![format!("https://api.example.com/?token={token}")],
            files_written: vec![format!("/tmp/{token}")],
            files_read: vec!["/tmp/readme.md".into()],
            risky: vec![0],
            counts: Counts {
                commands: 1,
                reads: 1,
                risky: 1,
                ..Counts::default()
            },
            turns: 2,
        };

        let mut all = audit.clone();
        sanitize_audit(&mut all, false);
        assert_eq!(all.actions.len(), 2);
        let detail = all.actions[0].detail.as_deref().unwrap();
        assert!(!detail.contains(token) && !detail.contains('\u{1b}'));
        assert!(!all.commands[0].text.contains(token) && !all.commands[0].text.contains('\u{1b}'));
        assert!(!all.urls[0].contains(token));
        assert!(!all.files_written[0].contains(token));

        sanitize_audit(&mut audit, true);
        assert_eq!(audit.actions.len(), 1);
        assert_eq!(audit.actions[0].index, 0);
        assert!(audit.commands.is_empty());
        assert!(audit.urls.is_empty());
        assert!(audit.files_written.is_empty());
        assert!(audit.files_read.is_empty());
        assert_eq!(audit.counts.risky, 1);
    }

    #[test]
    fn risky_only_keeps_each_action_index_and_renumbers_risky() {
        let action = |index: usize, risky: bool| Action {
            index,
            at: None,
            kind: ActionKind::Command,
            tool: "Bash".into(),
            detail: Some("ls".into()),
            risks: if risky {
                vec![Risk::Network]
            } else {
                Vec::new()
            },
        };
        let mut audit = Audit {
            actions: (0..9).map(|i| action(i, i == 8)).collect(),
            commands: Vec::new(),
            files_written: Vec::new(),
            files_read: Vec::new(),
            urls: Vec::new(),
            counts: Counts::default(),
            turns: 1,
            risky: vec![8],
        };
        sanitize_audit(&mut audit, true);
        assert_eq!(audit.actions.len(), 1);
        // The session position stays; `risky` points into the filtered list.
        assert_eq!(audit.actions[0].index, 8);
        assert_eq!(audit.risky, vec![0]);
    }
}
