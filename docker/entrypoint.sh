#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Container entrypoint: point every cache at the bind-mounted /work/.docker
# (persists across runs, stays owned by the host user), then run the
# requested package.json script under a session dbus and Xvfb.
set -euo pipefail

if [ ! -f /work/package.json ]; then
    echo "entrypoint: /work is not the repo root - run via scripts/test-in-container.sh" >&2
    exit 1
fi

# The container user is the host uid and has no real home; everything the
# toolchain wants to write goes into the repo-local cache dir.
export HOME=/work/.docker/home
export CARGO_HOME=/work/.docker/cargo
export CARGO_TARGET_DIR=/work/.docker/target
export XDG_CACHE_HOME=/work/.docker/cache
mkdir -p "$HOME" "$CARGO_HOME" "$CARGO_TARGET_DIR" "$XDG_CACHE_HOME"

# No GPU in the container - software-render WebKit and GL.
export WEBKIT_DISABLE_DMABUF_RENDERER=1
export WEBKIT_DISABLE_COMPOSITING_MODE=1
export LIBGL_ALWAYS_SOFTWARE=1

cd /work
bun install --frozen-lockfile

exec dbus-run-session -- xvfb-run -a -s '-screen 0 1920x1080x24' bun run "${1:-test:all}"
