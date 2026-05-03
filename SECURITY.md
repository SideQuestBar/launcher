# Security Policy

## Supported versions

Only the latest release receives security fixes.

## Reporting a vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.
Instead, email **raf@side-quest.bar** with a description of the issue, steps
to reproduce, and the affected version. You should receive a response within
a few days.

## Scope notes

- The launcher is designed for trusted, single-user cabinet/kiosk setups. The
  `config.yaml` is trusted input: anyone who can edit it can already execute
  arbitrary programs by design (it configures which binaries to launch).
- MQTT remote actions that control machine power (shutdown/reboot) are
  opt-in via the `mqtt.allow_system_actions` config flag (default off). The
  broker connection supports TLS via `mqtt.tls` (CA-verified); without it,
  credentials and traffic travel in cleartext — only use plain MQTT on a
  trusted network.
- Markdown rendered in-app (help pages, game descriptions) is sanitized
  (scripts, event handlers, and unsafe URL schemes are stripped); see
  `src/lib/markdown.ts` for the threat model.
