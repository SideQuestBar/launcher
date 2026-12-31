#!/usr/bin/env bash
# SideLauncher machine setup.
#
# Turns a Linux install into a SideLauncher cabinet: checks the hardware and
# distro, installs the launcher and its dependencies, offers Steam, PCSX2 and
# DuckStation, locks KDE Plasma 6 down for kiosk use, enables autologin and
# writes config.yaml. Every step is explained and asked for before it runs,
# and the script is safe to re-run. See docs/machine-setup.md.
#
#   sudo ./setup-machine.sh [options] [<user>]
#
#   <user>             account that logs in automatically and runs the
#                      launcher (default: the user who invoked sudo)
#   --yes              take the default answer to every question (unattended)
#   --dry-run          print the commands instead of running them
#   --keep-shell       keep the Plasma panel, desktop and notifications
#   --appimage <file>  install this SideLauncher AppImage instead of
#                      downloading the latest release
#   -h, --help         show this help

set -Eeuo pipefail

LAUNCHER_REPO=SideQuestBar/launcher
APP_ID=bar.side-quest.launcher

ASSUME_YES=0
DRY_RUN=0
KEEP_SHELL=0
APPIMAGE_SRC=""
# What the AppImage, built on Arch, needs of the system it runs on.
MIN_GLIBC=2.44
KIOSK_USER=""

usage() {
  sed -n '2,/^$/p' "$0" | sed 's/^# \{0,1\}//'
  exit "${1:-0}"
}

while (( $# )); do
  case "$1" in
    --yes|-y) ASSUME_YES=1 ;;
    --dry-run) DRY_RUN=1 ;;
    --keep-shell) KEEP_SHELL=1 ;;
    --appimage) shift; [[ $# -gt 0 ]] || usage 1; APPIMAGE_SRC=$(realpath -- "$1") ;;
    -h|--help) usage 0 ;;
    -*) echo "unknown option: $1" >&2; usage 1 ;;
    *) [[ -z "$KIOSK_USER" ]] || usage 1; KIOSK_USER=$1 ;;
  esac
  shift
done

# ── output ──────────────────────────────────────────────────────────────────

if [[ -t 1 ]]; then
  BOLD=$'\e[1m' DIM=$'\e[2m' RED=$'\e[31m' GREEN=$'\e[32m' YELLOW=$'\e[33m' BLUE=$'\e[34m' RESET=$'\e[0m'
else
  BOLD="" DIM="" RED="" GREEN="" YELLOW="" BLUE="" RESET=""
fi

info() { printf '    %s→%s %s\n' "$BLUE" "$RESET" "$*"; }
warn() { printf '    %s!%s %s\n' "$YELLOW" "$RESET" "$*"; }
die()  { printf '%serror:%s %s\n' "$RED" "$RESET" "$*" >&2; exit 1; }

trap 'printf "%serror:%s \"%s\" failed (line %d). Fix the cause and re-run; finished steps are skipped or redone safely.\n" "$RED" "$RESET" "$BASH_COMMAND" "$LINENO" >&2' ERR

PROBLEMS=0
WARNINGS=0
check_ok()   { printf '  %s✓%s %-16s %s\n' "$GREEN" "$RESET" "$1" "${2:-}"; }
check_warn() { printf '  %s!%s %-16s %s\n' "$YELLOW" "$RESET" "$1" "${2:-}"; WARNINGS=$((WARNINGS + 1)); }
check_bad()  { printf '  %s✗%s %-16s %s\n' "$RED" "$RESET" "$1" "${2:-}"; PROBLEMS=$((PROBLEMS + 1)); }

# ask <question> [Y|N]: the default answer is taken on Enter and under --yes.
ask() {
  local question=$1 default=${2:-Y} hint reply
  [[ $default == Y ]] && hint="[Y/n/q]" || hint="[y/N/q]"
  if (( ASSUME_YES )); then
    printf '%s %s %s(--yes: %s)%s\n' "$question" "$hint" "$DIM" "$default" "$RESET"
    [[ $default == Y ]]
    return
  fi
  while true; do
    read -r -p "$question $hint " reply </dev/tty || die "no terminal to ask on; re-run with --yes"
    case "${reply:-$default}" in
      [Yy]|[Yy][Ee][Ss]) return 0 ;;
      [Nn]|[Nn][Oo]) return 1 ;;
      [Qq]|[Qq][Uu][Ii][Tt]) echo "Stopped. Nothing after this point was changed."; exit 0 ;;
    esac
  done
}

run() {
  if (( DRY_RUN )); then printf '    %s[dry-run]%s' "$DIM" "$RESET"; printf ' %q' "$@"; echo; else "$@"; fi
}

# Everything in the kiosk user's home is read and written with this: any game
# can put a link there, which root would follow to a file of the system.
as_user() { run runuser -u "$KIOSK_USER" -- "$@"; }

# install_as <root | the kiosk user> <mode> <source> <destination>
install_as() {
  local owner=$1 mode=$2 src=$3 dest=$4
  if [[ $owner == root ]]; then
    run install -D -o root -g root -m "$mode" "$src" "$dest"
    return
  fi
  as_user mkdir -p "$(dirname "$dest")"
  if (( DRY_RUN )); then as_user install -m "$mode" "$src" "$dest"; return; fi
  # The source is opened by root: the user may not be able to read it.
  # shellcheck disable=SC2016
  as_user sh -c 'umask 077; cat >"$1.new" && chmod "$2" "$1.new" && mv -fT "$1.new" "$1"' \
    sh "$dest" "$mode" <"$src"
}

# write_file <owner> <mode> <path> <content>
write_file() {
  local owner=$1 mode=$2 path=$3 content=$4
  if (( DRY_RUN )); then
    printf '    %s[dry-run] write %s (%s, %s):%s\n' "$DIM" "$path" "$owner" "$mode" "$RESET"
    printf '%s\n' "$content" | sed 's/^/        /'
    return
  fi
  install_as "$owner" "$mode" /dev/stdin "$path" <<<"$content"
}

# ini_set <owner> <file> <section> <key> <value>: sets one key of an INI file
# (`Key = value`, as PCSX2 and DuckStation write them), adding the section
# when it is missing; every other line stays as it was.
ini_set() {
  local owner=$1 file=$2 section=$3 key=$4 value=$5 content
  if (( DRY_RUN )); then
    printf '    %s[dry-run] %s: [%s] %s = %s%s\n' "$DIM" "$file" "$section" "$key" "$value" "$RESET"
    return
  fi
  # shellcheck disable=SC2016
  content=$(as_user awk -v section="$section" -v key="$key" -v value="$value" '
    function put() { print key " = " value; done = 1 }
    function flush() { for (; blanks > 0; blanks--) print "" }
    /^[[:space:]]*\[/ {
      if (ins && !done) put()
      flush()
      ins = ($0 ~ "^[[:space:]]*\\[" section "\\][[:space:]]*$")
      if (ins) seen = 1
      print
      next
    }
    ins && /^[[:space:]]*$/ { blanks++; next }
    ins && $0 ~ "^[[:space:]]*" key "[[:space:]]*=" { flush(); if (!done) put(); next }
    { flush(); print }
    END {
      if (ins && !done) put()
      flush()
      if (!seen) { print ""; print "[" section "]"; put() }
    }' "$file")
  local mode
  mode=$(as_user stat -Lc %a "$file")
  install_as "$owner" "$mode" /dev/stdin "$file" <<<"$content"
}

# ini_section <file> <section>: prints the lines of one section, without blank
# ones.
ini_section() {
  # shellcheck disable=SC2016
  as_user awk -v header="[$2]" '
    /^[[:space:]]*\[/ { gsub(/[[:space:]]/, ""); ins = ($0 == header); next }
    ins && NF' "$1"
}

# ini_replace <owner> <file> <section> <lines>: gives a section other lines,
# adding it when it is missing; every other section stays as it was.
ini_replace() {
  local owner=$1 file=$2 section=$3 content mode
  # shellcheck disable=SC2016
  content=$(ini_lines=$4 as_user awk -v header="[$section]" '
    function put() { print header; print ENVIRON["ini_lines"]; done = 1 }
    /^[[:space:]]*\[/ {
      name = $0
      gsub(/[[:space:]]/, "", name)
      ins = (name == header)
      if (ins) { if (!done) put(); next }
    }
    ins && NF { next }
    { print }
    END { if (!done) { print ""; put() } }' "$file")
  mode=$(as_user stat -Lc %a "$file")
  install_as "$owner" "$mode" /dev/stdin "$file" <<<"$content"
}

# Pipelines never end in `grep -q` / `head`: under pipefail the writer then
# dies of SIGPIPE and a match reads as a failure.

# download <url> <destination>: as the kiosk user, executable, atomic rename.
# A failed download warns and returns 1 instead of aborting the script.
download() {
  local url=$1 dest=$2
  command -v curl >/dev/null || { warn "curl is missing (step 2 installs it); skipped $url"; return 1; }
  info "Downloading $url"
  if as_user mkdir -p "$(dirname "$dest")" \
     && as_user curl -fL --progress-bar -o "$dest.part" "$url" \
     && as_user chmod 755 "$dest.part" \
     && as_user mv -f "$dest.part" "$dest"; then
    return 0
  fi
  warn "Download failed: $url"
  as_user rm -f "$dest.part"
  return 1
}

# gh_asset <owner/repo> <latest | tags/NAME> <regex>: URL of a release asset.
gh_asset() {
  command -v curl >/dev/null || return 1
  curl -fsSL -H 'Accept: application/vnd.github+json' "https://api.github.com/repos/$1/releases/$2" 2>/dev/null \
    | re="$3" awk -F'"' '!found && $2 == "browser_download_url" && $4 ~ ENVIRON["re"] { print $4; found = 1 }'
}

# ── distro & package manager ────────────────────────────────────────────────

FAMILY=unknown
PRETTY="unknown Linux"
OS_ID=unknown
if [[ -r /etc/os-release ]]; then
  # shellcheck disable=SC1091
  . /etc/os-release
  PRETTY=${PRETTY_NAME:-${NAME:-unknown Linux}}
  OS_ID=${ID:-unknown}
  case " ${ID:-} ${ID_LIKE:-} " in
    *" arch "*) FAMILY=arch ;;
    *" debian "*|*" ubuntu "*) FAMILY=debian ;;
    *" fedora "*) FAMILY=fedora ;;
    *" suse "*|*" opensuse "*) FAMILY=suse ;;
  esac
fi

IMMUTABLE=""
if [[ -e /run/ostree-booted ]]; then IMMUTABLE="rpm-ostree image"
elif [[ $OS_ID == steamos ]]; then IMMUTABLE="SteamOS read-only image"
elif command -v transactional-update >/dev/null; then IMMUTABLE="transactional-update system"
fi

PKG_OK=0
[[ $FAMILY != unknown && -z $IMMUTABLE ]] && PKG_OK=1

PKG_REFRESHED=0
pkg_refresh() {
  (( PKG_REFRESHED )) && return 0
  PKG_REFRESHED=1
  # Arch is deliberately not refreshed: `pacman -Sy` without `-u` is a
  # partial upgrade.
  case $FAMILY in
    debian) run apt-get update ;;
  esac
}

pkg_installed() {
  case $FAMILY in
    arch) pacman -Qq "$1" &>/dev/null ;;
    debian) [[ "$(dpkg-query -W -f='${Status}' "$1" 2>/dev/null)" == "install ok installed" ]] ;;
    fedora|suse) rpm -q --whatprovides "$1" &>/dev/null ;;
    *) return 1 ;;
  esac
}

pkg_available() {
  case $FAMILY in
    arch) pacman -Si "$1" &>/dev/null ;;
    debian) apt-cache policy "$1" 2>/dev/null | grep 'Candidate: [^(]' >/dev/null ;;
    fedora) dnf -q info "$1" &>/dev/null ;;
    suse) zypper -q info "$1" 2>/dev/null | grep '^Name' >/dev/null ;;
    *) return 1 ;;
  esac
}

pkg_version() {
  case $FAMILY in
    arch) pacman -Q "$1" 2>/dev/null | awk '{print $2}' ;;
    debian) dpkg-query -W -f='${Version}' "$1" 2>/dev/null | sed 's/^[0-9]*://' ;;
    fedora|suse) rpm -q --qf '%{VERSION}' "$1" 2>/dev/null ;;
  esac
  return 0
}

first_available() {
  local p
  for p; do pkg_available "$p" && { echo "$p"; return; }; done
  echo "$1"
}

# pkg <name>: the distro's package(s) for a dependency. Every name below was
# checked against the distro's repositories (Arch/CachyOS, Debian 13,
# Ubuntu 24.04, Fedora 44, openSUSE Tumbleweed).
pkg() {
  case "$FAMILY:$1" in
    arch:webkit) echo webkit2gtk-4.1 ;;
    debian:webkit) echo libwebkit2gtk-4.1-0 ;;
    fedora:webkit) echo webkit2gtk4.1 ;;
    suse:webkit) echo libwebkit2gtk-4_1-0 ;;
    arch:pactl) echo libpulse ;;
    *:pactl) echo pulseaudio-utils ;;
    arch:pulse-server|debian:pulse-server) echo pipewire-pulse ;;
    *:pulse-server) echo pipewire-pulseaudio ;;
    arch:fuse2) echo fuse2 ;;
    debian:fuse2) first_available libfuse2t64 libfuse2 ;;
    fedora:fuse2) echo fuse-libs ;;
    suse:fuse2) echo libfuse2 ;;
    arch:qdbus) echo qt6-tools ;;
    debian:qdbus) echo qdbus-qt6 ;;
    fedora:qdbus) echo qt6-qttools ;;
    suse:qdbus) echo qt6-tools-qdbus ;;
    arch:kconfig) echo kconfig ;;
    debian:kconfig) echo libkf6config-bin ;;
    *:kconfig) echo kf6-kconfig ;;
    arch:plasma) echo plasma-desktop sddm ;;
    debian:plasma) echo kde-plasma-desktop ;;
    fedora:plasma) echo @kde-desktop-environment ;;
    suse:plasma) echo patterns-kde-kde_plasma sddm ;;
    arch:headers)
      local base
      for base in /usr/lib/modules/*/pkgbase; do [[ -r $base ]] && echo "$(<"$base")-headers"; done
      ;;
    debian:headers) echo "linux-headers-$(uname -r)" ;;
    fedora:headers) echo "kernel-devel-$(uname -r)" ;;
    suse:headers) echo "kernel-$(uname -r | sed 's/.*-//')-devel" ;;
    *:xdg-open) echo xdg-utils ;;
    *:xdotool|*:wmctrl|*:curl|*:dkms|*:git) echo "$1" ;;
  esac
  return 0
}

# pkg_list <name>...: the packages for several dependencies, one per line.
pkg_list() {
  local name
  for name; do pkg "$name" | tr ' ' '\n'; done
}

missing_pkgs() {
  local p
  for p; do
    # Groups and patterns can't be queried; they are only requested when
    # the thing they provide was found missing.
    [[ $p == @* ]] && { echo "$p"; continue; }
    pkg_installed "$p" || echo "$p"
  done
}

pkg_install() {
  (( $# )) || return 0
  info "Installing: $*"
  case $FAMILY in
    arch) run pacman -S --needed --noconfirm "$@" ;;
    debian) run apt-get install -y "$@" ;;
    fedora) run dnf install -y "$@" ;;
    suse) run zypper --non-interactive install --auto-agree-with-licenses "$@" ;;
  esac
}

# ── machine facts ───────────────────────────────────────────────────────────

detect_plasma() {
  HAS_PLASMA=0
  PLASMA_VERSION=""
  if command -v kwin_wayland >/dev/null || command -v kwin_x11 >/dev/null; then
    HAS_PLASMA=1
    PLASMA_VERSION=$(pkg_version plasma-workspace)
    [[ -n $PLASMA_VERSION ]] || PLASMA_VERSION=$(pkg_version plasma6-workspace)
  fi
  PLASMA_MAJOR=${PLASMA_VERSION%%.*}
  # Unknown distros can't report a version; kwriteconfig6 implies Plasma 6.
  if (( HAS_PLASMA )) && [[ -z $PLASMA_MAJOR ]] && command -v kwriteconfig6 >/dev/null; then
    PLASMA_MAJOR=6
  fi
}

detect_dm() {
  DM=$(basename "$(readlink -f /etc/systemd/system/display-manager.service 2>/dev/null || true)" .service)
  if [[ $DM == display-manager ]]; then DM=""; fi
}

has_pulse_server() { command -v pipewire-pulse >/dev/null || command -v pulseaudio >/dev/null; }
has_sse41() { grep -qw sse4_1 /proc/cpuinfo; }

secure_boot_on() {
  local vars
  mapfile -t vars < <(compgen -G '/sys/firmware/efi/efivars/SecureBoot-*' || true)
  (( ${#vars[@]} )) && [[ "$(od -An -t u1 "${vars[0]}" 2>/dev/null | awk '{print $NF}')" == 1 ]]
}

nvidia_driver_hint() {
  case $FAMILY in
    arch) echo "pacman -S nvidia-580xx-dkms nvidia-580xx-utils lib32-nvidia-580xx-utils" ;;
    *) echo "install your distro's 580xx legacy driver (closed kernel module)" ;;
  esac
}

GPU_VENDORS=""
check_gpus() {
  local dev class vendor device name found=0
  for dev in /sys/bus/pci/devices/*; do
    class=$(<"$dev/class")
    [[ $class == 0x03* ]] || continue
    found=1
    vendor=$(<"$dev/vendor")
    device=$(<"$dev/device")
    name=""
    if command -v lspci >/dev/null; then
      name=$(lspci -s "${dev##*/}" 2>/dev/null | sed -E 's/^[^:]*: //; s/.*\[([^]]+)\].*/\1/') || true
    fi
    case $vendor in
      0x10de) GPU_VENDORS+=" nvidia"; check_nvidia "$device" "${name:-NVIDIA $device}" ;;
      0x1002) GPU_VENDORS+=" amd"; check_ok "GPU" "${name:-AMD $device} (Mesa)" ;;
      0x8086) GPU_VENDORS+=" intel"; check_ok "GPU" "${name:-Intel $device} (Mesa)" ;;
      *) check_warn "GPU" "${name:-$vendor:$device}: untested vendor" ;;
    esac
  done
  (( found )) || check_warn "GPU" "no display controller found (VM without a virtual GPU?)"
}

check_nvidia() {
  local id=$(( $1 )) name=$2 version="" open=0
  if [[ -r /proc/driver/nvidia/version ]]; then
    version=$(awk 'NR == 1 { for (i = 1; i <= NF; i++) if ($i ~ /^[0-9]+\.[0-9]+(\.[0-9]+)?$/) { print $i; exit } }' /proc/driver/nvidia/version)
    grep -q 'Open Kernel Module' /proc/driver/nvidia/version && open=1
  fi
  # PCI device ids below 0x1e00 are pre-Turing: the open kernel modules don't
  # support them, and 580 is the last driver branch for Maxwell/Pascal/Volta.
  if (( id < 0x1340 )); then
    check_bad "GPU" "$name: Kepler or older needs the 470xx driver, which Plasma 6 Wayland does not support"
  elif (( id < 0x1e00 )); then
    if [[ -z $version ]]; then
      check_bad "GPU" "$name: no NVIDIA driver loaded. $(nvidia_driver_hint)"
    elif (( open )); then
      check_bad "GPU" "$name: the open kernel module does not support this GPU. $(nvidia_driver_hint)"
    else
      check_ok "GPU" "$name: NVIDIA $version, closed module (580 is this GPU's final branch)"
    fi
  elif [[ -z $version ]]; then
    check_warn "GPU" "$name: no NVIDIA driver loaded (nouveau works, but games will be slow)"
  else
    check_ok "GPU" "$name: NVIDIA $version"
  fi
  if [[ -r /sys/module/nvidia_drm/parameters/modeset ]] \
     && [[ "$(</sys/module/nvidia_drm/parameters/modeset)" != Y ]]; then
    check_bad "NVIDIA modeset" "off; Wayland needs 'options nvidia_drm modeset=1' in /etc/modprobe.d/"
  fi
}

# ── steps ───────────────────────────────────────────────────────────────────

STEPS=10
STEP=0
DONE=()
SKIPPED=()
STEP_TITLE=""
STEP_SKIPPED=0

skip() {
  info "Skipped: $*"
  SKIPPED+=("$STEP_TITLE ($*)")
  STEP_SKIPPED=1
}

# run_step <title> <description> <function> [noask]
# `noask` steps ask per item instead of once for the whole step.
run_step() {
  STEP=$((STEP + 1))
  STEP_TITLE=$1
  STEP_SKIPPED=0
  printf '\n%s[%d/%d] %s%s\n' "$BOLD" "$STEP" "$STEPS" "$1" "$RESET"
  printf '%s\n' "$2" | fold -s -w 74 | sed 's/^/    /'
  if [[ ${4:-} != noask ]] && ! ask "    Run this step?" Y; then
    SKIPPED+=("$1")
    return
  fi
  "$3"
  (( STEP_SKIPPED )) || DONE+=("$1")
}

step_check() {
  check_ok "Kiosk user" "$KIOSK_USER ($HOME_DIR)"
  case $FAMILY in
    unknown) check_bad "Distribution" "$PRETTY: not a supported family; install packages by hand" ;;
    *) check_ok "Distribution" "$PRETTY ($FAMILY family)" ;;
  esac
  local glibc; glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null || true); glibc=${glibc#glibc }
  if [[ $(printf '%s\n' "$MIN_GLIBC" "${glibc:-0}" | sort -V | head -n1) == "$MIN_GLIBC" ]]; then
    check_ok "glibc" "$glibc"
  else
    check_bad "glibc" "${glibc:-not found}: the launcher needs $MIN_GLIBC or newer (update the system; Debian and Ubuntu are too old)"
  fi
  if [[ $(uname -m) == x86_64 ]]; then check_ok "Architecture" "x86_64"
  else check_bad "Architecture" "$(uname -m): SideLauncher is built for x86_64 only"
  fi
  [[ -n $IMMUTABLE ]] && check_bad "Packages" "$IMMUTABLE: install packages by hand, the other steps still work"
  if [[ -d /run/systemd/system ]]; then check_ok "systemd" "running"
  else check_bad "systemd" "not running: shutdown/restart, autologin and sleep masking need it"
  fi

  if (( ! HAS_PLASMA )); then
    check_warn "KDE Plasma" "not installed; step 2 installs it"
  elif [[ $PLASMA_MAJOR == 6 ]]; then
    check_ok "KDE Plasma" "${PLASMA_VERSION:-6} (Wayland session)"
  else
    check_bad "KDE Plasma" "${PLASMA_VERSION:-unknown version}: Plasma 6 is required"
  fi

  case $DM in
    plasmalogin|sddm) check_ok "Login manager" "$DM" ;;
    "") check_warn "Login manager" "none enabled; step 8 can enable SDDM" ;;
    *) check_warn "Login manager" "$DM: autologin is only automated for SDDM / Plasma Login" ;;
  esac

  check_gpus

  if has_pulse_server; then check_ok "Audio" "PulseAudio-compatible server installed"
  else check_warn "Audio" "no PipeWire/PulseAudio server; step 2 installs pipewire-pulse"
  fi

  if has_sse41; then check_ok "CPU" "SSE4.1 (PCSX2 and DuckStation supported)"
  else check_warn "CPU" "no SSE4.1: PCSX2 2.x won't run, DuckStation uses its SSE2 build"
  fi

  if secure_boot_on; then check_warn "Secure Boot" "on: DKMS modules (xpadneo, NVIDIA) must be signed or they won't load"
  else check_ok "Secure Boot" "off"
  fi

  if command -v curl >/dev/null && curl -fsS --max-time 5 -o /dev/null https://api.github.com; then
    check_ok "Network" "GitHub reachable"
  else
    check_warn "Network" "GitHub unreachable (or curl missing): downloads will fail"
  fi

  echo
  if (( PROBLEMS == 0 && WARNINGS == 0 )); then
    printf '  %sEverything looks fine.%s\n' "$GREEN" "$RESET"
  else
    printf '  %d problem(s), %d warning(s).\n' "$PROBLEMS" "$WARNINGS"
  fi
  if (( PROBLEMS )) && ! ask "  Continue anyway?" N; then exit 1; fi
}

# Crashes of the launcher's page (signal, stack trace) are recorded in the
# system journal, which ordinary users can't read. Read access to the logs,
# nothing more.
join_journal_group() {
  getent group systemd-journal >/dev/null || return 0
  if id -nG "$KIOSK_USER" | tr ' ' '\n' | grep -qx systemd-journal; then
    info "$KIOSK_USER can already read the system journal."
    return
  fi
  run usermod -aG systemd-journal "$KIOSK_USER"
}

step_required() {
  join_journal_group
  (( PKG_OK )) || {
    skip "no supported package manager"
    info "Install by hand: WebKitGTK 4.1, pactl, libfuse2, xdg-utils, qdbus (Qt 6), kwriteconfig6, xdotool, wmctrl, curl"
    return
  }
  pkg_refresh
  local names=(webkit pactl fuse2 xdg-open qdbus kconfig xdotool wmctrl curl) wanted missing
  (( HAS_PLASMA )) || names+=(plasma)
  has_pulse_server || names+=(pulse-server)
  mapfile -t wanted < <(pkg_list "${names[@]}")
  mapfile -t missing < <(missing_pkgs "${wanted[@]}")
  if (( ${#missing[@]} == 0 )); then
    info "All required packages are already installed."
    return
  fi
  pkg_install "${missing[@]}"
  detect_plasma
}

install_xpadneo() {
  if modinfo hid_xpadneo &>/dev/null; then
    info "xpadneo is already installed."
    return
  fi
  secure_boot_on && warn "Secure Boot is on: sign the xpadneo module or enrol a MOK, or it won't load."
  local deps
  if [[ $FAMILY == arch ]] && pkg_available xpadneo-dkms; then
    mapfile -t deps < <(pkg_list dkms headers; echo xpadneo-dkms)
    mapfile -t deps < <(missing_pkgs "${deps[@]}")
    pkg_install "${deps[@]}"
    return
  fi
  # Everywhere else, upstream's DKMS installer is the documented route.
  mapfile -t deps < <(pkg_list dkms git headers)
  mapfile -t deps < <(missing_pkgs "${deps[@]}")
  pkg_install "${deps[@]}"
  command -v curl >/dev/null || { warn "curl is missing (step 2 installs it); xpadneo not installed."; return; }
  local tag src
  tag=$(curl -fsSL https://api.github.com/repos/atar-axis/xpadneo/releases/latest 2>/dev/null \
    | awk -F'"' '$2 == "tag_name" { print $4 }') || true
  if (( DRY_RUN )); then src=/tmp/sidelauncher-xpadneo; else src=$(mktemp -d); fi
  run git clone --depth 1 ${tag:+--branch "$tag"} https://github.com/atar-axis/xpadneo.git "$src/xpadneo"
  run env -C "$src/xpadneo" ./install.sh
  run rm -rf "$src"
}

step_optional() {
  if (( PKG_OK )); then
    if ask "    Install xpadneo? Makes the Xbox button work on Xbox Wireless controllers over Bluetooth." Y; then
      install_xpadneo
    fi
  else
    info "xpadneo: install it by hand from https://github.com/atar-axis/xpadneo"
  fi

  local cli="$HOME_DIR/.local/bin/side-launcher-cli" url
  if [[ -x $cli ]]; then
    info "side-launcher-cli is already installed at $cli."
  elif ask "    Install side-launcher-cli to $cli? Installs and checks game packages." Y; then
    url=$(gh_asset "$LAUNCHER_REPO" latest 'side-launcher-cli-.*-linux-x64$') || true
    if [[ -z $url ]]; then warn "No side-launcher-cli binary found on the latest $LAUNCHER_REPO release."
    elif ! download "$url" "$cli"; then warn "side-launcher-cli not installed."
    fi
  fi
}

step_launcher() {
  local dest="$HOME_DIR/.local/bin/sidequest-launcher.AppImage" url
  if [[ -n $APPIMAGE_SRC ]]; then
    info "Installing $APPIMAGE_SRC"
    install_as "$KIOSK_USER" 755 "$APPIMAGE_SRC" "$dest"
  else
    if [[ -e $dest ]] && ! ask "    $dest exists. Replace it with the latest release?" N; then
      LAUNCHER_PATH=$dest
      return
    fi
    url=$(gh_asset "$LAUNCHER_REPO" latest '_amd64\.AppImage$') || true
    if [[ -z $url ]]; then
      skip "no AppImage found on the latest $LAUNCHER_REPO release; re-run with --appimage <file>"
      return
    fi
    download "$url" "$dest" || { skip "download failed"; return; }
  fi
  LAUNCHER_PATH=$dest
}

steam_vulkan_driver() {
  case "$GPU_VENDORS" in
    *nvidia*) pkg_installed nvidia-580xx-utils && echo lib32-nvidia-580xx-utils || echo lib32-nvidia-utils ;;
    *amd*) echo lib32-vulkan-radeon ;;
    *intel*) echo lib32-vulkan-intel ;;
  esac
}

install_steam() {
  case $FAMILY in
    arch)
      # By its packages, not the section: a run that broke off in the upgrade
      # leaves the section without its package list.
      if [[ -z $(pacman -Sl multilib 2>/dev/null) ]]; then
        ask "    Steam needs the [multilib] repository. Enable it? (Syncing a new repository requires a full system upgrade, pacman -Syu.)" Y \
          || { warn "Steam not installed."; return; }
        if ! grep -q '^\[multilib\]' /etc/pacman.conf; then
          run cp -n /etc/pacman.conf /etc/pacman.conf.sidelauncher.bak
          run sed -i '/^#\[multilib\]/{s/^#//;n;s/^#//}' /etc/pacman.conf
        fi
        run pacman -Syu --noconfirm
      fi
      # Pre-selecting the 32-bit Vulkan driver keeps pacman from picking an
      # arbitrary provider for Steam's lib32-vulkan-driver dependency.
      local deps
      mapfile -t deps < <(steam_vulkan_driver; echo steam)
      pkg_install "${deps[@]}"
      ;;
    debian)
      if [[ " $(dpkg --print-foreign-architectures | tr '\n' ' ') " != *" i386 "* ]]; then
        run dpkg --add-architecture i386
        run apt-get update
      fi
      if pkg_available steam-installer; then
        pkg_install steam-installer
      else
        warn "steam-installer is not available: enable 'multiverse' (Ubuntu) or 'contrib non-free' (Debian) in your APT sources, then re-run."
      fi
      ;;
    fedora)
      if ! dnf -q repolist --enabled 2>/dev/null | grep rpmfusion-nonfree >/dev/null; then
        ask "    Steam comes from RPM Fusion. Enable the RPM Fusion free and nonfree repositories?" Y \
          || { warn "Steam not installed."; return; }
        local release
        release=$(rpm -E %fedora)
        run dnf install -y \
          "https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-$release.noarch.rpm" \
          "https://mirrors.rpmfusion.org/nonfree/fedora/rpmfusion-nonfree-release-$release.noarch.rpm"
      fi
      pkg_install steam
      ;;
    suse)
      if pkg_available steam; then pkg_install steam
      else warn "steam is not available: enable the repo-non-oss repository, then re-run."
      fi
      ;;
  esac
}

PCSX2_PATH=""
DUCKSTATION_PATH=""

step_runners() {
  if command -v steam >/dev/null || [[ -x /usr/games/steam ]]; then
    info "Steam is already installed."
  elif (( ! PKG_OK )); then
    info "Steam: install it from your distribution."
  elif ask "    Install Steam? Needed for Steam games and Proton." Y; then
    install_steam
  fi

  local pcsx2="$HOME_DIR/.local/bin/PCSX2.AppImage" url
  if [[ -x $pcsx2 ]]; then
    info "PCSX2 is already installed at $pcsx2."
    PCSX2_PATH=$pcsx2
  elif command -v pcsx2-qt >/dev/null; then
    info "pcsx2-qt is on \$PATH; the launcher uses it by default."
  elif ! has_sse41; then
    info "PCSX2: skipped, this CPU lacks SSE4.1."
  elif ask "    Install PCSX2 (PlayStation 2, GPL-3.0) from its official AppImage?" Y; then
    url=$(gh_asset PCSX2/pcsx2 latest 'linux-appimage-x64-Qt\.AppImage$') || true
    if [[ -z $url ]]; then warn "No PCSX2 AppImage found on the latest release."
    elif download "$url" "$pcsx2"; then PCSX2_PATH=$pcsx2
    fi
  fi

  local duckstation="$HOME_DIR/.local/bin/DuckStation.AppImage" build=DuckStation-x64.AppImage
  has_sse41 || build=DuckStation-x64-SSE2.AppImage
  if [[ -x $duckstation ]]; then
    info "DuckStation is already installed at $duckstation."
    DUCKSTATION_PATH=$duckstation
  elif command -v duckstation-qt >/dev/null; then
    info "duckstation-qt is on \$PATH; the launcher uses it by default."
  else
    warn "DuckStation is licensed CC BY-NC-ND 4.0 (non-commercial). Check that before running it in a paying venue."
    if ask "    Install DuckStation (PlayStation 1) from its official AppImage?" N; then
      if download "https://github.com/stenzek/duckstation/releases/download/latest/$build" "$duckstation"; then
        DUCKSTATION_PATH=$duckstation
      fi
    fi
  fi
  [[ -n $PCSX2_PATH$DUCKSTATION_PATH ]] && info "Both emulators need a BIOS dump: run each once to go through its setup wizard."
  if ask "    Set up the emulators' memory cards for preset and personal saves?" Y; then
    emulator_memory_cards
  fi
  if ask "    Set up PCSX2 for up to four controllers (multitap)?" Y; then
    pcsx2_multitap
  fi
  return 0
}

# emulator_ready <name> <settings file>: whether its settings can be changed.
# The file only exists once the emulator's setup wizard ran, and PCSX2 resets
# one without its settings version, so a missing one is left for a re-run.
emulator_ready() {
  if [[ ! -f $2 ]]; then
    info "$1: no $2 yet - run $1 once (its setup wizard), then run this script again."
    return 1
  fi
  # The emulator writes its settings back when it exits.
  if pgrep -u "$KIOSK_USER" -i -f "$1(-qt)?(\.appimage)?( |$)" >/dev/null; then
    warn "$1 is running: close it and run this script again for its settings."
    return 1
  fi
}

# What preset and personal memory cards (docs/emulators.md §6) need: PCSX2 on
# one file card in slot 1 named like the presets (Mcd001.ps2), DuckStation on
# one card per game, the same across the discs of a playlist. The launcher
# itself only points the card folder elsewhere for a launch.
emulator_memory_cards() {
  local pcsx2_ini="$HOME_DIR/.config/PCSX2/inis/PCSX2.ini"
  local duckstation_ini="$HOME_DIR/.local/share/duckstation/settings.ini"
  local name file
  for name in PCSX2 DuckStation; do
    if [[ $name == PCSX2 ]]; then file=$pcsx2_ini; else file=$duckstation_ini; fi
    emulator_ready "$name" "$file" || continue
    if [[ $name == PCSX2 ]]; then
      ini_set "$KIOSK_USER" "$file" MemoryCards Slot1_Enable true
      ini_set "$KIOSK_USER" "$file" MemoryCards Slot1_Filename Mcd001.ps2
      ini_set "$KIOSK_USER" "$file" MemoryCards Slot2_Enable false
      ini_set "$KIOSK_USER" "$file" MemoryCards Slot2_Filename Mcd002.ps2
      info "PCSX2: slot 1 on Mcd001.ps2, slot 2 off ($file)."
      if compgen -G "$HOME_DIR/.config/PCSX2/gamesettings/*.ini" >/dev/null &&
        grep -l -E '^[[:space:]]*(Slot[12]_Filename|MemoryCards)' \
          "$HOME_DIR"/.config/PCSX2/gamesettings/*.ini >/dev/null; then
        warn "PCSX2: a game's own settings choose a memory card (~/.config/PCSX2/gamesettings): its presets and personal saves won't be found."
      fi
    else
      ini_set "$KIOSK_USER" "$file" MemoryCards Card1Type PerGameTitle
      ini_set "$KIOSK_USER" "$file" MemoryCards Card2Type None
      ini_set "$KIOSK_USER" "$file" MemoryCards UsePlaylistTitle true
      info "DuckStation: one card per game in slot 1, slot 2 empty ($file)."
    fi
  done
}

# Games that read controller port 2 along with a multitap in port 1: with the
# settings for all games, controller 2 would be two of their players. Named like
# PCSX2 names a game's own settings, <serial>_<CRC>.
PCSX2_MULTITAP_ONLY=(
  SLES-51897_73E68475 # The Simpsons: Hit & Run
)

# pcsx2_pad <lines of pad 1> <controller>: the same mapping for another
# controller, without the keyboard and without Analog, which PCSX2's automatic
# mapping puts on the Guide button.
pcsx2_pad() {
  sed -E "/^[[:space:]]*Analog[[:space:]]*=/d; /(Keyboard|Pointer-[0-9]+)\//d; s|SDL-0/|SDL-$2/|g" <<<"$1"
}

# Up to four controllers in PCSX2 (docs/emulators.md §3). With a multitap in
# port 1, players 1 to 4 are its pads 1, 3, 4 and 5. Games without multitap
# support only see pads 1 and 2, so controller 2 is on both 2 and 3.
pcsx2_multitap() {
  local dir="$HOME_DIR/.config/PCSX2" pad1 pad game settings profile
  local ini="$dir/inis/PCSX2.ini"
  emulator_ready PCSX2 "$ini" || return 0
  if (( DRY_RUN )); then
    printf '    %s[dry-run] %s: multitap in port 1, controllers 2 to 4 mapped like controller 1; an input profile for %s%s\n' \
      "$DIM" "$ini" "${PCSX2_MULTITAP_ONLY[*]}" "$RESET"
    return 0
  fi
  pad1=$(ini_section "$ini" Pad1)
  if [[ $pad1 != *SDL-0/* ]]; then
    warn "PCSX2: no controller on port 1 yet, so there is no mapping to give to the others. Map it (docs/emulators.md §3), then run this script again."
    return 0
  fi

  ini_set "$KIOSK_USER" "$ini" Pad MultitapPort1 true
  if [[ $(ini_section "$ini" Pad2) != *SDL-1/* ]]; then
    ini_replace "$KIOSK_USER" "$ini" Pad2 "$(pcsx2_pad "$pad1" 1)"
  fi
  profile="[Pad]
$(ini_section "$ini" Pad)

[Pad1]
$pad1

[Pad2]
Type = None"
  for pad in 3 4 5; do
    ini_replace "$KIOSK_USER" "$ini" "Pad$pad" "$(pcsx2_pad "$pad1" $((pad - 2)))"
    profile+=$'\n\n'"[Pad$pad]"$'\n'"$(pcsx2_pad "$pad1" $((pad - 2)))"
  done
  info "PCSX2: multitap in port 1, controllers 2 to 4 mapped like controller 1 ($ini)."

  write_file "$KIOSK_USER" 644 "$dir/inputprofiles/Multitap.ini" "$profile"
  for game in "${PCSX2_MULTITAP_ONLY[@]}"; do
    settings="$dir/gamesettings/$game.ini"
    if [[ -f $settings ]]; then
      ini_set "$KIOSK_USER" "$settings" EmuCore InputProfileName Multitap
    else
      write_file "$KIOSK_USER" 644 "$settings" $'[EmuCore]\nInputProfileName = Multitap'
    fi
  done
  info "PCSX2: ${#PCSX2_MULTITAP_ONLY[@]} game(s) with nothing in port 2 (input profile Multitap)."
}

step_share_button() {
  write_file root 644 /etc/udev/rules.d/70-sidelauncher-controller-share.rules \
'# Written by SideLauncher setup-machine.sh.
# xpadneo reports the Xbox controller Share button as KEY_F12 on a separate
# "<controller> Keyboard" input device, and F12 is the screenshot key of Steam
# and many games. libinput (KWin, Xorg) ignores that device; the gamepad
# itself is a different device and keeps working. uaccess lets the logged-in
# user read the device, so SideLauncher can use Share as its screenshot button.
ACTION=="add|change", SUBSYSTEM=="input", KERNEL=="event*", ATTRS{id/vendor}=="045e", ATTRS{name}=="*Controller Keyboard", ENV{LIBINPUT_IGNORE_DEVICE}="1", TAG+="uaccess"'
  run udevadm control --reload-rules
  run udevadm trigger --subsystem-match=input --action=change
  info "Reconnect controllers that are already paired for the rule to apply."

  if [[ $PLASMA_MAJOR != 6 ]] || ! command -v kwriteconfig6 >/dev/null; then
    info "Print Screen as the screenshot key needs KDE Plasma 6 - not set up."
    return 0
  fi
  if [[ -z $LAUNCHER_PATH ]]; then
    warn "SideLauncher is not installed yet (step 4), so Print Screen was not set up."
    return 0
  fi
  # A keyboard's Print key reaches KWin, not the launcher (a game has the
  # focus): a global shortcut runs `sidequest-launcher --screenshot`, which
  # hands the request to the running launcher and exits.
  write_file "$KIOSK_USER" 644 "$HOME_DIR/.local/share/applications/sidelauncher-screenshot.desktop" "[Desktop Entry]
Type=Application
Name=SideLauncher screenshot
Comment=Screenshot of the running game for the signed-in player
Exec=$LAUNCHER_PATH --screenshot
NoDisplay=true
StartupNotify=false
X-KDE-Shortcuts=Print"
  kset kglobalshortcutsrc _launch none services org.kde.spectacle.desktop
  kset kglobalshortcutsrc _launch Print services sidelauncher-screenshot.desktop
  info "Print Screen now takes SideLauncher screenshots (from the next login) instead of opening Spectacle."
}

# kset <rc file> <key> <value> <group> [<subgroup>...]
kset() {
  local file=$1 key=$2 value=$3 groups=()
  shift 3
  local g
  for g in "$@"; do groups+=(--group "$g"); done
  as_user kwriteconfig6 --file "$CFG/$file" "${groups[@]}" --key "$key" "$value"
}

hide_autostart() {
  write_file "$KIOSK_USER" 644 "$CFG/autostart/$1.desktop" $'[Desktop Entry]\nHidden=true'
}

step_kde() {
  if [[ $PLASMA_MAJOR != 6 ]]; then skip "needs KDE Plasma 6"; return; fi
  command -v kwriteconfig6 >/dev/null || { skip "kwriteconfig6 missing (run step 2)"; return; }

  local rc_files=(kwinrc kscreenlockerrc powerdevilrc kwalletrc baloofilerc plasmanotifyrc ksplashrc ksmserverrc kdeglobals)
  local backup existing=() f
  backup="$CFG/sidelauncher-kiosk-backup-$(date +%Y%m%d-%H%M%S).tar"
  for f in "${rc_files[@]}" autostart systemd/user; do
    [[ -e "$CFG/$f" ]] && existing+=("$f")
  done
  if (( ${#existing[@]} )); then
    info "Backing up the current settings to $backup"
    as_user tar -C "$CFG" -cf "$backup" "${existing[@]}"
  fi
  as_user mkdir -p "$CFG/autostart" "$CFG/systemd/user"

  info "KWin: focus stealing prevention off, no Overview hot corner"
  # Level 0 (None): otherwise KWin drops the launcher's raise/focus requests
  # and the in-game menu never appears over the game.
  kset kwinrc FocusStealingPreventionLevel 0 Windows
  # 9 = ElectricNone: the Overview's top-left hot corner would otherwise fire
  # whenever a mouse or touchscreen brushes the corner.
  kset kwinrc BorderActivate 9 Effect-overview

  info "No screen locking, display blanking or suspend"
  kset kscreenlockerrc Autolock false Daemon
  kset kscreenlockerrc LockOnResume false Daemon
  kset kscreenlockerrc LockOnStart false Daemon
  kset kdeglobals action/lock_screen false "KDE Action Restrictions"
  kset kdeglobals action/switch_user false "KDE Action Restrictions"
  kset kdeglobals action/start_new_session false "KDE Action Restrictions"
  # The launcher's idle slideshow needs the screen lit.
  kset powerdevilrc DimDisplayWhenIdle false AC Display
  kset powerdevilrc TurnOffDisplayWhenIdle false AC Display
  kset powerdevilrc AutoSuspendAction 0 AC SuspendAndShutdown
  # 8 = Shutdown: the case's power button powers off cleanly instead of
  # opening a logout dialog nobody can click.
  kset powerdevilrc PowerButtonAction 8 AC SuspendAndShutdown
  run systemctl mask sleep.target suspend.target hibernate.target \
    hybrid-sleep.target suspend-then-hibernate.target

  info "No session restore, wallet prompts, indexing or tray notifiers"
  # A restored session would reopen whatever ran at shutdown (Steam, a game).
  kset ksmserverrc loginMode emptySession General
  kset kwalletrc Enabled false Wallet
  kset baloofilerc Indexing-Enabled false "Basic Settings"
  kset plasmanotifyrc WhenFullscreen true DoNotDisturb
  local entry
  for entry in org.kde.discover.notifier arch-update-tray limine-snapper-notify \
               limine-restore-notify org.kde.kdeconnect.daemon print-applet \
               baloo_file pam_kwallet_init; do
    hide_autostart "$entry"
  done

  if (( KEEP_SHELL )); then
    info "Keeping plasmashell (--keep-shell)"
  else
    # No panel, desktop or notification popups: behind the launcher there is
    # only a black screen. Plasma 6 starts the shell from a systemd user unit;
    # the autostart override covers sessions booted without systemd.
    info "Turning off plasmashell and the splash screen"
    as_user ln -sfn /dev/null "$CFG/systemd/user/plasma-plasmashell.service"
    hide_autostart org.kde.plasmashell
    # KSplash waits for plasmashell to report ready and would otherwise sit
    # there until its timeout.
    kset ksplashrc Engine none KSplash
    kset ksplashrc Theme None KSplash
  fi
  if (( ${#existing[@]} )); then KDE_BACKUP=$backup; fi
}

step_autologin() {
  detect_dm
  if [[ $DM != sddm && $DM != plasmalogin ]] && command -v sddm >/dev/null; then
    if ask "    The login manager is '${DM:-none}'. Switch to SDDM so autologin can be configured?" Y; then
      run systemctl enable --force sddm.service
      DM=sddm
    fi
  fi
  local conf session
  case $DM in
    plasmalogin) conf=/etc/plasmalogin.conf session=plasma ;;
    # The main file: it wins over everything in sddm.conf.d, and installers
    # write the account of the owner there.
    sddm) conf=/etc/sddm.conf session=plasma.desktop ;;
    *)
      skip "login manager '${DM:-none}' is not SDDM or Plasma Login; set up autologin for $KIOSK_USER by hand"
      return
      ;;
  esac
  command -v kwriteconfig6 >/dev/null || { skip "kwriteconfig6 missing (run step 2)"; return; }
  if [[ -e $conf ]]; then
    run cp -n "$conf" "$conf.sidelauncher.bak"
  else
    # For its mode: kwriteconfig6 makes files that only root can read.
    run install -m 644 /dev/null "$conf"
  fi
  run kwriteconfig6 --file "$conf" --group Autologin --key User "$KIOSK_USER"
  run kwriteconfig6 --file "$conf" --group Autologin --key Session "$session"
  run kwriteconfig6 --file "$conf" --group Autologin --key Relogin true
  # Where older versions of this script put it.
  run rm -f /etc/sddm.conf.d/50-sidelauncher-autologin.conf
  info "$KIOSK_USER now logs in automatically into the Plasma (Wayland) session, and again if the session ends."
}

# append_or_show <top-level key> <block>
append_or_show() {
  if grep -qE "^$1:" "$CONFIG"; then
    warn "$CONFIG already has a '$1:' section; merge this into it by hand:"
    printf '%s\n' "$2" | sed 's/^/        /'
  else
    info "Adding a '$1:' section"
    if (( DRY_RUN )); then printf '%s\n' "$2" | sed 's/^/        /'
    else printf '\n%s\n' "$2" | as_user tee -a "$CONFIG" >/dev/null
    fi
  fi
}

step_config() {
  local appdata="$HOME_DIR/.local/share/$APP_ID" runners="" autostart
  CONFIG="$appdata/config.yaml"
  if [[ -n $PCSX2_PATH || -n $DUCKSTATION_PATH ]]; then
    runners="runners:"
    [[ -n $PCSX2_PATH ]] && runners+=$'\n  pcsx2:\n    appImage: '"$PCSX2_PATH"
    [[ -n $DUCKSTATION_PATH ]] && runners+=$'\n  duckstation:\n    appImage: '"$DUCKSTATION_PATH"
  fi
  autostart=$'autostart:\n  enabled: true'

  if [[ -e $CONFIG ]]; then
    as_user cp "$CONFIG" "$CONFIG.bak-$(date +%Y%m%d-%H%M%S)"
    [[ -n $runners ]] && append_or_show runners "$runners"
    append_or_show autostart "$autostart"
    if grep -qE '^autostart:' "$CONFIG" && grep -qE '^[[:space:]]+enabled:[[:space:]]*false' "$CONFIG"; then
      warn "Until autostart is enabled there, the launcher removes its autostart entry the next time it starts."
    fi
  else
    write_file "$KIOSK_USER" 600 "$CONFIG" "# SideLauncher configuration, created by scripts/setup-machine.sh.
# Every option is documented in config.yaml.example and docs/configuration.md.
# Games are packages in games/ next to this file (docs/game-packages.md).
${runners:+
$runners
}
$autostart"
  fi

  # The launcher writes its own autostart entry, but only once it has run;
  # without this the first autologin would come up without it. Same content
  # as tauri-plugin-autostart's, so the launcher sees nothing to change.
  local entry="$CFG/autostart/SideLauncher.desktop"
  if [[ -z $LAUNCHER_PATH ]]; then
    warn "SideLauncher is not installed yet (step 4), so no autostart entry was written."
  elif [[ ! -e $entry ]]; then
    write_file "$KIOSK_USER" 644 "$entry" "[Desktop Entry]
Type=Application
Version=1.0
Name=SideLauncher
Comment=SideLauncherstartup script
Exec=$LAUNCHER_PATH
StartupNotify=false
Terminal=false"
  fi
}

step_system_updates() {
  case $FAMILY in
    arch|debian|fedora) ;;
    *) skip "supported on Arch, Fedora and Debian/Ubuntu only"; return ;;
  esac
  [[ -z $IMMUTABLE ]] || { skip "$IMMUTABLE: it updates as a whole"; return; }
  if [[ $FAMILY == arch ]]; then
    # checkupdates, which counts the updates without touching pacman's databases.
    local missing
    mapfile -t missing < <(missing_pkgs pacman-contrib fakeroot)
    pkg_install "${missing[@]}"
  fi
  local src
  src="$(dirname "$(realpath -- "$0")")/system-updates.sh"
  if [[ -r $src ]]; then
    run bash "$src" install "$KIOSK_USER"
    return
  fi
  # This script was downloaded on its own.
  local url="https://raw.githubusercontent.com/$LAUNCHER_REPO/master/scripts/system-updates.sh"
  info "Downloading $url"
  if (( DRY_RUN )); then src=/tmp/sidelauncher-system-updates.sh; else src=$(mktemp); fi
  if run curl -fsSL -o "$src" "$url"; then
    run bash "$src" install "$KIOSK_USER"
  else
    skip "download failed; get scripts/system-updates.sh and run: sudo ./system-updates.sh install $KIOSK_USER"
  fi
  run rm -f "$src"
}

# ── main ────────────────────────────────────────────────────────────────────

(( DRY_RUN )) || [[ $EUID -eq 0 ]] || die "run as root: sudo $0 $* (or pass --dry-run)"
for tool in awk sed grep od fold getent runuser install; do
  command -v "$tool" >/dev/null || die "'$tool' is missing; install it first (it is part of every desktop install)"
done
KIOSK_USER=${KIOSK_USER:-${SUDO_USER:-}}
[[ -n $KIOSK_USER ]] || die "name the kiosk user: sudo $0 <user>"
id "$KIOSK_USER" &>/dev/null || die "user '$KIOSK_USER' does not exist (create it first: useradd -m $KIOSK_USER)"
[[ "$(id -u "$KIOSK_USER")" -ne 0 ]] || die "the kiosk user must not be root"
HOME_DIR=$(getent passwd "$KIOSK_USER" | cut -d: -f6)
[[ -d $HOME_DIR ]] || die "home directory $HOME_DIR does not exist"
CFG="$HOME_DIR/.config"
[[ -z $APPIMAGE_SRC || -f $APPIMAGE_SRC ]] || die "$APPIMAGE_SRC is not a file"

LAUNCHER_PATH=""
[[ -x "$HOME_DIR/.local/bin/sidequest-launcher.AppImage" ]] && LAUNCHER_PATH="$HOME_DIR/.local/bin/sidequest-launcher.AppImage"
KDE_BACKUP=""
detect_plasma
detect_dm

printf '%sSideLauncher machine setup%s%s\n' "$BOLD" "$RESET" "$( (( DRY_RUN )) && echo " $DIM(dry run: nothing is changed)$RESET")"
cat <<EOF
Sets up this machine as a cabinet for $KIOSK_USER. Every step is explained and
asked for first (Enter takes the default, q quits):

  1. System check                   6. Screenshot buttons
  2. Required packages              7. KDE Plasma kiosk settings
  3. Optional packages              8. Autologin
  4. SideLauncher                   9. Launcher config.yaml
  5. Steam, PCSX2, DuckStation     10. System updates
EOF

STEP=1
STEP_TITLE="System check"
printf '\n%s[1/%d] System check%s\n' "$BOLD" "$STEPS" "$RESET"
step_check
DONE+=("System check")

run_step "Required packages" \
  "Installs what the launcher needs at runtime that is missing: WebKitGTK 4.1, pactl and a PipeWire/PulseAudio server for volume control, libfuse2 for AppImages, xdg-utils for Steam links, and the window-focus helpers (qdbus, kwriteconfig6, xdotool, wmctrl). Installs KDE Plasma too if it is missing. Also lets $KIOSK_USER read the system journal (group systemd-journal, from the next login), where the launcher finds the cause when its page crashed." \
  step_required

run_step "Optional packages" \
  "Asks about each: xpadneo (Xbox button on Bluetooth Xbox controllers) and side-launcher-cli (installs game packages)." \
  step_optional noask

run_step "SideLauncher" \
  "Installs the SideLauncher AppImage to ~/.local/bin/sidequest-launcher.AppImage for $KIOSK_USER, from ${APPIMAGE_SRC:-the latest $LAUNCHER_REPO release}." \
  step_launcher

run_step "Steam, PCSX2, DuckStation" \
  "Asks about each: Steam from your distribution, and PCSX2 / DuckStation from their official AppImages in ~/.local/bin. Step 9 points config.yaml at the emulators." \
  step_runners noask

run_step "Screenshot buttons" \
  "Makes the Share button of Xbox controllers (xpadneo) and the Print Screen key take SideLauncher screenshots for signed-in players. xpadneo sends Share as the F12 key, which is Steam's screenshot key: a udev rule hides the controller's virtual keyboard from the desktop (the gamepad keeps working) and lets the launcher read it. On KDE Plasma 6, Print Screen is bound to the launcher instead of Spectacle." \
  step_share_button

run_step "KDE Plasma kiosk settings" \
  "For $KIOSK_USER: lets the launcher raise itself over games (focus stealing prevention off), disables screen locking, blanking, sleep, session restore, KWallet, file indexing and tray notifiers, and $( (( KEEP_SHELL )) && echo "keeps the Plasma shell (--keep-shell)" || echo "turns off the panel and desktop (--keep-shell keeps them)"). The current settings are backed up first. Takes effect at the next login." \
  step_kde

run_step "Autologin" \
  "Logs $KIOSK_USER in automatically into the Plasma (Wayland) session at boot, and again if the session ends." \
  step_autologin

run_step "Launcher config.yaml" \
  "Writes ~/.local/share/$APP_ID/config.yaml for $KIOSK_USER: the emulator paths from step 5 and autostart, plus the autostart entry that starts the launcher at login. An existing config is backed up and only missing sections are added." \
  step_config

run_step "System updates" \
  "Lets the launcher install the system's pending updates, when an admin asks for it or on the schedule in config.yaml (systemUpdates, off by default): adds systemd services that download them and install them during a reboot, and a polkit rule that lets $KIOSK_USER start exactly those. Undo with: sudo ./scripts/system-updates.sh uninstall" \
  step_system_updates

# ── summary ─────────────────────────────────────────────────────────────────

printf '\n%sSummary%s\n' "$BOLD" "$RESET"
for s in "${DONE[@]}"; do printf '  %s✓%s %s\n' "$GREEN" "$RESET" "$s"; done
for s in "${SKIPPED[@]}"; do printf '  %s-%s %s\n' "$DIM" "$RESET" "$s"; done
cat <<EOF

Next:
  - Reboot. Plasma settings and autologin apply from the next login.
  - Steam: sign in once by hand and apply the settings in docs/getting-started.md §5.
  - PCSX2 / DuckStation: run each once as $KIOSK_USER for the setup wizard and BIOS.
  - Games: side-launcher-cli install <game>.zip, as $KIOSK_USER.
EOF
if [[ -n $KDE_BACKUP ]]; then
  cat <<EOF
  - Undo the Plasma settings: restore $KDE_BACKUP,
    delete $CFG/systemd/user/plasma-plasmashell.service and the Hidden=true
    entries in $CFG/autostart/, then
    systemctl unmask sleep.target suspend.target hibernate.target hybrid-sleep.target suspend-then-hibernate.target
EOF
fi
