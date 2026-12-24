# Changelog

All notable changes to SideLauncher will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **Usage counters for the SideQuest platform** - with remote management on, the launcher counts how its own screens are used and sends the sums per hour to the platform: visits after the slideshow and whether they led to a game, which inputs were used, time spent in the menus, categories and games looked at, launch options, screenshots and help opened, the steps of signing in, the in-game menu, how "Exit game?", "Restart game?" and "Still there?" were answered. Counts only: they never say who was at the station, also when a player is signed in. Nothing is counted without remote management.
- **More about a score on the leaderboard** - what a game says about a run (the skater, the car) is shown in parentheses next to the score.
- **Restart game** - a launch option with `restartable: true` in the manifest can be restarted from the in-game menu, for challenges where a player wants to try again right away. After a confirmation, the game closes and starts again exactly the way it was started: same launch option, same memory card. All tries count as one session.

## [1.1.4] - 2026-12-23

### Added

- **Launch option ids** - an entry of a game's `launchers` can have an `id` (e.g. `alcatraz`). A category's `launchOptions`, the SideQuest platform's deployments and MQTT `launch_game` (`"launchOption": "alcatraz"`) can name the option by it, so reordering a game's options no longer changes what they point at. Numbers keep working.
- **Memory cards in the setup script** - `scripts/setup-machine.sh` sets up PCSX2's and DuckStation's memory cards the way preset and personal saves need them. Each emulator has to have been run once first; on a machine that is already set up, run the script again.

### Changed

- **Personal saves come first** - a signed-in player's save slots are now in front of the game's other launch options. Guests no longer see them, unless the game has nothing else to start: then they are asked to sign in.

## [1.1.3] - 2026-12-22

### Added

- **Launcher updates on demand** - MQTT `cmd/check_launcher_update` looks for a new version of the launcher and `cmd/launcher_update` installs it, whatever `updater.enabled` says. Nothing restarts: the new version runs after `cmd/restart` or the next start. A station managed by the SideQuest platform reports what it found, the progress and the version waiting for a restart.

### Changed

- **The AppImage is built on Arch Linux** instead of Ubuntu, for a current WebKitGTK. It needs **glibc 2.44 or newer** (`ldd --version`), which an up-to-date CachyOS or Arch has. **Update the system of a cabinet before it takes this version**: on an older one the launcher doesn't start. Debian and Ubuntu are no longer supported. `scripts/setup-machine.sh` checks it.

### Fixed

- **Freezes and crashes on NVIDIA's 580 driver** - the page froze or crashed (`Too many open files`) after some 15 minutes of use, sooner the more someone scrolled, until the launcher restarted itself: the driver leaves a file open for many of the frames drawn, and the page's process ran into its limit of 1024 open files. The AppImage now carries WebKitGTK 2.54.4 or newer, which avoids the leak. As a safety net, the limit is now 524,288, and a launcher whose page has collected 20,000 restarts during the idle slideshow.
- A restarted launcher no longer inherits open files from the one before it, about 10 more with every restart.

## [1.1.2] - 2026-12-22

### Added

- **System updates** - the launcher can count the pending updates of the operating system and install them, on demand (MQTT `cmd/system_update`) or by itself on the days and in the time window set in `systemUpdates`, on CachyOS / Arch, Fedora and Debian / Ubuntu. Never while a game runs, and off by default. Installing needs a one-time setup as root (`scripts/setup-machine.sh` or `scripts/system-updates.sh`); see [docs/system-updates.md](docs/system-updates.md).
- **Crash reports of the launcher's page** - when the page crashes or hangs, the error now says how long it had been running, how its memory, open files, threads, CPU use and the graphics memory developed since it started, what was on screen and what the log said last. The restarted launcher adds the signal, the stack trace and what the graphics driver and the kernel logged, from the system journal.

### Changed

- `scripts/setup-machine.sh` adds the cabinet user to the `systemd-journal` group, which the crash reports need for the signal and the stack trace. On a machine that is already set up: `sudo usermod -aG systemd-journal <user>`, then reboot.

## [1.1.1] - 2026-12-21

### Changed

- **Leaderboard periods** - the leaderboard panel shows its periods in turn, with a progress bar for the time left on each; pressing the right stick shows the next one.

### Fixed

- The launcher restarts by itself when its screen freezes: the page it draws could crash, be ended for using too much memory or hang, leaving a still picture (a slide of the idle slideshow, typically) that no button woke up while the launcher looked fine from outside. The page now sends a sign of life every 5 seconds, and the launcher restarts when the page's process ends or stays silent for 90 seconds (never while a game runs; at most 3 times in 30 minutes). Each restart is logged with its cause and reported to the platform as a launcher error, and the page's memory use is logged every 30 minutes.

## [1.1.0] - 2026-12-20

### Added

- **Asking guests to sign in** - a launch option's `signIn` (`required`, `suggested` or `optional`) says whether a guest is asked to sign in before playing: `required` only lets signed-in players start it, `suggested` offers to play as a guest instead. Defaults to `suggested` for an option with a `leaderboard`.
- **Launcher logs on the SideQuest platform** - with remote management, the station sends its log files (every one `logging.retentionDays` keeps) when an admin asks from the platform, over MQTT `cmd/upload_logs`; files the platform already has aren't sent again.
- **Common saves** - a launch option with a prepared save (`preset`) and `keepProgress: true` keeps the progress for the next player: guests and signed-in players alike continue the game's common save of that preset, where the last player stopped, on every station managed by the SideQuest platform (on a station without remote management it stays on that station).

### Changed

- **Dependencies** - Rust and JavaScript dependencies updated to their latest releases (Tauri 2.13, Biome 2.6, Vitest 5), and the launcher builds cleanly on Rust 1.100.

## [1.0.1] - 2026-12-18

### Added

- **Launch options per category** - a category can offer only some of a game's launch options (`launchOptions` in `config.yaml`, or chosen on the SideQuest platform): the game in one tab, its challenges in another. A game left with one option starts straight away.
- **Emulator paths for executables** - an `executable` launch option gets `SIDELAUNCHER_PCSX2`, `SIDELAUNCHER_PCSX2_INI`, `SIDELAUNCHER_DUCKSTATION` and `SIDELAUNCHER_DUCKSTATION_INI`, so a script can start the station's emulator itself.

## [1.0.0] - Initial release

### Added

- **Game carousel** - browse a categorised library with cover art, screenshots, description, and metadata.
- **Screenshot viewer** - full-screen carousel of per-game screenshots.
- **Multi-source launcher** - Steam, standalone executables, Proton (Windows), PCSX2 (PS2), and DuckStation (PS1).
- **Category tabs** - organise games into custom categories.
- **Full controller support** - any gamepad via gilrs/XInput, with keyboard fallback.
- **Haptic feedback** - short rumble pulse on every navigation event for pads with force-feedback support; toggleable in Settings and persisted across launches.
- **Consolidated in-game view** - a single full-screen "Playing" view drives the launching, playing, and exiting phases of a session, with an in-game menu (Resume, Settings, Help, About game, Exit game).
- **Per-game playtime tracking** - optional, persisted across sessions, shown in the info panel and inside the in-game menu.
- **Idle screensaver** - optional kiosk-style game slideshow that fades in after a configurable inactivity timeout, cycling through the library with a random screenshot, logo/title, metadata, and customisable bottom call-to-action label.
- **Auto-close on idle** - the launcher pops to the foreground with an "Exit game" prompt and countdown when a game has been left running with no controller activity.
- **Settings menu** - language selection, system volume control, and controller vibration toggle.
- **System controls** - optional restart and shutdown buttons.
- **Lock mode** - disable all user input remotely via MQTT.
- **Single-game (`only_game`) mode** - when MQTT-restricted to a single game, the carousel, category strip, slideshow, and bottom-bar navigation hint are hidden.
- **Customisable help page** - edit `help.md` in the config directory; per-locale `help-<lang>.md` files (e.g. `help-de.md`, `help-fr.md`) are picked up automatically and fall back to `help.md` when missing.
- **MQTT integration** - publish retained launcher state, advertise availability via LWT, and accept remote commands (lock, launch, close game, slideshow, restart, reboot, shutdown, …).
- **Home Assistant MQTT auto-discovery** - self-registers a single device with sensors, binary sensors, a switch, buttons, and "Launch game" / "Only-game" / "Locked category" selects on connect.
- **Internationalisation** - English, German, and French UI translations, with per-locale country-name tables.
- **Multi-compositor window focus** - Hyprland, Sway, KDE Plasma (Wayland), generic Wayland, and X11.
- **File logging** - every session writes a timestamped `~/.local/share/bar.side-quest.launcher/sidequest-launcher-<timestamp>.log` (path configurable, old logs pruned after `retentionDays`). Log level is set in `config.yaml`, via the `RUST_LOG` env var, or with the `--log-level <LEVEL>` CLI flag.

[Unreleased]: https://github.com/SideQuestBar/launcher/compare/v1.1.4...HEAD
[1.1.4]: https://github.com/SideQuestBar/launcher/compare/v1.1.3...v1.1.4
[1.1.3]: https://github.com/SideQuestBar/launcher/compare/v1.1.2...v1.1.3
[1.1.2]: https://github.com/SideQuestBar/launcher/compare/v1.1.1...v1.1.2
[1.1.1]: https://github.com/SideQuestBar/launcher/compare/v1.1.0...v1.1.1
[1.1.0]: https://github.com/SideQuestBar/launcher/compare/v1.0.1...v1.1.0
[1.0.1]: https://github.com/SideQuestBar/launcher/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/SideQuestBar/launcher/releases/tag/v1.0.0
