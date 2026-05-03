# MQTT Integration

MQTT is optional. Configure it by adding an `mqtt` section to `config.yaml`. Omit the section entirely to disable it.

```yaml
mqtt:
  host: "192.168.1.100"
  port: 1883
  username: "user"       # optional
  password: "pass"       # optional
  machine_id: "cab-01"   # optional, defaults to hostname
```

---

## Topics

| Direction | Topic | Description |
|---|---|---|
| Publish | `gamestation/<machine-id>/state` | Current launcher state (retained) |
| Subscribe | `gamestation/<machine-id>/action` | Incoming remote commands |

The `machine_id` defaults to the system hostname if not set in config.

---

## State payload

The launcher publishes its state to the state topic whenever it changes. Messages are published with `QoS 1` and the **retained** flag set, so a new subscriber immediately receives the current state.

```json
{
  "state": "menu",
  "game": "celeste",
  "lastInput": "2026-05-03T14:30:45.123Z",
  "locked": false,
  "onlyGame": null
}
```

| Field | Type | Values | Description |
|---|---|---|---|
| `state` | string | see table below | Current launcher status |
| `game` | string \| null | game `id` or `null` | Currently selected or running game |
| `lastInput` | string | ISO 8601 UTC | Timestamp of the last controller or keyboard input |
| `locked` | boolean | — | Whether user input is locked |
| `onlyGame` | string \| null | game `id` or `null` | Active single-game restriction |

---

## Launcher states

```
Idle ──► Menu ──► PreLaunching ──► Launching ──► Playing ──► Overlay
          ▲            │ (cancel)       │              │ (return)  │
          │            └───────────────►┘              └───────────┘
          │                                                  │ (confirm close)
          │                                               Exiting
          │                                                  │
          └──────────────────────────────────────────────────┘
```

| State | When |
|---|---|
| `idle` | On startup, before the first game is selected |
| `menu` | A game is highlighted in the carousel |
| `pre-launching` | The launch countdown is active — user can still cancel |
| `launching` | The game process is being spawned (countdown finished or MQTT `launch_game`) |
| `playing` | The game is running in the foreground |
| `overlay` | The in-game overlay is open and the game is paused |
| `exiting` | The game is being stopped (between the stop signal and process exit) |

---

## Action payload

Send a JSON object to the action topic with an `"action"` field:

```json
{ "action": "lock" }
```

### Supported actions

| Action | Extra fields | Description |
|---|---|---|
| `lock` | — | Toggles the UI lock on/off |
| `launch_game` | `"gameId": "<id>"` | Launch a specific game by its `id` |
| `close_game` | — | Stop the currently running game |
| `only_game` | `"gameId": "<id>"` | Restrict the carousel to a single game. Send the same `gameId` again to toggle off. |
| `restart` | — | Restart the launcher process |
| `reboot` | — | Reboot the machine (`systemctl reboot`) |
| `shutdown` | — | Power off the machine (`systemctl poweroff`) |

### Examples

```json
{ "action": "launch_game", "gameId": "celeste" }

{ "action": "only_game", "gameId": "celeste" }

{ "action": "close_game" }

{ "action": "lock" }
```

---

## Lock mode

When `locked` is `true`:

- All controller and keyboard input is ignored by the frontend.
- The `LockOverlay` component covers the screen.
- MQTT commands continue to work (the backend is not locked, only the frontend UI).
- Send `{ "action": "lock" }` again to unlock.

The `locked` state is reflected in the published state payload so other subscribers can see it.

---

## `only_game` mode

When `onlyGame` is set to a game ID:

- The carousel shows only that one game (no other games, no category tabs).
- Navigation is disabled.
- Send `{ "action": "only_game", "gameId": "<same-id>" }` again to clear the restriction.
- The restriction is reflected in the `onlyGame` field of the state payload.

This is useful for managed environments where you want to restrict access to a single title at a given time without changing the config file.

---

## Connection and reconnect

The MQTT client connects at startup if configured. On connection error, it logs the error and sleeps for 5 seconds before the connection loop retries. On successful connection (ConnAck), the client:

1. Subscribes to the action topic.
2. Publishes the current state immediately.

State is re-published on every change via an internal channel. The channel coalesces back-to-back publishes, so rapid state changes do not flood the broker.
