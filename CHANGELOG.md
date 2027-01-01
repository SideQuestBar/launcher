# Changelog

All notable changes to SideLauncher will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **Up to four controllers on PS2 games** - `scripts/setup-machine.sh` sets up PCSX2's multitap for all games and maps controllers 2 to 4 like the first one. *The Simpsons: Hit & Run*, which would count controller 2 twice, gets an input profile of its own. On a cabinet that is already set up, close PCSX2 and run the script again (step 5).
- **How far an update is** - while games are downloaded, the SideQuest platform learns every 10 seconds how much of each game is there and how fast it goes, and shows the games that are done and the time left (platform 0.6.0 or later; before, only the bytes of the whole update, every 30 seconds).

### Changed

- **Clearer controls in the in-game menu** - the controls page shows a drawing of the controller with a line from each button to what it does. A, B, X and Y have their own colours, and buttons the game doesn't use stay dark. Before, there were two lists around a small picture.

### Fixed

- `scripts/setup-machine.sh` reports PCSX2 games whose own settings choose another memory card. It looked for those settings in the wrong folder and never found any.

## [1.2.0] - 2026-12-31

On a station managed by the SideQuest platform, update the platform to 0.5.0 before the launcher.

### Added

- **A new in-game menu** - what was started, the entries and the player on the left, the content on the right. It opens on the controls and the game's help, the first thing people need; **LB / RB** switch to the leaderboard of the launch option being played and to the description of the game, the right stick scrolls. A signed-in player sees the time of this session and their own total on the game on every station, a guest the time on this one.
- **PlayStation buttons on an Xbox controller** - for PS1 and PS2 games the in-game menu shows which button is which (✕ is A), with the game's own words for them next to it.
- **What a launch option is about** - a game that has only one launch option, or a category that offers only one of them (a challenge), shows its label and description on the main screen. Before, they were only shown when there were several to pick from.
- **Restart game** - a launch option with `restartable: true` in the manifest can be restarted from the in-game menu, for challenges where a player wants to try again right away. After a confirmation, the game closes and starts again exactly the way it was started: same launch option, same save. All tries count as one session, and the platform learns how long each one lasted.
- **More about a score on the leaderboard** - what a game says about a run (the skater, the car) is shown in parentheses next to the score.
- **Damaged game folders are repaired** - every sync puts back files of the platform's games that went missing or broke, and completes a folder without a manifest. Games installed by hand stay untouched.
- **Usage counters for the SideQuest platform** - with remote management on, the launcher counts how its own screens are used and sends the sums per hour to the platform: visits after the slideshow and whether they led to a game, which inputs were used, time spent in the menus, categories and games looked at, launch options, screenshots and help opened, the steps of signing in, the in-game menu, how "Exit game?", "Restart game?" and "Still there?" were answered. Counts only: they never say who was at the station, also when a player is signed in. Nothing is counted without remote management.
- The platform learns when a signed-in player finds the easter egg, and a station deletes what it keeps of players whose data was deleted there.

### Changed

- **One save per game** - a signed-in player has one save of their own per PS1 / PS2 game instead of three slots. It says when it was last saved, on the main screen and where the launch option is picked. The platform makes the card saved last the player's save and keeps the others in its history.
- Development builds read the `config.yaml` in the project root.

### Fixed

- **A game that was just saved no longer looks empty** - the launcher shows the save, and asks the platform for its state, as soon as the game exits instead of at the next check up to a minute later. A notification confirms that the progress is saved.
- **Progress is safer** - a power cut, a full disk or a refused upload no longer costs a save or leaves half of one: a save counts as uploaded only once the platform has it, and is sent again until then. A game that saves while it closes is done before its save is collected, also when Guide or a lock interrupts it or another game starts right after. What guests saved inside a game's package survives the next version of the game.
- **Pausing and closing games** - pausing a Steam or Proton game freezes the game itself, not only the wrapper around it. Closing works while a game is still being started, a game that another program of its package starts keeps its session, a launch that was called off in Steam is closed when it starts later, and restarting the launcher or the machine closes the running game first. No game starts while the machine is restarting.
- **The in-game menu no longer flashes** - one press of Guide that arrived twice opened the menu and closed it at once: from a button that bounces, a controller that is there a second time as a virtual one, or a second press because the menu took a moment. A press within half a second of the last one is now ignored, and the log says so.
- **Start belongs to the game** - it only opens the in-game menu on a controller without a Guide button.
- **Locks and restrictions hold** - a lock, `only_game` or a locked category given while the launcher starts, a game starts, a web page is open or an update runs is no longer lost, and a guest can't lift one by restarting the launcher.
- **MQTT** - messages over 10 KiB no longer break the connection, a station takes commands again after a longer time without the broker, TLS works without `ca_cert` (with the system's certificates), and launching a game no longer holds up the connection.
- **Updates** - a power cut during an update leaves a launcher that starts, the `prerelease` channel installs updates again, a dead connection no longer blocks later checks, and an update never restarts the launcher while a game starts or its saves are put away. System updates on Debian, Fedora and Arch recover from an interrupted run and say what went wrong.
- **Syncing games** - a deployment that doesn't fit on the disk is refused instead of filling it, a damaged game that can't be repaired no longer costs a download at every sync, and an update keeps what a game that was cut off had saved.
- **Games can't reach outside their package** - neither through links nor through their saves, and a broken, oversized or deeply nested manifest or help page no longer takes down the launcher or uses up its memory. Descriptions and help load nothing from the internet.
- **The page** - a page that dies during a game no longer leaves the game frozen, and the watchdog keeps working after it gave up once.
- **Inactivity** - a stick stuck in one direction, an open question or an unlock no longer keep the station from ever being idle, and the slideshow no longer ends a sign-in under way on a phone.
- **Between players** - a favourite or an answer that arrives late no longer shows up for the next player.
- **Logs** - the running launcher's log is no longer deleted every 40 kB, a log that can't be written doesn't keep the launcher from starting, and files with special characters in their names reach the platform.
- **`side-launcher-cli`** - `check` finds what the launcher would refuse, `pack` and `install` leave nothing half done when they are stopped or the disk is full, `install --category` no longer breaks a `config.yaml` it can't edit, and `steam` / `itch` keep the pictures a folder already has.
- **`scripts/setup-machine.sh`** - logs in the cabinet user instead of the account of the installer, and works in their home as that user, never as root.
- PCSX2 and DuckStation keep their default arguments when only their path is set, vibration switched off in the settings stays off after a restart, and a notification waits until the one before it could be read.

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

[Unreleased]: https://github.com/SideQuestBar/launcher/compare/v1.2.0...HEAD
[1.2.0]: https://github.com/SideQuestBar/launcher/compare/v1.1.4...v1.2.0
[1.1.4]: https://github.com/SideQuestBar/launcher/compare/v1.1.3...v1.1.4
[1.1.3]: https://github.com/SideQuestBar/launcher/compare/v1.1.2...v1.1.3
[1.1.2]: https://github.com/SideQuestBar/launcher/compare/v1.1.1...v1.1.2
[1.1.1]: https://github.com/SideQuestBar/launcher/compare/v1.1.0...v1.1.1
[1.1.0]: https://github.com/SideQuestBar/launcher/compare/v1.0.1...v1.1.0
[1.0.1]: https://github.com/SideQuestBar/launcher/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/SideQuestBar/launcher/releases/tag/v1.0.0
