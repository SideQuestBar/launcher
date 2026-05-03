# MQTT Integration

MQTT is optional. Configure it by adding an `mqtt` section to `config.yaml`. Omit the section entirely to disable it.

```yaml
mqtt:
  host: "192.168.1.100"
  port: 1883                   # optional, default 1883
  username: "user"             # optional
  password: "pass"             # optional
  machine_id: "cab-01"         # optional, falls back to system hostname
  topic_prefix: "gamestation"  # optional, default "gamestation"
  qos: 1                       # optional, 0/1/2; default 1
  discovery: false             # optional, publish Home Assistant discovery on connect
  discovery_prefix: "homeassistant"  # optional, only used when discovery: true
  allow_system_actions: true   # optional, honour restart/reboot/shutdown commands
```

The `machine_id` defaults to the system hostname when not set. All topics are namespaced under `<topic_prefix>/<machine_id>/…`.

---

## Topics

| Direction | Topic | Retained | Description |
|---|---|---|---|
| Publish | `<prefix>/<machine_id>/availability` | yes | `online` / `offline` (LWT-driven; see below) |
| Publish | `<prefix>/<machine_id>/state` | yes | Full state JSON payload |
| Publish | `<prefix>/<machine_id>/state/<field>` | yes | Individual leaf for each field of the state JSON |
| Publish | `<prefix>/<machine_id>/cmd_result` | no | Per-command acknowledgement (`{"action","ok","message"}`) |
| Subscribe | `<prefix>/<machine_id>/action` | - | Combined-ingress JSON commands (legacy) |
| Subscribe | `<prefix>/<machine_id>/cmd/<name>` | - | Per-command topics (Home Assistant–friendly) |
| Subscribe | `<prefix>/<machine_id>/locked/set` | - | Set lock state (`ON` / `OFF`) for HA `switch` entity |

When `discovery: true`, the launcher additionally publishes Home Assistant MQTT-Discovery configs to `<discovery_prefix>/<component>/sidelauncher_<machine_id>/<object>/config` on connect.

---

## Availability (online/offline)

The launcher uses standard MQTT Last Will & Testament (LWT). On connect it publishes `online` to the availability topic; the broker is configured to publish `offline` automatically if our connection drops without a clean disconnect (e.g. crash, kill, power loss). Subscribers should treat any state payload as stale when availability is `offline`.

```
gamestation/cab-01/availability  →  "online"  | "offline"
```

---

## State payload

The launcher publishes its state to the state topic whenever it changes. Messages are published with `QoS 1` and the **retained** flag set, so a new subscriber immediately receives the current state. All field names are `snake_case`.

```json
{
  "state": "menu",
  "game": "celeste",
  "last_input": "2026-05-03T14:30:45.123Z",
  "locked": false,
  "only_game": null,
  "locked_category": null,
  "last_launch": null,
  "slideshow": false,
  "in_game_idle_prompt_active": false
}
```

| Field | Type | Values | Description |
|---|---|---|---|
| `state` | string | see table below | Current launcher status |
| `game` | string \| null | game `id` or `null` | Currently selected or running game |
| `last_input` | string | ISO 8601 UTC | Timestamp of the last controller or keyboard input |
| `locked` | boolean | - | Whether user input is locked |
| `only_game` | string \| null | game `id` or `null` | Active single-game restriction |
| `locked_category` | string \| null | category `id` or `null` | When set, the launcher hides the category-cycle controls and only shows games in this category |
| `last_launch` | string \| null | game `id` or `null` | The most recent `launch_game` request received via MQTT. Briefly set during dispatch and cleared right after, so HA's launch-game select widget snaps back to blank - without this the widget stays "stuck" on the last-launched id and re-selecting the same game doesn't trigger a new launch |
| `slideshow` | boolean | - | True while the idle game slideshow is on screen. Implies `state == "idle"` |
| `in_game_idle_prompt_active` | boolean | - | True while the in-game "Still there?" auto-close prompt is shown over a paused running game. Implies `state == "overlay"` and that the launcher window has been raised back to the foreground |

In addition to the JSON payload, the launcher publishes individual leaves under `<prefix>/<machine_id>/state/<field>` for naive subscribers that don't parse JSON. Booleans are published as `ON` / `OFF`. `null` values become an empty string.

Successive identical payloads are skipped: the publish loop coalesces back-to-back state changes (e.g. a controller-driven `last_input` burst) into a single publish, and elides republishing if the JSON didn't change.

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
| `pre-launching` | The launch countdown is active - user can still cancel |
| `launching` | The game process is being spawned (countdown finished or MQTT `launch_game`) |
| `playing` | The game is running in the foreground |
| `overlay` | The in-game overlay is open and the game is paused |
| `exiting` | The game is being stopped (between the stop signal and process exit) |

---

## Commands

Two ingress styles are supported in parallel; pick whichever is most convenient for your tooling.

### A. Per-command topics (recommended, HA-native)

Send the payload directly to a dedicated topic:

| Topic | Payload | Description |
|---|---|---|
| `<prefix>/<machine_id>/cmd/lock` | (ignored) | Toggle UI lock |
| `<prefix>/<machine_id>/locked/set` | `ON` / `OFF` (or `true`/`false`) | Set UI lock to a specific state (HA switch convention) |
| `<prefix>/<machine_id>/cmd/launch_game` | `<game_id>` (plain string) or `{"gameId":"…"}` | Launch a game |
| `<prefix>/<machine_id>/cmd/close_game` | (ignored) | Stop the running game |
| `<prefix>/<machine_id>/cmd/only_game` | `<game_id>` or empty / `all` / `reset` / `clear` / `none` | Set or clear the only-game restriction. Sending the same id again toggles off; sending one of the sentinel words clears explicitly. Unknown game ids are rejected with `cmd_result.ok=false` |
| `<prefix>/<machine_id>/cmd/clear_only_game` | (ignored) | Explicit reset - clears the only-game restriction unconditionally. Equivalent to publishing an empty payload to `cmd/only_game`, but easier to wire as an HA `button` |
| `<prefix>/<machine_id>/cmd/lock_category` | `<category_id>` or empty / `all` / `reset` / `clear` / `none` | Lock the launcher to a single category - hides the category-cycle controls and the category tab strip, keeps only games in that category visible. Same toggle-off + sentinel-clear semantics as `only_game`. Unknown category ids are rejected |
| `<prefix>/<machine_id>/cmd/unlock_category` | (ignored) | Explicit reset - clears the locked category. Alias: `clear_locked_category` |
| `<prefix>/<machine_id>/cmd/easter_egg` | (ignored) | Open the easter-egg overlay |
| `<prefix>/<machine_id>/cmd/slideshow` | (ignored) | Start the idle slideshow now. Alias: `start_slideshow`. Ignored while a game is launching/running, while locked, while `only_game` is set, with no games configured, or while the slideshow is already active |
| `<prefix>/<machine_id>/cmd/restart` | (ignored) | Restart the launcher process (gated by `allow_system_actions`) |
| `<prefix>/<machine_id>/cmd/reboot` | (ignored) | Reboot the machine (gated by `allow_system_actions`) |
| `<prefix>/<machine_id>/cmd/shutdown` | (ignored) | Power off the machine (gated by `allow_system_actions`) |

Per-command topics map cleanly to Home Assistant `button` / `switch` / `select` entities - each entity's `command_topic` is a single fixed topic with a fixed (or templatable) payload.

### B. Combined `action` topic (legacy)

Send a JSON object to `<prefix>/<machine_id>/action` with an `"action"` field:

```json
{ "action": "launch_game", "gameId": "celeste" }
```

| Action | Extra fields | Description |
|---|---|---|
| `lock` (alias `lock_toggle`) | - | Toggle UI lock |
| `launch_game` | `"gameId": "<id>"` | Launch a specific game by its `id`. The state field `last_launch` is briefly set then cleared so HA's select widget resets |
| `close_game` | - | Stop the currently running game |
| `only_game` | `"gameId": "<id>"` (or omit / sentinel string) | Restrict the carousel to a single game. Same id again, omitting `gameId`, or passing one of `""` / `"all"` / `"reset"` / `"clear"` / `"none"` clears the restriction |
| `clear_only_game` (alias `reset_only_game`) | - | Explicitly clear the only-game restriction |
| `lock_category` | `"categoryId": "<id>"` (or omit / sentinel string) | Restrict the launcher to a single category - hides the category-cycle controls. Same toggle-off + sentinel-clear semantics as `only_game` |
| `unlock_category` (alias `clear_locked_category`) | - | Explicitly clear the locked category |
| `easter_egg` | - | Open the easter-egg overlay (dismissed by any input) |
| `slideshow` (alias `start_slideshow`) | - | Start the idle slideshow now. Ignored under the same conditions as the dedicated topic |
| `restart` | - | Restart the launcher process (gated by `allow_system_actions`) |
| `reboot` | - | Reboot the machine (gated by `allow_system_actions`) |
| `shutdown` | - | Power off the machine (gated by `allow_system_actions`) |

### Command results

Every command produces a non-retained acknowledgement on `<prefix>/<machine_id>/cmd_result`:

```json
{ "action": "launch_game", "ok": true,  "message": "launching celeste" }
{ "action": "launch_game", "ok": false, "message": "unknown gameId 'foo'" }
{ "action": "shutdown",    "ok": false, "message": "blocked: allow_system_actions=false" }
```

Use this to surface errors in your dashboard or to gate downstream automations on a successful action.

---

## Home Assistant integration

### Option 1 - auto-discovery (set `discovery: true`)

When `discovery: true`, the launcher publishes a set of MQTT-Discovery configs on connect. Home Assistant auto-creates a single device named `SideLauncher (<machine_id>)` containing:

- **Sensor** `Launcher state` - the `state` field, with the full JSON exposed as attributes
- **Sensor** `Current game`, `Only-game restriction`, `Last input` (timestamp device class)
- **Binary sensor** `Slideshow active`, `In-game idle prompt`
- **Switch** `Lock UI` (uses the `locked/set` topic)
- **Buttons** `Close game`, `Reset only-game (show all)`, `Unlock category`, plus `Restart launcher` / `Reboot system` / `Shutdown system` (only if `allow_system_actions: true`)
- **Select** `Launch game` - pick any configured game ID and HA sends it on the launch command topic; the widget snaps back to the empty option as soon as the launcher dispatches the launch
- **Select** `Only-game` - same, plus an empty option to clear the restriction
- **Select** `Locked category` - pick a configured category to lock the launcher to it, or the empty option to unlock

All entities advertise the `availability` topic, so HA shows them as Unavailable while the launcher is offline.

### Option 2 - manual entities (`discovery: false`)

Add a block like this to your HA `configuration.yaml`:

```yaml
mqtt:
  sensor:
    - name: "SideLauncher state"
      state_topic: "gamestation/cab-01/state"
      value_template: "{{ value_json.state }}"
      json_attributes_topic: "gamestation/cab-01/state"
      availability_topic: "gamestation/cab-01/availability"
      payload_available: "online"
      payload_not_available: "offline"
  switch:
    - name: "SideLauncher lock"
      state_topic: "gamestation/cab-01/state"
      value_template: "{{ 'ON' if value_json.locked else 'OFF' }}"
      command_topic: "gamestation/cab-01/locked/set"
      availability_topic: "gamestation/cab-01/availability"
      payload_available: "online"
      payload_not_available: "offline"
  button:
    - name: "SideLauncher close game"
      command_topic: "gamestation/cab-01/cmd/close_game"
      availability_topic: "gamestation/cab-01/availability"
  select:
    - name: "SideLauncher launch game"
      command_topic: "gamestation/cab-01/cmd/launch_game"
      state_topic: "gamestation/cab-01/state"
      value_template: "{{ value_json.last_launch if value_json.last_launch else '' }}"
      options:
        - ""
        - "celeste"
        - "hollow-knight"
        - "spelunky2"
      optimistic: false
      availability_topic: "gamestation/cab-01/availability"
      payload_available: "online"
      payload_not_available: "offline"
  binary_sensor:
    - name: "SideLauncher slideshow active"
      state_topic: "gamestation/cab-01/state/slideshow"
      payload_on: "ON"
      payload_off: "OFF"
      device_class: running
      availability_topic: "gamestation/cab-01/availability"
      payload_available: "online"
      payload_not_available: "offline"
    - name: "SideLauncher in-game idle prompt"
      state_topic: "gamestation/cab-01/state/in_game_idle_prompt_active"
      payload_on: "ON"
      payload_off: "OFF"
      device_class: running
      availability_topic: "gamestation/cab-01/availability"
      payload_available: "online"
      payload_not_available: "offline"
```

The `select` entity uses the `last_launch` field from the state JSON so
the dropdown snaps back to the empty option as soon as the launcher
dispatches a launch - without that, HA holds onto its last selection
forever and selecting the same game twice in a row doesn't fire a new
command. The two binary sensors subscribe to the per-field state leaves
(`state/slideshow`, `state/in_game_idle_prompt_active`) which the
launcher publishes as plain `ON` / `OFF` payloads alongside the main
state JSON.

---

## Lock mode

When `locked` is `true`:

- All controller and keyboard input is ignored by the frontend.
- The `LockOverlay` component covers the screen.
- MQTT commands continue to work (the backend is not locked, only the frontend UI).
- Toggle off with `cmd/lock`, or set explicitly via `locked/set` (`ON`/`OFF`) or the legacy `{"action":"lock"}`.

The `locked` state is reflected in the published state payload so other subscribers can see it.

---

## `only_game` mode

When `only_game` is set to a game ID:

- The carousel shows only that one game (no other games, no category tabs).
- Navigation is disabled.
- Clear it by:
  - sending the same game id again (toggle off), or
  - sending an empty payload, or
  - sending one of the sentinel strings `all`, `all_games`, `any`, `clear`, `reset`, `none`, `null` (case-insensitive), or
  - publishing anything to `cmd/clear_only_game` (HA-friendly button).
- Unknown game ids are rejected with `cmd_result.ok=false`; the launcher will not silently lock onto a non-existent id.
- The restriction is reflected in the `only_game` field of the state payload.

This is useful for managed environments where you want to restrict access to a single title at a given time without changing the config file.

---

## `locked_category` mode

When `locked_category` is set to a category ID:

- The category-cycle controls (LB / RB hint, the category tab strip) are hidden.
- The carousel shows only games whose `categoryId` matches the locked category.
- LB / RB / category-cycle inputs become no-ops.
- Same payload semantics as `only_game`: send the same id to toggle off, send an empty payload or any of the clear sentinels (`all` / `reset` / `clear` / …) to release. `cmd/unlock_category` is the explicit-reset variant.
- Unknown category ids are rejected.
- The restriction is reflected in the `locked_category` field of the state payload.

`only_game` and `locked_category` compose. If both are set, `only_game` wins for the visible games (it pins the carousel to one entry); `locked_category` still hides the category-cycle controls.

---

## Connection, reconnect and backoff

The MQTT client connects at startup if configured. On the underlying eventloop's first reconnect attempts, the launcher logs the error and sleeps with exponential backoff (1, 2, 4, 8, … capped at 60s). Subsequent identical errors are not logged on every iteration to avoid log spam.

On every successful connection (CONNACK):

1. Subscribe to the action, command-wildcard, and `locked/set` topics.
2. If `discovery: true`, publish all Home Assistant discovery configs (retained).
3. Publish `online` to the availability topic (retained).
4. Publish the current state snapshot.

Subscriptions are re-established on every reconnect (the client uses MQTT's default `clean_session: true`).

---

## Security notes

- `allow_system_actions: false` blocks `restart`, `reboot`, and `shutdown` regardless of how they are received (per-command topic, legacy action, or HA button). Setting this to `false` is recommended on cabs reachable from broker accounts you don't fully trust.
- Username/password is sent in plaintext over MQTT unless TLS is configured at the broker level. (TLS support inside the launcher is not yet implemented.)
- Setting only `username` without `password` (or vice versa) is silently ignored; the launcher logs a warning at startup so you can spot the misconfiguration.
