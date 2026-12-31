# Machine Setup

`scripts/setup-machine.sh` turns a Linux install into a SideLauncher cabinet: it checks the hardware and distro, installs the launcher and everything it depends on, offers Steam, PCSX2 and DuckStation, locks KDE Plasma down for kiosk use, turns on autologin and writes `config.yaml`. This is the recommended way to set up a cabinet; [getting-started.md](getting-started.md) describes the same things by hand.

## The reference machine

| | Recommended | Why |
|---|---|---|
| Desktop | **KDE Plasma 6, Wayland session** | The launcher's focus code is built for KWin (see [window-management.md](window-management.md)). X11 window managers also work; other Wayland compositors don't. |
| Distro | **CachyOS** or Arch, up to date | The launcher is built on Arch and needs **glibc 2.44 or newer**. Fedora and openSUSE Tumbleweed work once they have it; Debian and Ubuntu are not supported (the script still knows their packages, for a launcher built there from source). Immutable images (Fedora Atomic, Bazzite, SteamOS, openSUSE Aeon/Kalpa) can run every step except package installs. |
| GPU | AMD or Intel (Mesa), or NVIDIA with the proprietary driver | GTX 900/10-series (Maxwell, Pascal) need the **closed** 580xx legacy driver - the open kernel modules only support Turing (GTX 16 / RTX 20) and newer. The system check verifies this. |
| Controllers | Xbox Wireless (Bluetooth, with xpadneo), DualSense, any XInput pad | |

## Running it

Run it from a checkout (or download the script on its own) in a folder of your own account, not the cabinet's, as root, naming the account the cabinet logs in with:

```bash
sudo ./scripts/setup-machine.sh arcade
```

The account must exist and should not be an administrator (create it with `useradd -m arcade` and a password). Without a name, the user who invoked `sudo` is set up.

| Option | |
|---|---|
| `--dry-run` | Run the checks and print every command instead of running it. Start with this on a new machine. |
| `--yes` | Take the default answer to every question - unattended installs. DuckStation defaults to *no* (see its licence below), and "Continue anyway?" after a failed check defaults to *no*. |
| `--keep-shell` | Keep the Plasma panel, desktop and notifications. |
| `--appimage <file>` | Install this SideLauncher AppImage instead of downloading the latest release. |

Every step is explained and asked for before it runs (Enter takes the default, `q` stops). The script is safe to re-run: installed packages, AppImages and existing settings are detected and kept, so re-running is also how you resume after fixing a failed step.

In the cabinet user's home it works as that user, not as root: a link that a game left there can't lead it to the system's files. If it stops with "Permission denied" on a path in that home, look at what is there before you run it again.

## The steps

1. **System check.** Reports distro and package manager, the glibc version, architecture, systemd, the Plasma version, the login manager, each GPU and its driver (flags a Maxwell/Pascal card on the open kernel module, or `nvidia_drm modeset` off), the audio server, SSE4.1 (PCSX2), Secure Boot (DKMS modules must be signed) and network access. Ends with "Everything looks fine" or a count of problems and warnings; with problems it asks before continuing.
2. **Required packages.** Installs whatever is missing of: WebKitGTK 4.1, `pactl` plus a PipeWire/PulseAudio server (volume control), libfuse2 (AppImages), `xdg-utils` (Steam links), the window-focus helpers `qdbus6`, `kwriteconfig6`, `xdotool` and `wmctrl`, and `curl`. Installs KDE Plasma (with SDDM) if it is missing. The cabinet user also joins the `systemd-journal` group (read access to the system's logs, from the next login): when the launcher's page crashes, its signal and stack trace are only there.
3. **Optional packages**, each asked separately:
   - **xpadneo** - makes the Xbox button work on Xbox Wireless controllers over Bluetooth. From the distro repository when it has it (CachyOS), otherwise built with upstream's DKMS installer.
   - **side-launcher-cli** - the game package CLI ([cli/README.md](../cli/README.md)), to `~/.local/bin/side-launcher-cli`.
4. **SideLauncher.** The latest release AppImage to `~/.local/bin/sidequest-launcher.AppImage`, or the file given with `--appimage`.
5. **Steam, PCSX2, DuckStation**, each asked separately:
   - **Steam** from the distro: enables `[multilib]` on Arch (which needs a full `pacman -Syu`) and pre-selects the 32-bit Vulkan driver for your GPU, adds the `i386` architecture on Debian/Ubuntu, enables RPM Fusion on Fedora.
   - **PCSX2** (PlayStation 2, GPL-3.0) - the official AppImage to `~/.local/bin/PCSX2.AppImage`. Needs a CPU with SSE4.1.
   - **DuckStation** (PlayStation 1) - the official AppImage to `~/.local/bin/DuckStation.AppImage` (the SSE2 build on CPUs without SSE4.1). **DuckStation is licensed CC BY-NC-ND 4.0, which excludes commercial use** - check that before running it in a paying venue. The question defaults to *no* for that reason.
   - **Memory cards** for [preset and personal saves](emulators.md#6-memory-cards-and-player-saves): in `PCSX2.ini`, slot 1 on `Mcd001.ps2` and slot 2 off; in DuckStation's `settings.ini`, one card per game (`Card1Type = PerGameTitle`, kept across the discs of a playlist) and slot 2 empty. Only those lines of `[MemoryCards]` change. The files exist once each emulator's setup wizard ran: on a fresh install, run the emulators once and then the script again. A running emulator is skipped (it writes its settings back when it exits), and a PCSX2 game whose own settings choose another memory card is reported.
   - **Up to four controllers** in PCSX2 ([multitap](emulators.md#up-to-four-controllers)): controllers 2 to 4 are mapped like the first one, for all games, and games that would count controller 2 twice get an input profile of their own. Needs the first controller mapped in PCSX2, and PCSX2 closed.
6. **Screenshot buttons.** xpadneo reports the Share button of Xbox controllers as the **F12** key, on a separate "*&lt;controller&gt;* Keyboard" input device - and F12 is Steam's screenshot key (and many games'), so every press saved a screenshot. A udev rule (`/etc/udev/rules.d/70-sidelauncher-controller-share.rules`) tells libinput to ignore that device (the gamepad itself is a different device and keeps working) and tags it `uaccess`, so the logged-in user - SideLauncher - can read it and use Share as its own screenshot button. On KDE Plasma 6 the **Print Screen** key is rebound from Spectacle to `sidequest-launcher.AppImage --screenshot` (`~/.local/share/applications/sidelauncher-screenshot.desktop`, registered in `kglobalshortcutsrc`), which hands the request to the running launcher. Screenshots are only taken while a player is signed in on a station connected to the SideQuest platform: a notification over the game shows the picture and says it is on their profile. With nobody signed in nothing is captured and the notification suggests signing in; without player sign-in (`remote.player.enabled`) both buttons do nothing. Reconnect already-paired controllers afterwards; the Print Screen binding applies from the next login.
7. **KDE Plasma kiosk settings**, written for the cabinet user with `kwriteconfig6` (existing files are merged, and backed up to `~/.config/sidelauncher-kiosk-backup-<timestamp>.tar` first):

   | Setting | File | Why |
   |---|---|---|
   | Focus stealing prevention → None | `kwinrc` | Otherwise KWin drops the launcher's focus requests and the in-game menu never appears over the game |
   | Overview hot corner off | `kwinrc` | A mouse or touchscreen brushing the top-left corner would open the Overview |
   | Screen locker off (idle, resume, start), lock / switch-user actions blocked | `kscreenlockerrc`, `kdeglobals` | Nobody can type a password on a cabinet |
   | No dimming, no screen-off, no auto-suspend; power button → shut down | `powerdevilrc` | The idle slideshow needs the screen lit; the case button powers off cleanly |
   | `sleep`/`suspend`/`hibernate` targets masked | systemd | Nothing can put the machine to sleep |
   | Start with an empty session | `ksmserverrc` | A restored session would reopen whatever ran at shutdown (Steam, a game) |
   | KWallet and Baloo file indexing off | `kwalletrc`, `baloofilerc` | No wallet prompts, no background indexing |
   | Discover / arch-update / limine notifiers, KDE Connect, print applet hidden | `~/.config/autostart/*.desktop` (`Hidden=true`) | No tray popups; KDE Connect would expose the machine on the network |
   | Plasma shell and splash screen off (unless `--keep-shell`) | `~/.config/systemd/user/plasma-plasmashell.service` → `/dev/null`, `ksplashrc` | No panel or desktop; behind the launcher there is only a black screen |

8. **Autologin.** Logs the cabinet user into the Plasma (Wayland) session at boot, and again if the session ends. Plasma Login Manager (`/etc/plasmalogin.conf`) and SDDM (`/etc/sddm.conf`) are supported, the file is backed up first; an account the installer logs in automatically is replaced; with another login manager the script offers to switch to SDDM.
9. **Launcher `config.yaml`.** Creates `~/.local/share/bar.side-quest.launcher/config.yaml` with the emulator paths from step 5 and `autostart.enabled: true`, plus the `~/.config/autostart/SideLauncher.desktop` entry - the launcher maintains that entry itself, but only once it has run, so without it the first boot would not start it. An existing `config.yaml` is backed up and only sections it lacks are added; for sections it already has, the script prints what to merge by hand.
10. **System updates.** Lets the launcher install the pending updates of the operating system (Arch, Fedora and Debian families): `pacman-contrib` and `fakeroot` on Arch, then `scripts/system-updates.sh install <user>`. Nothing is updated until `systemUpdates` is turned on in `config.yaml` or an admin asks for it - see [system-updates.md](system-updates.md). To add only this to a cabinet that is already set up, run `sudo ./scripts/system-updates.sh install <user>`.

## After the script

- **Reboot.** Plasma settings and autologin apply from the next login.
- **Steam:** sign in once by hand and apply the settings in [getting-started.md §5](getting-started.md#5-setting-up-steam-so-it-doesnt-interfere).
- **PCSX2 / DuckStation:** run each once as the cabinet user, add a BIOS dump and go through [emulators.md](emulators.md). Add `defaultArgs: ["-batch", "-fullscreen"]` for PCSX2 to `config.yaml`. Then run the script again for their memory cards and PCSX2's other controllers (step 5): it skips everything that is already done.
- **Games:** `side-launcher-cli install <game>.zip` as the cabinet user ([§4](getting-started.md#4-adding-games)).

## Undoing it

The summary at the end of a run prints the undo commands for that run. In short: restore the backup tar into `~/.config`, delete `~/.config/systemd/user/plasma-plasmashell.service` and the `Hidden=true` entries in `~/.config/autostart/`, `systemctl unmask` the sleep targets, remove the udev rule, take the user out of the `systemd-journal` group (`sudo gpasswd -d <user> systemd-journal`) and delete the `[Autologin]` section from `/etc/sddm.conf` or `/etc/plasmalogin.conf` (as it was before the first run: `<file>.sidelauncher.bak`).

## Testing changes to the script

`--dry-run` needs no root and changes nothing, so it runs anywhere - including in throwaway containers, which is the quickest way to check every package manager:

```bash
podman run --rm -v "$PWD/scripts:/mnt:ro,Z" docker.io/library/fedora:latest \
  bash -c 'dnf -yq install util-linux; mkdir -p /run/systemd/system; useradd -m kiosk;
           bash /mnt/setup-machine.sh --dry-run --yes kiosk'
```

(`/run/systemd/system` fakes a booted systemd, which containers lack.) Lint with `shellcheck -x scripts/setup-machine.sh scripts/system-updates.sh`. What the script does in the cabinet user's home is tested in `scripts/setup-machine.test.ts`, which needs root and therefore only runs in CI's container. Real runs belong on a VM or a spare machine - never on a development machine.
