//! Spotlight's privacy list (System Settings → Spotlight → Search Privacy), read and
//! changed through the two Metadata.framework functions System Settings itself uses:
//! `_MDCopyExclusionList` and `_MDSetExclusion`. They are reached from a fixed
//! JavaScript for Automation script run by `/usr/bin/osascript` (sent on stdin, the
//! folder as an argument): no `unsafe`, no new crate, no password. Measured on macOS 26:
//! a normal user may change the list; an excluded folder leaves the index at once and
//! stays excluded when it is deleted and made again; removing the entry brings its
//! files back within seconds.
//!
//! [`set`] changes one entry and reads the whole list before and after; it fails when
//! the entry did not change or any other entry disappeared. Callers check the folder
//! first ([`super::forbidden`]); this module only refuses paths that would break the
//! script's argument handling.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{norm, Runner};

const OSASCRIPT: &str = "/usr/bin/osascript";
const TIMEOUT: Duration = Duration::from_secs(15);

/// The script. Commands: `symbols`, `list`, `add <path>`, `remove <path>`. Output
/// lines: `OK …` or `ERR …` first, then `PATH\t<entry>` (list), or `BEFORE\t<entry>`
/// and `AFTER\t<entry>` (add, remove).
const SCRIPT: &str = r"ObjC.import('Foundation');
var MD = '/System/Library/Frameworks/CoreServices.framework/Frameworks/Metadata.framework/Metadata';
function run(argv) {
  var cmd = argv[0] || 'symbols';
  ObjC.bindFunction('dlopen', ['void *', ['char *', 'int']]);
  ObjC.bindFunction('dlsym', ['void *', ['void *', 'char *']]);
  var h = $.dlopen(MD, 1);
  if (!h) return 'ERR dlopen';
  var hasList = !!$.dlsym(h, '_MDCopyExclusionList');
  var hasSet = !!$.dlsym(h, '_MDSetExclusion');
  if (!hasList || !hasSet) return 'ERR symbols list=' + hasList + ' set=' + hasSet;
  if (cmd === 'symbols') return 'OK symbols';
  ObjC.bindFunction('_MDCopyExclusionList', ['id', []]);
  ObjC.bindFunction('_MDSetExclusion', ['int', ['id', 'unsigned int']]);
  function list() {
    var r = $._MDCopyExclusionList();
    if (r === undefined || r === null) return null;
    var v = ObjC.deepUnwrap(r);
    if (!Array.isArray(v)) return null;
    return v.map(function (x) { return String(x); });
  }
  function lines(tag, l) { return l.map(function (x) { return tag + '\t' + x; }); }
  if (cmd === 'list') {
    var l = list();
    if (l === null) return 'ERR list';
    return ['OK list'].concat(lines('PATH', l)).join('\n');
  }
  if (cmd === 'add' || cmd === 'remove') {
    var p = argv[1];
    if (!p || p.charAt(0) !== '/') return 'ERR path';
    var before = list();
    if (before === null) return 'ERR list';
    var rc = $._MDSetExclusion($(p), cmd === 'add' ? 1 : 0);
    delay(0.5);
    var after = list();
    if (after === null) return 'ERR list after rc=' + rc;
    return ['OK set rc=' + rc].concat(lines('BEFORE', before), lines('AFTER', after)).join('\n');
  }
  return 'ERR command';
}
";

/// Why the privacy list could not be read or changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "detail")]
pub enum ListError {
    /// `osascript` could not run or timed out.
    Run(String),
    /// The functions are missing from this macOS.
    Missing,
    /// Spotlight did not hand out the list (its server is off or unreachable).
    Unreadable,
    /// The path has characters the script cannot take (a newline or a tab).
    BadPath,
    /// After the change the entry is not where it should be.
    NotChanged,
    /// After the change other entries were missing: the list is not what it was.
    LostOthers(Vec<String>),
    /// Output that does not follow the script's format.
    Garbled(String),
}

impl std::fmt::Display for ListError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Run(e) => write!(f, "osascript failed: {e}"),
            Self::Missing => f.write_str("Spotlight's privacy-list functions are missing"),
            Self::Unreadable => f.write_str("Spotlight did not return its privacy list"),
            Self::BadPath => f.write_str("the folder's name has a newline or a tab"),
            Self::NotChanged => f.write_str("the privacy list did not change"),
            Self::LostOthers(l) => write!(f, "{} other entries left the privacy list", l.len()),
            Self::Garbled(s) => write!(f, "unexpected output: {s}"),
        }
    }
}

impl std::error::Error for ListError {}

/// The result of one change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetOutcome {
    /// The entry as the list stores it after an add (`None` after a remove).
    pub stored: Option<String>,
    /// The whole list after the change.
    pub after: Vec<String>,
}

fn call(runner: &dyn Runner, args: &[&str]) -> Result<String, ListError> {
    let mut cmd_args: Vec<OsString> = vec!["-l".into(), "JavaScript".into(), "-".into()];
    cmd_args.extend(args.iter().map(OsString::from));
    let out = runner
        .run(
            Path::new(OSASCRIPT),
            &cmd_args,
            Some(SCRIPT.as_bytes()),
            TIMEOUT,
        )
        .map_err(|e| ListError::Run(e.to_string()))?;
    if out.timed_out {
        return Err(ListError::Run("timed out".into()));
    }
    let text = out.stdout;
    let first = text.lines().next().unwrap_or("").trim_end();
    if first.starts_with("ERR symbols") || first == "ERR dlopen" {
        return Err(ListError::Missing);
    }
    if first.starts_with("ERR list") {
        return Err(ListError::Unreadable);
    }
    if first.starts_with("OK") {
        return Ok(text);
    }
    let mut short: String = first.chars().take(120).collect();
    if short.is_empty() {
        short = format!("exit {:?}", out.code);
    }
    Err(ListError::Garbled(short))
}

fn tagged(text: &str, tag: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix(tag)?.strip_prefix('\t'))
        .map(str::to_owned)
        .collect()
}

/// Whether the functions exist on this Mac.
///
/// # Errors
///
/// [`ListError::Missing`] when they do not; others when `osascript` fails.
pub fn symbols(runner: &dyn Runner) -> Result<(), ListError> {
    call(runner, &["symbols"]).map(|_| ())
}

/// The privacy list, as Spotlight stores it.
///
/// # Errors
///
/// When it cannot be read.
pub fn list(runner: &dyn Runner) -> Result<Vec<String>, ListError> {
    call(runner, &["list"]).map(|t| tagged(&t, "PATH"))
}

/// Whether `path` is on `entries` (same folder, trailing slashes ignored).
#[must_use]
pub fn contains(entries: &[String], path: &Path) -> bool {
    let p = path.to_string_lossy();
    entries.iter().any(|e| norm(e) == norm(&p))
}

/// The entry in `entries` that is `path` or the nearest folder above it.
#[must_use]
pub fn covering(entries: &[String], path: &Path) -> Option<PathBuf> {
    entries
        .iter()
        .map(|e| PathBuf::from(norm(e)))
        .filter(|e| path.starts_with(e))
        .max_by_key(|e| e.as_os_str().len())
}

/// Adds (`exclude`) or removes one folder, then checks the list: the folder is on it
/// (or gone), and every other entry from before is still there.
///
/// # Errors
///
/// When the list cannot be read or did not end up as expected.
pub fn set(runner: &dyn Runner, path: &Path, exclude: bool) -> Result<SetOutcome, ListError> {
    let text = path.to_str().ok_or(ListError::BadPath)?;
    if text.contains(['\n', '\r', '\t']) || !path.is_absolute() {
        return Err(ListError::BadPath);
    }
    let out = call(runner, &[if exclude { "add" } else { "remove" }, text])?;
    if !out.starts_with("OK set") {
        return Err(ListError::Garbled(
            out.lines().next().unwrap_or("").chars().take(120).collect(),
        ));
    }
    let before = tagged(&out, "BEFORE");
    let after = tagged(&out, "AFTER");
    let target = norm(text);
    let lost: Vec<String> = before
        .iter()
        .filter(|b| norm(b) != target && !after.iter().any(|a| norm(a) == norm(b)))
        .cloned()
        .collect();
    if !lost.is_empty() {
        return Err(ListError::LostOthers(lost));
    }
    let stored = after.iter().find(|a| norm(a) == target).cloned();
    if stored.is_some() != exclude {
        return Err(ListError::NotChanged);
    }
    Ok(SetOutcome { stored, after })
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::spotlight::run::fake::{ok, Fake};

    #[test]
    fn list_parses_entries_and_sends_script_on_stdin() {
        let fake = Fake::new(|_| ok("OK list\nPATH\t/Users/a/x\nPATH\t/Users/a/y z/\n"));
        let l = list(&fake).unwrap();
        assert_eq!(l, vec!["/Users/a/x", "/Users/a/y z/"]);
        let calls = fake.calls();
        assert_eq!(calls[0].program, Path::new("/usr/bin/osascript"));
        assert_eq!(calls[0].args, vec!["-l", "JavaScript", "-", "list"]);
        assert!(calls[0]
            .stdin
            .as_deref()
            .unwrap()
            .contains("_MDCopyExclusionList"));
        assert!(contains(&l, Path::new("/Users/a/y z")));
        assert!(!contains(&l, Path::new("/Users/a")));
    }

    #[test]
    fn errors_map() {
        let f = Fake::new(|_| ok("ERR list\n"));
        assert_eq!(list(&f), Err(ListError::Unreadable));
        let f = Fake::new(|_| ok("ERR symbols list=false set=true\n"));
        assert_eq!(symbols(&f), Err(ListError::Missing));
        let f = Fake::new(|_| ok("garbage"));
        assert!(matches!(list(&f), Err(ListError::Garbled(_))));
        let f = Fake::new(|_| Err(std::io::Error::other("nope")));
        assert!(matches!(list(&f), Err(ListError::Run(_))));
    }

    #[test]
    fn set_checks_target_and_others() {
        let f = Fake::new(|c| {
            assert_eq!(c.args[3..], ["add".to_string(), "/Users/a/t".to_string()]);
            ok("OK set rc=0\nBEFORE\t/Users/a/u\nAFTER\t/Users/a/u\nAFTER\t/Users/a/t/\n")
        });
        let o = set(&f, Path::new("/Users/a/t"), true).unwrap();
        assert_eq!(o.stored.as_deref(), Some("/Users/a/t/"));

        let f = Fake::new(|_| ok("OK set rc=0\nBEFORE\t/Users/a/u\nAFTER\t/Users/a/t\n"));
        assert_eq!(
            set(&f, Path::new("/Users/a/t"), true),
            Err(ListError::LostOthers(vec!["/Users/a/u".into()]))
        );

        let f = Fake::new(|_| ok("OK set rc=1\nBEFORE\t/Users/a/u\nAFTER\t/Users/a/u\n"));
        assert_eq!(
            set(&f, Path::new("/Users/a/t"), true),
            Err(ListError::NotChanged)
        );

        let f = Fake::new(|_| ok("OK set rc=0\nBEFORE\t/Users/a/t/\nAFTER\t/Users/a/t\n"));
        assert_eq!(
            set(&f, Path::new("/Users/a/t"), false),
            Err(ListError::NotChanged)
        );
        let f = Fake::new(|_| ok("OK set rc=0\nBEFORE\t/Users/a/t/\nBEFORE\t/x\nAFTER\t/x\n"));
        assert!(set(&f, Path::new("/Users/a/t"), false).is_ok());
    }

    #[test]
    fn set_refuses_bad_paths_without_running() {
        let f = Fake::new(|_| ok("OK set"));
        assert_eq!(
            set(&f, Path::new("/Users/a/x\ny"), true),
            Err(ListError::BadPath)
        );
        assert_eq!(set(&f, Path::new("rel"), true), Err(ListError::BadPath));
        assert!(f.calls().is_empty());
    }

    #[test]
    fn covering_picks_nearest() {
        let e = vec!["/Users/a/p/".to_string(), "/Users/a/p/q".to_string()];
        assert_eq!(
            covering(&e, Path::new("/Users/a/p/q/r")),
            Some(PathBuf::from("/Users/a/p/q"))
        );
        assert_eq!(
            covering(&e, Path::new("/Users/a/p")),
            Some(PathBuf::from("/Users/a/p"))
        );
        assert_eq!(covering(&e, Path::new("/Users/a/pq")), None);
    }
}
