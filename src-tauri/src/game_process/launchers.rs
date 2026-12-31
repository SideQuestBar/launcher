// SPDX-License-Identifier: GPL-3.0-or-later
//! Per-launcher-variant launch routines and the public `launch()` dispatcher.
//!
//! Each routine here is responsible for spawning the game process (or
//! finding it via `/proc` scan, in the case of Steam / emulator AppImages
//! that re-fork internally), wiring up stdout/stderr capture where
//! applicable, and spawning a watcher thread that emits `game_started` /
//! `game_stopped` events to the frontend.
//!
//! The [`super::GameProcessManager`] state fields are mutated directly via
//! the `pub(super)` visibility set in [`super::mod`]; that's intentional -
//! the launchers all juggle the same small set of locks (current_game_id,
//! game_running, game_started_at, watched_pid, …), and an abstraction over
//! them would be more noise than the handful of direct call sites save.

use super::{GameProcessManager, LaunchRequest, SessionLaunch};
use crate::config::{expand_tilde, RunnersConfig};
use crate::mqtt_state::SharedLauncherState;
use crate::remote::incidents::{GameExit, OutputTail};
use crate::types::{
    GameStartedPayload, GameStoppedPayload, Launcher, LauncherError, LauncherStatus,
};
use std::{
    io::{BufRead, BufReader, Read},
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::Emitter;

use crate::util::{lock_or_recover, sanitize_child_env, wait_until};

/// Interval between playtime checkpoints. Bounds how much of a session a hard
/// power cut on a cabinet can destroy (the failure mode `PlaytimeStore`'s
/// pre-rename fsync already guards the file itself against) while keeping the
/// write rate - one small fsync'd rename per game per minute - negligible.
const PLAYTIME_CHECKPOINT_INTERVAL_SECS: u64 = 60;

/// The per-session [`GameProcessManager`] slots every watcher thread updates.
///
/// Bundled into one struct because each launcher used to clone the same
/// handful of `Arc`s by hand and hand them to `finish_session` individually,
/// which had already grown past the `too_many_arguments` threshold.
#[derive(Clone)]
struct SessionHandles {
    running: Arc<Mutex<bool>>,
    paused: Arc<Mutex<bool>>,
    game_id: Arc<Mutex<Option<String>>>,
    started: Arc<Mutex<Option<Instant>>>,
    watched: Arc<Mutex<Option<u32>>>,
    process_group: Arc<Mutex<Option<u32>>>,
    game_tag: Arc<Mutex<Option<String>>>,
    credited: Arc<Mutex<u64>>,
    playtime: Arc<crate::playtime::PlaytimeStore>,
    launch: Arc<Mutex<Option<SessionLaunch>>>,
    restarting: Arc<AtomicBool>,
    stop_requested: Arc<AtomicBool>,
}

impl SessionHandles {
    fn from_manager(m: &GameProcessManager) -> Self {
        Self {
            running: Arc::clone(&m.game_running),
            paused: Arc::clone(&m.game_paused),
            game_id: Arc::clone(&m.current_game_id),
            started: Arc::clone(&m.game_started_at),
            watched: Arc::clone(&m.watched_pid),
            process_group: Arc::clone(&m.process_group),
            game_tag: Arc::clone(&m.game_tag),
            credited: Arc::clone(&m.session_credited_secs),
            playtime: Arc::clone(&m.playtime),
            launch: Arc::clone(&m.session_launch),
            restarting: Arc::clone(&m.restarting),
            stop_requested: Arc::clone(&m.stop_requested),
        }
    }

    /// Writes the playtime accrued since the last checkpoint without ending
    /// the session; returns the seconds credited by this call.
    ///
    /// The whole read-modify-write runs under the `credited` lock, so a
    /// checkpoint thread left over from a previous session that ticks
    /// concurrently with the current one can only ever compute a zero delta -
    /// it can't double-count.
    ///
    /// Lock order is `credited` → `started` → `game_id`, matching
    /// [`end_session_state`].
    fn checkpoint_playtime(&self) -> u64 {
        let mut credited = lock_or_recover(&self.credited);
        let elapsed = match *lock_or_recover(&self.started) {
            Some(i) => i.elapsed().as_secs(),
            None => return 0,
        };
        let gid = match lock_or_recover(&self.game_id).clone() {
            Some(g) if !g.is_empty() => g,
            _ => return 0,
        };
        let delta = elapsed.saturating_sub(*credited);
        if delta == 0 {
            return 0;
        }
        self.playtime.add(&gid, delta);
        *credited = elapsed;
        delta
    }
}

/// Checkpoints playtime on a timer until the session ends.
///
/// Playtime used to reach disk only when a game exited, so pulling the plug on
/// a cabinet mid-session threw the whole session away. Sleeping before the
/// first checkpoint means a session shorter than one interval never writes and
/// is recorded in one go by [`end_session_state`].
fn spawn_playtime_checkpointer(handles: SessionHandles) {
    // A restarted game is running again long before the next tick: the
    // thread belongs to one session, not to whatever runs by then.
    let session = *lock_or_recover(&handles.started);
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(
            PLAYTIME_CHECKPOINT_INTERVAL_SECS,
        ));
        if *lock_or_recover(&handles.started) != session {
            return;
        }
        handles.checkpoint_playtime();
    });
}

/// Clears the per-launch tracking state and records the playtime the periodic
/// checkpoint hasn't already written. Returns the game id and the session's
/// total elapsed seconds.
///
/// Split out of [`finish_session`] so it can be exercised without a Tauri
/// `AppHandle`.
fn end_session_state(handles: &SessionHandles) -> (String, u64) {
    *lock_or_recover(&handles.watched) = None;
    *lock_or_recover(&handles.process_group) = None;
    *lock_or_recover(&handles.game_tag) = None;
    // A session that ends without going through `stop()` - crash, OOM kill,
    // quit from inside the game - used to leave `game_paused` latched from the
    // in-game menu. The next launch then saw `paused == true`, so the Guide
    // button skipped both `pause()` and `focus_launcher()`: no way back to the
    // menu on a keyboard-less cabinet.
    *lock_or_recover(&handles.paused) = false;

    let mut credited = lock_or_recover(&handles.credited);
    let elapsed_secs = lock_or_recover(&handles.started)
        .take()
        .map(|i| i.elapsed().as_secs())
        .unwrap_or(0);
    let gid = lock_or_recover(&handles.game_id).take().unwrap_or_default();
    let unbilled = elapsed_secs.saturating_sub(*credited);
    if !gid.is_empty() && unbilled > 0 {
        handles.playtime.add(&gid, unbilled);
    }
    *credited = 0;
    (gid, elapsed_secs)
}

/// Takes the launch of the session that is ending; returns it when the game
/// was closed to be started again, holding off other launches from here on.
/// Call while the game still counts as running: after that, only `restarting`
/// keeps them out.
fn take_restart(handles: &SessionHandles) -> Option<LaunchRequest> {
    let mut launch = lock_or_recover(&handles.launch);
    let request = launch.take().filter(|l| l.restart)?.request;
    handles.restarting.store(true, Ordering::SeqCst);
    // The one that closed the game. From here on a stop calls the restart off.
    handles.stop_requested.store(false, Ordering::SeqCst);
    Some(request)
}

/// How long the end of a session, and a restart, wait for what is left of the
/// closed game. Longer than the SIGTERM grace period, after which the rest is
/// killed.
const EXIT_WAIT: Duration = Duration::from_secs(10);

/// The very end of a session: back to the launcher, or, for `restart`, the
/// game once more. `gone` tells that no process of the ended session is left:
/// a second instance would share its save files, sockets and Wine prefix, and
/// the Steam and emulator scans would take the old process for the new one.
fn after_session(
    app_handle: &tauri::AppHandle,
    shared: &Arc<SharedLauncherState>,
    stop_requested: &AtomicBool,
    restart: Option<LaunchRequest>,
    gone: impl Fn() -> bool,
) {
    let Some(request) = restart else {
        refocus_launcher_after_exit(app_handle);
        return;
    };
    if !wait_until(
        || gone() || stop_requested.load(Ordering::SeqCst),
        EXIT_WAIT,
    ) {
        log::warn!(
            "restarting '{}' although processes of the closed game are still there",
            request.game_id
        );
    }
    crate::launch::restart(app_handle, shared, &request);
}

/// Resets the session state and has `put_away` take care of what belongs to
/// the session (its record, saves and memory cards), given the game, its
/// seconds and whether it is being restarted. The game counts as running until
/// that is done: a launch in between would have its cards and files swapped
/// under it.
fn end_session(
    handles: &SessionHandles,
    put_away: impl FnOnce(&str, u64, bool),
) -> (String, u64, Option<LaunchRequest>) {
    let restart = take_restart(handles);
    let (gid, elapsed_secs) = end_session_state(handles);
    put_away(&gid, elapsed_secs, restart.is_some());
    *lock_or_recover(&handles.running) = false;
    (gid, elapsed_secs, restart)
}

/// Shared cleanup tail for every watcher thread: ends the session (see
/// [`end_session`]), flips the launcher back to Menu, and emits
/// `game_stopped`. Returns the game id and elapsed seconds so each watcher can
/// add its own context to the exit log line, and the launch to repeat when the
/// game is being restarted (for [`after_session`]). The three watcher tails had
/// already drifted apart once (a stale `stop_requested` reset was missing from
/// one of them) - keep all common steps in here.
///
/// `exit` is what the watcher knows about how the game ended and `output` the
/// last lines it wrote; remote management reports an exit that looks like a
/// failure.
fn finish_session(
    app_handle: &tauri::AppHandle,
    shared: &SharedLauncherState,
    handles: &SessionHandles,
    exit: GameExit,
    output: &OutputTail,
) -> (String, u64, Option<LaunchRequest>) {
    let exit_code = exit.exit_code;
    let mut progress_saved = false;
    let (gid, elapsed_secs, restart) = end_session(handles, |gid, duration_secs, restarting| {
        let exit = GameExit {
            duration_secs,
            ..exit
        };
        crate::remote::on_game_exit(app_handle, gid, &exit, || {
            // The output readers can be a few lines behind the exit, and those
            // last lines are the ones that say why.
            std::thread::sleep(std::time::Duration::from_millis(100));
            output.lines()
        });
        // Remote management's session log uses the same clock as playtime. A
        // local append only - never waits on the network.
        progress_saved = crate::remote::on_session_end(app_handle, gid, duration_secs, restarting);
        // After the remote hook, which reads a player's cards for upload.
        crate::memory_cards::on_session_end(app_handle, gid);
    });

    match &restart {
        Some(_) => shared.set_status_and_game(LauncherStatus::Launching, Some(gid.clone())),
        None => shared.set_status_and_game(LauncherStatus::Menu, None),
    }
    let _ = app_handle.emit(
        "game_stopped",
        GameStoppedPayload {
            game_id: gid.clone(),
            exit_code,
            restarting: restart.is_some(),
            progress_saved,
        },
    );
    (gid, elapsed_secs, restart)
}

/// The longest piece of a game's output handed on as one line.
const MAX_LINE_BYTES: usize = 4096;

/// Where the text starts and ends that a terminal shows of `line`: what follows
/// a carriage return replaces what was there.
fn shown(line: &[u8]) -> (usize, usize) {
    let end = line
        .iter()
        .rposition(|b| *b != b'\r')
        .map_or(0, |at| at + 1);
    let start = line[..end].iter().rposition(|b| *b == b'\r');
    (start.map_or(0, |at| at + 1), end)
}

/// Streams `reader` line by line into `on_line`, decoding with
/// `String::from_utf8_lossy`. Never holds more than [`MAX_LINE_BYTES`]: a game
/// may rewrite one status line for hours, or write no newline at all.
///
/// `BufRead::lines()` yields `Err(InvalidData)` for a line that isn't valid
/// UTF-8, and the `map_while(Result::ok)` this replaced ended the iterator
/// there: the reader thread returned, dropped its end of the pipe, and the
/// game's *next* write to that fd raised SIGPIPE - whose default disposition
/// is to terminate the process. One Latin-1 or binary log line was enough to
/// kill a running game mid-session. Lossy decoding keeps the pipe drained
/// until real EOF.
fn drain_lines<R: Read>(reader: R, mut on_line: impl FnMut(String)) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        let room = (MAX_LINE_BYTES - line.len()) as u64;
        let ended = match reader.by_ref().take(room).read_until(b'\n', &mut line) {
            Ok(0) if line.is_empty() => return,
            Ok(0) => true,
            Ok(_) => line.last() == Some(&b'\n'),
            Err(e) => {
                log::debug!("game output reader stopped: {e}");
                return;
            }
        };
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        let (start, end) = shown(&line);
        if ended || start == 0 {
            on_line(String::from_utf8_lossy(&line[start..end]).into_owned());
            line.clear();
        } else {
            line.drain(..start);
        }
    }
}

/// Waits on `child` from a background thread. Rust does not reap a dropped
/// [`Child`], so a fire-and-forget spawn (`xdg-open`, the emulator AppImage
/// wrapper) otherwise leaves a defunct process around for the launcher's whole
/// lifetime. Backgrounded rather than inline so a wrapper that unexpectedly
/// blocks can't stall the launch path.
fn reap_in_background(mut child: Child) {
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

/// Cmdline needle used to find the real emulator process behind an AppImage
/// wrapper.
///
/// NUL-terminated so the disc path matches a *complete* argv entry: `/games/
/// disc.cue` used to also match an unrelated process holding
/// `/games/disc.cue.bak` or `…/disc.cue.log`, and that process would then be
/// adopted as "the emulator" - and SIGKILLed by the abort sweep. It cannot
/// distinguish a process legitimately carrying the exact same path as one of
/// its own arguments (an editor, `md5sum`); that remains the known limit of
/// cmdline-based identification.
fn iso_scan_needle(iso_path: &str) -> String {
    format!("{iso_path}\0")
}

/// PIDs whose `/proc/<pid>/stat` pgrp field equals `pgid`.
fn group_members<S: crate::proc::ProcSource + ?Sized>(src: &S, pgid: u32) -> Vec<u32> {
    src.list_pids()
        .into_iter()
        .filter(|pid| crate::proc::read_pgid(src, *pid) == Some(pgid))
        .collect()
}

/// SIGKILLs every process currently in `pgid` plus their descendants,
/// addressing each by PID rather than via `kill(2)`'s negative-pgid form.
/// Returns the PIDs signalled.
///
/// By the time the pgrp drain loop gives up, the group leader is the direct
/// child the watcher has already reaped - its PID is free for reuse, so
/// `kill(-pgid)` could land on an unrelated group that inherited the recycled
/// pgid, and `kill_process_tree(pgid)` would walk a recycled PID's tree.
/// Enumerating the members from a fresh `/proc` snapshot reduces that to the
/// ordinary PID-recycle race every signal path already carries: a member would
/// have to die *and* be replaced between the snapshot and the `kill`.
fn kill_process_group_members(pgid: u32) -> Vec<u32> {
    let src = crate::proc::LinuxProcSource;
    let members = group_members(&src, pgid);
    // A member that called setpgid() left the group but is still part of the
    // game, so pull in each member's descendants from the same snapshot.
    let mut targets = members.clone();
    for member in &members {
        for pid in crate::proc::all_descendants(&src, *member) {
            if !targets.contains(&pid) {
                targets.push(pid);
            }
        }
    }
    for pid in &targets {
        let _ = crate::util::signal_pid(*pid, libc::SIGKILL);
    }
    targets
}

/// How soon after its launch the program in the package has to exit to be taken
/// for one that only starts the real game. What a game that was played for
/// longer leaves behind are its helpers, and nobody waits for those.
const HANDOVER: Duration = Duration::from_secs(3 * 60);

/// Whether this is the command line of a Windows program of the game, and not
/// of one that Wine or Proton runs beside it, nor of a crash reporter (it stays
/// until somebody clicks, which nobody can at a cabinet).
fn is_windows_game(cmdline: &[u8]) -> bool {
    let program = cmdline.split(|b| *b == 0).next().unwrap_or_default();
    let program = String::from_utf8_lossy(program)
        .to_lowercase()
        .replace('/', "\\");
    let program = program.trim_start_matches(r"\??\");
    let name = program.rsplit('\\').next().unwrap_or_default();
    let on_a_drive = program.get(1..3) == Some(r":\");
    (on_a_drive || name.ends_with(".exe"))
        && !program.starts_with(r"c:\windows\")
        && name != "xalia.exe"
        && !name.contains("crash")
}

/// A running Windows program of the game that was launched with `tag`.
fn windows_game(tag: &str) -> Option<u32> {
    use crate::proc::ProcSource;
    let is_game = |pid: &u32| {
        let cmdline = crate::proc::LinuxProcSource.read_cmdline(*pid);
        cmdline.is_some_and(|cmdline| is_windows_game(&cmdline))
    };
    super::tagged_processes(tag).into_iter().find(is_game)
}

/// Waits for the rest of a launch whose direct child has exited: when that was
/// a wrapper that forked the real game, members of the pgrp are still alive.
/// Two early-exit paths:
///   * `stop()` flipped `stop_requested` - the user clicked Stop and is
///     waiting on us. SIGKILL the pgrp and bail.
///   * 60 s sanity cap - non-Steam runaways (Wine helper, orphaned daemon)
///     shouldn't pin the launcher forever.
///
/// The real game that a Windows program started (the child exited within
/// [`HANDOVER`], `played` is how long it ran) is waited for without a cap. Wine
/// has usually moved it out of the pgrp.
///
/// Returns the seconds it took.
fn drain_launch(handles: &SessionHandles, pgid: u32, tag: &str, played: Duration) -> u64 {
    const PGRP_DRAIN_TIMEOUT_SECS: u64 = 60;
    let stop_requested = &handles.stop_requested;
    let proc_src = crate::proc::LinuxProcSource;
    let mut pgrp_alive = crate::proc::process_group_alive(&proc_src, pgid);
    let mut game_secs: u64 = 0;
    while let Some(game) = (played < HANDOVER)
        .then(|| windows_game(tag))
        .flatten()
        .filter(|_| !stop_requested.load(Ordering::SeqCst))
    {
        if game_secs == 0 {
            log::info!(
                "Direct child of pgid {pgid} exited but had started another Windows program (pid {game}) - keeping game state until that exits"
            );
        }
        pgrp_alive = pgrp_alive && crate::proc::process_group_alive(&proc_src, pgid);
        if !pgrp_alive {
            // The number is free for reuse: a pause or a stop would hit others.
            *lock_or_recover(&handles.watched) = None;
            *lock_or_recover(&handles.process_group) = crate::proc::read_pgid(&proc_src, game);
        }
        std::thread::sleep(Duration::from_secs(1));
        game_secs += 1;
    }

    let mut waited_secs: u64 = 0;
    let mut gave_up = false;
    while pgrp_alive && crate::proc::process_group_alive(&proc_src, pgid) {
        if stop_requested.load(Ordering::SeqCst) {
            let killed = kill_process_group_members(pgid);
            log::info!(
                "Pgrp {pgid} drain interrupted by stop request - SIGKILL'd {} member(s): {killed:?}",
                killed.len()
            );
            break;
        }
        if waited_secs == 0 {
            log::info!(
                "Direct child of pgid {pgid} exited but pgrp still has live members - keeping game state until they exit"
            );
        }
        std::thread::sleep(Duration::from_secs(1));
        waited_secs += 1;
        if waited_secs > PGRP_DRAIN_TIMEOUT_SECS {
            let killed = kill_process_group_members(pgid);
            super::kill_tagged_processes(tag);
            log::warn!(
                "Pgrp {pgid} still alive after {PGRP_DRAIN_TIMEOUT_SECS}s - SIGKILL'd {} member(s) {killed:?} and flipping back to menu",
                killed.len()
            );
            gave_up = true;
            break;
        }
    }
    // What had left the group was told to end as well: a game that saves then
    // has to be done before its save is collected.
    if (gave_up || stop_requested.load(Ordering::SeqCst))
        && !wait_until(|| super::tagged_processes(tag).is_empty(), EXIT_WAIT)
    {
        log::warn!("Processes of the closed game (pgid {pgid}) are still there");
    }
    game_secs + waited_secs
}

/// Give the compositor a beat to react to the game window disappearing,
/// then pull focus back to the launcher.
fn refocus_launcher_after_exit(app_handle: &tauri::AppHandle) {
    std::thread::sleep(std::time::Duration::from_millis(200));
    crate::window_utils::focus_launcher(app_handle);
}

/// Allowlist of environment-variable prefixes that may be set via the
/// per-game `extraEnv` field for Proton launches. A malicious or careless
/// config could otherwise inject `LD_PRELOAD=/tmp/evil.so` or rewrite `PATH`
/// for the spawned child. Vars outside the allowlist are dropped with a
/// `warn!` so the operator sees what was rejected.
const PROTON_ENV_ALLOWLIST_PREFIXES: &[&str] = &[
    "DXVK_",
    "PROTON_",
    "PROTONFIXES_",
    "VKD3D_",
    "VK_",
    "WINE",
    "STEAM_",
    "MANGOHUD",
    "SDL_",
    "RADV_",
    "MESA_",
    "__GL",
    "__NV_",
    "GAMEMODE",
    "GAMESCOPE_",
];

fn proton_env_allowed(name: &str) -> bool {
    PROTON_ENV_ALLOWLIST_PREFIXES
        .iter()
        .any(|p| name.starts_with(p))
}

/// Build DuckStation's argv: the configured switches, then `--`, then the
/// disc path. DuckStation documents its usage as `[parameters] [--] [boot
/// filename]`; the `--` separator is what makes a path containing spaces or a
/// leading dash be treated as the disc to boot rather than as an unknown
/// switch (which leaves DuckStation sitting on its own UI instead of starting
/// the game). The separator is harmless for plain paths, so it's always added.
/// Where this station's emulators are, for an `executable` option that
/// starts one itself (a challenge script around a PlayStation game).
fn runner_env(runners: &RunnersConfig) -> Vec<(String, String)> {
    [
        ("SIDELAUNCHER_PCSX2", &runners.pcsx2.app_image),
        ("SIDELAUNCHER_PCSX2_INI", &runners.pcsx2.settings_ini),
        ("SIDELAUNCHER_DUCKSTATION", &runners.duckstation.app_image),
        (
            "SIDELAUNCHER_DUCKSTATION_INI",
            &runners.duckstation.settings_ini,
        ),
    ]
    .into_iter()
    .map(|(name, path)| (name.to_string(), expand_tilde(path)))
    .collect()
}

fn duckstation_args(args: &[String], iso_path: &str) -> Vec<String> {
    let mut argv: Vec<String> = args.to_vec();
    argv.push("--".to_string());
    argv.push(iso_path.to_string());
    argv
}

/// How a Steam game is started. Without launch parameters, the
/// `steam://rungameid/` URL through `xdg-open`, which reaches any Steam
/// install. With them, `steam -applaunch`: Steam asks for confirmation before
/// running a `steam://run/<id>//<args>` URL with parameters, and nobody at a
/// cabinet can answer that.
fn steam_command(app_id: u64, args: &[String]) -> (&'static str, Vec<String>) {
    if args.is_empty() {
        return ("xdg-open", vec![format!("steam://rungameid/{app_id}")]);
    }
    let mut argv = vec!["-applaunch".to_string(), app_id.to_string()];
    argv.extend(args.iter().cloned());
    ("steam", argv)
}

/// Closes what is there of a stopped Steam game and waits until all of it is
/// gone, `stopping` (what the stop has already told to end) included: a game
/// that saves when it is told to quit has to be done before the save is
/// collected.
fn end_steam_app(app_id: u64, stopping: &Mutex<Vec<u32>>) {
    let mut pids = std::mem::take(&mut *lock_or_recover(stopping));
    pids.extend(super::kill_steam_app(app_id));
    let proc_src = crate::proc::LinuxProcSource;
    let gone = || !pids.iter().any(|p| crate::proc::is_running(&proc_src, *p));
    if !wait_until(gone, EXIT_WAIT) {
        log::warn!("Steam game (AppId={app_id}) is still there after it was killed");
    }
}

/// Steam's note that a game runs (`steam::read_app_running`) during a launch.
/// It stays set when the machine loses power or Steam is killed during the
/// game, so one from before the launch counts only once Steam has cleared it.
struct RunningFlag {
    stale: bool,
}

impl RunningFlag {
    fn before_launch(flag: Option<bool>) -> Self {
        Self {
            stale: flag == Some(true),
        }
    }

    fn says_running(&mut self, flag: Option<bool>) -> bool {
        if flag == Some(false) {
            self.stale = false;
        }
        flag == Some(true) && !self.stale
    }
}

/// How long, and how often, the launcher looks for a Steam game whose launch
/// was called off before it came up.
const CALLED_OFF_WATCH: Duration = Duration::from_secs(30 * 60);
const CALLED_OFF_POLL: Duration = Duration::from_secs(2);

/// Closes the Steam game `app_id`, whose launch was called off, whenever it
/// comes up within `watch`. Steam can't be told to forget about a launch: it
/// goes on with it once it has started up or updated the game. Ends when the
/// game is launched again (it is the `current` one).
fn close_when_it_comes_up(
    app_id: u64,
    current: &Mutex<Option<u64>>,
    poll: Duration,
    watch: Duration,
) {
    let until = Instant::now() + watch;
    while Instant::now() < until {
        std::thread::sleep(poll);
        if *lock_or_recover(current) == Some(app_id) {
            return;
        }
        if !super::steam_wrappers(app_id).is_empty() {
            log::info!("Steam started the game (AppId={app_id}) although its launch was called off - closing it");
            super::kill_steam_app(app_id);
        }
    }
}

impl GameProcessManager {
    /// Starts the launch option of `request`. `sidequest_env` (the game API variables, see
    /// [`crate::remote::launch_env`]) is set on every process the launcher
    /// spawns itself; a Steam game is started by Steam and never sees it.
    pub fn launch(
        &self,
        request: &LaunchRequest,
        app_handle: tauri::AppHandle,
        shared: Arc<SharedLauncherState>,
        runners: &RunnersConfig,
        sidequest_env: &[(String, String)],
    ) -> Result<(), LauncherError> {
        let game_id = request.game_id.as_str();
        let mut running = self
            .game_running
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)?;
        if *running {
            return Err(LauncherError::AlreadyRunning);
        }
        // Before the spawn: the watcher thread takes it when the game ends.
        *lock_or_recover(&self.session_launch) = Some(SessionLaunch {
            request: request.clone(),
            restart: false,
        });

        let launched = match &request.launch_option.launcher {
            Launcher::Steam { app_id, args } => {
                self.launch_steam(*app_id, args, game_id, app_handle, &mut running, shared)
            }
            Launcher::Executable {
                path,
                args,
                working_dir,
            } => {
                let mut cmd = Command::new(path);
                cmd.args(args)
                    .envs(runner_env(runners))
                    .envs(sidequest_env.iter().cloned());
                if let Some(dir) = working_dir {
                    cmd.current_dir(dir);
                }
                self.spawn_and_monitor(cmd, path, game_id, app_handle, &mut running, shared)
            }
            Launcher::Pcsx2 {
                iso_path,
                extra_args,
                ..
            } => {
                let bin = expand_tilde(&runners.pcsx2.app_image);
                let args = extra_args.as_ref().unwrap_or(&runners.pcsx2.default_args);
                let mut cmd = Command::new(&bin);
                cmd.args(args)
                    .arg(iso_path)
                    .envs(sidequest_env.iter().cloned());
                self.launch_with_iso_scan(
                    cmd,
                    &bin,
                    iso_path,
                    game_id,
                    app_handle,
                    &mut running,
                    shared,
                )
            }
            Launcher::DuckStation {
                iso_path,
                extra_args,
                ..
            } => {
                let bin = expand_tilde(&runners.duckstation.app_image);
                let args = extra_args
                    .as_ref()
                    .unwrap_or(&runners.duckstation.default_args);
                let mut cmd = Command::new(&bin);
                cmd.args(duckstation_args(args, iso_path))
                    .envs(sidequest_env.iter().cloned());
                self.launch_with_iso_scan(
                    cmd,
                    &bin,
                    iso_path,
                    game_id,
                    app_handle,
                    &mut running,
                    shared,
                )
            }
            Launcher::Proton {
                exe,
                prefix,
                extra_env,
                extra_args,
            } => self.launch_proton(
                exe,
                prefix.as_deref(),
                extra_env,
                extra_args.as_ref().map(Vec::as_slice),
                runners,
                sidequest_env,
                game_id,
                app_handle,
                &mut running,
                shared,
            ),
        };
        if launched.is_err() {
            *lock_or_recover(&self.session_launch) = None;
        }
        launched
    }

    fn started_payload(&self, game_id: &str) -> GameStartedPayload {
        let launch = lock_or_recover(&self.session_launch);
        let request = launch.as_ref().map(|l| &l.request);
        GameStartedPayload {
            game_id: game_id.to_string(),
            restartable: request.is_some_and(|r| r.launch_option.restartable),
            option: request.and_then(|r| r.option).unwrap_or(0),
            launch_option: request.map(|r| r.launch_option.clone()),
        }
    }

    /// Gives `f` the `game_started` of the running game, if there is one. That
    /// game can't end meanwhile: its `game_stopped` comes after what `f` sends.
    pub fn with_running_game(&self, f: impl FnOnce(GameStartedPayload)) {
        let running = lock_or_recover(&self.game_running);
        if let Some(game_id) = self.current_game_id_snapshot().filter(|_| *running) {
            f(self.started_payload(&game_id));
        }
    }

    /// Launches a Steam game and tracks it via two independent signals so a
    /// single failure path (slow Steam cold-start, Flatpak/Snap sandboxing,
    /// reaper PID hidden, …) doesn't leave an orphan running with no UI to
    /// kill it.
    ///
    /// **Discovery (unbounded):** poll for either
    /// 1. any `/proc` entry whose cmdline contains `AppId=<id>\0` (Steam
    ///    reaper, `pressure-vessel-wrap`, etc.), **or**
    /// 2. Steam flipping `StateAppRunning` in `appmanifest_<id>.acf` (one
    ///    that was set before the launch is stale, see [`RunningFlag`]).
    ///
    /// Either is sufficient to declare the game launched. There is
    /// deliberately no deadline: Steam may cold-boot or sit installing an
    /// update for many minutes before the game starts, and a timeout would
    /// flip the launcher back to Menu while the game later comes up
    /// untracked. The loop instead polls
    /// [`super::GameProcessManager::stop_requested`] every 500 ms so the
    /// user can always cancel via the in-game menu (Exit game); the
    /// in-game idle auto-close prompt is the backstop for a launch nobody
    /// is waiting on.
    ///
    /// **Monitoring:** poll the PID signal every second. The game is
    /// considered stopped after `STEAM_STOPPED_CONSECUTIVE_POLLS`
    /// consecutive polls report no live `AppId=<id>` PIDs. The
    /// `StateAppRunning` flag is intentionally **not** required to be
    /// clear, because Steam can leave it stale after a crash or when Steam
    /// itself is killed - relying on it would pin the launcher to
    /// "Playing" forever.
    ///
    /// **Stop:** the manager's `stop()` runs a comprehensive cmdline-based
    /// sweep (see [`super::kill_steam_app`]) and sets `stop_requested` so
    /// the watcher can abort discovery / monitoring promptly.
    fn launch_steam(
        &self,
        app_id: u64,
        args: &[String],
        game_id: &str,
        app_handle: tauri::AppHandle,
        running: &mut std::sync::MutexGuard<bool>,
        shared: Arc<SharedLauncherState>,
    ) -> Result<(), LauncherError> {
        // Steam treats `steam://rungameid/0` as Spacewar (Valve's test app),
        // so a YAML typo `appId: 0` silently launches an unrelated game and
        // pins the launcher to "Playing" forever waiting for a PID that
        // doesn't share the AppId=0 needle. Reject upfront.
        if app_id == 0 {
            return Err(LauncherError::ProcessSpawnFailed(format!(
                "Invalid Steam appId 0 for game '{game_id}' - set a real appId in config.yaml"
            )));
        }
        const STEAM_DISCOVERY_INTERVAL_MS: u64 = 500;
        const STEAM_DISCOVERY_HEARTBEAT_SECS: u64 = 30;
        const STEAM_MONITOR_INTERVAL_MS: u64 = 1000;
        // Consecutive "no AppId=<id> PIDs" polls required before declaring
        // the game gone. At 1 s/poll this is a 5 s grace period - long
        // enough to ride out reaper-exit / child-spawn races, short enough
        // that users don't notice on a normal quit.
        const STEAM_STOPPED_CONSECUTIVE_POLLS: u32 = 5;

        // Publish all our tracking state BEFORE the xdg-open spawn so a
        // user clicking Stop in the brief window between launch and the
        // watcher starting is guaranteed to find `current_steam_app_id`
        // and run a sweep against the just-spawned game.
        **running = true;
        *self
            .current_game_id
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(game_id.to_string());
        *self
            .current_steam_app_id
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(app_id);

        shared.set_status_and_game(LauncherStatus::Playing, Some(game_id.to_string()));
        // `game_started_at` is deliberately NOT set here - see the discovery
        // phase below.

        let manifest_path = crate::steam::find_appmanifest(app_id);
        let mut running_flag = RunningFlag::before_launch(
            manifest_path
                .as_deref()
                .and_then(crate::steam::read_app_running),
        );

        let (program, argv) = steam_command(app_id, args);
        let mut opener = Command::new(program);
        // When Steam isn't running yet, it (and every game it starts) is a
        // child of this process and inherits its environment.
        sanitize_child_env(&mut opener);
        match opener
            .args(&argv)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => reap_in_background(child),
            Err(e) => {
                // Roll back the state we published before the spawn so the
                // launcher doesn't get stuck thinking a game is running.
                **running = false;
                if let Ok(mut g) = self.current_game_id.lock() {
                    *g = None;
                }
                if let Ok(mut s) = self.current_steam_app_id.lock() {
                    *s = None;
                }
                shared.set_status_and_game(LauncherStatus::Menu, None);
                return Err(LauncherError::ProcessSpawnFailed(format!(
                    "Failed to start Steam ({program}): {e}"
                )));
            }
        }

        log::info!("Steam game '{game_id}' opened via {program} {argv:?}");

        let _ = app_handle.emit("game_started", self.started_payload(game_id));

        let handles = SessionHandles::from_manager(self);
        let watched_arc = Arc::clone(&handles.watched);
        let steam_app_id_arc = Arc::clone(&self.current_steam_app_id);
        let stopping = Arc::clone(&self.stopping);
        let stop_requested_arc = Arc::clone(&self.stop_requested);
        let shared_arc = Arc::clone(&shared);
        let needle = format!("AppId={app_id}\0");
        let gid = game_id.to_string();

        std::thread::spawn(move || {
            let proc_src = crate::proc::LinuxProcSource;
            let watch = |pid: Option<u32>| {
                let before = std::mem::replace(&mut *lock_or_recover(&watched_arc), pid);
                if before.is_none() && pid.is_some() {
                    crate::launch::on_game_up(&app_handle);
                }
            };
            if manifest_path.is_none() {
                log::warn!(
                    "Steam appmanifest_{app_id}.acf not found in any known library - \
                     falling back to PID-only detection. \
                     Check ~/.steam, ~/.local/share/Steam, Flatpak, Snap installs."
                );
            }

            // ---------- Discovery phase ----------
            // Unbounded - see the launch_steam doc comment. Ends only on a
            // positive signal or a stop request.
            let discovery_started = std::time::Instant::now();
            let mut next_heartbeat_secs = STEAM_DISCOVERY_HEARTBEAT_SECS;
            let mut detected_via: Option<&'static str> = None;
            loop {
                if stop_requested_arc.load(std::sync::atomic::Ordering::SeqCst) {
                    log::info!(
                        "Steam game '{gid}' (AppId={app_id}) discovery aborted by stop request"
                    );
                    break;
                }
                let pids = crate::proc::find_processes_by_cmdline(&proc_src, &needle);
                if !pids.is_empty() {
                    watch(Some(pids[0]));
                    detected_via = Some("cmdline");
                    log::info!(
                        "Steam game '{}' discovered via cmdline scan: {} pid(s) ({:?})",
                        gid,
                        pids.len(),
                        pids
                    );
                    break;
                }
                if let Some(path) = manifest_path.as_ref() {
                    if running_flag.says_running(crate::steam::read_app_running(path)) {
                        detected_via = Some("acf");
                        log::info!(
                            "Steam game '{gid}' discovered via appmanifest StateAppRunning bit"
                        );
                        break;
                    }
                }
                let waited_secs = discovery_started.elapsed().as_secs();
                if waited_secs >= next_heartbeat_secs {
                    log::info!(
                        "Steam game '{gid}' (AppId={app_id}) not up after {waited_secs}s - \
                         still waiting (Steam may be installing an update); cancel via the \
                         in-game menu if needed"
                    );
                    next_heartbeat_secs = waited_secs + STEAM_DISCOVERY_HEARTBEAT_SECS;
                }
                std::thread::sleep(std::time::Duration::from_millis(
                    STEAM_DISCOVERY_INTERVAL_MS,
                ));
            }

            // ---------- Monitoring phase ----------
            // Skipped entirely on stop-during-discovery; the cleanup tail
            // still runs in that case.
            if detected_via.is_some() {
                // The playtime clock starts here, not at `xdg-open`: Steam can
                // cold-boot or sit installing an update for many minutes
                // first, and counting that as play time inflates every Steam
                // total. Leaving `game_started_at` unset until discovery
                // succeeds also means a launch cancelled during discovery
                // records no session at all.
                *lock_or_recover(&handles.started) = Some(Instant::now());
                spawn_playtime_checkpointer(handles.clone());

                let mut consecutive_stopped = 0u32;
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(STEAM_MONITOR_INTERVAL_MS));

                    // Honour an in-flight stop request without waiting out
                    // the consecutive-idle hysteresis.
                    if stop_requested_arc.load(std::sync::atomic::Ordering::SeqCst) {
                        log::info!(
                            "Steam game '{gid}' (AppId={app_id}) monitoring aborted by stop request"
                        );
                        break;
                    }

                    let pids = crate::proc::find_processes_by_cmdline(&proc_src, &needle);

                    // Keep `watched_pid` pointing at a live AppId-matching
                    // process so pause/resume (which target a single PID)
                    // continue to work as long as something is alive.
                    watch(pids.first().copied());

                    // PID-only exit signal. The ACF `StateAppRunning` bit
                    // is consulted only for *discovery*: relying on it for
                    // exit would pin us to "Playing" whenever Steam fails
                    // to clear it (a known quirk after crashes or when
                    // Steam itself is killed mid-game).
                    if pids.is_empty() {
                        consecutive_stopped += 1;
                        if consecutive_stopped >= STEAM_STOPPED_CONSECUTIVE_POLLS {
                            log::info!(
                                "Steam game '{gid}' (AppId={app_id}) confirmed stopped after {consecutive_stopped} consecutive idle polls"
                            );
                            break;
                        }
                    } else {
                        consecutive_stopped = 0;
                    }
                }
            }

            // ---------- Cleanup ----------
            // If we exited because stop() was requested (either during
            // discovery or monitoring), do a final sweep to catch any
            // AppId-matching processes that Steam may have spawned in the
            // race window between stop() and this thread reading the
            // flag. stop()'s own kill_steam_app may have run too early
            // (game not yet spawned by Steam), so this second pass is the
            // belt-and-suspenders that prevents orphans on fast stops.
            if stop_requested_arc.load(std::sync::atomic::Ordering::SeqCst) {
                log::info!("Steam game (AppId={app_id}) cleanup running final kill_steam_app sweep after stop request");
                end_steam_app(app_id, &stopping);
            }

            if let Ok(mut sid) = steam_app_id_arc.lock() {
                *sid = None;
            }
            // Steam owns the process: no exit status and no output to show.
            let exit = GameExit::of(
                None,
                stop_requested_arc.load(std::sync::atomic::Ordering::SeqCst),
            );
            let (gid_final, elapsed_secs, restart) = finish_session(
                &app_handle,
                &shared_arc,
                &handles,
                exit,
                &OutputTail::default(),
            );
            log::info!("Steam game '{gid_final}' stopped after {elapsed_secs}s");
            let called_off = detected_via.is_none() && restart.is_none();
            after_session(
                &app_handle,
                &shared_arc,
                &stop_requested_arc,
                restart,
                || {
                    // Steam won't start a game it still believes to be running.
                    crate::proc::find_processes_by_cmdline(&proc_src, &needle).is_empty()
                        && manifest_path
                            .as_ref()
                            .is_none_or(|path| crate::steam::read_app_running(path) != Some(true))
                },
            );
            if called_off {
                close_when_it_comes_up(
                    app_id,
                    &steam_app_id_arc,
                    CALLED_OFF_POLL,
                    CALLED_OFF_WATCH,
                );
            }
        });

        Ok(())
    }

    // Shared by PCSX2 and DuckStation: spawn the AppImage wrapper, reap it
    // immediately, then watch the actual emulator process by its cmdline.
    #[allow(clippy::too_many_arguments)]
    fn launch_with_iso_scan(
        &self,
        mut cmd: Command,
        label: &str,
        iso_path: &str,
        game_id: &str,
        app_handle: tauri::AppHandle,
        running: &mut std::sync::MutexGuard<bool>,
        shared: Arc<SharedLauncherState>,
    ) -> Result<(), LauncherError> {
        // Spawn the process but don't monitor the direct child - emulators launched via AppImage
        // may re-fork internally, causing the spawned wrapper to exit immediately while the real
        // emulator keeps running. Instead we scan /proc for the process that has iso_path in its
        // cmdline, mirroring how the Steam launcher watches the reaper.
        log::info!(
            "Launching iso-scan game '{}': {} {:?}",
            game_id,
            label,
            cmd.get_args().collect::<Vec<_>>()
        );
        sanitize_child_env(&mut cmd);
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                LauncherError::ProcessSpawnFailed(format!("Failed to launch '{}': {}", label, e))
            })?;

        // Capture the emulator's stdout/stderr so launch failures (missing
        // BIOS, unreadable disc image, AppImage/FUSE errors) land in the log
        // instead of vanishing. Without readers draining these pipes a chatty
        // emulator could also block on a full pipe buffer. The last lines are
        // also kept for the incident report of a failed session.
        let tail = OutputTail::default();
        if let Some(out) = child.stdout.take() {
            let gid = game_id.to_string();
            let tail = tail.clone();
            std::thread::spawn(move || {
                drain_lines(out, |line| {
                    tail.push(&line);
                    log::info!("[{gid}] {line}");
                })
            });
        }
        if let Some(err) = child.stderr.take() {
            let gid = game_id.to_string();
            let tail = tail.clone();
            std::thread::spawn(move || {
                drain_lines(err, |line| {
                    tail.push(&line);
                    log::warn!("[{gid}] {line}");
                })
            });
        }

        reap_in_background(child);

        log::info!("Game '{}' started via iso-scan: {}", game_id, label);

        **running = true;
        *self
            .current_game_id
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(game_id.to_string());

        shared.set_status_and_game(LauncherStatus::Playing, Some(game_id.to_string()));
        *self
            .game_started_at
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(Instant::now());

        let _ = app_handle.emit("game_started", self.started_payload(game_id));

        let handles = SessionHandles::from_manager(self);
        spawn_playtime_checkpointer(handles.clone());
        let watched_arc = Arc::clone(&handles.watched);
        let stop_requested_arc = Arc::clone(&self.stop_requested);
        let shared_arc = Arc::clone(&shared);
        let needle = iso_scan_needle(iso_path);
        let gid = game_id.to_string();

        std::thread::spawn(move || {
            let proc_src = crate::proc::LinuxProcSource;
            // Unbounded scan: first-run AppImage/FUSE extraction or a slow
            // disk can push emulator startup well past any small timeout,
            // and giving up would flip the launcher to Menu while the
            // emulator comes up untracked moments later. The loop ends on a
            // match or a user cancel (stop_requested); a startup crash is
            // visible via the captured stderr and leaves the user one
            // cancel away from the menu.
            const SCAN_HEARTBEAT_SECS: u64 = 30;
            let scan_started = std::time::Instant::now();
            let mut next_heartbeat_secs = SCAN_HEARTBEAT_SECS;
            let mut emu_pid: Option<u32> = None;
            let mut aborted = false;
            loop {
                if stop_requested_arc.load(std::sync::atomic::Ordering::SeqCst) {
                    log::info!("Emulator scan for '{gid}' aborted by stop request");
                    aborted = true;
                    break;
                }
                if let Some(pid) = crate::proc::find_process_by_cmdline(&proc_src, &needle) {
                    emu_pid = Some(pid);
                    break;
                }
                let waited_secs = scan_started.elapsed().as_secs();
                if waited_secs >= next_heartbeat_secs {
                    log::info!(
                        "Emulator process for '{gid}' (iso='{needle}') not up after \
                         {waited_secs}s - still waiting; cancel via the in-game menu if needed"
                    );
                    next_heartbeat_secs = waited_secs + SCAN_HEARTBEAT_SECS;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }

            if let Some(pid) = emu_pid {
                log::info!("Emulator process found for '{}': pid={}", gid, pid);
                *lock_or_recover(&watched_arc) = Some(pid);
                crate::launch::on_game_up(&app_handle);
                while crate::proc::process_exists(&proc_src, pid) {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                log::info!("Emulator process for '{}' (pid={}) exited", gid, pid);
                *lock_or_recover(&watched_arc) = None;
            } else if aborted {
                // The emulator may have appeared in the race window between
                // the last scan and the stop request - sweep by cmdline so a
                // cancel never leaves an orphan running behind the menu.
                for pid in crate::proc::find_processes_by_cmdline(&proc_src, &needle) {
                    super::kill_process_tree(pid);
                }
            }

            // The emulator isn't our child (the AppImage wrapper re-forks):
            // no exit status, but its output is captured.
            let exit = GameExit::of(
                None,
                stop_requested_arc.load(std::sync::atomic::Ordering::SeqCst),
            );
            let (gid_final, elapsed_secs, restart) =
                finish_session(&app_handle, &shared_arc, &handles, exit, &tail);
            log::info!("Game '{}' stopped after {}s", gid_final, elapsed_secs);
            after_session(
                &app_handle,
                &shared_arc,
                &stop_requested_arc,
                restart,
                || crate::proc::find_processes_by_cmdline(&proc_src, &needle).is_empty(),
            );
        });

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn launch_proton(
        &self,
        exe: &str,
        prefix: Option<&str>,
        extra_env: &std::collections::HashMap<String, String>,
        extra_args: Option<&[String]>,
        runners: &RunnersConfig,
        sidequest_env: &[(String, String)],
        game_id: &str,
        app_handle: tauri::AppHandle,
        running: &mut std::sync::MutexGuard<bool>,
        shared: Arc<SharedLauncherState>,
    ) -> Result<(), LauncherError> {
        let steam_root = expand_tilde(&runners.proton.steam_root);
        let proton_bin = format!(
            "{}/steamapps/common/{}/proton",
            steam_root, runners.proton.version
        );

        let exe_expanded = expand_tilde(exe);
        let prefix_path = crate::save_files::proton_prefix(prefix, exe, runners);

        std::fs::create_dir_all(&prefix_path).map_err(|e| {
            LauncherError::Io(format!(
                "Failed to create Proton prefix '{}': {}",
                prefix_path, e
            ))
        })?;

        let mut cmd = Command::new(&proton_bin);
        cmd.arg("run").arg(&exe_expanded);
        if let Some(args) = extra_args {
            cmd.args(args);
        }
        cmd.env("STEAM_COMPAT_DATA_PATH", &prefix_path)
            .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", &steam_root)
            .envs(sidequest_env.iter().cloned());
        for (k, v) in extra_env {
            if proton_env_allowed(k) {
                cmd.env(k, v);
            } else {
                log::warn!(
                    "Proton launch '{}': dropping disallowed env var '{}' (allowed prefixes: {:?})",
                    game_id,
                    k,
                    PROTON_ENV_ALLOWLIST_PREFIXES
                );
            }
        }

        if let Some(parent) = std::path::Path::new(&exe_expanded).parent() {
            if parent.exists() {
                cmd.current_dir(parent);
            }
        }

        self.spawn_and_monitor(cmd, &proton_bin, game_id, app_handle, running, shared)
    }

    /// Common path for executable and Proton launches: spawn the child,
    /// pipe stdout/stderr, watch for exit.
    fn spawn_and_monitor(
        &self,
        mut cmd: Command,
        label: &str,
        game_id: &str,
        app_handle: tauri::AppHandle,
        running: &mut std::sync::MutexGuard<bool>,
        shared: Arc<SharedLauncherState>,
    ) -> Result<(), LauncherError> {
        // Put the spawned game in its own process group. When a wrapper
        // script or shell launcher forks the real game and exits, the
        // direct child's `wait()` returns immediately - but every member
        // of the original pgid is still alive. We use the pgid below to
        // keep the watcher thread blocked until the **whole tree** exits.
        sanitize_child_env(&mut cmd);
        let tag = super::game_tag_entry();
        if let Some((name, value)) = tag.split_once('=') {
            cmd.env(name, value);
        }
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|e| {
                LauncherError::ProcessSpawnFailed(format!("Failed to launch '{}': {}", label, e))
            })?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        // The pgid equals the child's PID because `process_group(0)` makes
        // the child a process-group leader.
        let game_pgid = child.id();

        *self
            .current_process
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(child);
        *self
            .current_game_id
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(game_id.to_string());
        *self
            .game_tag
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(tag.clone());
        **running = true;

        shared.set_status_and_game(LauncherStatus::Playing, Some(game_id.to_string()));
        *self
            .game_started_at
            .lock()
            .map_err(|_| LauncherError::LockPoisoned)? = Some(Instant::now());

        let _ = app_handle.emit("game_started", self.started_payload(game_id));
        log::info!("Game '{}' started: {}", game_id, label);

        let tail = OutputTail::default();
        if let Some(out) = stdout {
            let gid = game_id.to_string();
            let tail = tail.clone();
            std::thread::spawn(move || {
                drain_lines(out, |line| {
                    tail.push(&line);
                    log::info!("[{gid}] {line}");
                })
            });
        }

        if let Some(err) = stderr {
            let gid = game_id.to_string();
            let tail = tail.clone();
            std::thread::spawn(move || {
                drain_lines(err, |line| {
                    tail.push(&line);
                    log::warn!("[{gid}] {line}");
                })
            });
        }

        let handles = SessionHandles::from_manager(self);
        spawn_playtime_checkpointer(handles.clone());
        let launched = Instant::now();
        let process_arc = Arc::clone(&self.current_process);
        let shared_arc = Arc::clone(&shared);
        let stop_requested_arc = Arc::clone(&self.stop_requested);
        // Make the pgid visible to `stop()` / `kill_process_tree()` paths
        // by stashing it as the watched PID alongside the direct child, and
        // record it as the live process group so pause/resume can freeze
        // the whole tree instead of just the (possibly wrapper) child.
        *lock_or_recover(&handles.watched) = Some(game_pgid);
        *lock_or_recover(&handles.process_group) = Some(game_pgid);
        std::thread::spawn(move || {
            // Take the Child out of the mutex before waiting on it.
            // Holding `current_process` across `wait()` would block
            // `stop()` (which also locks `current_process` to call kill)
            // for the entire game session, defeating its purpose.
            let mut taken: Option<Child> = lock_or_recover(&process_arc).take();
            let status = taken.as_mut().and_then(|c| c.wait().ok());
            let exit_code = status.and_then(|s| s.code());

            let waited_extra_secs = drain_launch(&handles, game_pgid, &tag, launched.elapsed());

            let exit = GameExit::of(
                status,
                stop_requested_arc.load(std::sync::atomic::Ordering::SeqCst),
            );
            let (gid, elapsed_secs, restart) =
                finish_session(&app_handle, &shared_arc, &handles, exit, &tail);
            log::info!(
                "Game '{}' exited with code {:?} after {}s (extra pgrp wait {}s)",
                gid,
                exit_code,
                elapsed_secs,
                waited_extra_secs,
            );
            after_session(
                &app_handle,
                &shared_arc,
                &stop_requested_arc,
                restart,
                || super::tagged_processes(&tag).is_empty(),
            );
        });

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::process::Command;

    fn test_handles(dir: &tempfile::TempDir) -> SessionHandles {
        SessionHandles {
            running: Arc::new(Mutex::new(true)),
            paused: Arc::new(Mutex::new(false)),
            game_id: Arc::new(Mutex::new(Some("celeste".to_string()))),
            started: Arc::new(Mutex::new(Some(Instant::now()))),
            watched: Arc::new(Mutex::new(Some(1234))),
            process_group: Arc::new(Mutex::new(Some(1234))),
            game_tag: Arc::new(Mutex::new(Some("SIDELAUNCHER_GAME=1-2".to_string()))),
            credited: Arc::new(Mutex::new(0)),
            playtime: Arc::new(crate::playtime::PlaytimeStore::load(
                dir.path().join("playtime.json"),
            )),
            launch: Arc::new(Mutex::new(None)),
            restarting: Arc::new(AtomicBool::new(false)),
            stop_requested: Arc::new(AtomicBool::new(false)),
        }
    }

    fn session_launch(restart: bool) -> SessionLaunch {
        let mut game = crate::types::sample_game(
            "celeste",
            vec![Launcher::Steam {
                app_id: 1,
                args: vec![],
            }],
        );
        SessionLaunch {
            request: LaunchRequest {
                game_id: "celeste".into(),
                option: Some(3),
                launch_option: game.launch_options.remove(0),
                asked_at: Instant::now(),
            },
            restart,
        }
    }

    #[test]
    fn a_session_closed_for_a_restart_hands_over_its_launch_once() {
        let dir = tempfile::TempDir::new().unwrap();
        let handles = test_handles(&dir);
        *lock_or_recover(&handles.launch) = Some(session_launch(true));
        handles.stop_requested.store(true, Ordering::SeqCst);

        let request = take_restart(&handles).expect("a restart was asked for");
        assert_eq!(request.option, Some(3));
        assert!(handles.restarting.load(Ordering::SeqCst));
        assert!(
            !handles.stop_requested.load(Ordering::SeqCst),
            "that stop would call off the launch to come"
        );
        assert!(take_restart(&handles).is_none(), "not for the next session");
    }

    #[test]
    fn a_session_that_just_ends_is_not_restarted() {
        let dir = tempfile::TempDir::new().unwrap();
        let handles = test_handles(&dir);
        *lock_or_recover(&handles.launch) = Some(session_launch(false));

        assert!(take_restart(&handles).is_none());
        assert!(!handles.restarting.load(Ordering::SeqCst));
        assert!(
            lock_or_recover(&handles.launch).is_none(),
            "a restart asked for too late must find nothing"
        );
    }

    #[test]
    fn a_restart_waits_for_the_closed_game_but_not_forever() {
        let polls = std::cell::Cell::new(0);
        let third_time = || {
            polls.set(polls.get() + 1);
            polls.get() == 3
        };
        assert!(wait_until(third_time, Duration::from_secs(5)));
        assert!(!wait_until(|| false, Duration::from_millis(150)));
    }

    // A game that prints a non-UTF-8 line used to kill the reader thread,
    // which dropped the pipe and left the game's next write to raise SIGPIPE
    // (default disposition: terminate). Every line must survive lossy-decoded.
    #[test]
    fn drain_lines_survives_invalid_utf8_and_reaches_eof() {
        // Latin-1 "café" (0xE9) followed by a raw binary byte run.
        let input: Vec<u8> = b"first\n\
                               caf\xE9 latin1\n\
                               \xFF\xFE\x00binary\n\
                               last\n"
            .to_vec();
        let mut lines = Vec::new();
        drain_lines(input.as_slice(), |l| lines.push(l));

        assert_eq!(lines.len(), 4, "reader stopped early: {lines:?}");
        assert_eq!(lines[0], "first");
        assert!(lines[1].contains("latin1"), "got {:?}", lines[1]);
        assert!(lines[2].contains("binary"), "got {:?}", lines[2]);
        assert_eq!(lines[3], "last");
    }

    #[test]
    fn drain_lines_strips_crlf_and_keeps_unterminated_tail() {
        let mut lines = Vec::new();
        drain_lines(&b"windows\r\nunix\ntail-no-newline"[..], |l| lines.push(l));
        assert_eq!(lines, vec!["windows", "unix", "tail-no-newline"]);
    }

    // A game that rewrote its status line 60 times a second cost the launcher
    // 20 MB of memory an hour.
    #[test]
    fn drain_lines_keeps_what_a_terminal_shows_of_a_rewritten_line() {
        let lines = |output: &str| {
            let mut lines = Vec::new();
            drain_lines(output.as_bytes(), |l| lines.push(l));
            lines
        };
        assert_eq!(lines("10 %\r100 %\ndone\r\n"), ["100 %", "done"]);
        // Text written with `\r\n` in Windows' text mode.
        assert_eq!(lines("one\r\r\n\r\ntwo"), ["one", "", "two"]);

        let status = "x".repeat(99);
        let hours = format!("{status}\r").repeat(MAX_LINE_BYTES);
        assert_eq!(lines(&hours), [status.as_str()]);
        assert_eq!(lines(&format!("{hours}crash\n")), ["crash"]);
    }

    #[test]
    fn drain_lines_hands_over_an_endless_line_in_parts() {
        let output = "0123456789".repeat(MAX_LINE_BYTES / 4);
        let mut lines = Vec::new();
        drain_lines(output.as_bytes(), |l| lines.push(l));
        assert!(lines.iter().all(|l| l.len() <= MAX_LINE_BYTES));
        assert_eq!(lines.concat(), output);
    }

    // The `xdg-open` child used to be dropped without a `wait()`, leaving a
    // defunct process for the launcher's whole lifetime.
    #[test]
    fn reap_in_background_leaves_no_zombie() {
        let child = Command::new("true").spawn().expect("spawn true");
        let pid = child.id();
        reap_in_background(child);

        let src = crate::proc::LinuxProcSource;
        let deadline = Instant::now() + std::time::Duration::from_secs(3);
        while crate::proc::process_exists(&src, pid) && Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(
            !crate::proc::process_exists(&src, pid),
            "pid {pid} still in /proc - an unreaped child stays a zombie forever"
        );
    }

    // The disc path is matched raw against every /proc cmdline, so it must be
    // anchored to a complete argv entry.
    #[test]
    fn iso_scan_needle_matches_whole_argv_entry_only() {
        struct FakeProc(std::collections::HashMap<u32, Vec<u8>>);
        impl crate::proc::ProcSource for FakeProc {
            fn list_pids(&self) -> Vec<u32> {
                let mut p: Vec<u32> = self.0.keys().copied().collect();
                p.sort_unstable();
                p
            }
            fn read_status(&self, _pid: u32) -> Option<String> {
                None
            }
            fn read_cmdline(&self, pid: u32) -> Option<Vec<u8>> {
                self.0.get(&pid).cloned()
            }
            fn exists(&self, pid: u32) -> bool {
                self.0.contains_key(&pid)
            }
        }
        fn argv(args: &[&str]) -> Vec<u8> {
            let mut b = Vec::new();
            for a in args {
                b.extend_from_slice(a.as_bytes());
                b.push(0);
            }
            b
        }

        let iso = "/games/disc.cue";
        let src = FakeProc(std::collections::HashMap::from([
            // Backup / log files sharing the disc-path prefix must not be
            // adopted as the emulator (and later SIGKILLed).
            (100, argv(&["gzip", "/games/disc.cue.bak"])),
            (101, argv(&["tail", "-f", "/games/disc.cue.log"])),
            (102, argv(&["pcsx2-qt", "-batch", iso])),
        ]));

        let needle = iso_scan_needle(iso);
        assert_eq!(
            crate::proc::find_processes_by_cmdline(&src, &needle),
            vec![102]
        );
    }

    #[test]
    fn group_members_selects_only_matching_pgid() {
        struct FakeProc(std::collections::HashMap<u32, String>);
        impl crate::proc::ProcSource for FakeProc {
            fn list_pids(&self) -> Vec<u32> {
                let mut p: Vec<u32> = self.0.keys().copied().collect();
                p.sort_unstable();
                p
            }
            fn read_status(&self, _pid: u32) -> Option<String> {
                None
            }
            fn read_cmdline(&self, _pid: u32) -> Option<Vec<u8>> {
                None
            }
            fn exists(&self, pid: u32) -> bool {
                self.0.contains_key(&pid)
            }
            fn read_stat(&self, pid: u32) -> Option<String> {
                self.0.get(&pid).cloned()
            }
        }
        let src = FakeProc(std::collections::HashMap::from([
            (10, "10 (game) S 1 10 0 0".to_string()),
            (11, "11 (helper) S 10 10 0 0".to_string()),
            (12, "12 (unrelated) S 1 12 0 0".to_string()),
        ]));
        assert_eq!(group_members(&src, 10), vec![10, 11]);
        assert_eq!(group_members(&src, 12), vec![12]);
        assert!(group_members(&src, 99).is_empty());
    }

    // A session that ends without stop() (crash, OOM kill) used to leave
    // `game_paused` latched, which made the next launch swallow the Guide
    // button entirely.
    #[test]
    fn end_session_state_clears_paused_flag() {
        let dir = tempfile::TempDir::new().unwrap();
        let handles = test_handles(&dir);
        *lock_or_recover(&handles.paused) = true;

        end_session_state(&handles);

        assert!(!*lock_or_recover(&handles.paused));
        assert!(lock_or_recover(&handles.watched).is_none());
        assert!(lock_or_recover(&handles.process_group).is_none());
        assert!(lock_or_recover(&handles.game_tag).is_none());
        assert!(lock_or_recover(&handles.game_id).is_none());
    }

    // A launch in between got its memory cards and save files swapped under it.
    #[test]
    fn a_game_counts_as_running_until_its_saves_are_put_away() {
        let dir = tempfile::TempDir::new().unwrap();
        let handles = test_handles(&dir);
        *lock_or_recover(&handles.launch) = Some(session_launch(true));
        let running = || *lock_or_recover(&handles.running);

        let mut meanwhile = None;
        let (gid, _, restart) = end_session(&handles, |gid, _, restarting| {
            assert_eq!((gid, restarting), ("celeste", true));
            meanwhile = Some(running());
        });
        assert_eq!(meanwhile, Some(true));
        assert!(!running());
        assert_eq!(gid, "celeste");
        assert!(restart.is_some());
    }

    #[test]
    fn checkpoint_then_finish_does_not_double_count_playtime() {
        let dir = tempfile::TempDir::new().unwrap();
        let handles = test_handles(&dir);
        // Pretend the session started 100 s ago.
        *lock_or_recover(&handles.started) =
            Some(Instant::now() - std::time::Duration::from_secs(100));

        assert_eq!(handles.checkpoint_playtime(), 100);
        assert_eq!(handles.playtime.total("celeste"), 100);
        // A second checkpoint in the same second adds nothing.
        assert_eq!(handles.checkpoint_playtime(), 0);

        let (gid, elapsed) = end_session_state(&handles);
        assert_eq!(gid, "celeste");
        assert!(elapsed >= 100);
        assert_eq!(
            handles.playtime.total("celeste"),
            elapsed,
            "session end must only write the seconds the checkpoint hadn't"
        );
        assert_eq!(*lock_or_recover(&handles.credited), 0);
    }

    #[test]
    fn checkpoint_is_noop_before_the_session_clock_starts() {
        // Steam's discovery phase leaves `started` unset, so a launch
        // cancelled before the game came up must record nothing at all.
        let dir = tempfile::TempDir::new().unwrap();
        let handles = test_handles(&dir);
        *lock_or_recover(&handles.started) = None;

        assert_eq!(handles.checkpoint_playtime(), 0);
        let (_, elapsed) = end_session_state(&handles);
        assert_eq!(elapsed, 0);
        assert_eq!(handles.playtime.total("celeste"), 0);
    }

    // The launcher must not leak its own bundle/AppImage runtime vars into a
    // spawned game (root cause of the DuckStation `png_get_num_frames` crash).
    #[test]
    fn sanitize_child_env_removes_leaked_runtime_vars_and_keeps_others() {
        let mut cmd = Command::new("true");
        cmd.env("LD_LIBRARY_PATH", "/launcher/lib");
        cmd.env("LD_PRELOAD", "/launcher/shim.so");
        cmd.env("APPDIR", "/tmp/.mount_launcher");
        cmd.env("HOME", "/home/player");
        sanitize_child_env(&mut cmd);

        let removed: Vec<_> = cmd
            .get_envs()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.to_owned())
            .collect();
        assert!(removed.contains(&OsStr::new("LD_LIBRARY_PATH").to_owned()));
        assert!(removed.contains(&OsStr::new("LD_PRELOAD").to_owned()));
        assert!(removed.contains(&OsStr::new("APPDIR").to_owned()));

        // Unrelated overrides are left untouched.
        let kept_home = cmd
            .get_envs()
            .any(|(k, v)| k == OsStr::new("HOME") && v == Some(OsStr::new("/home/player")));
        assert!(kept_home);
    }

    // "Exit game" used to collect the save while the game was still writing it:
    // the rest went into the files of the next guest.
    #[test]
    fn a_closed_steam_game_is_gone_before_its_session_ends() {
        let app_id = 4_200_000_000 + u64::from(std::process::id());
        let dir = tempfile::TempDir::new().unwrap();
        let (ready, saved) = (dir.path().join("ready"), dir.path().join("saved"));
        let mut game = Command::new("sh")
            .arg("-c")
            .arg(format!(
                "trap 'sleep 0.7; echo yes > {}; exit' TERM; echo > {}; \
                 while :; do sleep 0.05; done",
                saved.display(),
                ready.display()
            ))
            .arg("sh")
            .arg(format!("AppId={app_id}"))
            .spawn()
            .unwrap();
        assert!(wait_until(|| ready.exists(), Duration::from_secs(3)));

        // Told twice: by the stop, and by the sweep after it.
        let started = Instant::now();
        let stopping = Mutex::new(super::super::kill_steam_app(app_id));
        end_steam_app(app_id, &stopping);
        let (has_saved, took) = (saved.exists(), started.elapsed());
        let _ = game.kill();
        let _ = game.wait();
        assert!(has_saved, "its save would have been collected too early");
        // It stays a zombie until its parent reaps it, which can take forever.
        assert!(took < Duration::from_secs(2), "{took:?}");
    }

    // After a power cut during the game Steam's flag still said that it runs.
    // The launcher took that for its launch, found no process for 5 s and gave
    // it up while Steam was still starting.
    #[test]
    fn a_running_flag_from_before_the_launch_does_not_count() {
        let mut flag = RunningFlag::before_launch(Some(true));
        assert!(!flag.says_running(Some(true)));
        assert!(!flag.says_running(None));
        assert!(!flag.says_running(Some(true)), "still the old one");
        assert!(!flag.says_running(Some(false)));
        assert!(flag.says_running(Some(true)));
    }

    #[test]
    fn a_running_flag_that_appears_after_the_launch_counts() {
        for before in [None, Some(false)] {
            let mut flag = RunningFlag::before_launch(before);
            assert!(!flag.says_running(before));
            assert!(flag.says_running(Some(true)));
        }
    }

    /// Steam bringing up the game `app_id`, a moment after its launch was called
    /// off. Whether it is still there after the launcher has had its time.
    fn survives_being_called_off(app_id: u64, current: Option<u64>) -> bool {
        let current = Mutex::new(current);
        std::thread::scope(|scope| {
            let sweep = scope.spawn(|| {
                let every = Duration::from_millis(50);
                close_when_it_comes_up(app_id, &current, every, Duration::from_millis(1500));
            });
            std::thread::sleep(Duration::from_millis(300));
            let mut game = Command::new("sh")
                .args(["-c", "while :; do sleep 0.05; done", "sh"])
                .arg(format!("AppId={app_id}"))
                .spawn()
                .unwrap();
            sweep.join().unwrap();
            let survives = game.try_wait().unwrap().is_none();
            let _ = game.kill();
            let _ = game.wait();
            survives
        })
    }

    // Steam was still booting or updating the game when the guest gave up. It
    // came up later, and nothing in the launcher could close it.
    #[test]
    fn a_steam_game_that_comes_up_after_its_launch_was_called_off_is_closed() {
        let app_id = 4_400_000_000 + u64::from(std::process::id());
        assert!(!survives_being_called_off(app_id, None));
    }

    #[test]
    fn a_steam_game_launched_again_is_left_alone() {
        let app_id = 4_500_000_000 + u64::from(std::process::id());
        assert!(survives_being_called_off(app_id, Some(app_id)));
    }

    #[test]
    fn a_closed_game_outside_its_group_is_gone_before_its_session_ends() {
        let tag = super::super::game_tag_entry();
        let (name, value) = tag.split_once('=').unwrap();
        let dir = tempfile::TempDir::new().unwrap();
        let (ready, saved) = (dir.path().join("ready"), dir.path().join("saved"));
        let mut game = Command::new("setsid")
            .args(["sh", "-c"])
            .arg(format!(
                "trap 'sleep 0.7; echo yes > {}; exit' TERM; echo > {}; \
                 while :; do sleep 0.05; done",
                saved.display(),
                ready.display()
            ))
            .env(name, value)
            .spawn()
            .unwrap();
        assert!(wait_until(|| ready.exists(), Duration::from_secs(3)));
        let mut starter = Command::new("true").process_group(0).spawn().unwrap();
        let _ = starter.wait();

        // What the stop does; the group is empty already.
        super::super::kill_tagged_processes(&tag);
        let handles = test_handles(&dir);
        handles.stop_requested.store(true, Ordering::SeqCst);
        drain_launch(&handles, starter.id(), &tag, Duration::from_secs(600));
        let has_saved = saved.exists();
        let _ = game.kill();
        let _ = game.wait();
        assert!(has_saved, "its save would have been collected too early");
    }

    #[test]
    fn a_windows_program_of_the_game_is_told_from_wines_own() {
        let cmdline = |args: &[&str]| args.join("\0").into_bytes();
        for game in [
            &[r"Z:\games\Real Game\real.exe", "-windowed"][..],
            &["real.exe"],
            &["Z:/games/REAL.EXE"],
            // An unquoted path, cut at the first space.
            &[r"Z:\games\Real", r"Game\real"],
        ] {
            assert!(is_windows_game(&cmdline(game)), "{game:?}");
        }
        for other in [
            &["/opt/proton/files/bin/wineserver"][..],
            &[
                "python3",
                "/opt/proton/proton",
                "run",
                "/games/launcher.exe",
            ],
            &[r"C:\windows\system32\services.exe"],
            &[r"c:\windows\system32\steam.exe", r"Z:\games\launcher.exe"],
            &[r"\??\C:\windows\system32\conhost.exe", "--headless"],
            &["C:/Windows/system32/explorer.exe", "/desktop"],
            &[r"Z:\opt\proton\files\share\xalia\xalia.exe"],
            // They stay until somebody clicks.
            &[r"Z:\games\UnityCrashHandler64.exe", "--attach"],
            &["CrashReportClient.exe"],
            &[],
        ] {
            assert!(!is_windows_game(&cmdline(other)), "{other:?}");
        }
    }

    /// What `drain_launch` does when the program of a launch exits after
    /// `played` and leaves a Windows program behind that runs for 1.5 s: how
    /// long it takes, and the group the game is found by meanwhile.
    fn drain_with_a_windows_program(played: Duration) -> (Duration, bool) {
        let tag = super::super::game_tag_entry();
        let (name, value) = tag.split_once('=').unwrap();
        let mut game = Command::new("sh")
            .arg0(r"Z:\games\real.exe")
            .args(["-c", "sleep 1.5; :"])
            .env(name, value)
            .process_group(0)
            .spawn()
            .unwrap();
        let mut starter = Command::new("true").process_group(0).spawn().unwrap();
        let _ = starter.wait();
        let dir = tempfile::TempDir::new().unwrap();
        let handles = test_handles(&dir);

        let (took, found) = std::thread::scope(|scope| {
            let drain = scope.spawn(|| {
                let started = Instant::now();
                drain_launch(&handles, starter.id(), &tag, played);
                started.elapsed()
            });
            let group = Some(game.id());
            let found = wait_until(
                || *lock_or_recover(&handles.process_group) == group,
                Duration::from_secs(1),
            );
            (drain.join().unwrap(), found)
        });
        let _ = game.kill();
        let _ = game.wait();
        (took, found)
    }

    // The exe in the package started the real game and exited: the session
    // ended, the launcher came up over the game every 5 s and nothing could
    // close it.
    #[test]
    fn a_windows_game_that_another_program_started_keeps_its_session() {
        let (took, found) = drain_with_a_windows_program(Duration::from_secs(5));
        assert!(took >= Duration::from_millis(1400), "{took:?}");
        assert!(found, "a pause or a stop would go to a group that is gone");
    }

    // A helper of the game that hangs must not keep the launcher waiting.
    #[test]
    fn what_a_windows_game_leaves_behind_does_not_keep_its_session() {
        let (took, _) = drain_with_a_windows_program(Duration::from_secs(600));
        assert!(took < Duration::from_millis(500), "{took:?}");
    }

    #[test]
    fn steam_without_parameters_opens_the_url() {
        assert_eq!(
            steam_command(504230, &[]),
            ("xdg-open", vec!["steam://rungameid/504230".to_string()])
        );
    }

    #[test]
    fn steam_parameters_go_through_applaunch() {
        let args = ["-novid".to_string(), "+map de_dust2".to_string()];
        assert_eq!(
            steam_command(730, &args),
            (
                "steam",
                vec![
                    "-applaunch".to_string(),
                    "730".to_string(),
                    "-novid".to_string(),
                    "+map de_dust2".to_string(),
                ]
            )
        );
    }

    // LAUNCH-40: the disc path is appended after a `--` separator so paths with
    // spaces (or a leading dash) are parsed by DuckStation as the boot file.
    #[test]
    fn an_executable_learns_where_the_emulators_are() {
        let mut runners = RunnersConfig::default();
        runners.pcsx2.app_image = "/opt/pcsx2.AppImage".into();
        runners.pcsx2.settings_ini = "/cfg/PCSX2.ini".into();
        let env = runner_env(&runners);
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("SIDELAUNCHER_PCSX2"), Some("/opt/pcsx2.AppImage"));
        assert_eq!(get("SIDELAUNCHER_PCSX2_INI"), Some("/cfg/PCSX2.ini"));
        assert!(get("SIDELAUNCHER_DUCKSTATION").is_some());
        assert!(get("SIDELAUNCHER_DUCKSTATION_INI").is_some());
    }

    #[test]
    fn duckstation_args_places_disc_after_separator() {
        let defaults = ["-batch".to_string(), "-fullscreen".to_string()];
        let argv = duckstation_args(&defaults, "/media/games/Final Fantasy VII (Disc 1).cue");
        assert_eq!(
            argv,
            vec![
                "-batch".to_string(),
                "-fullscreen".to_string(),
                "--".to_string(),
                "/media/games/Final Fantasy VII (Disc 1).cue".to_string(),
            ]
        );
    }

    // LAUNCH-41: the separator is still emitted when no switches are configured,
    // and the disc remains the final argument.
    #[test]
    fn duckstation_args_emits_separator_with_empty_args() {
        let argv = duckstation_args(&[], "/games/disc.bin");
        assert_eq!(argv, vec!["--".to_string(), "/games/disc.bin".to_string()]);
    }
}
