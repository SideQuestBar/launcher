// SPDX-License-Identifier: GPL-3.0-or-later
//! Linux `/proc` access behind a trait so the helpers that walk it
//! (`find_children`, `find_process_by_cmdline`, `find_processes_by_cmdline`,
//! `all_descendants`) can be unit-tested without a real `/proc`.
//!
//! Production code uses [`LinuxProcSource`], which delegates to `std::fs`.
//! Tests construct a fake source that returns canned process listings.
//!
//! The trait is small on purpose: each method maps to a single `read_*` call
//! against `/proc/<pid>/...`. Higher-level helpers compose those primitives.

/// Read-only view onto the kernel's `/proc` filesystem.
///
/// Implementors back the four primitives the launcher needs to walk process
/// trees and identify processes by their command line.
pub trait ProcSource {
    /// Returns every numeric `/proc/<pid>` entry currently present.
    /// Order is implementation-defined; callers must not rely on it.
    fn list_pids(&self) -> Vec<u32>;

    /// Returns the contents of `/proc/<pid>/status`, or `None` if the file
    /// can't be read (PID gone, permission denied, etc.).
    fn read_status(&self, pid: u32) -> Option<String>;

    /// Returns the raw bytes of `/proc/<pid>/cmdline`. Cmdlines are
    /// NUL-separated; callers handle that themselves.
    fn read_cmdline(&self, pid: u32) -> Option<Vec<u8>>;

    /// Cheaply tests whether `/proc/<pid>` exists, without reading any of
    /// its contents.
    fn exists(&self, pid: u32) -> bool;

    /// Returns the contents of `/proc/<pid>/stat`, or `None` if the file
    /// can't be read. Used by [`process_group_alive`] to read the pgid
    /// field, which lets the launcher follow a game across `fork`/`exec`
    /// and wrapper processes that the direct child may exit before.
    fn read_stat(&self, pid: u32) -> Option<String> {
        // Default impl is a `None` stub so test ProcSources don't need to
        // override unless they specifically exercise pgid tracking.
        let _ = pid;
        None
    }

    /// Returns the raw bytes of `/proc/<pid>/environ`: the environment the
    /// process was started with, `NAME=value` entries separated by NULs.
    fn read_environ(&self, pid: u32) -> Option<Vec<u8>> {
        let _ = pid;
        None
    }
}

/// Real `/proc` source backed by `std::fs`. Zero-sized - construct it
/// inline at every call site (`&LinuxProcSource`).
pub struct LinuxProcSource;

impl ProcSource for LinuxProcSource {
    fn list_pids(&self) -> Vec<u32> {
        let mut pids = Vec::new();
        for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            if let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse().ok()) {
                pids.push(pid);
            }
        }
        // `read_dir` order is filesystem-dependent. Sort so callers like
        // `find_processes_by_cmdline(...).first()` get a deterministic
        // pick - used by the Steam watcher to track a stable `watched_pid`
        // for pause/resume, and matched by `FakeProc` in tests.
        pids.sort_unstable();
        pids
    }

    fn read_status(&self, pid: u32) -> Option<String> {
        read_text(&format!("/proc/{pid}/status"))
    }

    fn read_cmdline(&self, pid: u32) -> Option<Vec<u8>> {
        std::fs::read(format!("/proc/{}/cmdline", pid)).ok()
    }

    fn exists(&self, pid: u32) -> bool {
        std::path::Path::new(&format!("/proc/{}", pid)).exists()
    }

    fn read_stat(&self, pid: u32) -> Option<String> {
        read_text(&format!("/proc/{pid}/stat"))
    }

    fn read_environ(&self, pid: u32) -> Option<Vec<u8>> {
        std::fs::read(format!("/proc/{}/environ", pid)).ok()
    }
}

/// A file that holds the name of a process, which isn't always valid UTF-8.
fn read_text(path: &str) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Returns the direct children of `ppid` (PIDs whose `PPid:` line equals
/// `ppid`). Order matches whatever order [`ProcSource::list_pids`] returns.
pub fn find_children<S: ProcSource + ?Sized>(src: &S, ppid: u32) -> Vec<u32> {
    let mut children = Vec::new();
    for pid in src.list_pids() {
        if let Some(status) = src.read_status(pid) {
            for line in status.lines() {
                if let Some(val) = line.strip_prefix("PPid:") {
                    if val.trim().parse::<u32>().ok() == Some(ppid) {
                        children.push(pid);
                    }
                    break;
                }
            }
        }
    }
    children
}

/// Returns the first PID whose cmdline contains `needle` as a contiguous
/// byte substring. Cmdlines on Linux are NUL-separated arg vectors, so the
/// caller must encode any expected NUL boundaries into `needle` itself.
pub fn find_process_by_cmdline<S: ProcSource + ?Sized>(src: &S, needle: &str) -> Option<u32> {
    let needle_bytes = needle.as_bytes();
    for pid in src.list_pids() {
        if let Some(cmdline) = src.read_cmdline(pid) {
            if cmdline
                .windows(needle_bytes.len())
                .any(|w| w == needle_bytes)
            {
                return Some(pid);
            }
        }
    }
    None
}

/// Returns every PID whose cmdline contains `needle` as a contiguous byte
/// substring. Like [`find_process_by_cmdline`] but exhaustive - used to
/// catch the full constellation of helpers spawned for a Steam app
/// (`reaper`, `pressure-vessel-wrap`, `proton`, …) so the caller can both
/// monitor and kill the whole set rather than relying on a single PID.
pub fn find_processes_by_cmdline<S: ProcSource + ?Sized>(src: &S, needle: &str) -> Vec<u32> {
    let needle_bytes = needle.as_bytes();
    let mut matches = Vec::new();
    for pid in src.list_pids() {
        if let Some(cmdline) = src.read_cmdline(pid) {
            if cmdline
                .windows(needle_bytes.len())
                .any(|w| w == needle_bytes)
            {
                matches.push(pid);
            }
        }
    }
    matches
}

/// Returns every PID started with the environment entry `entry`
/// (`NAME=value`, matched whole). Environment variables are inherited across
/// `fork`, `setsid` and double-forks alike, so this finds what a game started
/// even when it left the game's process group and process tree - Wine does
/// both for wineserver and for every Windows program it runs.
pub fn find_processes_by_environ<S: ProcSource + ?Sized>(src: &S, entry: &str) -> Vec<u32> {
    let entry = entry.as_bytes();
    src.list_pids()
        .into_iter()
        .filter(|pid| {
            src.read_environ(*pid)
                .is_some_and(|env| env.split(|b| *b == 0).any(|e| e == entry))
        })
        .collect()
}

/// Returns `root` plus every descendant in BFS order from a single
/// snapshot of `/proc`. Reading the whole directory once and then walking
/// the in-memory parent→children map avoids race conditions where children
/// fork during the scan.
pub fn all_descendants<S: ProcSource + ?Sized>(src: &S, root: u32) -> Vec<u32> {
    let mut children_of: std::collections::HashMap<u32, Vec<u32>> =
        std::collections::HashMap::new();
    for pid in src.list_pids() {
        if let Some(status) = src.read_status(pid) {
            for line in status.lines() {
                if let Some(val) = line.strip_prefix("PPid:") {
                    if let Ok(ppid) = val.trim().parse::<u32>() {
                        children_of.entry(ppid).or_default().push(pid);
                    }
                    break;
                }
            }
        }
    }

    // The visited set guards against PPid cycles. A real /proc can't
    // contain one, but the snapshot is read non-atomically and the kill
    // path must never hang on raced or corrupt data.
    let mut result = vec![root];
    let mut seen = std::collections::HashSet::from([root]);
    let mut queue = std::collections::VecDeque::from([root]);
    while let Some(pid) = queue.pop_front() {
        if let Some(kids) = children_of.get(&pid) {
            for &kid in kids {
                if seen.insert(kid) {
                    result.push(kid);
                    queue.push_back(kid);
                }
            }
        }
    }
    result
}

/// Cheap "is this PID still alive?" test. Equivalent to
/// `LinuxProcSource::exists`, but kept as a free function so callers using
/// custom `ProcSource` impls in tests can also exercise it.
pub fn process_exists<S: ProcSource + ?Sized>(src: &S, pid: u32) -> bool {
    src.exists(pid)
}

/// Returns the process group id (pgid) recorded in `/proc/<pid>/stat`,
/// or `None` if the file is missing or malformed.
///
/// `/proc/<pid>/stat` looks like:
///   `pid (comm) state ppid pgrp session ...`
/// The `comm` field is wrapped in parentheses and may contain spaces, so
/// we slice from the **last** `)` to find the end of the comm field, then
/// the third whitespace-separated value after that is `pgrp`.
pub fn read_pgid<S: ProcSource + ?Sized>(src: &S, pid: u32) -> Option<u32> {
    let stat = src.read_stat(pid)?;
    let last_paren = stat.rfind(')')?;
    let after_comm = stat.get(last_paren + 1..)?;
    // After the closing paren we have: " <state> <ppid> <pgrp> <session> ..."
    // Split into fields and pick index 2 (skipping leading empty from the space).
    let mut fields = after_comm.split_whitespace();
    let _state = fields.next()?;
    let _ppid = fields.next()?;
    let pgrp = fields.next()?;
    pgrp.parse().ok()
}

/// The state letter in `/proc/<pid>/stat`: `T` while stopped, `Z` for a zombie.
pub fn read_state<S: ProcSource + ?Sized>(src: &S, pid: u32) -> Option<char> {
    state_in(&src.read_stat(pid)?)
}

fn state_in(stat: &str) -> Option<char> {
    let (_, after_comm) = stat.rsplit_once(')')?;
    after_comm.trim_start().chars().next()
}

/// Whether every thread of `pid` has stopped or ended.
pub fn stands_still(pid: u32) -> bool {
    let threads = std::fs::read_dir(format!("/proc/{pid}/task"));
    threads.into_iter().flatten().flatten().all(|thread| {
        let stat = read_text(&format!("{}/stat", thread.path().display()));
        let state = stat.as_deref().and_then(state_in);
        state.is_none_or(|state| matches!(state, 'T' | 't' | 'Z' | 'X'))
    })
}

/// Whether `pid` is still running. A zombie isn't: it has ended and waits for
/// its parent to notice, which can take forever.
pub fn is_running<S: ProcSource + ?Sized>(src: &S, pid: u32) -> bool {
    read_state(src, pid).is_some_and(|state| state != 'Z')
}

/// Returns true if any process currently in `/proc` belongs to the given
/// process group. Used to tell whether a game spawned in its own pgrp is
/// still alive after the direct child (a wrapper, shell, or launcher) has
/// exited - wrapper-based games (Steam-launched executables, Wine helpers,
/// shell-script launchers, …) routinely fork their real game process and
/// exit, leaving the game running but reparented to PID 1. Following the
/// process group instead of the parent–child tree keeps the launcher in
/// "playing" state until the actual game is gone.
pub fn process_group_alive<S: ProcSource + ?Sized>(src: &S, pgid: u32) -> bool {
    for pid in src.list_pids() {
        if read_pgid(src, pid) == Some(pgid) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// In-memory ProcSource for unit tests.
    struct FakeProc {
        cmdlines: HashMap<u32, Vec<u8>>,
        statuses: HashMap<u32, String>,
        stats: HashMap<u32, String>,
        environs: HashMap<u32, Vec<u8>>,
    }

    impl FakeProc {
        fn new() -> Self {
            Self {
                cmdlines: HashMap::new(),
                statuses: HashMap::new(),
                stats: HashMap::new(),
                environs: HashMap::new(),
            }
        }

        fn with_environ(mut self, pid: u32, vars: &[&str]) -> Self {
            let mut bytes = Vec::new();
            for var in vars {
                bytes.extend_from_slice(var.as_bytes());
                bytes.push(0);
            }
            self.environs.insert(pid, bytes);
            self.cmdlines.entry(pid).or_default();
            self
        }

        fn with_cmdline(mut self, pid: u32, args: &[&str]) -> Self {
            let mut bytes = Vec::new();
            for arg in args {
                bytes.extend_from_slice(arg.as_bytes());
                bytes.push(0);
            }
            self.cmdlines.insert(pid, bytes);
            self
        }
    }

    impl ProcSource for FakeProc {
        fn list_pids(&self) -> Vec<u32> {
            let mut pids: Vec<u32> = self.cmdlines.keys().copied().collect();
            pids.sort_unstable();
            pids
        }
        fn read_status(&self, pid: u32) -> Option<String> {
            self.statuses.get(&pid).cloned()
        }
        fn read_cmdline(&self, pid: u32) -> Option<Vec<u8>> {
            self.cmdlines.get(&pid).cloned()
        }
        fn exists(&self, pid: u32) -> bool {
            self.cmdlines.contains_key(&pid)
        }
        fn read_stat(&self, pid: u32) -> Option<String> {
            self.stats.get(&pid).cloned()
        }
        fn read_environ(&self, pid: u32) -> Option<Vec<u8>> {
            self.environs.get(&pid).cloned()
        }
    }

    #[test]
    fn find_processes_by_environ_matches_whole_entries_only() {
        let src = FakeProc::new()
            .with_environ(100, &["HOME=/home/p", "SIDELAUNCHER_GAME=1-2"])
            .with_environ(101, &["SIDELAUNCHER_GAME=1-2"])
            .with_environ(102, &["SIDELAUNCHER_GAME=1-23"])
            .with_environ(103, &["X_SIDELAUNCHER_GAME=1-2"])
            .with_cmdline(104, &["no-environ-readable"]);
        assert_eq!(
            find_processes_by_environ(&src, "SIDELAUNCHER_GAME=1-2"),
            vec![100, 101]
        );
    }

    #[test]
    fn find_processes_by_cmdline_returns_all_matches() {
        let src = FakeProc::new()
            .with_cmdline(101, &["reaper", "SteamLaunch", "AppId=480", "--", "./game"])
            .with_cmdline(102, &["pressure-vessel-wrap", "AppId=480"])
            .with_cmdline(103, &["unrelated", "AppId=999"]);
        let mut matches = find_processes_by_cmdline(&src, "AppId=480\0");
        matches.sort_unstable();
        assert_eq!(matches, vec![101, 102]);
    }

    #[test]
    fn nul_terminator_prevents_appid_prefix_collision() {
        // Without a NUL terminator, "AppId=480" would also match "AppId=4801".
        let src = FakeProc::new()
            .with_cmdline(101, &["reaper", "AppId=4801"])
            .with_cmdline(102, &["reaper", "AppId=480"]);
        let matches = find_processes_by_cmdline(&src, "AppId=480\0");
        assert_eq!(matches, vec![102]);
    }

    #[test]
    fn find_processes_by_cmdline_empty_when_no_match() {
        let src = FakeProc::new()
            .with_cmdline(101, &["bash"])
            .with_cmdline(102, &["nginx"]);
        assert!(find_processes_by_cmdline(&src, "AppId=480\0").is_empty());
    }

    // ── Additional coverage (UNIT-R-12, R-13a) ──────────────────────────────

    impl FakeProc {
        fn with_status(mut self, pid: u32, ppid: u32) -> Self {
            self.statuses
                .insert(pid, format!("Name: test\nPPid: {}\n", ppid));
            self.cmdlines.entry(pid).or_default();
            self
        }

        fn with_stat_pgrp(mut self, pid: u32, pgrp: u32) -> Self {
            // /proc/<pid>/stat layout: pid (comm) state ppid pgrp session ...
            self.stats
                .insert(pid, format!("{} (test) S 1 {} 0 0", pid, pgrp));
            self.cmdlines.entry(pid).or_default();
            self
        }
    }

    #[test]
    fn find_children_returns_direct_children_only() {
        let src = FakeProc::new()
            .with_status(10, 1) // root
            .with_status(11, 10) // child of 10
            .with_status(12, 10) // child of 10
            .with_status(13, 11); // grandchild of 10

        let mut kids = find_children(&src, 10);
        kids.sort_unstable();
        assert_eq!(kids, vec![11, 12]);
        // grandchildren are not direct children
        assert_eq!(find_children(&src, 11), vec![13]);
        // unknown root yields empty
        assert!(find_children(&src, 999).is_empty());
    }

    #[test]
    fn all_descendants_returns_root_first_then_bfs() {
        let src = FakeProc::new()
            .with_status(10, 1)
            .with_status(11, 10)
            .with_status(12, 10)
            .with_status(13, 11)
            .with_status(14, 12);
        let result = all_descendants(&src, 10);
        assert_eq!(result[0], 10);
        // BFS: 11 and 12 (children) appear before 13 and 14 (grandchildren).
        let idx = |pid: u32| result.iter().position(|&p| p == pid).unwrap();
        assert!(idx(11) < idx(13));
        assert!(idx(12) < idx(14));
        assert_eq!(result.len(), 5);
    }

    #[test]
    fn all_descendants_terminates_on_cyclic_data() {
        // A PPid cycle can't appear in a healthy /proc, but the snapshot is
        // read non-atomically, so the walk must treat one as finite rather
        // than hanging the kill path.
        let src = FakeProc::new().with_status(10, 11).with_status(11, 10);
        assert_eq!(all_descendants(&src, 10), vec![10, 11]);
    }

    #[test]
    fn process_exists_matches_fake_proc_state() {
        let src = FakeProc::new().with_cmdline(42, &["foo"]);
        assert!(process_exists(&src, 42));
        assert!(!process_exists(&src, 43));
    }

    // The kernel cuts names at 15 bytes, also inside a character. The session of
    // a game with such a name ended while it ran, and closing it missed it.
    #[test]
    fn a_name_cut_inside_a_character_hides_no_process() {
        use std::os::unix::process::CommandExt;
        let name = r"printf 'abcdefghijklmn\303\251' > /proc/$$/comm";
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("{name}; while :; do sleep 0.05; done"))
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        let cut = || {
            std::fs::read(format!("/proc/{pid}/comm")).is_ok_and(|n| n == b"abcdefghijklmn\xc3\n")
        };
        let is_cut = crate::util::wait_until(cut, std::time::Duration::from_secs(3));
        let group = read_pgid(&LinuxProcSource, pid);
        let children = find_children(&LinuxProcSource, std::process::id());
        let _ = child.kill();
        let _ = child.wait();
        assert!(is_cut);
        assert_eq!(group, Some(pid));
        assert!(children.contains(&pid));
    }

    #[test]
    fn read_pgid_parses_stat_line() {
        let src = FakeProc::new().with_stat_pgrp(100, 99);
        assert_eq!(read_pgid(&src, 100), Some(99));
        // unknown pid yields None
        assert_eq!(read_pgid(&src, 200), None);
    }

    #[test]
    fn read_pgid_handles_comm_with_spaces_and_parens() {
        // /proc/<pid>/stat has the comm field wrapped in parens and it can
        // contain spaces / parens itself. `rfind(')')` slices from the *last*
        // ')', which is what `read_pgid` does.
        let src = FakeProc {
            cmdlines: std::collections::HashMap::new(),
            statuses: std::collections::HashMap::new(),
            stats: {
                let mut m = std::collections::HashMap::new();
                m.insert(101u32, "101 (my game (rc1)) S 1 222 0 0".to_string());
                m
            },
            environs: std::collections::HashMap::new(),
        };
        assert_eq!(read_pgid(&src, 101), Some(222));
    }

    #[test]
    fn read_state_finds_the_letter_behind_any_name() {
        let mut src = FakeProc::new().with_stat_pgrp(100, 99);
        src.stats
            .insert(101, "101 (a) T (b) Z 1 222 0 0".to_string());
        assert_eq!(read_state(&src, 100), Some('S'));
        assert_eq!(read_state(&src, 101), Some('Z'));
        assert_eq!(read_state(&src, 200), None);
    }

    #[test]
    fn a_process_stands_still_once_it_is_stopped_or_gone() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();
        let running = !stands_still(pid);
        let _ = crate::util::signal_pid(pid, libc::SIGSTOP);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !stands_still(pid) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let stopped = stands_still(pid);
        let _ = child.kill();
        let _ = child.wait();
        assert!(running && stopped && stands_still(pid));
    }

    #[test]
    fn process_group_alive_when_member_present() {
        let src = FakeProc::new()
            .with_stat_pgrp(100, 7777)
            .with_stat_pgrp(101, 7777)
            .with_stat_pgrp(102, 8888);
        assert!(process_group_alive(&src, 7777));
        assert!(process_group_alive(&src, 8888));
        assert!(!process_group_alive(&src, 9999));
    }

    #[test]
    fn find_process_by_cmdline_returns_first_match_in_sorted_order() {
        let src = FakeProc::new()
            .with_cmdline(300, &["AppId=480"])
            .with_cmdline(200, &["AppId=480"])
            .with_cmdline(100, &["unrelated"]);
        // sort_unstable on list_pids guarantees 200 (lowest matching PID)
        // is found first, not whichever Vec iteration order would visit.
        assert_eq!(find_process_by_cmdline(&src, "AppId=480"), Some(200));
    }
}
