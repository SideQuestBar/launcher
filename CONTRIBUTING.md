# Contributing to SideQuest Launcher

Thanks for your interest in contributing! This document covers the practical
basics; the full developer documentation lives in [docs/](docs/) and the
project conventions in [CLAUDE.md](CLAUDE.md).

## Getting set up

Prerequisites: Linux, [Bun](https://bun.sh), the Rust toolchain, and the
Tauri 2 system dependencies (see [docs/development.md](docs/development.md)).

```bash
bun install          # frontend deps (also runs codegen + licenses)
bun run tauri dev    # windowed dev build with hot reload
```

## Before opening a pull request

Run the same checks CI runs:

```bash
bun run lint                                   # Biome
bunx tsc --noEmit                              # TypeScript
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
bun run test:unit                              # Vitest
bun run test:rust                              # cargo test
bun run i18n:check                             # locale key + placeholder parity
```

Optionally enable the pre-commit hook that runs the lint/format gate
automatically: `git config core.hooksPath .githooks`.

## Conventions in brief

- **SolidJS, not React** — `createSignal` / `createMemo` / `Show` / `For`; no
  hooks-style `useState`/`useEffect`.
- **Comments explain *why*, not *what*.** Don't annotate self-explanatory code.
- **Every user-facing string is translated** — add keys to `src/i18n/en.ts`,
  `de.ts`, and `fr.ts` together.
- **Every behaviour change lands with a test** in the layer that exercises it;
  bug fixes add the regression test first. See the testing matrix in
  [CLAUDE.md](CLAUDE.md) and the canonical case list in
  [docs/TEST_PLAN.md](docs/TEST_PLAN.md).
- **Config changes** must update `config.yaml.example` and
  [docs/configuration.md](docs/configuration.md) in the same PR.
- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org)
  (releases are cut by release-please from commit history).

## Reporting bugs and proposing features

Open a GitHub issue with reproduction steps (launcher logs help — see
`logging` in [docs/configuration.md](docs/configuration.md)). For larger
features, please open an issue to discuss the design before investing time in
an implementation.

## License

By contributing, you agree that your contributions will be licensed under the
GPL-3.0-or-later, the same license as the project ([LICENSE](LICENSE)).
