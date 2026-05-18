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
        // Default impl reads from `/proc` directly so test ProcSources don't
        // need to override unless they specifically exercise pgid tracking.
        let _ = pid;
        None
    }
}

/// Real `/proc` source backed by `std::fs`. Zero-sized — construct it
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
        // pick — used by the Steam watcher to track a stable `watched_pid`
        // for pause/resume, and matched by `FakeProc` in tests.
        pids.sort_unstable();
        pids
    }

    fn read_status(&self, pid: u32) -> Option<String> {
        std::fs::read_to_string(format!("/proc/{}/status", pid)).ok()
    }

    fn read_cmdline(&self, pid: u32) -> Option<Vec<u8>> {
        std::fs::read(format!("/proc/{}/cmdline", pid)).ok()
    }

    fn exists(&self, pid: u32) -> bool {
        std::path::Path::new(&format!("/proc/{}", pid)).exists()
    }

    fn read_stat(&self, pid: u32) -> Option<String> {
        std::fs::read_to_string(format!("/proc/{}/stat", pid)).ok()
    }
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
/// substring. Like [`find_process_by_cmdline`] but exhaustive — used to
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

    let mut result = vec![root];
    let mut queue = std::collections::VecDeque::from([root]);
    while let Some(pid) = queue.pop_front() {
        if let Some(kids) = children_of.get(&pid) {
            for &kid in kids {
                result.push(kid);
                queue.push_back(kid);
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

/// Returns true if any process currently in `/proc` belongs to the given
/// process group. Used to tell whether a game spawned in its own pgrp is
/// still alive after the direct child (a wrapper, shell, or launcher) has
/// exited — wrapper-based games (Steam-launched executables, Wine helpers,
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
    }

    impl FakeProc {
        fn new() -> Self {
            Self {
                cmdlines: HashMap::new(),
                statuses: HashMap::new(),
                stats: HashMap::new(),
            }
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
}
