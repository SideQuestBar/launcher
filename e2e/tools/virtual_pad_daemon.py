#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""
Virtual Xbox-360-pad daemon for SideLauncher E2E tests.

Creates a uinput device with the exact capability set + vendor/product
ID that the SDL controllerdb (and therefore gilrs) recognises as a
Microsoft X-Box 360 pad, then reads JSON-per-line commands on stdin
and translates them into evdev events.

Wire-protocol contract (one JSON object per line on stdin):

    {"op":"press","button":"a","ms":80}
    {"op":"hold","button":"dpad_right","ms":800}
    {"op":"down","button":"a"}
    {"op":"up","button":"a"}
    {"op":"stick","side":"left","x":-32000,"y":0}
    {"op":"trigger","side":"left","value":255}
    {"op":"reset"}
    {"op":"ping"}                  # replies with {"ok":true,"ping":true}

Each successful command is acknowledged with `{"ok":true,...}` on a
single stdout line; errors with `{"ok":false,"error":"..."}`. The
acknowledgement is what the WebdriverIO `pad.ts` helper waits on.

Requirements:
    - python3 with `python-evdev` (pip install evdev OR your distro
      package manager - Arch: `python-evdev`, Debian: `python3-evdev`).
    - Read+write access to /dev/uinput. See `docs/testing-setup.md`
      for the one-time udev rule.

Run standalone for debugging:
    python3 virtual_pad_daemon.py
    {"op":"press","button":"a"}
    # → {"ok":true,"op":"press","button":"a","ms":80}
"""

from __future__ import annotations

import json
import sys
import time
from typing import Any, Dict, Optional

try:
    from evdev import AbsInfo, UInput
    from evdev import ecodes as e
except ImportError as exc:  # pragma: no cover - environment-dependent
    print(
        json.dumps(
            {
                "ok": False,
                "error": (
                    "python-evdev not installed. Install with: "
                    "`pip install evdev` or your distro package "
                    "(python-evdev on Arch, python3-evdev on Debian)."
                ),
            }
        ),
        flush=True,
    )
    sys.exit(2)


# ── Button name → kernel code ────────────────────────────────────────────────
# Names map to SideLauncher's `ControllerAction` strings so a test author
# writes `pad.press("a")` and gets BTN_A, etc.
BUTTON_MAP: Dict[str, int] = {
    "a": e.BTN_A,
    "b": e.BTN_B,
    "x": e.BTN_X,
    "y": e.BTN_Y,
    "lb": e.BTN_TL,
    "rb": e.BTN_TR,
    "select": e.BTN_SELECT,
    "start": e.BTN_START,
    "mode": e.BTN_MODE,
    "home": e.BTN_MODE,
    "guide": e.BTN_MODE,
    "thumb_l": e.BTN_THUMBL,
    "thumb_r": e.BTN_THUMBR,
}

# ── D-pad helpers ────────────────────────────────────────────────────────────
# D-pad is reported via ABS_HAT0X / ABS_HAT0Y, not as buttons.
DPAD_BUTTONS: Dict[str, tuple[int, int]] = {
    "dpad_left": (e.ABS_HAT0X, -1),
    "dpad_right": (e.ABS_HAT0X, 1),
    "dpad_up": (e.ABS_HAT0Y, -1),
    "dpad_down": (e.ABS_HAT0Y, 1),
    # Aliases matching SideLauncher's nav_* actions.
    "nav_left": (e.ABS_HAT0X, -1),
    "nav_right": (e.ABS_HAT0X, 1),
    "nav_up": (e.ABS_HAT0Y, -1),
    "nav_down": (e.ABS_HAT0Y, 1),
}


def build_capabilities():
    abs_stick = AbsInfo(value=0, min=-32768, max=32767, fuzz=16, flat=128, resolution=0)
    abs_trig = AbsInfo(value=0, min=0, max=255, fuzz=0, flat=0, resolution=0)
    abs_dpad = AbsInfo(value=0, min=-1, max=1, fuzz=0, flat=0, resolution=0)
    return {
        e.EV_KEY: [
            e.BTN_A,
            e.BTN_B,
            e.BTN_X,
            e.BTN_Y,
            e.BTN_TL,
            e.BTN_TR,
            e.BTN_SELECT,
            e.BTN_START,
            e.BTN_MODE,
            e.BTN_THUMBL,
            e.BTN_THUMBR,
        ],
        e.EV_ABS: [
            (e.ABS_X, abs_stick),
            (e.ABS_Y, abs_stick),
            (e.ABS_RX, abs_stick),
            (e.ABS_RY, abs_stick),
            (e.ABS_Z, abs_trig),
            (e.ABS_RZ, abs_trig),
            (e.ABS_HAT0X, abs_dpad),
            (e.ABS_HAT0Y, abs_dpad),
        ],
    }


def make_device() -> UInput:
    return UInput(
        build_capabilities(),
        name="Microsoft X-Box 360 pad",
        vendor=0x045E,
        product=0x028E,
        version=0x0114,
        bustype=e.BUS_USB,
    )


def press_button(ui: UInput, button: str, ms: int) -> None:
    if button in DPAD_BUTTONS:
        axis, value = DPAD_BUTTONS[button]
        ui.write(e.EV_ABS, axis, value)
        ui.syn()
        time.sleep(ms / 1000)
        ui.write(e.EV_ABS, axis, 0)
        ui.syn()
        return
    code = BUTTON_MAP.get(button)
    if code is None:
        raise ValueError(f"unknown button {button!r}")
    ui.write(e.EV_KEY, code, 1)
    ui.syn()
    time.sleep(ms / 1000)
    ui.write(e.EV_KEY, code, 0)
    ui.syn()


def set_button(ui: UInput, button: str, down: bool) -> None:
    if button in DPAD_BUTTONS:
        axis, value = DPAD_BUTTONS[button]
        ui.write(e.EV_ABS, axis, value if down else 0)
        ui.syn()
        return
    code = BUTTON_MAP.get(button)
    if code is None:
        raise ValueError(f"unknown button {button!r}")
    ui.write(e.EV_KEY, code, 1 if down else 0)
    ui.syn()


def stick(ui: UInput, side: str, x: int, y: int) -> None:
    if side == "left":
        ax_x, ax_y = e.ABS_X, e.ABS_Y
    elif side == "right":
        ax_x, ax_y = e.ABS_RX, e.ABS_RY
    else:
        raise ValueError(f"stick side must be left/right, got {side!r}")
    ui.write(e.EV_ABS, ax_x, int(x))
    ui.write(e.EV_ABS, ax_y, int(y))
    ui.syn()


def trigger(ui: UInput, side: str, value: int) -> None:
    if side == "left":
        ax = e.ABS_Z
    elif side == "right":
        ax = e.ABS_RZ
    else:
        raise ValueError(f"trigger side must be left/right, got {side!r}")
    ui.write(e.EV_ABS, ax, max(0, min(255, int(value))))
    ui.syn()


def reset(ui: UInput) -> None:
    # Release every button and centre every axis. Run at the start of each
    # test so leftover state from a previous spec doesn't bleed into the
    # next.
    for code in BUTTON_MAP.values():
        ui.write(e.EV_KEY, code, 0)
    for ax in (e.ABS_X, e.ABS_Y, e.ABS_RX, e.ABS_RY, e.ABS_HAT0X, e.ABS_HAT0Y):
        ui.write(e.EV_ABS, ax, 0)
    for ax in (e.ABS_Z, e.ABS_RZ):
        ui.write(e.EV_ABS, ax, 0)
    ui.syn()


def handle(ui: UInput, cmd: Dict[str, Any]) -> Dict[str, Any]:
    op = cmd.get("op")
    if op == "press":
        button = cmd["button"]
        ms = int(cmd.get("ms", 80))
        press_button(ui, button, ms)
        return {"ok": True, "op": op, "button": button, "ms": ms}
    if op == "hold":
        button = cmd["button"]
        ms = int(cmd.get("ms", 200))
        press_button(ui, button, ms)
        return {"ok": True, "op": op, "button": button, "ms": ms}
    if op == "down":
        set_button(ui, cmd["button"], True)
        return {"ok": True, "op": op, "button": cmd["button"]}
    if op == "up":
        set_button(ui, cmd["button"], False)
        return {"ok": True, "op": op, "button": cmd["button"]}
    if op == "stick":
        stick(ui, cmd["side"], int(cmd["x"]), int(cmd["y"]))
        return {"ok": True, "op": op, "side": cmd["side"], "x": cmd["x"], "y": cmd["y"]}
    if op == "trigger":
        trigger(ui, cmd["side"], int(cmd["value"]))
        return {
            "ok": True,
            "op": op,
            "side": cmd["side"],
            "value": cmd["value"],
        }
    if op == "reset":
        reset(ui)
        return {"ok": True, "op": op}
    if op == "ping":
        return {"ok": True, "ping": True}
    raise ValueError(f"unknown op {op!r}")


def main() -> None:
    try:
        ui = make_device()
    except PermissionError:
        print(
            json.dumps(
                {
                    "ok": False,
                    "error": (
                        "Permission denied opening /dev/uinput. Run "
                        "`sudo usermod -aG uinput $USER`, install the udev rule "
                        "documented in docs/testing-setup.md, and re-login."
                    ),
                }
            ),
            flush=True,
        )
        sys.exit(2)

    # Give udev/gilrs a moment to enumerate the new device.
    time.sleep(0.5)
    print(json.dumps({"ok": True, "ready": True}), flush=True)

    try:
        for raw in sys.stdin:
            line = raw.strip()
            if not line:
                continue
            try:
                cmd = json.loads(line)
            except json.JSONDecodeError as exc:
                print(
                    json.dumps({"ok": False, "error": f"bad json: {exc}"}),
                    flush=True,
                )
                continue
            try:
                resp = handle(ui, cmd)
            except Exception as exc:  # pragma: no cover - defensive
                resp = {"ok": False, "error": str(exc), "op": cmd.get("op")}
            print(json.dumps(resp), flush=True)
    finally:
        ui.close()


if __name__ == "__main__":
    main()
