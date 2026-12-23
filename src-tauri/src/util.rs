// SPDX-License-Identifier: GPL-3.0-or-later
//! Small cross-module helpers: poison-recovering mutex locking, raw signal
//! delivery, bounded subprocess waits, and a clean environment for the
//! programs the launcher starts.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Component, Path};
use std::process::{Command, ExitStatus};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Lock a mutex, recovering its inner value if the mutex was poisoned by a
/// panic in a sibling thread. Used by the MQTT threads and every watcher's
/// cleanup tail - a poisoned lock there used to crash the watcher silently
/// and leave the UI stuck on the Playing screen forever. We'd rather log
/// and keep going than drag the whole launcher down.
pub fn lock_or_recover<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| {
        log::warn!("recovered from poisoned mutex");
        e.into_inner()
    })
}

/// Polls `done` until it holds or `timeout` is over; whether it did.
pub fn wait_until(done: impl Fn() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn kill_raw(target: i32, sig: i32) -> std::io::Result<()> {
    // SAFETY: kill(2) has no memory-safety preconditions; any pid/sig
    // combination is valid to *call*, errors come back via errno.
    if unsafe { libc::kill(target, sig) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Send `sig` to a single process. Direct kill(2) instead of forking
/// `/usr/bin/kill`: no process spawn per signal, and the caller gets a real
/// errno (ESRCH = already gone, EPERM = not ours) instead of a status code.
pub fn signal_pid(pid: u32, sig: i32) -> std::io::Result<()> {
    // Both degenerate ids turn a single-process kill into a *group* kill:
    // `kill(0, sig)` targets the launcher's own process group, and any
    // value above `i32::MAX` wraps to a negative `i32`, which kill(2)
    // reads as a pgid. This sits on the SIGKILL path - fail instead.
    if pid == 0 || pid > i32::MAX as u32 {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    kill_raw(pid as i32, sig)
}

/// Send `sig` to every member of a process group.
pub fn signal_pgid(pgid: u32, sig: i32) -> std::io::Result<()> {
    // Guard the degenerate ids: `kill(-0, sig)` == `kill(0, sig)` would
    // signal the launcher's own process group, and a value above `i32::MAX`
    // wraps negative, so the negation turns the group kill into a
    // single-process kill of an unrelated pid. This sits on the SIGKILL
    // path - fail instead.
    if pgid == 0 || pgid > i32::MAX as u32 {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    kill_raw(-(pgid as i32), sig)
}

/// Raises how many files another process of this user may have open to
/// `wanted`, or to the most it is allowed to be given (its hard limit), and
/// returns the limit it has now. Never lowers it.
///
/// Set on that process alone, not on the launcher for its children to
/// inherit: games would get it too, and old ones that use `select(2)` break
/// on a file number above 1023.
pub fn raise_open_files_limit(pid: u32, wanted: u64) -> std::io::Result<u64> {
    // For prlimit(2), pid 0 is the calling process.
    if pid == 0 || pid > i32::MAX as u32 {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    let pid = pid as libc::pid_t;
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: no new limit is given, and `limit` outlives the call.
    if unsafe { libc::prlimit(pid, libc::RLIMIT_NOFILE, std::ptr::null(), &mut limit) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let raised = wanted.min(limit.rlim_max);
    if raised <= limit.rlim_cur {
        return Ok(limit.rlim_cur);
    }
    limit.rlim_cur = raised;
    // SAFETY: `limit` outlives the call, and the old limit isn't asked for.
    if unsafe { libc::prlimit(pid, libc::RLIMIT_NOFILE, &limit, std::ptr::null_mut()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(raised)
}

/// Keeps what this process has open from the programs it starts from now on
/// (what a `Command` sets up as their stdin, stdout and stderr still
/// arrives). For the last moment before the launcher restarts: libraries
/// leave some of their files inheritable, and every launcher would hold those
/// of all before it, and hand them on to its web process.
pub fn keep_open_files_private() {
    // SAFETY: only sets a flag on descriptors; none is closed or reused.
    let done = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3 as libc::c_uint,
            libc::c_uint::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    };
    if done != 0 {
        log::warn!(
            "the restarted launcher inherits open files: {}",
            std::io::Error::last_os_error()
        );
    }
}

const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Spawn `cmd`, wait up to `timeout` for it, and return its exit status plus
/// captured stdout (empty unless the caller piped it). A child that overruns
/// the deadline is killed and reaped so it can't linger as a zombie.
///
/// Every helper binary the launcher shells out to (`pactl`, `qdbus`,
/// `xdotool`, `wmctrl`) talks to a daemon over a socket and blocks
/// for as long as that daemon is wedged, and the callers are Tauri command
/// handlers and the MQTT network thread.
///
/// stdout is drained only after the child exits, which is fine for the
/// handful of short lines these tools print but would deadlock on a command
/// that fills the 64 KiB pipe buffer.
pub fn run_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
) -> std::io::Result<(ExitStatus, String)> {
    let mut child = cmd.spawn()?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut stdout = String::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_string(&mut stdout);
                }
                return Ok((status, stdout));
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(WAIT_POLL_INTERVAL),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("timed out after {timeout:?}"),
                ));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        }
    }
}

/// Env vars a bundle/AppImage exports for *its own* runtime, removed whatever
/// their value: inherited by a spawned game they make it resolve the
/// launcher's libs instead of its own, surfacing as dynamic-linker "undefined
/// symbol" crashes (e.g. an emulator AppImage picking up the launcher's libpng
/// and dying on `png_get_num_frames`).
const LEAKED_RUNTIME_ENV_VARS: &[&str] = &[
    "LD_LIBRARY_PATH",
    "LD_PRELOAD",
    "APPDIR",
    "APPIMAGE",
    "ARGV0",
    "OWD",
];

/// Starts `cmd` with the environment the launcher had before its AppImage set
/// it up. Besides `LEAKED_RUNTIME_ENV_VARS`, AppRun and its GTK hook point
/// PYTHONHOME, PYTHONPATH, PATH, XDG_DATA_DIRS, GTK_PATH, … into the mount
/// (Proton's python3 then fails to import `encodings`), and a launcher that
/// restarted itself carries the mounts of earlier instances too. Variables the
/// caller set on `cmd` are left as they are.
pub fn sanitize_child_env(cmd: &mut Command) {
    let appdir = std::env::var_os("APPDIR");
    sanitize_child_env_from(cmd, std::env::vars_os(), appdir.as_deref());
}

fn sanitize_child_env_from(
    cmd: &mut Command,
    inherited: impl IntoIterator<Item = (OsString, OsString)>,
    appdir: Option<&OsStr>,
) {
    let set_by_caller: HashSet<OsString> = cmd.get_envs().map(|(k, _)| k.to_owned()).collect();
    for (key, value) in inherited {
        if set_by_caller.contains(&key) {
            continue;
        }
        match without_appimage_paths(&value, appdir) {
            Scrub::Keep => {}
            Scrub::Remove => {
                cmd.env_remove(&key);
            }
            Scrub::Set(cleaned) => {
                cmd.env(&key, cleaned);
            }
        }
    }
    for var in LEAKED_RUNTIME_ENV_VARS {
        cmd.env_remove(var);
    }
}

#[derive(Debug, PartialEq)]
enum Scrub {
    Keep,
    Remove,
    Set(String),
}

/// `value` read as a `:`-separated list, without its entries inside an
/// AppImage: the running one (`appdir`), or any AppImage's mount
/// (`/tmp/.mount_*`) or extraction (`/tmp/appimage_extracted_*`). Empty
/// entries go too once something was removed: AppRun appends the original
/// value after a `:`, leaving one when the variable was unset, and an empty
/// entry means "the current directory" to PATH and PYTHONPATH.
fn without_appimage_paths(value: &OsStr, appdir: Option<&OsStr>) -> Scrub {
    let Some(value) = value.to_str() else {
        return Scrub::Keep;
    };
    let appdir = appdir.filter(|a| !a.is_empty()).map(Path::new);
    let inside = |entry: &str| {
        let path = Path::new(entry);
        appdir.is_some_and(|a| path.starts_with(a))
            || path.components().any(|c| match c {
                Component::Normal(name) => name.to_str().is_some_and(|n| {
                    n.starts_with(".mount_") || n.starts_with("appimage_extracted_")
                }),
                _ => false,
            })
    };
    if !value.split(':').any(inside) {
        return Scrub::Keep;
    }
    let kept: Vec<&str> = value
        .split(':')
        .filter(|e| !e.is_empty() && !inside(e))
        .collect();
    if kept.is_empty() {
        Scrub::Remove
    } else {
        Scrub::Set(kept.join(":"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_pid_zero_probe_succeeds_on_own_process() {
        // Signal 0 performs the permission/existence check without
        // delivering anything - safe to aim at ourselves.
        assert!(signal_pid(std::process::id(), 0).is_ok());
    }

    #[test]
    fn the_open_files_limit_of_another_process_is_raised_but_never_lowered() {
        let soft_limit = |pid: u32| -> u64 {
            let limits = std::fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
            let line = limits.lines().find(|l| l.starts_with("Max open files"));
            line.unwrap()
                .split_whitespace()
                .nth(3)
                .unwrap()
                .parse()
                .unwrap()
        };
        let mut child = Command::new("sh")
            .args(["-c", "ulimit -Sn 300; ulimit -Hn 900; echo; exec sleep 30"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // The line says that the limits are set.
        let mut ready = [0u8; 1];
        child.stdout.take().unwrap().read_exact(&mut ready).unwrap();
        let pid = child.id();
        let own = soft_limit(std::process::id());

        assert_eq!(raise_open_files_limit(pid, 500).unwrap(), 500);
        assert_eq!(soft_limit(pid), 500);
        assert_eq!(raise_open_files_limit(pid, 400).unwrap(), 500);
        assert_eq!(soft_limit(pid), 500);
        // As far as the hard limit goes.
        assert_eq!(raise_open_files_limit(pid, 524_288).unwrap(), 900);
        assert_eq!(soft_limit(pid), 900);
        assert_eq!(soft_limit(std::process::id()), own);

        child.kill().unwrap();
        child.wait().unwrap();
        assert!(raise_open_files_limit(pid, 500).is_err());
        assert!(raise_open_files_limit(0, 500).is_err());
    }

    #[test]
    fn a_program_started_after_going_private_inherits_no_open_files() {
        const CHILD: &str = "SIDEQUEST_TEST_PRIVATE_FILES";
        // The flag is set on every file of the process: in one of its own, or
        // it would reach the tests that run beside this one.
        if std::env::var_os(CHILD).is_none() {
            let status = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "util::tests::a_program_started_after_going_private_inherits_no_open_files",
                ])
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let file = std::fs::File::open("/dev/null").unwrap();
        let fd = std::os::fd::AsRawFd::as_raw_fd(&file);
        // SAFETY: `fd` is open; this clears its close-on-exec flag.
        assert_eq!(unsafe { libc::fcntl(fd, libc::F_SETFD, 0) }, 0);
        let inherited = || {
            Command::new("test")
                .args(["-e", &format!("/proc/self/fd/{fd}")])
                .status()
                .unwrap()
                .success()
        };
        assert!(inherited());
        keep_open_files_private();
        assert!(!inherited());
        // Still open here.
        assert!(file.metadata().is_ok());
    }

    #[test]
    fn signal_pgid_rejects_zero() {
        assert!(signal_pgid(0, 0).is_err());
    }

    #[test]
    fn signal_pgid_rejects_ids_above_i32_max() {
        // `-(u32::MAX as i32)` is 1: without the guard this would signal
        // pid 1 instead of failing.
        for pgid in [i32::MAX as u32 + 1, u32::MAX] {
            let err = signal_pgid(pgid, 0).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        }
    }

    #[test]
    fn signal_pid_rejects_zero() {
        // kill(0, sig) would signal the launcher's own process group.
        let err = signal_pid(0, 0).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[test]
    fn signal_pid_rejects_ids_above_i32_max() {
        // Regression: `pid as i32` wrapped negative here, silently turning a
        // single-process kill into a process-group kill.
        for pid in [i32::MAX as u32 + 1, u32::MAX] {
            let err = signal_pid(pid, 0).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        }
    }

    #[test]
    fn signal_pid_reports_esrch_for_nonexistent_pid() {
        // i32::MAX - 1 is far above kernel.pid_max (default 4194304), so it
        // can never be a live PID. (Values that don't fit i32 would wrap
        // into negative pgid targets - PIDs never exceed i32 on Linux.)
        let err = signal_pid((i32::MAX - 1) as u32, 0).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(libc::ESRCH));
    }

    // The two tests below spawn real coreutils binaries (`echo`, `sleep`),
    // which are present on every target the launcher supports.

    #[test]
    fn run_with_timeout_returns_status_and_stdout_for_a_fast_command() {
        let mut cmd = Command::new("echo");
        cmd.arg("hello").stdout(std::process::Stdio::piped());
        let (status, stdout) = run_with_timeout(&mut cmd, Duration::from_secs(5)).unwrap();
        assert!(status.success());
        assert_eq!(stdout.trim(), "hello");
    }

    #[test]
    fn run_with_timeout_kills_a_hung_child() {
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        let started = Instant::now();
        let err = run_with_timeout(&mut cmd, Duration::from_millis(100)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timeout should fire promptly, took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn lock_or_recover_recovers_from_poisoned_mutex() {
        use std::sync::Arc;
        let m = Arc::new(Mutex::new(0_u32));
        let mc = Arc::clone(&m);
        let _ = std::thread::spawn(move || {
            let mut guard = mc.lock().unwrap();
            *guard = 7;
            panic!("intentional poison");
        })
        .join();
        assert!(m.is_poisoned());
        assert_eq!(*lock_or_recover(&m), 7);
    }

    const MOUNT: &str = "/tmp/.mount_SideLaFfCjnM";

    fn scrub(value: &str) -> Scrub {
        without_appimage_paths(OsStr::new(value), Some(OsStr::new(MOUNT)))
    }

    // Regression: a Proton game died with "Failed to import encodings
    // module" - the launcher's AppImage PYTHONHOME / PYTHONPATH (including a
    // stale mount from an earlier instance) reached Proton's python3.
    #[test]
    fn appimage_python_vars_are_removed() {
        assert_eq!(scrub("/tmp/.mount_SideLaFfCjnM/usr/"), Scrub::Remove);
        assert_eq!(
            scrub("/tmp/.mount_SideLaFfCjnM/usr/share/pyshared/:/tmp/.mount_SideLalepIND/usr/share/pyshared/:"),
            Scrub::Remove
        );
    }

    #[test]
    fn appimage_entries_are_taken_out_of_path_lists() {
        assert_eq!(
            scrub("/tmp/.mount_SideLaFfCjnM/usr/share/:/tmp/.mount_SideLaFfCjnM//usr/share:/usr/share:/usr/local/share"),
            Scrub::Set("/usr/share:/usr/local/share".into())
        );
        assert_eq!(
            scrub("/tmp/.mount_SideLaFfCjnM/usr/bin/::/usr/bin:/bin"),
            Scrub::Set("/usr/bin:/bin".into())
        );
    }

    #[test]
    fn extracted_and_custom_appdirs_count_as_appimage() {
        assert_eq!(
            scrub("/tmp/appimage_extracted_0123abcd/usr/lib"),
            Scrub::Remove
        );
        assert_eq!(
            without_appimage_paths(
                OsStr::new("/opt/SideLauncher.AppDir/usr/lib/gtk-3.0"),
                Some(OsStr::new("/opt/SideLauncher.AppDir"))
            ),
            Scrub::Remove
        );
    }

    #[test]
    fn values_without_appimage_paths_are_kept() {
        for value in ["Adwaita:light", "/home/player", "/usr/bin::/bin", "", "fps"] {
            assert_eq!(scrub(value), Scrub::Keep, "{value:?}");
        }
        // A directory that merely contains the word is not a mount.
        assert_eq!(scrub("/home/player/my.mount_notes"), Scrub::Keep);
    }

    fn env_of(cmd: &Command) -> Vec<(String, Option<String>)> {
        let mut envs: Vec<_> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        envs.sort();
        envs
    }

    #[test]
    fn child_env_loses_the_launchers_appimage_runtime() {
        let inherited = [
            ("PYTHONHOME", "/tmp/.mount_SideLaFfCjnM/usr/"),
            ("PATH", "/tmp/.mount_SideLaFfCjnM/usr/bin/:/usr/bin"),
            ("GTK_THEME", "Adwaita:light"),
            ("HOME", "/home/sidequest"),
            (
                "GDK_PIXBUF_MODULE_FILE",
                "/tmp/.mount_SideLaFfCjnM//usr/lib/loaders.cache",
            ),
        ]
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let mut cmd = Command::new("true");
        cmd.env("LD_LIBRARY_PATH", "/launcher/lib")
            .env("LD_PRELOAD", "/launcher/shim.so")
            .env("APPDIR", MOUNT)
            // Set by the caller on purpose: never rewritten.
            .env("STEAM_COMPAT_DATA_PATH", "/tmp/.mount_SideLaFfCjnM/prefix");
        sanitize_child_env_from(&mut cmd, inherited, Some(OsStr::new(MOUNT)));

        let s = |v: &str| Some(v.to_string());
        assert_eq!(
            env_of(&cmd),
            vec![
                ("APPDIR".into(), None),
                ("APPIMAGE".into(), None),
                ("ARGV0".into(), None),
                ("GDK_PIXBUF_MODULE_FILE".into(), None),
                ("LD_LIBRARY_PATH".into(), None),
                ("LD_PRELOAD".into(), None),
                ("OWD".into(), None),
                ("PATH".into(), s("/usr/bin")),
                ("PYTHONHOME".into(), None),
                (
                    "STEAM_COMPAT_DATA_PATH".into(),
                    s("/tmp/.mount_SideLaFfCjnM/prefix")
                ),
            ]
        );
    }
}
