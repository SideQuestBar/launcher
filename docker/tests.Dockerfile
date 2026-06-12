# Full test-suite image: Rust unit + integration tests, Vitest, and the
# WebdriverIO E2E suite under Xvfb. Built and run via
# scripts/test-in-container.sh (rootless podman or docker) - see
# docs/testing-setup.md §1.6.
#
# Ubuntu base because Debian-family distros are the only ones that package
# WebKitWebDriver (webkit2gtk-driver), which tauri-driver requires.
# Fully-qualified image name so podman's short-name resolution never asks.
FROM docker.io/library/ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive \
    LANG=C.UTF-8

RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential curl ca-certificates file pkg-config git unzip \
    libwebkit2gtk-4.1-dev webkit2gtk-driver \
    libgtk-3-dev librsvg2-dev libssl-dev \
    python3 python3-evdev \
    xvfb dbus dbus-x11 \
    xdotool wmctrl \
    && rm -rf /var/lib/apt/lists/*

# Rust toolchain + tauri-driver, system-wide and world-readable so the
# container can run as the host user's uid (keeps bind-mounted files from
# becoming root-owned). At runtime CARGO_HOME is redirected into the
# bind-mounted repo cache; only the toolchain itself lives here.
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --no-modify-path --profile minimal \
    && cargo install tauri-driver --locked \
    && chmod -R a+rX "$RUSTUP_HOME" "$CARGO_HOME"

# Bun, system-wide (/usr/local/bin/bun).
RUN curl -fsSL https://bun.sh/install | BUN_INSTALL=/usr/local bash

COPY entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod +x /usr/local/bin/entrypoint.sh

WORKDIR /work
ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
CMD ["test:all"]
