//! Find a port nobody is listening on, probe a single port by binding it, and derive a
//! stable port per folder.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, SocketAddrV6, TcpListener};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::model::{Protocol, Snapshot};

/// What binding `127.0.0.1:<port>` (and `[::1]:<port>`) told us.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum PortProbe {
    /// The bind succeeded (and was released immediately).
    Free,
    /// The bind failed although no listener is visible to this user.
    Bound {
        /// OS error text.
        error: String,
        /// Likely explanation for this platform.
        hint: String,
    },
}

/// Try to bind `127.0.0.1:<port>` and `[::1]:<port>` on TCP and report the result.
///
/// Use it when the socket table shows nothing on a port that still refuses to bind:
/// another user's process (macOS and Linux hide those from unprivileged scans) or, on
/// Windows, a port range reserved by Hyper-V / WSL. Port `0` is rejected because it asks
/// the OS for an ephemeral port rather than probing a concrete service port.
#[must_use]
pub fn probe(port: u16) -> PortProbe {
    if port == 0 {
        return PortProbe::Bound {
            error: "port 0 is reserved for OS-assigned ephemeral ports".to_owned(),
            hint: "pass a port between 1 and 65535".to_owned(),
        };
    }
    if let Err(e) = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)) {
        return PortProbe::Bound {
            error: e.to_string(),
            hint: bound_hint(port, e.kind()).to_string(),
        };
    }
    match TcpListener::bind(SocketAddrV6::new(Ipv6Addr::LOCALHOST, port, 0, 0)) {
        Ok(_) => PortProbe::Free,
        Err(e) if is_ipv6_unavailable(&e) => PortProbe::Free,
        Err(e) => PortProbe::Bound {
            error: e.to_string(),
            hint: bound_hint(port, e.kind()).to_string(),
        },
    }
}

fn is_ipv6_unavailable(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::AddrNotAvailable | std::io::ErrorKind::Unsupported
    ) || matches!(
        err.raw_os_error(),
        // EPROTONOSUPPORT / EAFNOSUPPORT on macOS (43, 47), Linux (93, 97), Windows (10043, 10047).
        Some(43 | 47 | 93 | 97 | 10043 | 10047)
    )
}

fn bound_hint(port: u16, kind: std::io::ErrorKind) -> &'static str {
    if !cfg!(windows) && port < 1024 && kind == std::io::ErrorKind::PermissionDenied {
        return "ports below 1024 need elevated rights on this system; use a port above 1023";
    }
    if cfg!(windows) && kind == std::io::ErrorKind::PermissionDenied {
        return "on Windows a PermissionDenied bind with no listener usually means the port \
                is inside a reserved range (Hyper-V / WSL); see `netsh int ipv4 show \
                excludedportrange protocol=tcp`";
    }
    if cfg!(windows) {
        return "a process you cannot inspect owns it; run the command as Administrator";
    }
    "a process owned by another user (or a system service) owns it; run as root to see it"
}

/// Default search range for `free-port`.
pub const DEFAULT_RANGE: (u16, u16) = (3000, 3999);

/// First port in `from..=to` that is absent from `snapshot` and can be bound on
/// `127.0.0.1` and `[::1]` right now. Port `0` is never returned (`from` is clamped to
/// at least `1`).
///
/// # Errors
///
/// Returns [`Error::NoFreePort`] when the whole range is busy.
pub fn find(snapshot: &Snapshot, from: u16, to: u16) -> Result<u16> {
    let orig_from = from;
    let from = from.max(1);
    if from > to {
        return Err(Error::NoFreePort(orig_from, to));
    }
    for port in from..=to {
        if snapshot.is_in_use(port, Protocol::Tcp) {
            continue;
        }
        if probe(port) == PortProbe::Free {
            return Ok(port);
        }
    }
    Err(Error::NoFreePort(orig_from, to))
}

/// A port derived from a folder, so the same worktree gets the same port every run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StablePort {
    /// The port to use.
    pub port: u16,
    /// The folder's own port from the hash. Equal to `port` unless another folder's
    /// server, or something that is not ours, holds it.
    pub preferred: u16,
    /// `true` when `port` is already held by a listener whose working directory is
    /// inside the folder (the folder's server is up; reuse it instead of starting one).
    pub running_here: bool,
}

/// The port for `dir` inside `from..=to`: the same one every run while it is free or
/// held by a server running from `dir`.
///
/// Starts at [`preferred_port`] and walks upward, wrapping inside the range, visiting
/// each port at most once. The first port that either has a TCP listener whose working
/// directory is inside `dir` (`running_here`), or is absent from `snapshot` and can be
/// bound right now, wins. Nothing is stored: the answer is a function of the folder and
/// of what is listening.
///
/// # Errors
///
/// Returns [`Error::NoFreePort`] when `from > to` or every port in the range is taken
/// by something else.
pub fn stable(snapshot: &Snapshot, dir: &Path, from: u16, to: u16) -> Result<StablePort> {
    let orig_from = from;
    let from = from.max(1);
    if from > to {
        return Err(Error::NoFreePort(orig_from, to));
    }
    let preferred = preferred_port(dir, from, to);
    let resolved = resolve(dir);
    for port in (preferred..=to).chain(from..preferred) {
        if let Some(entry) = snapshot.tcp(port) {
            let inside = entry
                .cwd
                .as_deref()
                .is_some_and(|cwd| cwd.starts_with(&resolved) || cwd.starts_with(dir));
            if inside {
                return Ok(StablePort {
                    port,
                    preferred,
                    running_here: true,
                });
            }
        } else if probe(port) == PortProbe::Free {
            return Ok(StablePort {
                port,
                preferred,
                running_here: false,
            });
        }
    }
    Err(Error::NoFreePort(orig_from, to))
}

/// The port a folder hashes to inside `from..=to`: `from + fnv1a64(folder) % (to - from + 1)`.
///
/// The folder is resolved with `canonicalize` when it exists (otherwise used as given),
/// stripped of trailing separators, and lowercased on Windows, so `~/app` and `~/app/`
/// agree. Pure apart from that one filesystem lookup. When `from >= to` the range holds
/// one port and `from` is returned.
#[must_use]
pub fn preferred_port(dir: &Path, from: u16, to: u16) -> u16 {
    if from >= to {
        return from;
    }
    let span = u64::from(to - from) + 1;
    let offset = fnv1a64(normalise(dir).as_bytes()) % span;
    // `offset < span <= 65_536`, so it fits; the fallback is unreachable.
    from + u16::try_from(offset).unwrap_or(0)
}

/// The folder as the filesystem names it, or as given when it cannot be resolved.
fn resolve(dir: &Path) -> PathBuf {
    dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf())
}

/// The text that gets hashed: resolved, no trailing separator, lowercase on Windows
/// (paths there are case-insensitive).
fn normalise(dir: &Path) -> String {
    let resolved = resolve(dir);
    let text = resolved.to_string_lossy();
    let trimmed = text.trim_end_matches(std::path::is_separator);
    // A root such as `/` trims to nothing; keep the original then.
    let base = if trimmed.is_empty() { &*text } else { trimmed };
    if cfg!(windows) {
        base.to_lowercase()
    } else {
        base.to_owned()
    }
}

/// 64-bit FNV-1a (public domain; <http://www.isthe.com/chongo/tech/comp/fnv/>), written
/// out to avoid a dependency for four lines.
fn fnv1a64(bytes: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;
    bytes.iter().fold(OFFSET_BASIS, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(PRIME)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::{Category, Classification};
    use crate::model::{BindScope, PortEntry};

    #[test]
    fn skips_ports_held_by_this_test() {
        let held = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = held.local_addr().expect("addr").port();
        let empty = Snapshot {
            taken_at_ms: 0,
            entries: Vec::new(),
            notes: Vec::new(),
        };
        let found = find(&empty, port, port.saturating_add(20)).expect("free port");
        assert_ne!(found, port);
    }

    #[test]
    fn probe_distinguishes_free_from_bound() {
        let held = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = held.local_addr().expect("addr").port();
        assert!(
            matches!(probe(port), PortProbe::Bound { .. }),
            "a bound port reported free"
        );
        drop(held);
        // macOS keeps a closed socket's port unusable for a moment, so give it a few
        // tries rather than reading the first probe.
        for _ in 0..50 {
            if probe(port) == PortProbe::Free {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(probe(port), PortProbe::Free);
    }

    // -- stable ports -----------------------------------------------------------

    fn empty_snapshot() -> Snapshot {
        Snapshot {
            taken_at_ms: 0,
            entries: Vec::new(),
            notes: Vec::new(),
        }
    }

    fn listener(port: u16, cwd: &Path) -> PortEntry {
        PortEntry {
            port,
            protocol: Protocol::Tcp,
            bind_addrs: vec![],
            scope: BindScope::Loopback,
            pid: 4242,
            parent_pid: None,
            process_name: "node".into(),
            exe: None,
            cmdline: vec![],
            cwd: Some(cwd.to_path_buf()),
            cwd_exists: true,
            started_at: None,
            cpu_percent: 0.0,
            memory_bytes: 0,
            user: None,
            same_user: true,
            project: None,
            agent: None,
            orphan: None,
            classification: Classification {
                category: Category::Dev,
                hidden_by_default: false,
                helper_port: false,
                protected_by_default: false,
            },
        }
    }

    fn snapshot_with(entries: Vec<PortEntry>) -> Snapshot {
        Snapshot {
            entries,
            ..empty_snapshot()
        }
    }

    use super::test_support::free_block;

    #[test]
    fn fnv1a64_matches_the_published_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn preferred_port_is_deterministic_and_in_range() {
        for i in 0..200 {
            let dir = PathBuf::from(format!("/work/project-{i}/app"));
            let first = preferred_port(&dir, 3000, 3999);
            assert_eq!(first, preferred_port(&dir, 3000, 3999));
            assert!((3000..=3999).contains(&first), "{first}");
        }
        // The ends of the range are reachable and a one-port range is that port.
        assert_eq!(preferred_port(Path::new("/x"), 4000, 4000), 4000);
        assert_eq!(preferred_port(Path::new("/x"), 65_535, 65_535), 65_535);
        let wide = preferred_port(Path::new("/x"), 0, u16::MAX);
        assert_eq!(wide, preferred_port(Path::new("/x"), 0, u16::MAX));
    }

    #[test]
    fn different_folders_usually_get_different_ports() {
        let ports: std::collections::HashSet<u16> = (0..50)
            .map(|i| preferred_port(Path::new(&format!("/work/tree-{i}")), 3000, 3999))
            .collect();
        // Expected collisions among 50 draws from 1000 are about one; allow a few.
        assert!(ports.len() >= 45, "only {} distinct ports", ports.len());
    }

    #[test]
    fn a_trailing_separator_does_not_change_the_port() {
        let with = format!("/work/project{}", std::path::MAIN_SEPARATOR);
        assert_eq!(
            preferred_port(Path::new(&with), 3000, 3999),
            preferred_port(Path::new("/work/project"), 3000, 3999)
        );
    }

    #[test]
    fn stable_returns_the_preferred_port_when_it_is_free() {
        let dir = tempfile::tempdir().expect("tempdir");
        // Retried: `stable` bind-probes the port, and a sibling test's probe can still hold
        // the one `free_block` just handed out.
        for _ in 0..20 {
            let start = free_block(1);
            let Ok(got) = stable(&empty_snapshot(), dir.path(), start, start) else {
                continue;
            };
            assert_eq!(
                got,
                StablePort {
                    port: start,
                    preferred: start,
                    running_here: false
                }
            );
            // Asking again gives the same answer; if a sibling's probe took the port in
            // between, that probe's own free run answers this in the next attempt.
            if stable(&empty_snapshot(), dir.path(), start, start).ok() != Some(got) {
                continue;
            }
            return;
        }
        panic!("no port stayed free for stable()");
    }

    #[test]
    fn stable_skips_a_port_held_by_another_folder() {
        let from = free_block(4);
        let to = from + 3;
        let mine = tempfile::tempdir().expect("tempdir");
        let theirs = tempfile::tempdir().expect("tempdir");
        let preferred = preferred_port(mine.path(), from, to);
        let theirs_cwd = theirs.path().canonicalize().expect("canonical");
        let snapshot = snapshot_with(vec![listener(preferred, &theirs_cwd)]);

        let got = stable(&snapshot, mine.path(), from, to).expect("stable");
        assert_eq!(got.preferred, preferred);
        assert_ne!(got.port, preferred);
        assert!((from..=to).contains(&got.port));
        assert!(!got.running_here);
    }

    #[test]
    fn stable_reports_a_listener_running_inside_the_folder() {
        let from = free_block(4);
        let to = from + 3;
        let dir = tempfile::tempdir().expect("tempdir");
        let preferred = preferred_port(dir.path(), from, to);
        let inside = dir.path().canonicalize().expect("canonical").join("web");
        let snapshot = snapshot_with(vec![listener(preferred, &inside)]);

        let got = stable(&snapshot, dir.path(), from, to).expect("stable");
        assert_eq!(
            got,
            StablePort {
                port: preferred,
                preferred,
                running_here: true
            }
        );
    }

    #[test]
    fn stable_wraps_inside_the_range() {
        // Retried as a whole: `stable` bind-probes the ports below the preferred one, and a
        // sibling test's probe can hold one for a moment, which moves the wrap past the
        // range (`NoFreePort`) rather than into it.
        for _ in 0..20 {
            if let Some(()) = try_stable_wraps() {
                return;
            }
        }
        panic!("no run of stable_wraps_inside_the_range kept its ports free");
    }

    fn try_stable_wraps() -> Option<()> {
        let from = free_block(4);
        let to = from + 3;
        // A folder whose preferred port is not the first of the range, so there is room
        // below it to wrap into.
        let dir = (0..1000)
            .map(|i| PathBuf::from(format!("/work/wrap-{i}")))
            .find(|d| preferred_port(d, from, to) != from)
            .expect("a folder that does not hash to the first port");
        let preferred = preferred_port(&dir, from, to);
        // Everything from the preferred port to the end of the range is held by others.
        let elsewhere = Path::new("/somewhere/else");
        let held: Vec<PortEntry> = (preferred..=to).map(|p| listener(p, elsewhere)).collect();

        let Ok(got) = stable(&snapshot_with(held), &dir, from, to) else {
            return None;
        };
        assert!((from..preferred).contains(&got.port), "{got:?}");
        assert_eq!(got.preferred, preferred);
        assert!(!got.running_here);
        Some(())
    }

    #[test]
    fn stable_errors_when_the_whole_range_is_taken_or_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        let start = free_block(1);
        let elsewhere = Path::new("/somewhere/else");
        let snapshot = snapshot_with(vec![listener(start, elsewhere)]);
        assert!(matches!(
            stable(&snapshot, dir.path(), start, start),
            Err(Error::NoFreePort(a, b)) if (a, b) == (start, start)
        ));
        assert!(matches!(
            stable(&empty_snapshot(), dir.path(), 4000, 3000),
            Err(Error::NoFreePort(4000, 3000))
        ));
    }

    #[test]
    fn port_zero_is_rejected_by_probe_find_and_stable() {
        assert!(matches!(probe(0), PortProbe::Bound { .. }));
        assert!(matches!(
            find(&empty_snapshot(), 0, 0),
            Err(Error::NoFreePort(0, 0))
        ));
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(matches!(
            stable(&empty_snapshot(), dir.path(), 0, 0),
            Err(Error::NoFreePort(0, 0))
        ));
        let found = find(&empty_snapshot(), 0, 2000).expect("clamps from to 1");
        assert!(found >= 1);
    }

    #[test]
    fn probe_detects_ipv6_only_listeners() {
        let Ok(held) = TcpListener::bind(SocketAddrV6::new(Ipv6Addr::LOCALHOST, 0, 0, 0)) else {
            return;
        };
        let port = held.local_addr().expect("addr").port();
        assert!(matches!(probe(port), PortProbe::Bound { .. }));
        drop(held);
        #[cfg(target_os = "macos")]
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(probe(port), PortProbe::Free);
    }
}

/// Ports for tests that need a range nobody else in this test binary touches: tests run
/// in parallel and `probe` / `find` briefly bind every port they look at.
#[cfg(test)]
pub(crate) mod test_support {
    use super::{probe, PortProbe};
    use std::sync::atomic::{AtomicU16, Ordering};

    /// Each call owns a block of 128 ports, below every OS's ephemeral range, whose first
    /// `len` ports could be bound when it was handed out.
    pub(crate) fn free_block(len: u16) -> u16 {
        static NEXT: AtomicU16 = AtomicU16::new(20_000);
        for _ in 0..40 {
            let start = NEXT.fetch_add(128, Ordering::SeqCst);
            // A port a sibling test probed a moment ago is briefly still bound on macOS,
            // and probing `[::1]` too made that race show up more often, so a candidate is
            // re-probed before it is given up on.
            for _ in 0..5 {
                if (0..len).all(|i| probe(start + i) == PortProbe::Free) {
                    return start;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        panic!("no free block of ports below 25000");
    }

    /// `check` against a fresh free port, retried: a sibling test's probe briefly holds a
    /// port it looked at, so even a port that `free_block` just saw free can refuse a bind
    /// a moment later. `check` returns `Some` once the answer is the one wanted.
    pub(crate) fn with_free_port<T>(mut check: impl FnMut(u16) -> Option<T>) -> T {
        let mut tries = 0;
        loop {
            let port = free_block(1);
            if let Some(out) = check(port) {
                return out;
            }
            tries += 1;
            assert!(tries < 20, "no port stayed free for the check");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// A listener on a port of its own, retried: `probe` said the port was free, but the
    /// kernel on macOS can still refuse the bind for a moment after a sibling test's
    /// probe socket closed.
    pub(crate) fn bind_listener() -> std::net::TcpListener {
        let mut last = None;
        for _ in 0..20 {
            let port = free_block(1);
            match std::net::TcpListener::bind(("127.0.0.1", port)) {
                Ok(l) => return l,
                Err(e) => {
                    last = Some(e);
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
        }
        panic!("no bindable listener port: {last:?}");
    }
}
