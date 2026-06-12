#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Build the test image and run the test suite inside a container. Prefers
# rootless podman, falls back to docker; override with CONTAINER_ENGINE.
# This is the supported way to run the E2E suite on distros that don't
# package WebKitWebDriver (Arch, Fedora, …) - see docs/testing-setup.md §1.6.
#
#   ./scripts/test-in-container.sh             # bun run test:all
#   ./scripts/test-in-container.sh test:e2e    # a single package.json script
#   CONTAINER_ENGINE=docker ./scripts/test-in-container.sh
#
# Linux hosts only: the E2E virtual gamepad is created through the HOST
# kernel's /dev/uinput and enumerated through the host's udev database, so
# this cannot work under Docker Desktop / podman machine on macOS/Windows.
set -euo pipefail
cd "$(dirname "$0")/.."

ENGINE="${CONTAINER_ENGINE:-}"
if [ -z "$ENGINE" ]; then
    if command -v podman >/dev/null 2>&1; then
        ENGINE=podman
    elif command -v docker >/dev/null 2>&1; then
        ENGINE=docker
    else
        echo "neither podman nor docker found - install one (sudo pacman -S podman)" >&2
        exit 1
    fi
fi

IMAGE=sidequest-launcher-tests

if [ ! -e /dev/uinput ]; then
    echo "/dev/uinput is missing - load the module first:  sudo modprobe uinput" >&2
    echo "(Make it permanent with:  echo uinput | sudo tee /etc/modules-load.d/uinput.conf)" >&2
    exit 1
fi

"$ENGINE" build -t "$IMAGE" -f docker/tests.Dockerfile docker

# Input-device plumbing for the virtual gamepad:
#   --device /dev/uinput   the pad daemon creates the virtual pad here
#   /dev/input             the event node the host kernel creates for it
#   /run/udev (ro)         gilrs enumerates gamepads via libudev's db
RUN_ARGS=(
    --rm -it
    --device /dev/uinput
    -v /dev/input:/dev/input
    -v /run/udev:/run/udev:ro
    -v "$PWD:/work"
)

if [ "$ENGINE" = podman ] && [ "$(id -u)" -ne 0 ]; then
    # Rootless podman: keep-id maps our uid/gid 1:1 into the container (so
    # bind-mounted files keep their ownership) and keep-groups carries our
    # supplementary groups (input, uinput) across, so the host's
    # device-node permissions from §1.3 keep applying. Device cgroups
    # don't exist rootless - access is governed by plain file permissions.
    RUN_ARGS+=(--userns=keep-id --user "$(id -u):$(id -g)" --group-add keep-groups)
else
    # Docker / rootful podman: explicit uid, the host's input/uinput gids,
    # and a device-cgroup rule for the dynamically created
    # /dev/input/event* nodes (char devices, major 13).
    RUN_ARGS+=(--user "$(id -u):$(id -g)" --device-cgroup-rule='c 13:* rmw')
    for grp in input uinput; do
        gid="$(getent group "$grp" | cut -d: -f3 || true)"
        [ -n "$gid" ] && RUN_ARGS+=(--group-add "$gid")
    done
fi

exec "$ENGINE" run "${RUN_ARGS[@]}" "$IMAGE" "${1:-test:all}"
