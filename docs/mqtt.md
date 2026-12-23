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
  allow_system_actions: false  # optional, honour restart/reboot/shutdown commands (default false)
  tls:                         # optional, TLS for the broker connection
    enabled: true              # switch `port` too - brokers conventionally use 8883 for TLS
    ca_cert: ~/certs/mqtt-ca.pem  # optional, PEM CA bundle used to verify the broker; default the system's CAs
```

The `machine_id` defaults to the system hostname when not set. All topics are namespaced under `<topic_prefix>/<machine_id>/…`.

`machine_id` and `topic_prefix` are validated at startup. Neither may be empty or contain the MQTT wildcards `+` / `#`, and `machine_id` may not contain `/` (a `/` there would shift every topic level and break command routing); `topic_prefix` may, so multi-level prefixes like `site/floor1` work. A rejected value logs an error and **disables MQTT** rather than producing subscriptions that silently never match.

`discovery_prefix` is validated by the same rules, but a bad value only logs an error and **disables Home Assistant discovery** - commands and state publishing keep working, since a discovery-only misconfiguration is no reason to take the whole integration down.

Set `machine_id` explicitly on every cabinet. When it is omitted the launcher logs a warning and derives it from the hostname - which changes if the host is renamed, and degenerates to the literal `unknown` on a host with no hostname, so two such machines would publish and take commands on the *same* topics.

> **Security:** without `tls`, credentials and all traffic travel in cleartext - enable TLS or stay on a trusted network. `allow_system_actions` is opt-in (default `false`); once enabled, anyone who can publish to the broker can shut down or reboot the machine. See [SECURITY.md](../SECURITY.md) and the [security notes](#security-notes) below.

---

## Topics

| Direction | Topic | Retained | Description |
|---|---|---|---|
| Publish | `<prefix>/<machine_id>/availability` | yes | `online` / `offline` (LWT-driven; see below) |
| Publish | `<prefix>/<machine_id>/state` | yes | Full state JSON payload |
| Publish | `<prefix>/<machine_id>/state/<field>` | yes | Individual leaf for each field of the state JSON |
| Publish | `<prefix>/<machine_id>/cmd_result` | no | Per-command acknowledgement (`{"action","ok","message"}`) |
| Subscribe | `<prefix>/<machine_id>/cmd/<name>` | - | Per-command topics (Home Assistant–friendly) |
| Subscribe | `<prefix>/<machine_id>/locked/set` | - | Set lock state (`ON` / `OFF`) for HA `switch` entity |

When `discovery: true`, the launcher additionally publishes Home Assistant MQTT-Discovery configs to `<discovery_prefix>/<component>/sidelauncher_<machine_id>/<object>/config` on connect.

### Inbound messages must not be retained

The launcher **ignores (and logs) any inbound publish that carries the retain flag** on `cmd/…` or `locked/set`. It connects with a clean session, so the broker re-delivers every retained message on those topics after each reconnect - a retained `cmd/shutdown` would power the machine off, let it boot, reconnect, and power off again. Always publish commands with `retain` off (`mosquitto_pub` without `-r`; Home Assistant's `mqtt.publish` service defaults to `retain: false`).

If a retained command is already stuck on the broker, clear it by publishing an empty **retained** payload to that topic:

```bash
mosquitto_pub -h broker -t 'gamestation/cab-01/cmd/shutdown' -r -n
```

---

## Availability (online/offline)

The launcher uses standard MQTT Last Will & Testament (LWT). On connect it publishes `online` to the availability topic; the broker is configured to publish `offline` automatically if our connection drops without a clean disconnect (e.g. crash, kill, power loss). Subscribers should treat any state payload as stale when availability is `offline`.

```
gamestation/cab-01/availability  →  "online"  | "offline"
```

---

## State payload

The launcher publishes its state to the state topic whenever it changes. Messages are published with the configured `mqtt.qos` (default `1`) and the **retained** flag set, so a new subscriber immediately receives the current state. All field names are `snake_case`.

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
  "in_game_idle_prompt_active": false,
  "browser": null
}
```

| Field | Type | Values | Description |
|---|---|---|---|
| `state` | string | see table below | Current launcher status |
| `game` | string \| null | game `id` or `null` | Currently selected or running game |
| `last_input` | string | ISO 8601 UTC | Timestamp of the last controller or keyboard input. Input-driven publishes are throttled to one per ~2 s, so this can lag real input by up to that interval |
| `locked` | boolean | - | Whether user input is locked |
| `only_game` | string \| null | game `id` or `null` | Active single-game restriction |
| `locked_category` | string \| null | category `id` or `null` | When set, the launcher hides the category-cycle controls and only shows games in this category |
| `last_launch` | string \| null | game `id` or `null` | The most recent `launch_game` request received via MQTT. Briefly set during dispatch and cleared right after, so HA's launch-game select widget snaps back to blank - without this the widget stays "stuck" on the last-launched id and re-selecting the same game doesn't trigger a new launch |
| `slideshow` | boolean | - | True while the idle game slideshow is on screen. Implies `state == "idle"` |
| `in_game_idle_prompt_active` | boolean | - | True while the in-game "Still there?" auto-close prompt is shown over a paused running game. Implies `state == "overlay"` and that the launcher window has been raised back to the foreground |
| `browser` | string \| null | - | URL of the web page shown full screen over the launcher (`cmd/open_url`); `null` when none is |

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

Send the payload directly to a dedicated per-command topic:

| Topic | Payload | Description |
|---|---|---|
| `<prefix>/<machine_id>/cmd/lock` | (ignored) | Toggle UI lock. Alias: `lock_toggle` |
| `<prefix>/<machine_id>/locked/set` | `ON` / `OFF` (or `true`/`false`) | Set UI lock to a specific state (HA switch convention) |
| `<prefix>/<machine_id>/cmd/launch_game` | `<game_id>` (plain string) or `{"gameId":"…"}`, optionally `{"gameId":"…","launchOption":2}` or `{"gameId":"…","launchOption":"alcatraz"}` | Launch a game. `launchOption` picks one of the game's launch options, 1-based (matching the package's `launch/<n>.jpg`), or by its `id` in the manifest; omitted → the first option. `0`, non-integers, out-of-range numbers and unknown ids are rejected, and so is a `personal-save` option (it needs a player signed in on the cabinet). Games that aren't in any category can still be launched this way. A web page opened with `open_url` is closed first |
| `<prefix>/<machine_id>/cmd/close_game` | (ignored) | Stop the running game, or call off the one that is being started. Acks `ok=false` / `no game running` when there is none - the launcher state is left untouched in that case |
| `<prefix>/<machine_id>/cmd/only_game` | `<game_id>` or empty / `all` / `reset` / `clear` / `none` | Set or clear the only-game restriction. Sending the same id again toggles off; sending one of the sentinel words clears explicitly. Unknown game ids are rejected with `cmd_result.ok=false` |
| `<prefix>/<machine_id>/cmd/clear_only_game` | (ignored) | Explicit reset - clears the only-game restriction unconditionally. Equivalent to publishing an empty payload to `cmd/only_game`, but easier to wire as an HA `button`. Alias: `reset_only_game` |
| `<prefix>/<machine_id>/cmd/lock_category` | `<category_id>` (the category's `id`, or the slug of its label when no `id` is set) or empty / `all` / `reset` / `clear` / `none` | Lock the launcher to a single category - hides the category-cycle controls and the category tab strip, keeps only games in that category visible. Same toggle-off + sentinel-clear semantics as `only_game`. Unknown category ids are rejected |
| `<prefix>/<machine_id>/cmd/unlock_category` | (ignored) | Explicit reset - clears the locked category. Alias: `clear_locked_category` |
| `<prefix>/<machine_id>/cmd/notify` | `{"message":"…"}`, optionally with `"title"` and `"durationSecs"` (2-60, default 6), or the message as plain text | Show a short notification at the top of the screen, over the launcher or a running game (it never takes focus or pauses the game). Title up to 80 characters, message up to 300. While another notification is on screen it waits until that one was shown for 4 seconds (up to 5 wait). Acks `ok=false` / `notify needs a message` for an empty payload |
| `<prefix>/<machine_id>/cmd/sign_out` | (ignored), or `{"sessionId":"…"}` | Sign the signed-in player out of the cabinet (they see "You were signed out"). With a `sessionId` - what the web platform sends when a player signs out of the station from the website - only that player session is ended ("Signed out from the website"), so a player who signed in meanwhile is left alone. Alias: `player_sign_out`. Acks `ok=true` / `nobody was signed in` when there is nobody, `ok=false` / `player sign-in is off` without `remote.player.enabled`. Starting the slideshow - by `cmd/slideshow` or the idle timer - signs the player out too |
| `<prefix>/<machine_id>/cmd/refresh_player` | (ignored), or `{"sessionId":"…"}` | Reload the signed-in player's favourites, saves and play stats from the web platform now instead of within a minute. The platform sends it when a player changes their favourites on the website; with a `sessionId`, only if that player session is still the active one. Acks `ok=true` / `nobody to refresh` when it isn't or nobody is signed in, `ok=false` / `player sign-in is off` without `remote.player.enabled` |
| `<prefix>/<machine_id>/cmd/easter_egg` | (ignored) | Ask the frontend to open the easter-egg overlay. For the web platform this doesn't count as the signed-in player finding it. The frontend may ignore it (see [Fire-and-forget commands](#fire-and-forget-commands)) |
| `<prefix>/<machine_id>/cmd/slideshow` | (ignored) | Start the idle slideshow now. Alias: `start_slideshow`. Closes whatever is open over the carousel, a sign-in included. Ignored while a game is launching/running, while locked, while `only_game` is set, with no games configured, or while the slideshow is already active |
| `<prefix>/<machine_id>/cmd/sync` | (ignored) | Run a [remote management](configuration.md#remote) sync now (download the platform's current deployment and apply it - right away, or once the game being played ends). Acks `ok=true` / `sync requested` once queued - the sync itself runs in the background, its result goes to the web platform. Acks `ok=false` / `remote disabled` when `remote.enabled` is false |
| `<prefix>/<machine_id>/cmd/upload_logs` | (ignored) | Send the launcher's log files (every one `logging.retentionDays` still keeps, the current one included) to the [remote management](configuration.md#remote) web platform, where admins read them. Acks `ok=true` / `sending N log file(s)` once the upload has started - it runs in the background, and files the platform already has aren't sent again. Acks `ok=false` / `remote disabled` when `remote.enabled` is false, `already sending the logs` while an upload is under way |
| `<prefix>/<machine_id>/cmd/check_updates` | (ignored) | Look for updates of the operating system now (see [system-updates.md](system-updates.md)). Acks `ok=true` / `checking for updates`; `ok=false` when the distribution isn't supported |
| `<prefix>/<machine_id>/cmd/system_update` | (ignored) | Download the operating system's pending updates and restart the machine to install them, once no game is being played (gated by `allow_system_actions`). Works in every `systemUpdates.mode`. Acks `ok=true` once the download is queued or when an update is already under way; `ok=false` when the distribution isn't supported or `scripts/system-updates.sh` isn't set up on the machine |
| `<prefix>/<machine_id>/cmd/check_launcher_update` | (ignored) | Look for a new version of the launcher now, on the channel of [`updater`](configuration.md#auto-updates), whatever `updater.enabled` says. Acks `ok=true` / `checking for a launcher update`; `ok=false` while a check or an installation is under way. The result goes into the status report of a remotely managed station and into the log |
| `<prefix>/<machine_id>/cmd/launcher_update` | (ignored) | Download and install the newest version of the launcher. Nothing restarts: the new version runs after `cmd/restart` or the next start. Acks `ok=true` / `installing the launcher update`; `ok=false` while a game is running, while another one is under way, or when one is already installed and waits for the restart |
| `<prefix>/<machine_id>/cmd/open_url` | `<url>` (plain string) or `{"url":"…"}` | Show a web page full screen over the launcher, in Firefox's kiosk mode (a profile of its own under the app data directory; `firefox` must be on `$PATH`). Only `http` / `https` URLs. The launcher is locked while the page is up (`locked` turns `ON`, and back `OFF` when the page closes, unless it was locked before or a command locked it meanwhile) so controllers can't drive the carousel behind it, and the page is kept in the foreground. A new URL replaces the page. Refused while a game is running or being started |
| `<prefix>/<machine_id>/cmd/close_url` | (ignored) | Close the page opened with `open_url` and bring the launcher back. Acks `ok=true` / `no page was open` when there is none |
| `<prefix>/<machine_id>/cmd/quit` | (ignored) | Close the launcher and leave the desktop, for maintenance on the machine (gated by `allow_system_actions`). A running game and an open page are closed first. Nothing restarts the launcher afterwards - it comes back at the next login or reboot, or when somebody starts it - and it can't be reached over MQTT meanwhile |
| `<prefix>/<machine_id>/cmd/restart` | (ignored) | Restart the launcher process (gated by `allow_system_actions`). A running game and an open page are closed first; the restart waits until the game's saves are collected and its session is recorded, for 10 seconds at most, and no other game starts meanwhile |
| `<prefix>/<machine_id>/cmd/reboot` | (ignored) | Reboot the machine (gated by `allow_system_actions`). Closes a running game and an open page first, like `restart` |
| `<prefix>/<machine_id>/cmd/shutdown` | (ignored) | Power off the machine (gated by `allow_system_actions`). Closes a running game and an open page first, like `restart` |

Per-command topics map cleanly to Home Assistant `button` / `switch` / `select` entities - each entity's `command_topic` is a single fixed topic with a fixed (or templatable) payload.

### Command results

Every command produces a non-retained acknowledgement on `<prefix>/<machine_id>/cmd_result`:

```json
{ "action": "launch_game", "ok": true,  "message": "launching celeste" }
{ "action": "launch_game", "ok": false, "message": "unknown gameId 'foo'" }
{ "action": "launch_game", "ok": false, "message": "'celeste' has 1 launch option(s)" }
{ "action": "shutdown",    "ok": false, "message": "blocked: allow_system_actions=false" }
{ "action": "sync",        "ok": false, "message": "remote disabled" }
```

Use this to surface errors in your dashboard or to gate downstream automations on a successful action.

A command whose payload is a JSON object with a `"requestId"` gets it echoed in its result (`{ "action": "restart", "ok": true, "message": "…", "requestId": "…" }`), so a sender can match the acknowledgement to the exact command it sent. The management platform always sends one; plain payloads ack without it.

`action` always echoes the verb the launcher received, including aliases - a command sent to `cmd/lock_toggle` acks with `"action": "lock_toggle"`, one sent to `cmd/lock` acks with `"action": "lock"`. Match on the verb your automation publishes.

#### Fire-and-forget commands

`easter_egg` and `slideshow` / `start_slideshow` ack `ok=true` as soon as the event is handed to the frontend. **That is all `ok=true` means for these two: "event dispatched", not "action performed."** The frontend applies its own gating and may silently drop the event - the slideshow, for instance, refuses to start while a game is launching or running, while the UI is locked, while `only_game` is set, with no games configured, or when it is already on screen. The easter egg is ignored while a game is launching or running and while the UI is locked. There is no negative ack for those cases.

To confirm a slideshow actually started, watch the state instead of the ack: `state/slideshow` flips to `ON` (or `slideshow` becomes `true` in the state JSON). The easter-egg overlay is not reflected in the state payload at all, so it cannot be confirmed over MQTT.

#### Idempotency and QoS-1 redelivery

At QoS 1 the broker may deliver the same command **more than once** (that is what "at least once" means; a re-publish after a lost PUBACK is normal). Commands that toggle are therefore not safe to retry:

| Not idempotent | Idempotent alternative |
|---|---|
| `cmd/lock` / `cmd/lock_toggle` | `locked/set` with `ON` / `OFF`, or `cmd/lock_set` with `{"locked": true}` |
| `cmd/only_game` with the id that is already set (toggles it off) | `cmd/only_game` with a *different* id to set, `cmd/clear_only_game` to clear |
| `cmd/lock_category` with the id that is already set (toggles it off) | `cmd/lock_category` with a *different* id to set, `cmd/unlock_category` to clear |

A duplicate delivery of a toggle verb lands the launcher in the opposite state from the one the automation intended. Prefer the set/clear forms in automations and reserve the toggle forms for a human pressing a button. Using `qos: 0` avoids redelivery but drops commands instead, which is rarely the better trade.

---

## Home Assistant integration

### Option 1 - auto-discovery (set `discovery: true`)

When `discovery: true`, the launcher publishes a set of MQTT-Discovery configs on connect. Home Assistant auto-creates a single device named `SideLauncher (<machine_id>)` containing:

- **Sensor** `Launcher state` - the `state` field, with the full JSON exposed as attributes
- **Sensor** `Current game`, `Only-game restriction`, `Last input` (timestamp device class)
- **Binary sensor** `Slideshow active`, `In-game idle prompt`
- **Switch** `Lock UI` (uses the `locked/set` topic)
- **Buttons** `Close game`, `Easter egg`, `Start slideshow`, `Reset only-game (show all)`, `Unlock category`, plus `Restart launcher` / `Reboot system` / `Shutdown system` (only if `allow_system_actions: true`) and `Sync now` (only if [`remote.enabled: true`](configuration.md#remote))
- **Select** `Launch game` - pick any configured game ID and HA sends it on the launch command topic; the widget snaps back to the empty option as soon as the launcher dispatches the launch
- **Select** `Only-game` - same, plus an empty option to clear the restriction
- **Select** `Locked category` - pick a configured category to lock the launcher to it, or the empty option to unlock

All entities advertise the `availability` topic, so HA shows them as Unavailable while the launcher is offline.

Entities that do not currently apply are **withdrawn** on connect: the launcher publishes an empty retained payload to their config topic, which tells Home Assistant to delete the entity. That covers the system buttons when `allow_system_actions` is `false`, the `Sync now` button when remote management is off, the `Launch game` / `Only-game` / `Reset only-game` entities when no games are configured, and the `Locked category` / `Unlock category` entities when no categories are. Without this, a config retained by an earlier run keeps a dead button in HA forever - most visibly a Shutdown button that stays clickable (and always acks `blocked: allow_system_actions=false`) after the flag has been turned back off.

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
- MQTT commands continue to work (the backend is not locked, only the frontend UI): a game started with `cmd/launch_game` on a locked station can be played, but not left with the Guide button.
- A launch that is still counting down is called off.
- A running game is frozen (SIGSTOP) and the launcher is raised over it, a game that is still being started as soon as it is up. Unlocking resumes the game, unless it was already paused by the in-game menu or the idle prompt when the lock fired - in that case it stays paused and the user lands back on that menu.
- Toggle off with `cmd/lock`, or set explicitly via `locked/set` (`ON`/`OFF`). Automations should use `locked/set`: the toggle verbs flip state on every delivery, so a QoS-1 redelivery leaves the lock in the wrong position (see [Idempotency and QoS-1 redelivery](#idempotency-and-qos-1-redelivery)).

The `locked` state is reflected in the published state payload so other subscribers can see it.

The lock, `only_game` and `locked_category` are not saved: a launcher that restarts comes back without them. An automation that wants them to hold sets them again when the availability topic turns `online`; a command that arrives while the launcher is still loading its artwork takes effect as soon as the carousel appears.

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
- Unknown game ids are rejected with `cmd_result.ok=false`; the launcher will not silently lock onto a non-existent id. When the game is removed later, the other games are shown until it is back or the restriction is cleared.
- The restriction is reflected in the `only_game` field of the state payload.

This is useful for managed environments where you want to restrict access to a single title at a given time without changing the config file.

---

## `locked_category` mode

When `locked_category` is set to a category ID:

- The category-cycle controls (LB / RB hint, the category tab strip) are hidden.
- The carousel shows only the games listed in the locked category (`categories[].games` in config.yaml).
- LB / RB / category-cycle inputs become no-ops.
- Same payload semantics as `only_game`: send the same id to toggle off, send an empty payload or any of the clear sentinels (`all` / `reset` / `clear` / …) to release. `cmd/unlock_category` is the explicit-reset variant.
- Unknown category ids are rejected.
- The restriction is reflected in the `locked_category` field of the state payload.

While either is set, the settings menu offers no *Restart* and no *Restart launcher*: the launcher would come back without the restriction (see [Lock mode](#lock-mode)). Whoever cuts the power gets the same, so an automation that needs it to hold sets it again when the launcher comes `online`.

`only_game` and `locked_category` compose. If both are set, `only_game` wins for the visible games (it pins the carousel to one entry); `locked_category` still hides the category-cycle controls.

---

## Connection, reconnect and backoff

The MQTT client connects at startup if configured. On the underlying connection's first reconnect attempts, the launcher logs the error and sleeps with exponential backoff (2, 4, 8, 16, 32, then capped at 60s). Subsequent identical errors are not logged on every iteration to avoid log spam.

On every successful connection (CONNACK):

1. Subscribe to the command-wildcard and `locked/set` topics.
2. If `discovery: true`, publish all Home Assistant discovery configs (retained), including empty payloads that withdraw entities which no longer apply.
3. Publish `online` to the availability topic (retained).
4. Publish the current state snapshot. Nothing is queued while the broker is away, this snapshot covers what changed meanwhile.

Subscriptions are re-established on every reconnect (the client uses MQTT's default `clean_session: true`). Because of that, the broker replays every retained message on the subscribed command topics after each CONNACK - which is exactly why [retained inbound commands are ignored](#inbound-messages-must-not-be-retained).

---

## Security notes

- `allow_system_actions` defaults to `false`, which blocks `restart`, `reboot`, and `shutdown` regardless of how they are received (per-command topic or HA button). Only enable it if every account on the broker is trusted with power control of the machine.
- Username/password travel in plaintext unless TLS is enabled. Set `mqtt.tls.enabled: true` to encrypt the connection, with the broker's CA as a `ca_cert` PEM bundle if it isn't one the system trusts (e.g. your local Mosquitto CA); the launcher refuses to start an unverifiable TLS session rather than silently fall back to plain TCP.
- Setting only `username` without `password` (or vice versa) is silently ignored; the launcher logs a warning at startup so you can spot the misconfiguration.
- Retained inbound commands are ignored. A single retained `cmd/shutdown` left on the broker would otherwise be replayed on every reconnect and put the machine into a power-off / boot / power-off loop that cannot be escaped from the cabinet.
