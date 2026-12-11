//! `yardmaster spotlight`: the CLI side of the macOS Spotlight page. Which dev folders
//! Spotlight indexes, and keeping chosen ones out through Spotlight's own privacy list.
//!
//! Every change to that list happens in `yardmaster_space::spotlight::apply` (a dry run,
//! then a checked apply that reads the list back); this module edits the choices in the
//! config, prints, and asks for `--yes`. Nothing is kept out until folders are chosen and
//! applied.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context as _};
use clap::{Subcommand, ValueEnum};
use yardmaster_core::config::data_dir;
use yardmaster_core::{Config, ImpactRange};
use yardmaster_space::spotlight::apply::{self, Context, StepError};
use yardmaster_space::spotlight::{
    choices, impact, powerlog, report, Api, ApplyReport, Change, Forbidden, Plan, SpotlightReport,
    Status, SystemRunner,
};
use yardmaster_space::Env;

use super::config::tilde;
use super::{plural, ui};

/// `--range`.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum RangeArg {
    /// Since local midnight
    Today,
    /// The last 7 days
    Week,
    /// The last 30 days
    Month,
    /// Everything since the feature was turned on
    Total,
}

impl RangeArg {
    fn range(self) -> ImpactRange {
        match self {
            Self::Today => ImpactRange::Today,
            Self::Week => ImpactRange::Week,
            Self::Month => ImpactRange::Month,
            Self::Total => ImpactRange::Total,
        }
    }
}

#[derive(Subcommand)]
pub(crate) enum SpotlightAction {
    /// Turn the feature on (nothing is kept out until you choose folders and apply)
    On,
    /// Turn the feature off and put back every folder Yardmaster added to the list
    ///
    /// Without --yes only prints what would be put back.
    Off {
        /// Actually turn it off and put the folders back
        #[arg(long)]
        yes: bool,
    },
    /// Choose folders to keep out of Spotlight (applied with `spotlight apply`)
    Exclude {
        /// Folders (`~` works); each must be an existing folder in your home
        #[arg(required = true)]
        paths: Vec<String>,
    },
    /// Stop choosing folders (the entry Yardmaster added is removed by `spotlight apply`)
    Include {
        /// Folders, as `yardmaster spotlight` lists them
        #[arg(required = true)]
        paths: Vec<String>,
        /// Also drop a hand-added folder from the page
        #[arg(long)]
        forget: bool,
    },
    /// Make Spotlight's privacy list follow your choices
    ///
    /// Without --yes only prints the plan. Each step is checked again, changes one
    /// entry, and reads the whole list back; the entries you made yourself are never
    /// touched.
    Apply {
        /// Actually change the privacy list
        #[arg(long)]
        yes: bool,
    },
    /// What Spotlight costs this Mac before and after the feature was turned on
    Impact {
        /// The span to sum over (default: the Settings choice)
        #[arg(long, value_enum)]
        range: Option<RangeArg>,
    },
}

/// Where everything lives, or why the command cannot run.
struct Place {
    home: PathBuf,
    data_dir: PathBuf,
}

fn place() -> anyhow::Result<Place> {
    let home = Env::current()
        .map(|e| e.home)
        .context("no home folder known")?;
    let data_dir = data_dir().context("no Yardmaster data folder known")?;
    Ok(Place { home, data_dir })
}

fn not_macos() -> bool {
    !cfg!(target_os = "macos")
}

const MAC_ONLY: &str = "Spotlight is macOS only; nothing to do on this system.";

pub(crate) fn run(json: bool, action: Option<SpotlightAction>) -> anyhow::Result<()> {
    let Some(action) = action else {
        return page(json);
    };
    match action {
        SpotlightAction::Impact { range } => show_impact(json, range),
        _ if not_macos() => bail!("{MAC_ONLY}"),
        SpotlightAction::On => on(json),
        SpotlightAction::Off { yes } => off(json, yes),
        SpotlightAction::Exclude { paths } => choose(json, &paths, true, false),
        SpotlightAction::Include { paths, forget } => choose(json, &paths, false, forget),
        SpotlightAction::Apply { yes } => apply_cmd(json, yes),
    }
}

fn measured(place: &Place, config: &Config) -> anyhow::Result<SpotlightReport> {
    report::measure(&place.data_dir, &config.app.spotlight)
        .context("could not measure Spotlight (no home folder)")
}

macro_rules! print_json {
    ($value:expr) => {{
        println!("{}", serde_json::to_string_pretty($value)?);
        Ok::<(), anyhow::Error>(())
    }};
}

fn page(json: bool) -> anyhow::Result<()> {
    if not_macos() {
        if json {
            return print_json!(&serde_json::json!({ "api": { "state": "unsupported" } }));
        }
        println!("{MAC_ONLY}");
        return Ok(());
    }
    let place = place()?;
    let config = Config::load()?;
    let report = measured(&place, &config)?;
    if json {
        return print_json!(&report);
    }
    print!("{}", report_text(&report, Some(&place.home)));
    Ok(())
}

fn on(json: bool) -> anyhow::Result<()> {
    let place = place()?;
    let mut config = Config::load()?;
    let was = config.app.spotlight.enabled;
    config.app.spotlight.enabled = true;
    config.save()?;
    // Only a real switch starts the impact box's "after" side (as in the app).
    if !was {
        impact::mark(&impact::file(&place.data_dir), true, super::usage::now_ms())
            .context("could not record the start in the impact log")?;
    }
    if json {
        return print_json!(&serde_json::json!({ "enabled": true }));
    }
    println!("Spotlight page on. Nothing is kept out of Spotlight until you choose folders");
    println!(
        "(`yardmaster spotlight exclude <PATH>`) and apply (`yardmaster spotlight apply --yes`)."
    );
    Ok(())
}

fn off(json: bool, yes: bool) -> anyhow::Result<()> {
    let place = place()?;
    let mut config = Config::load()?;
    if !yes {
        let report = measured(&place, &config)?;
        let plan = apply::plan_undo_all(&report);
        if json {
            return print_json!(&plan);
        }
        print!("{}", plan_text(&plan, Some(&place.home), "put back"));
        if plan.steps.is_empty() {
            println!("Run again with --yes to turn the feature off.");
        } else {
            println!("Run again with --yes to turn the feature off and put them back.");
        }
        return Ok(());
    }
    let was = config.app.spotlight.enabled;
    config.app.spotlight.enabled = false;
    config.save()?;
    if was {
        impact::mark(
            &impact::file(&place.data_dir),
            false,
            super::usage::now_ms(),
        )
        .context("could not record the stop in the impact log")?;
    }
    let report = measured(&place, &config)?;
    let plan = apply::plan_undo_all(&report);
    let applied = run_apply(&place, &config, &plan)?;
    finish_apply(json, &applied, &place.home)
}

fn choose(json: bool, paths: &[String], on: bool, forget: bool) -> anyhow::Result<()> {
    let place = place()?;
    let mut config = Config::load()?;
    let before = measured(&place, &config)?;
    let mut refused: Vec<(String, Forbidden)> = Vec::new();
    let mut taken = Vec::new();
    for input in paths {
        let mut settings = config.app.spotlight.clone();
        match choices::choose(&mut settings, &before, &place.home, input, on) {
            Ok(id) => {
                if forget {
                    choices::forget(&mut settings, &place.home, input);
                }
                config.app.spotlight = settings;
                taken.push(id);
            }
            Err(why) => refused.push((input.clone(), why)),
        }
    }
    if !taken.is_empty() {
        config.save()?;
    }
    let after = if taken.is_empty() {
        before
    } else {
        measured(&place, &config)?
    };
    let plan = apply::plan(&after);
    if json {
        print_json!(&serde_json::json!({
            "chosen": config.app.spotlight.chosen,
            "refused": refused.iter().map(|(p, w)| serde_json::json!({
                "path": p,
                "reason": forbidden_words(*w),
            })).collect::<Vec<_>>(),
            "plan": plan,
        }))?;
    } else {
        for (path, why) in &refused {
            eprintln!("Refused {path}: {}", forbidden_words(*why));
        }
        if !taken.is_empty() {
            println!(
                "{} {} (saved).",
                if on { "Chosen:" } else { "No longer chosen:" },
                taken
                    .iter()
                    .map(|t| tilde(Path::new(t), Some(&place.home)))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            if on && !config.app.spotlight.enabled {
                println!(
                    "The feature is off; run `yardmaster spotlight on` for the choices to count."
                );
            }
            print!("{}", plan_text(&plan, Some(&place.home), "pending"));
            if !plan.steps.is_empty() {
                println!("Run `yardmaster spotlight apply` to see the plan, then --yes.");
            }
        }
    }
    if refused.is_empty() {
        Ok(())
    } else {
        bail!(
            "{} refused",
            plural(refused.len(), "folder was", "folders were")
        )
    }
}

fn run_apply(place: &Place, config: &Config, plan: &Plan) -> anyhow::Result<ApplyReport> {
    let cx = Context {
        runner: &SystemRunner,
        home: &place.home,
        data_dir: &place.data_dir,
        settings: &config.app.spotlight,
    };
    apply::apply(plan, &cx).map_err(|e| anyhow::anyhow!("nothing changed: {e}"))
}

fn finish_apply(json: bool, applied: &ApplyReport, home: &Path) -> anyhow::Result<()> {
    if json {
        print_json!(applied)?;
    } else {
        print!("{}", apply_text(applied, Some(home)));
    }
    if applied.all_ok() {
        Ok(())
    } else {
        bail!("some changes did not happen")
    }
}

fn apply_cmd(json: bool, yes: bool) -> anyhow::Result<()> {
    let place = place()?;
    let config = Config::load()?;
    let report = measured(&place, &config)?;
    if !matches!(report.api, Api::Ready) {
        bail!("{}", api_words(&report.api));
    }
    let plan = apply::plan(&report);
    if !yes {
        if json {
            return print_json!(&plan);
        }
        print!("{}", plan_text(&plan, Some(&place.home), "planned"));
        if !plan.steps.is_empty() {
            println!("Run again with --yes to change Spotlight's privacy list.");
        }
        return Ok(());
    }
    if plan.steps.is_empty() {
        if json {
            return print_json!(&ApplyReport {
                results: Vec::new(),
                forgotten: Vec::new(),
            });
        }
        println!("Nothing to change.");
        return Ok(());
    }
    let applied = run_apply(&place, &config, &plan)?;
    finish_apply(json, &applied, &place.home)
}

fn show_impact(json: bool, range: Option<RangeArg>) -> anyhow::Result<()> {
    if not_macos() {
        if json {
            return print_json!(&serde_json::json!({ "api": { "state": "unsupported" } }));
        }
        println!("{MAC_ONLY}");
        return Ok(());
    }
    let place = place()?;
    let config = Config::load()?;
    let range = range.map_or(config.app.spotlight.impact_range, RangeArg::range);
    let lines = impact::load(&impact::file(&place.data_dir));
    let now = super::usage::now_ms();
    let history = powerlog::recent(&SystemRunner, now);
    let summary = impact::summarize(
        &lines,
        range,
        now,
        yardmaster_agents::usage::local_day_start_ms(now),
        impact::sample(&SystemRunner),
        impact::logical_cores(),
        history.as_deref(),
    );
    if json {
        return print_json!(&summary);
    }
    print!("{}", impact_text(&summary));
    Ok(())
}

// ---- formatting (pure) ----

/// `1234567` as `1,234,567`.
fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn opt_count(n: Option<u64>) -> String {
    n.map_or_else(|| "?".to_owned(), count)
}

/// Why a folder may not be kept out, in words.
fn forbidden_words(why: Forbidden) -> &'static str {
    match why {
        Forbidden::NotAbsolute => "not an absolute path (use a full path or ~/…)",
        Forbidden::OutsideHome => "outside your home folder",
        Forbidden::Home => "your home folder, or a folder above it",
        Forbidden::TopFolder => {
            "a top folder of your home (Desktop, Documents, Library, …); choose a folder inside it"
        }
        Forbidden::XcodeArchives => "Xcode's archives; Xcode finds debug symbols through Spotlight",
        Forbidden::NotAFolder => "not an existing folder (a file, a missing path, or a link)",
    }
}

fn api_words(api: &Api) -> String {
    match api {
        Api::Ready => "ready".to_owned(),
        Api::Unsupported => MAC_ONLY.to_owned(),
        Api::Unavailable(why) => format!(
            "Spotlight's privacy list cannot be used here ({why}); use System Settings → Spotlight → Search Privacy"
        ),
    }
}

fn status_words(status: Status) -> &'static str {
    match status {
        Status::Indexed => "indexed",
        Status::NotIndexed => "not indexed",
        Status::ExcludedByYardmaster => "kept out",
        Status::ExcludedByUser => "excluded by you",
        Status::Unknown => "unknown",
    }
}

fn change_words(change: Change) -> &'static str {
    match change {
        Change::Exclude => "keep out",
        Change::Include => "put back",
    }
}

fn path_text(path: &Path, home: Option<&Path>) -> String {
    tilde(path, home)
}

/// The page, compact.
fn report_text(report: &SpotlightReport, home: Option<&Path>) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Spotlight page: {} · privacy list: {}",
        if report.enabled { "on" } else { "off" },
        match &report.api {
            Api::Ready => "ready".to_owned(),
            other => api_words(other),
        }
    );
    if report.rows.is_empty() {
        let _ = writeln!(out, "No folders listed.");
    } else {
        let mut table = ui::table();
        table.set_header(vec![
            "GROUP", "FOLDER", "PATH", "STATUS", "INDEXED", "CHOSEN", "PENDING", "24H",
        ]);
        for row in &report.rows {
            table.add_row(vec![
                format!("{:?}", row.candidate.group),
                row.candidate.label.clone(),
                path_text(&row.candidate.path, home),
                status_words(row.status).to_owned(),
                opt_count(row.indexed),
                if row.chosen { "yes" } else { "" }.to_owned(),
                row.pending.map(change_words).unwrap_or_default().to_owned(),
                row.changes_24h.map(count).unwrap_or_default(),
            ]);
        }
        let _ = writeln!(out, "{table}");
    }
    if !report.others.is_empty() {
        let _ = writeln!(out, "Your own entries on the privacy list (never touched):");
        for p in &report.others {
            let _ = writeln!(out, "  {}", path_text(p, home));
        }
    }
    if !report.lost.is_empty() {
        let _ = writeln!(
            out,
            "Removed in System Settings (forgotten on the next apply):"
        );
        for p in &report.lost {
            let _ = writeln!(out, "  {}", path_text(p, home));
        }
    }
    if !report.enabled {
        let p = report.potential;
        if p.folders > 0 {
            let _ = writeln!(
                out,
                "Keeping all {} out would spare Spotlight {} items and {} changes a day. \
                 `yardmaster spotlight on` starts; nothing changes until you apply.",
                plural(p.folders as usize, "indexed folder", "indexed folders"),
                count(p.indexed),
                count(p.changes_24h)
            );
        }
    }
    out
}

/// A plan, one line per step, or why there is none.
fn plan_text(plan: &Plan, home: Option<&Path>, word: &str) -> String {
    if plan.steps.is_empty() {
        return "Nothing to change.\n".to_owned();
    }
    let mut table = ui::table();
    table.set_header(vec!["CHANGE", "FOLDER", "PATH", "INDEXED BEFORE"]);
    for s in &plan.steps {
        table.add_row(vec![
            change_words(s.change).to_owned(),
            s.label.clone(),
            path_text(&s.path, home),
            opt_count(s.indexed_before),
        ]);
    }
    format!(
        "{} ({word}):\n{table}\n",
        plural(plan.steps.len(), "change", "changes")
    )
}

fn step_error_words(error: &StepError) -> String {
    match error {
        StepError::NotChosen => "no longer chosen (or the feature is off)".to_owned(),
        StepError::Forbidden(why) => format!("refused: {}", forbidden_words(*why)),
        StepError::UserEntry => "already on the list through an entry of yours".to_owned(),
        StepError::NotOurs => "not an entry Yardmaster added, so it stays".to_owned(),
        StepError::List(e) => e.to_string(),
        StepError::Record(e) => format!("changed, but not recorded: {e}"),
    }
}

/// What apply did, per step.
fn apply_text(applied: &ApplyReport, home: Option<&Path>) -> String {
    let mut out = String::new();
    if applied.results.is_empty() {
        out.push_str("Nothing to change.\n");
    }
    for r in &applied.results {
        let path = path_text(&r.path, home);
        let verb = match r.change {
            Change::Exclude => "kept out",
            Change::Include => "put back",
        };
        if r.ok {
            let _ = writeln!(
                out,
                "ok   {verb}: {path} (Spotlight now holds {} items from it)",
                opt_count(r.indexed_after)
            );
        } else {
            let why = r
                .error
                .as_ref()
                .map_or_else(|| "failed".to_owned(), step_error_words);
            let _ = writeln!(out, "FAIL {verb}: {path}: {why}");
        }
    }
    if !applied.forgotten.is_empty() {
        let _ = writeln!(
            out,
            "Forgot {} removed in System Settings.",
            plural(applied.forgotten.len(), "entry", "entries")
        );
    }
    out
}

fn window_text(label: &str, w: &impact::Window, cores: u32) -> String {
    let c = f64::from(cores.max(1));
    let memory = if w.mem_hours > 0.0 {
        format!(
            "memory avg {:.0} MB peak {:.0} MB ({:.1} h sampled)",
            w.rss_avg_mb, w.rss_peak_mb, w.mem_hours
        )
    } else {
        "memory: no samples".to_owned()
    };
    format!(
        "{label}: CPU avg {:.1}% peak {:.1}% of this Mac (avg {:.1}% of one core, {cores} cores) · {:.0} CPU s/hour over {:.0} h · {memory}\n",
        w.cpu_avg / c,
        w.cpu_peak / c,
        w.cpu_avg,
        w.cpu_secs_per_hour,
        w.hours
    )
}

fn impact_text(i: &impact::Impact) -> String {
    let mut out = String::new();
    let range = match i.range {
        ImpactRange::Today => "today",
        ImpactRange::Week => "last 7 days",
        ImpactRange::Month => "last 30 days",
        ImpactRange::Total => "since the feature was turned on",
    };
    let _ = writeln!(out, "Spotlight's load ({range}):");
    match (i.cpu_source, i.history_from_ms) {
        (impact::CpuSource::Powerlog, Some(from)) => {
            let hours = super::usage::now_ms().saturating_sub(from) / 3_600_000;
            let days = f64::from(u32::try_from(hours).unwrap_or(u32::MAX)) / 24.0;
            let _ = writeln!(
                out,
                "  CPU from macOS's energy log (powerlog, last {days:.1} days), memory from Yardmaster's samples"
            );
        }
        _ => out.push_str("  CPU and memory from Yardmaster's samples (once a minute)\n"),
    }
    if let Some(until) = i.settle_until_ms {
        let mins = until.saturating_sub(super::usage::now_ms()) / 60_000;
        let _ = writeln!(
            out,
            "  Spotlight is settling after the last change; those hours are left out (about {mins} min more)"
        );
    }
    match &i.before {
        Some(w) => out.push_str(&window_text("  before", w, i.cores)),
        None => out.push_str("  before: no samples\n"),
    }
    match &i.after {
        Some(w) => out.push_str(&window_text("  after ", w, i.cores)),
        None => out.push_str("  after : no samples yet\n"),
    }
    if let Some(n) = i.skipped_changes {
        let _ = writeln!(
            out,
            "  file changes Spotlight skipped in kept-out folders: {}",
            count(n)
        );
    }
    if !i.comparable {
        let have = i
            .before
            .map_or(0.0, |b| b.hours)
            .min(i.after.map_or(0.0, |a| a.hours));
        let _ = writeln!(
            out,
            "  comparison still collecting: have {have:.1} h of {:.0} h in each window",
            i.min_hours
        );
    }
    if let Some(secs) = i.cpu_saved_secs {
        let early = if i.comparable {
            ""
        } else {
            " (early estimate)"
        };
        let _ = writeln!(
            out,
            "  CPU time saved, about: {:.1} h{early}",
            secs / 3600.0
        );
    }
    if let Some(s) = &i.now {
        let _ = writeln!(
            out,
            "  now   : CPU {:.1}% · memory {} MB",
            s.cpu_pct,
            s.rss_kb / 1024
        );
    }
    out
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use yardmaster_space::spotlight::apply::StepResult;
    use yardmaster_space::spotlight::{Candidate, Group, Potential, Row};

    fn row(path: &str, status: Status, pending: Option<Change>) -> Row {
        Row {
            candidate: Candidate {
                path: PathBuf::from(path),
                group: Group::BuildOutput,
                label: "app · target".into(),
                writer: None,
            },
            status,
            indexed: Some(12_345),
            chosen: pending == Some(Change::Exclude),
            pending,
            changes_24h: Some(900),
        }
    }

    fn report(enabled: bool) -> SpotlightReport {
        SpotlightReport {
            api: Api::Ready,
            enabled,
            rows: vec![row(
                "/Users/a/app/target",
                Status::Indexed,
                Some(Change::Exclude),
            )],
            others: vec![PathBuf::from("/Users/a/secret")],
            lost: vec![PathBuf::from("/Users/a/gone")],
            potential: Potential {
                folders: 1,
                indexed: 12_345,
                changes_24h: 900,
            },
            checked_at_ms: 0,
        }
    }

    #[test]
    fn counts_get_separators() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1_000), "1,000");
        assert_eq!(count(1_234_567), "1,234,567");
    }

    #[test]
    fn page_text_lists_rows_others_and_lost() {
        let text = report_text(&report(true), Some(Path::new("/Users/a")));
        assert!(text.contains("Spotlight page: on"));
        assert!(text.contains("~/app/target"));
        assert!(text.contains("12,345"));
        assert!(text.contains("keep out"));
        assert!(text.contains("~/secret"));
        assert!(text.contains("~/gone"));
        assert!(!text.contains("would spare"));
        let off = report_text(&report(false), None);
        assert!(off.contains("Spotlight page: off"));
        assert!(off.contains("would spare Spotlight 12,345 items"));
    }

    #[test]
    fn unavailable_api_says_so() {
        let mut r = report(true);
        r.api = Api::Unavailable("self-test failed".into());
        let text = report_text(&r, None);
        assert!(text.contains("self-test failed"));
        assert!(text.contains("Search Privacy"));
    }

    #[test]
    fn plan_text_names_each_change() {
        let plan = apply::plan(&report(true));
        let text = plan_text(&plan, Some(Path::new("/Users/a")), "planned");
        assert!(text.contains("1 change (planned)"));
        assert!(text.contains("keep out"));
        assert!(text.contains("~/app/target"));
        let mut empty = report(false);
        empty.rows.clear();
        let none = plan_text(&apply::plan(&empty), None, "planned");
        assert_eq!(none, "Nothing to change.\n");
    }

    #[test]
    fn apply_text_shows_failures_with_reasons() {
        let applied = ApplyReport {
            results: vec![
                StepResult {
                    path: PathBuf::from("/Users/a/app/target"),
                    change: Change::Exclude,
                    ok: true,
                    indexed_after: Some(0),
                    error: None,
                },
                StepResult {
                    path: PathBuf::from("/Users/a/Desktop"),
                    change: Change::Exclude,
                    ok: false,
                    indexed_after: None,
                    error: Some(StepError::Forbidden(Forbidden::TopFolder)),
                },
            ],
            forgotten: vec![PathBuf::from("/Users/a/gone")],
        };
        assert!(!applied.all_ok());
        let text = apply_text(&applied, Some(Path::new("/Users/a")));
        assert!(text.contains("ok   kept out: ~/app/target"));
        assert!(text.contains("FAIL kept out: ~/Desktop: refused: a top folder"));
        assert!(text.contains("Forgot 1 entry"));
    }

    #[test]
    fn impact_text_reports_both_sides() {
        let w = impact::Window {
            hours: 10.0,
            cpu_avg: 12.5,
            cpu_peak: 80.0,
            rss_avg_mb: 300.0,
            rss_peak_mb: 450.0,
            cpu_secs_per_hour: 450.0,
            mem_hours: 2.0,
        };
        let i = impact::Impact {
            range: ImpactRange::Week,
            enabled_at_ms: Some(1),
            before: Some(w),
            after: None,
            skipped_changes: Some(1_500),
            now: Some(impact::Sample {
                at_ms: 0,
                cpu_pct: 3.0,
                rss_kb: 2048,
                cpu_secs: 0.0,
            }),
            cpu_saved_secs: None,
            kept_since_ms: None,
            cores: 8,
            comparable: false,
            min_hours: 6.0,
            series: Vec::new(),
            changes_by_hour: Vec::new(),
            cpu_source: impact::CpuSource::Powerlog,
            history_from_ms: Some(1),
            memory_comparable: false,
            settle_until_ms: None,
        };
        let text = impact_text(&i);
        assert!(text.contains("CPU from macOS's energy log"));
        assert!(text.contains("memory avg 300 MB peak 450 MB (2.0 h sampled)"));
        assert!(text.contains("last 7 days"));
        assert!(text.contains(
            "before: CPU avg 1.6% peak 10.0% of this Mac (avg 12.5% of one core, 8 cores)"
        ));
        assert!(text.contains("have 0.0 h of 6 h"));
        assert!(text.contains("after : no samples yet"));
        assert!(text.contains("1,500"));
        assert!(text.contains("memory 2 MB"));
    }

    #[test]
    fn every_forbidden_kind_has_words() {
        for f in [
            Forbidden::NotAbsolute,
            Forbidden::OutsideHome,
            Forbidden::Home,
            Forbidden::TopFolder,
            Forbidden::XcodeArchives,
            Forbidden::NotAFolder,
        ] {
            assert!(!forbidden_words(f).is_empty());
        }
    }
}
