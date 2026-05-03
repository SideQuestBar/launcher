# Window Management

SideLauncher needs to raise its own window when the Guide/Home button is pressed during gameplay, and then restore focus to the game window when the player resumes. Because Linux has no single cross-compositor API for this, the launcher detects the running desktop environment and calls the appropriate tool.

This logic lives in `src-tauri/src/window_utils.rs`.

---

## Compositor detection order

The launcher tests compositors in this order and uses the first one it can confirm is running:

1. **Hyprland** - `HYPRLAND_INSTANCE_SIGNATURE` env var, or any instance directory under `$XDG_RUNTIME_DIR/hypr/` (Hyprland 0.40 and later) or `/tmp/hypr/` (older releases). The directory scan covers autostart / systemd launches that lose the env var
2. **Sway** - `SWAYSOCK` env var
3. **KDE / KWin** - `XDG_CURRENT_DESKTOP` contains `KDE`, or `KDE_FULL_SESSION` is set
4. **Generic Wayland** - `WAYLAND_DISPLAY` env var
5. **X11** - unconditional fallback (the launcher will call `xdotool` even if `DISPLAY` is unset, in which case the call simply no-ops)

---

## Per-compositor focus methods

### Hyprland

Uses `hyprctl dispatch focuswindow title:<window-title>`. The window title used is `SideLauncher`.

To focus a game window by PID the launcher first traverses `/proc` to find all descendent PIDs (the game may have spawned child processes), then tries each PID with:

```
hyprctl dispatch focuswindow pid:<pid>
```

### Sway

Uses `swaymsg` with JSON queries:

```bash
swaymsg '[title="SideLauncher"] focus'
swaymsg '[pid=<pid>] focus'
```

### KDE / KWin (Wayland)

KWin blocks focus requests from background processes via its **Focus Stealing Prevention** (FSP) policy. To work around this, the launcher injects a small JavaScript snippet into KWin via DBus:

1. Writes a temporary JS file to `$XDG_RUNTIME_DIR/.sidequest-kwin-focus-<pid>-<seq>.js` (falls back to `/tmp`). The name is unique per call - a per-process sequence counter plus the launcher PID - so concurrent invocations can't stomp each other's script.
2. Loads the script via `qdbus6 org.kde.KWin /Scripting loadScript <path>`.
3. Runs the script: `qdbus6 org.kde.KWin /Scripting start`.
4. Unloads the script and deletes the temp file.

The JS uses the KWin scripting API to find and activate the target window by title or PID. When raising the launcher window on KDE, `xdotool` (for the XWayland case) and `wmctrl -a SideLauncher` are also tried as fallbacks.

**Prerequisite:** FSP must be set to **None** or **Low** in KDE System Settings → Window Management → Window Behavior → Advanced. Without this, KWin silently drops the focus request.

**KDE 5 vs KDE 6:** The launcher tries `qdbus6` first, then falls back to `qdbus`.

### X11

Uses `xdotool`, always searching by PID (never by window name):

```bash
xdotool search --pid <launcher-pid> windowactivate --sync   # raising the launcher
xdotool search --pid <game-pid> windowactivate              # raising a game window
```

### Generic Wayland / fallback

Attempts `xdotool` (for XWayland windows) then `swaymsg` (in case the compositor is Sway-compatible).

On **every** compositor, raising the launcher additionally falls through to Tauri's `window.show()` and `window.set_focus()` as a final best-effort step.

Every helper call (`hyprctl`, `swaymsg`, `qdbus6`/`qdbus`, `wmctrl`, `xdotool`) is bounded to 2 seconds. A helper that is still running at that point is killed, so a wedged compositor IPC socket cannot hang the Guide button, the MQTT thread, or a Tauri command.

---

## Required tools

Install the appropriate tool for your compositor:

| Compositor | Required tool | Install (Arch) |
|---|---|---|
| Hyprland | `hyprctl` (bundled with Hyprland) | `sudo pacman -S hyprland` |
| Sway | `swaymsg` (bundled with Sway) | `sudo pacman -S sway` |
| KDE Plasma | `qdbus6` (bundled with Qt 6 tools) | `sudo pacman -S qt6-tools` |
| X11 | `xdotool` | `sudo pacman -S xdotool` |

---

## Game window focus after resume

When the player chooses **Resume** in the in-game menu:

1. `SIGCONT` is sent to the game process.
2. After a 150ms delay (to allow the game window to come up), the launcher searches for the game's window by traversing descendent PIDs from the monitored process, then uses the compositor-specific method to focus the first match.

The delay is a heuristic. If the game window does not come to the foreground reliably on your setup, it is typically a compositor-level FSP or permissions issue rather than a timing problem.

---

## Troubleshooting

**Launcher does not come to the foreground when Guide is pressed**
- Check that the relevant tool (`hyprctl`, `swaymsg`, `qdbus6`, `xdotool`) is installed.
- On KDE: set Focus Stealing Prevention to **None** in System Settings.
- Run with `RUST_LOG=debug` to see which compositor path is being used and what commands are executed.

**Game window does not re-focus after Resume**
- Same compositor tool requirements as above.
- On KDE: FSP must be **None** for game windows too.
- Some games (especially those with custom window managers or multi-window setups) may not be found by PID alone.
