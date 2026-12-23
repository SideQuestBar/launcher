# Releasing SideLauncher

This document is the source of truth for how SideLauncher releases work - the
three release "tracks", how versions are bumped, how the changelog gets
written, and what to do when things go wrong.

The release pipeline is automated: you ask for a release PR and merge it. You
should almost never need to bump a version number, edit `CHANGELOG.md`, or push a git tag by hand;
those steps are handled by [release-please](https://github.com/googleapis/release-please)
and the workflows under [`.github/workflows/`](../.github/workflows/).

---

## Release tracks at a glance

SideLauncher publishes three kinds of artefacts. Each one comes from its own
workflow and serves a different audience.

| Track | Trigger | GitHub release tag | Audience | Workflow |
|---|---|---|---|---|
| **Per-commit pre-release** | Every push to `master` | `prerelease-<short-sha>` (last 10 kept) | Anyone bisecting or testing a specific commit | [`release-prerelease.yml`](../.github/workflows/release-prerelease.yml) |
| **Rolling pre-release** | Every push to `master` (replaces the previous rolling build) | `rolling-prerelease` | Cabinets on the `prerelease` update channel | [`release-prerelease.yml`](../.github/workflows/release-prerelease.yml) |
| **Stable release** | The release PR is merged, or a `vX.Y.Z` git tag is pushed by hand | `vX.Y.Z` | Cabinets on the `stable` update channel | [`release.yml`](../.github/workflows/release.yml) |

The auto-updater inside the launcher reads `latest.json` from one of two URLs
depending on the configured channel:

- `stable` → `https://github.com/<owner>/<repo>/releases/latest/download/latest.json`
- `prerelease` → `https://github.com/<owner>/<repo>/releases/download/rolling-prerelease/latest.json`

Both endpoints are populated automatically by the workflows above. See
[docs/configuration.md](configuration.md#auto-updates) for the client-side
side.

---

## The happy path: shipping a release

1. **Land your work on `master`** using Conventional Commits. Every commit
   on master that touches a user-visible surface should be prefixed with
   `feat:`, `fix:`, `perf:`, `refactor:`, or `docs:`. Internal-only changes
   (`chore:`, `ci:`, `build:`, `test:`, `style:`) won't show up in the
   changelog.

   ```text
   feat(slideshow): add per-game logo fallback
   fix(mqtt): reconnect after broker restart
   perf(controller): debounce repeated D-pad events
   ```

   Breaking changes use `!` after the type or a `BREAKING CHANGE:` footer
   - these bump the major version. Anything starting with `feat` bumps the
   minor; anything else (within `fix`/`perf`/`refactor`) bumps the patch.

2. **Pre-releases publish automatically.** Every push to `master` triggers
   [`release-prerelease.yml`](../.github/workflows/release-prerelease.yml),
   which builds the AppImage, signs it with the updater key, and publishes
   *two* GitHub releases:

   - `prerelease-<short-sha>` - a permanent record of that specific commit.
     The 11th oldest one is auto-pruned to keep the release list tidy.
   - `rolling-prerelease` - the moving "latest pre-release" pointer. Its tag
     and release are deleted and recreated on every push so the URL stays
     stable while the underlying SHA rotates.

   The build is versioned `X.Y.Z-prerelease.<run number>`, with `X.Y.Z` the
   patch after the version in `package.json`: after release 1.1.4 that is
   `1.1.5-prerelease.213`, which the updater ranks above 1.1.4 and every
   pre-release before it, and below 1.1.5.

   Anyone on the `prerelease` update channel picks the new build up at the
   next launcher boot.

3. **Ask for a release PR.** Run
   [`release-please.yml`](../.github/workflows/release-please.yml) (Actions →
   Release Please → Run workflow). If one or more non-`chore`/`ci`/`test`
   conventional commits landed on master since the last release, it opens a PR
   titled `chore(master): release X.Y.Z`. The PR contains:

   - A bumped version number in `package.json`, `src-tauri/Cargo.toml`,
     `src-tauri/tauri.conf.json` and `cli/package.json` (all four
     in lockstep - the release workflow refuses to build if they don't
     match).
   - A new section at the top of `CHANGELOG.md` with the accumulated
     commits grouped under "Features", "Bug Fixes", etc.
   - An update to `.release-please-manifest.json` recording the new version.

   Run the workflow again after further commits: it rewrites the open PR with
   the next version + the updated changelog.

4. **Merge the release PR when you're ready to ship.** That runs
   `release-please.yml` once more, which:

   - pushes a `vX.Y.Z` git tag at the merge commit,
   - creates a GitHub Release for the tag, marked as a pre-release as long as
     it has no artefacts: the previous one stays the latest, where stations
     look for updates,
   - starts the next step (GitHub would not do that by itself for a tag made by
     a workflow).

5. **Stable artefacts publish automatically.**
   [`release.yml`](../.github/workflows/release.yml), started like this or by a
   tag pushed by hand:

   - Verifies `package.json` / `Cargo.toml` / `tauri.conf.json` all match
     the tag's `X.Y.Z`.
   - Builds the AppImage in an Arch Linux container and signs it with
     `TAURI_SIGNING_PRIVATE_KEY`. It carries that day's WebKitGTK of Arch, and
     needs a glibc about as new on the cabinet: **update the cabinets'
     system before they take a release** - one that is too old downloads the
     launcher but can't start it (`GLIBC_2.xx not found`).
   - Generates a `latest.json` updater manifest.
   - Builds the `side-launcher-cli` binaries (`bun run cli:build`).
   - Attaches the AppImage, the `.sig`, `latest.json` and the `side-launcher-cli`
     binaries to the release that release-please created (or to a new one), and
     marks it as the latest release.

   Cabinets on the `stable` update channel pick the new build up at the
   next launcher boot.

That's it. From your perspective, shipping is "merge a PR".

---

## Releasing a specific older commit

The default release-please flow always tags the head of `master`. If you've
already merged work that you don't want in this release but want to ship an
earlier SHA, you have two options.

### Option A - Tag manually from the local clone

Pick the SHA you want to release (probably one of the `prerelease-<short-sha>`
tags), bump the version files to match, regenerate the changelog, then push
a tag:

```bash
# Check out the commit you want to release as v1.1.0
git checkout <sha>
git switch -c release/v1.1.0

# Bump versions everywhere release-please normally bumps them
sed -i 's/"version": "1.0.0"/"version": "1.1.0"/' package.json
sed -i 's/^version = "1.0.0"$/version = "1.1.0"/' src-tauri/Cargo.toml
sed -i 's/"version": "1.0.0"/"version": "1.1.0"/' src-tauri/tauri.conf.json
sed -i 's/"version": "1.0.0"/"version": "1.1.0"/' cli/package.json
sed -i 's/"\.": "1.0.0"/"\.": "1.1.0"/' .release-please-manifest.json

# Edit CHANGELOG.md by hand to add a [1.1.0] section.

git add -A
git commit -m "chore(release): 1.1.0"
git tag -a v1.1.0 -m "Release v1.1.0"
git push origin release/v1.1.0
git push origin v1.1.0
```

Pushing the `v1.1.0` tag fires `release.yml` exactly the same way as it
would have for a release-please-managed release.

This is the right escape hatch for hotfixes - branch off the previous tag,
cherry-pick the fix, run the script above with the next patch version.

### Option B - Reset the release-please PR

If you want to ship an older SHA *and* keep release-please managing future
versions: revert the unwanted commits on `master`, run `release-please.yml` to
update its PR with the now-clean changelog, then merge. Heavier but keeps the
automation honest.

---

## What gets tagged in CHANGELOG.md

Conventional-commit types and how they appear in the changelog:

| Type | Bumps | Changelog section |
|---|---|---|
| `feat:` | minor | Features |
| `fix:` | patch | Bug Fixes |
| `perf:` | patch | Performance Improvements |
| `refactor:` | patch | Code Refactoring |
| `docs:` | patch | Documentation |
| `revert:` | patch | Reverts |
| `feat!:` or `BREAKING CHANGE:` footer | major | called out under any section |
| `chore:`, `ci:`, `build:`, `test:`, `style:` | none | hidden |

The mapping is configured in [`release-please-config.json`](../release-please-config.json).
Tweak the `changelog-sections` array there if you want to surface, hide, or
re-group anything.

---

## Required GitHub secrets

The release workflows assume the following repository secrets exist. Without
them, signed updater builds fail loudly.

| Secret | Purpose | How to generate |
|---|---|---|
| `TAURI_SIGNING_PRIVATE_KEY` | Base64-encoded Ed25519 private key. Tauri uses it to sign the AppImage so the auto-updater can verify it. | `bun tauri signer generate -w ~/.tauri/sidequest.key` (or `cargo tauri signer generate …`). The command prints both keys; the **private** half goes into this secret. |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | The passphrase you typed when generating the keypair. | Whatever you typed. Pick something memorable but non-trivial. |

The matching public key lives in
[`src-tauri/tauri.conf.json`](../src-tauri/tauri.conf.json) under
`plugins.updater.pubkey`. If you rotate the private key you **must** roll the
public key in the same release - otherwise every existing cabinet will reject
the next update.

`GITHUB_TOKEN` is provided automatically by Actions. For release-please to open
its PR with it, *Allow GitHub Actions to create and approve pull requests* has to
be on (Settings → Actions → General).

---

## Smoke test before merging the release PR

CI doesn't run on the release PR by itself, since a workflow opened it (close and
reopen it to start the checks). It only changes versions and the changelog, so
check that CI is green on the `master` commit it is based on. Before merging, do
at least:

1. **Pull the latest rolling pre-release** and run it on a real cabinet for
   a few minutes. Carousel scroll, launch a game, exit, look at the in-game
   menu. The rolling pre-release was built from the same commit you're
   about to tag.

   > If you don't have the signing secrets locally and just want to smoke-test
   > a release-flavoured build of your current working tree, use
   > `bun run tauri:build:unsigned`. It produces a plain AppImage without the
   > `.tar.gz` / `.sig` updater artifacts (so no `TAURI_SIGNING_PRIVATE_KEY`
   > needed). Don't ship the output - the auto-updater can't verify it.
2. **Read the release PR's auto-generated changelog**. Anything missing or
   miscategorised is a sign of a commit that didn't follow Conventional
   Commits - fix on master and run `release-please.yml` again.
3. **Check the version triple is consistent** in the PR diff
   (`package.json`, `Cargo.toml`, `tauri.conf.json`). The release workflow
   asserts this too, but catching it pre-merge avoids a failed release run.

Beyond CI, the release gate includes manual checks (full-session smoke,
perf, soak, compositor matrix); the manual smoke checklist in
[docs/testing.md](testing.md) covers the core flow.

---

## When something goes wrong

**No release PR appeared.** It only does after you run the `Release Please`
workflow (Actions tab), and only if there are user-visible commits since the last
release. If the run failed, its log says why: usually the setting under
[Required GitHub secrets](#required-github-secrets) or
`release-please-config.json`.

**The release PR was merged, but the release has no files** (and is still marked
as a pre-release). The build failed or was never started. Run
[`release.yml`](../.github/workflows/release.yml) on the tag: Actions → Release →
Run workflow, with the `vX.Y.Z` tag under "Use workflow from".

**The release PR has the wrong next version.** release-please derives the
bump from commit types since the last release tag. If the manifest is out
of sync (e.g. you tagged manually without updating it), edit
`.release-please-manifest.json` on master to match the latest real tag, then
run `release-please.yml` again.

**The release built but `release.yml` failed on the version check.** One of
`package.json` / `Cargo.toml` / `tauri.conf.json` didn't get bumped. Push a
follow-up `chore(release): align version files` commit fixing the file that
drifted, then re-tag (`git tag -d vX.Y.Z && git push :refs/tags/vX.Y.Z` then
re-tag from the new commit).

**The auto-updater stopped seeing new builds.** Check that `latest.json` is
attached to the latest release (stable) or to the `rolling-prerelease`
release (prerelease). If it's missing, the build step didn't have access to
the signing key - confirm the two `TAURI_SIGNING_*` secrets are set and
re-run the failing workflow.

**You need to yank a release.** Delete the GitHub release and its tag, then
either roll forward with a fix or, for a serious issue, push a new release
that supersedes it. Auto-updaters always compare against the published
`latest.json`, so as long as that points at a known-good version, in-the-field
cabinets recover on their next update check.
