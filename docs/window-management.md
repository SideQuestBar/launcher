# Window Management

SideLauncher needs to raise its own window when the Guide/Home button is pressed during gameplay, and then restore focus to the game window when the player resumes. Because Linux has no single cross-compositor API for this, the launcher detects the session it runs in and calls the matching tool.

Two sessions are supported:

- **KDE Plasma 6 (Wayland)** - the recommended setup, and what [`scripts/setup-machine.sh`](machine-setup.md) configures. Plasma 6.7 and older also work in their X11 session.
- **X11** with any window manager (XFCE, i3, Openbox, …).

Other Wayland compositors (GNOME, Hyprland, Sway, niri, …) are not supported. Wayland deliberately gives applications no way to raise their own window, so every compositor needs its own focus code, and supporting one well means testing every release of it.

This logic lives in `src-tauri/src/window_utils.rs`.

---

## Session detection

Checked in this order; the first match wins:

1. **KDE Plasma** - `XDG_CURRENT_DESKTOP` contains `KDE`, or `KDE_FULL_SESSION` is set.
2. **Unsupported** - `WAYLAND_DISPLAY` is set (a Wayland session that isn't Plasma). Every focus request logs `window focus: unsupported Wayland compositor` and only the generic best-effort step below runs, so the in-game menu may stay behind the game.
3. **X11** - everything else. If `DISPLAY` is unset too, the `xdotool` calls simply no-op.

---

## Per-session focus methods

### KDE Plasma (KWin)

KWin blocks focus requests from background processes via its **Focus Stealing Prevention** (FSP) policy. To work around this, the launcher injects a small JavaScript snippet into KWin via DBus:

1. Writes a temporary JS file to `$XDG_RUNTIME_DIR/.sidequest-kwin-focus-<pid>-<seq>.js` (falls back to `/tmp`). The name is unique per call - a per-process sequence counter plus the launcher PID - so concurrent invocations can't stomp each other's script.
2. Loads the script via `qdbus6 org.kde.KWin /Scripting loadScript <path>`.
3. Runs the script: `qdbus6 org.kde.KWin /Scripting start`.
4. Unloads the script and deletes the temp file.

The JS uses the KWin scripting API to find and activate the target window by title or PID. When raising the launcher window, `xdotool` (for the XWayland case) and `wmctrl -a SideLauncher` are also tried as fallbacks.

**Prerequisite:** FSP must be set to **None** or **Low** in KDE System Settings → Window Management → Window Behavior → Advanced. Without this, KWin silently drops the focus request. `scripts/setup-machine.sh` sets it to None.

**Finding `qdbus`:** Qt 6's `qdbus` is installed under a different name on nearly every distro, so the launcher tries these in order and remembers the first one that exists:

| Candidate | Where it comes from |
|---|---|
| `qdbus6` | Arch / CachyOS (`qt6-tools`), Debian 13 (`qdbus-qt6`), openSUSE (`qt6-tools-qdbus`) |
| `qdbus-qt6` | Fedora (`qt6-qttools`) |
| `/usr/lib/qt6/bin/qdbus` | Ubuntu 24.04 (`qdbus-qt6` installs no wrapper on `$PATH`) |
| `/usr/lib64/qt6/bin/qdbus` | Fedora's libexec copy |
| `qdbus` | Qt 5 (Plasma 5) |

If none is found, a warning naming the packages is logged on every focus request.

### X11

Uses `xdotool`, always searching by PID (never by window name):

```bash
xdotool search --pid <launcher-pid> windowactivate --sync   # raising the launcher
xdotool search --pid <game-pid> windowactivate              # raising a game window
```

### Every session

Raising the launcher additionally falls through to Tauri's `window.show()` and `window.set_focus()` as a final best-effort step (an xdg-activation request on Wayland).

Every helper call (`qdbus6` and its alternatives, `wmctrl`, `xdotool`) is bounded to 2 seconds. A helper that is still running at that point is killed, so a wedged compositor IPC socket cannot hang the Guide button, the MQTT thread, or a Tauri command.

---

## Required tools

| Session | Tools | Arch / CachyOS | Debian / Ubuntu | Fedora | openSUSE |
|---|---|---|---|---|---|
| KDE Plasma | `qdbus6` | `qt6-tools` | `qdbus-qt6` | `qt6-qttools` | `qt6-tools-qdbus` |
| KDE Plasma (XWayland fallback), X11 | `xdotool`, `wmctrl` | `xdotool wmctrl` | `xdotool wmctrl` | `xdotool wmctrl` | `xdotool wmctrl` |

`scripts/setup-machine.sh` installs all of them.

---

## Game window focus after resume

When the player chooses **Resume** in the in-game menu:

1. `SIGCONT` is sent to the game process.
2. After a 150ms delay (to allow the game window to come up), the launcher searches for the game's window by traversing descendent PIDs from the monitored process, then uses the session's method to focus the first match.

The delay is a heuristic. If the game window does not come to the foreground reliably on your setup, it is typically a compositor-level FSP or permissions issue rather than a timing problem.

---

## Troubleshooting

**Launcher does not come to the foreground when Guide is pressed**
- Check the log for `kwin: no qdbus binary found` (install the package from the table above) or `unsupported Wayland compositor` (switch to Plasma or an X11 session).
- On KDE: set Focus Stealing Prevention to **None** in System Settings.
- Run with `--log-level=debug` to see which session path is used and what commands are executed.

**Game window does not re-focus after Resume**
- Same tool requirements as above.
- On KDE: FSP must be **None** for game windows too.
- Some games (especially those with custom window managers or multi-window setups) may not be found by PID alone.
