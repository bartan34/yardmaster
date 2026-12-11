//! Edits to the user's Spotlight choices in the settings, shared by the app and the CLI.
//! Nothing here touches the privacy list; the caller saves the settings, and apply
//! ([`super::apply`]) makes the list follow them.

use std::path::{Path, PathBuf};

use yardmaster_core::SpotlightSettings;

use super::{forbidden, norm, Forbidden, SpotlightReport, Status};

/// `~` or `~/…` becomes a path in `home`; surrounding whitespace and trailing slashes
/// go. Anything else is returned as typed (and later refused when not absolute).
#[must_use]
pub fn expand(input: &str, home: &Path) -> PathBuf {
    let text = input.trim();
    let path = if text == "~" {
        home.to_path_buf()
    } else if let Some(rest) = text.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(text)
    };
    PathBuf::from(norm(&path.to_string_lossy()))
}

/// Chooses `path` to be kept out (`on`) or not. A folder that is not a row on the page
/// is checked with [`forbidden`] and, when allowed, added to the hand-added folders.
/// Returns the path as stored.
///
/// # Errors
///
/// Why a folder that is not a row may not be added (nothing changes then).
pub fn choose(
    settings: &mut SpotlightSettings,
    report: &SpotlightReport,
    home: &Path,
    input: &str,
    on: bool,
) -> Result<String, Forbidden> {
    let path = expand(input, home);
    let id = path.to_string_lossy().into_owned();
    if !on {
        settings.chosen.retain(|c| norm(c) != id);
        return Ok(id);
    }
    let listed = report.rows.iter().any(|r| r.candidate.path == path);
    if !listed {
        if let Some(why) = forbidden(&path, home) {
            return Err(why);
        }
        if !settings.extra_paths.iter().any(|p| norm(p) == id) {
            settings.extra_paths.push(id.clone());
        }
    }
    if !settings.chosen.iter().any(|c| norm(c) == id) {
        settings.chosen.push(id.clone());
    }
    Ok(id)
}

/// Removes a hand-added folder from the page and from the choices. An entry Yardmaster
/// already added for it stays until apply removes it.
pub fn forget(settings: &mut SpotlightSettings, home: &Path, input: &str) -> String {
    let id = expand(input, home).to_string_lossy().into_owned();
    settings.extra_paths.retain(|p| norm(p) != id);
    settings.chosen.retain(|c| norm(c) != id);
    id
}

/// Drops unapplied choices: `chosen` becomes the folders Yardmaster has on the list.
pub fn discard(settings: &mut SpotlightSettings, report: &SpotlightReport) {
    settings.chosen = report
        .rows
        .iter()
        .filter(|r| r.status == Status::ExcludedByYardmaster)
        .map(|r| r.candidate.path.to_string_lossy().into_owned())
        .collect();
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::super::{Api, Candidate, Group, Potential, Row};
    use super::*;

    fn report(rows: Vec<(&str, Status)>) -> SpotlightReport {
        SpotlightReport {
            api: Api::Ready,
            enabled: true,
            rows: rows
                .into_iter()
                .map(|(p, status)| Row {
                    candidate: Candidate {
                        path: PathBuf::from(p),
                        group: Group::BuildOutput,
                        label: p.to_string(),
                        writer: None,
                    },
                    status,
                    indexed: Some(1),
                    chosen: false,
                    pending: None,
                    changes_24h: None,
                })
                .collect(),
            others: Vec::new(),
            lost: Vec::new(),
            potential: Potential::default(),
            checked_at_ms: 0,
        }
    }

    #[test]
    fn expands_tilde_and_trims() {
        let home = Path::new("/Users/a");
        assert_eq!(
            expand(" ~/p/target/ ", home),
            PathBuf::from("/Users/a/p/target")
        );
        assert_eq!(expand("~", home), PathBuf::from("/Users/a"));
        assert_eq!(expand("/x/y", home), PathBuf::from("/x/y"));
        assert_eq!(expand("~other", home), PathBuf::from("~other"));
    }

    #[test]
    fn choose_rows_and_new_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let mine = home.join("proj/out");
        std::fs::create_dir_all(&mine).unwrap();
        let row = home.join("proj/target");
        let r = report(vec![(row.to_str().unwrap(), Status::Indexed)]);
        let mut s = SpotlightSettings::default();

        // A row: chosen, not added to the hand-added list.
        choose(&mut s, &r, &home, row.to_str().unwrap(), true).unwrap();
        assert_eq!(s.chosen, vec![row.to_string_lossy().into_owned()]);
        assert!(s.extra_paths.is_empty());

        // A new folder: checked, added, chosen; twice is once.
        let typed = format!("{}/", mine.display());
        choose(&mut s, &r, &home, &typed, true).unwrap();
        choose(&mut s, &r, &home, &typed, true).unwrap();
        assert_eq!(s.extra_paths, vec![mine.to_string_lossy().into_owned()]);
        assert_eq!(s.chosen.len(), 2);

        // Refused: the home folder, a top folder, something missing.
        assert_eq!(choose(&mut s, &r, &home, "~", true), Err(Forbidden::Home));
        assert_eq!(
            choose(&mut s, &r, &home, home.join("nope").to_str().unwrap(), true),
            Err(Forbidden::NotAFolder)
        );
        assert_eq!(
            choose(&mut s, &r, &home, "rel/path", true),
            Err(Forbidden::NotAbsolute)
        );
        assert_eq!(s.chosen.len(), 2);

        // Unchoose keeps the hand-added folder; forget drops both.
        choose(&mut s, &r, &home, mine.to_str().unwrap(), false).unwrap();
        assert_eq!(s.chosen.len(), 1);
        assert_eq!(s.extra_paths.len(), 1);
        forget(&mut s, &home, mine.to_str().unwrap());
        assert!(s.extra_paths.is_empty());
    }

    #[test]
    fn discard_returns_to_applied() {
        let r = report(vec![
            ("/Users/a/p/target", Status::ExcludedByYardmaster),
            ("/Users/a/q/target", Status::Indexed),
        ]);
        let mut s = SpotlightSettings {
            chosen: vec!["/Users/a/q/target".into()],
            ..SpotlightSettings::default()
        };
        discard(&mut s, &r);
        assert_eq!(s.chosen, vec!["/Users/a/p/target".to_string()]);
    }
}
