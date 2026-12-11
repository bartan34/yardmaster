//! Edits to the user's Spotlight choices in the settings, shared by the app and the CLI.
//! Nothing here touches the privacy list; the caller saves the settings, and apply
//! ([`super::apply`]) makes the list follow them.

use std::path::{Path, PathBuf};

use yardmaster_core::SpotlightSettings;

use super::{forbidden, norm, Forbidden, Group, SpotlightReport, Status};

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

/// The folders Turn on suggests: every catalog row Spotlight indexes now. Hand-added
/// folders, the user's own privacy-list entries, and rows that are not indexed (or
/// whose count failed) are left out. Only folders the catalog listed are returned, so
/// each one already passed the catalog's shape checks.
#[must_use]
pub fn recommended(report: &SpotlightReport) -> Vec<String> {
    report
        .rows
        .iter()
        .filter(|r| r.status == Status::Indexed && r.candidate.group != Group::Custom)
        .map(|r| r.candidate.path.to_string_lossy().into_owned())
        .collect()
}

/// Chooses the [`recommended`] folders when nothing is chosen yet (the first Turn on).
/// Choices only: the privacy list changes later, from the user's apply. Returns how
/// many folders were chosen; 0 when the user already has choices.
pub fn preselect(settings: &mut SpotlightSettings, report: &SpotlightReport, home: &Path) -> usize {
    if !settings.chosen.is_empty() {
        return 0;
    }
    recommended(report)
        .iter()
        .filter(|p| choose(settings, report, home, p, true).is_ok())
        .count()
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

    #[test]
    fn recommended_is_indexed_catalog_rows_only() {
        let mut r = report(vec![
            ("/Users/a/p/target", Status::Indexed),
            ("/Users/a/p/node_modules", Status::NotIndexed),
            ("/Users/a/q/node_modules", Status::ExcludedByUser),
            ("/Users/a/r/target", Status::ExcludedByYardmaster),
            ("/Users/a/s/target", Status::Unknown),
            ("/Users/a/mine", Status::Indexed),
        ]);
        r.rows[5].candidate.group = Group::Custom;
        assert_eq!(recommended(&r), vec!["/Users/a/p/target".to_string()]);
    }

    #[test]
    fn preselect_only_when_nothing_is_chosen() {
        let home = Path::new("/Users/a");
        let r = report(vec![
            ("/Users/a/p/target", Status::Indexed),
            ("/Users/a/q/target", Status::Indexed),
            ("/Users/a/q/dist", Status::NotIndexed),
        ]);
        let mut fresh = SpotlightSettings::default();
        assert_eq!(preselect(&mut fresh, &r, home), 2);
        assert_eq!(
            fresh.chosen,
            vec![
                "/Users/a/p/target".to_string(),
                "/Users/a/q/target".to_string()
            ]
        );
        assert!(fresh.extra_paths.is_empty());

        let mut picked = SpotlightSettings {
            chosen: vec!["/Users/a/q/target".into()],
            ..SpotlightSettings::default()
        };
        assert_eq!(preselect(&mut picked, &r, home), 0);
        assert_eq!(picked.chosen, vec!["/Users/a/q/target".to_string()]);
    }
}
