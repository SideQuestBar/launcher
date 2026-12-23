# System Updates

SideLauncher can keep the operating system of a cabinet up to date: it counts the pending updates and installs them when an admin asks for it, or by itself inside a time window. It drives the distribution's own package manager - pacman on CachyOS / Arch, dnf on Fedora, apt on Debian / Ubuntu. Image-based systems (SteamOS, Bazzite, Fedora Atomic) and other distributions are not supported.

This is about the system's packages. The launcher's own updates are the [`updater`](configuration.md#auto-updates) section; AUR packages, Flatpaks, firmware and the emulator AppImages are not touched.

## Setting it up

1. Once per machine, as root (`scripts/setup-machine.sh` does it as its last step):

   ```bash
   sudo ./scripts/system-updates.sh install <kiosk user>
   ```

   On Arch / CachyOS also install `pacman-contrib` and `fakeroot`, which the check needs. Without this step the launcher still counts the updates but can't install them.

2. In `config.yaml`:

   ```yaml
   systemUpdates:
     mode: auto          # off (default), notify or auto
     days: [mon, tue, wed, thu]
     from: "04:00"
     to: "07:00"
   ```

| Field | Type | Default | Description |
|---|---|---|---|
| `mode` | string | `off` | `off` never looks for updates. `notify` counts them. `auto` also installs them in the window |
| `days` | string list | every day | `auto`: the days a window starts on (`mon` … `sun`) |
| `from` / `to` | `HH:MM` | `04:00` / `07:00` | `auto`: the window, in local time. `to` before `from` ends the next morning; both the same is the whole day |
| `checkIntervalHours` | integer | `6` | Hours between checks |

Installing on demand is the MQTT command [`cmd/system_update`](mqtt.md) (gated by `mqtt.allow_system_actions`); it works in every mode. `cmd/check_updates` looks for updates now.

## What happens during an update

1. **Download.** The packages are fetched in the background; the launcher stays usable.
2. **Wait.** The restart waits for the game being played to end. The automatic one also waits until nobody has touched a controller for 5 minutes, and gives up until the next window if this one closes first.
3. **Restart and install.** A notification says so and the screen is locked. The machine reboots into systemd's [offline update mode](https://www.freedesktop.org/software/systemd/man/latest/systemd.offline-updates.html), where the packages are installed with nothing else running - no NVIDIA driver, Plasma or launcher is replaced while in use.
4. **Restart again**, into the normal system, whether or not the installation worked.

A failed automatic update is not tried again before the next window. The outcome is in the launcher's log, and with [remote management](configuration.md#remote) a failure is reported to the platform.

## Risks

A rolling distribution can ship an update that leaves a machine without a picture. The launcher can't undo that:

- Keep one cabinet a few days ahead of the others, and use `notify` for those.
- Use a filesystem with snapshots. CachyOS on Btrfs with Limine or GRUB and `snapper` / `snap-pac` takes one before every update, which the boot menu can start.
- After a kernel update, DKMS drivers (`nvidia-580xx-dkms`, xpadneo) are built for the new kernel. If that fails the update still counts as installed, but it is reported with a warning.

## How it works

The launcher runs as the kiosk user and has no privileges. `system-updates.sh install` puts these on the machine:

| File | |
|---|---|
| `/usr/local/libexec/sidelauncher-system-updates` | The script itself |
| `sidelauncher-update-download.service` | Fetches the updates. Startable by the kiosk user |
| `sidelauncher-update-apply.service` | Links `/system-update` and reboots. Startable by the kiosk user |
| `sidelauncher-update-offline.service` | Installs them, in `system-update.target` |
| `/etc/polkit-1/rules.d/50-sidelauncher-system-updates.rules` | Lets that one user start those two services, and nothing else |
| `/var/lib/sidelauncher/system-update.state`, `.log` | Progress and the package manager's output, readable by everyone |

The services take no arguments: the most somebody who got into the launcher can do with them is install the distribution's own updates.

- **pacman** works on a copy of its databases (`/var/lib/sidelauncher/pacman-db`), so a download that is never installed doesn't turn the next `pacman -S` into a partial upgrade. Keyring packages are updated first, during the download. Questions are answered with their default, so a conflict stops the update instead of removing a package.
- **apt** runs `upgrade --with-new-pkgs`: new kernels are installed, nothing is removed. Changed configuration files are kept. An installation that a power cut interrupted is finished before the next download.
- **dnf** runs `upgrade`.

On the launcher's side, `src-tauri/src/system_updates/` holds the schedule (`mod.rs`) and the unprivileged check (`check.rs`), which keeps its metadata in `<appdata>/cache/system-updates/`. The last check and the last result are in `<appdata>/system-updates.json`.

`sudo ./scripts/system-updates.sh uninstall` removes all of it.

## When something goes wrong

- `/var/lib/sidelauncher/system-update.log` has the package manager's output of the last run, and `journalctl -u 'sidelauncher-update-*'` the services'.
- *another offline update is pending*: something else (`pacman-offline`, GNOME Software, `dnf offline`) has prepared one. Reboot to install it, or cancel it there.
- To try it by hand: `systemctl start sidelauncher-update-download.service`, then `sidelauncher-update-apply.service` - the second one reboots.
