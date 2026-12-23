#!/usr/bin/env bash
# SideLauncher system updates: the part that needs root.
#
# The launcher runs as an unprivileged kiosk user. It counts the pending
# updates itself, but installing them takes root: this script installs itself
# as a few fixed systemd services, and a polkit rule that lets the kiosk user
# start two of them. They take no arguments, so all the launcher (or somebody
# who got into it) can do is "install the distro's own pending updates".
# See docs/system-updates.md.
#
#   sudo ./system-updates.sh install <user>   set it up for the kiosk user
#   sudo ./system-updates.sh uninstall        remove it again
#
# Run by the services:
#   download   fetch the pending updates, changing nothing else
#   apply      reboot into the installation of what was downloaded
#   offline    install it, with nothing else running (systemd's
#              system-update.target, see systemd.offline-updates(7)), and
#              reboot back into the normal system
#
# Supports pacman (Arch, CachyOS), dnf (Fedora) and apt (Debian, Ubuntu).

set -Eeuo pipefail
export LC_ALL=C
# For the packages' own scripts: a service has no HOME, and nobody to ask.
export HOME=/root DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1

HELPER=/usr/local/libexec/sidelauncher-system-updates
UNIT_DIR=/etc/systemd/system
RULE=/etc/polkit-1/rules.d/50-sidelauncher-system-updates.rules
UNITS=(sidelauncher-update-download.service sidelauncher-update-apply.service sidelauncher-update-offline.service)

STATE_DIR=/var/lib/sidelauncher
STATE=$STATE_DIR/system-update.state
LOG=$STATE_DIR/system-update.log
LINK=/system-update
PACMAN_DB=$STATE_DIR/pacman-db

die() { echo "error: $*" >&2; exit 1; }

family() {
  local ID="" ID_LIKE=""
  # shellcheck disable=SC1091
  [[ ! -r /etc/os-release ]] || . /etc/os-release
  # An image is replaced as a whole; there are no packages to upgrade.
  if [[ -e /run/ostree-booted || $ID == steamos ]]; then echo unsupported; return; fi
  case " $ID $ID_LIKE " in
    *" arch "*) echo arch ;;
    *" debian "*|*" ubuntu "*) echo debian ;;
    *" fedora "*) echo fedora ;;
    *) echo unsupported ;;
  esac
}

# ── state, read by the launcher ─────────────────────────────────────────────

# One `key=value` per line, replaced atomically.
PHASE="" STARTED="" FINISHED="" PACKAGES="" ERROR="" WARNING=""

load_state() {
  local key value
  [[ -r $STATE ]] || return 0
  while IFS='=' read -r key value; do
    case $key in
      started) STARTED=$value ;;
      packages) PACKAGES=$value ;;
      phase) PHASE=$value ;;
    esac
  done <"$STATE"
}

save_state() {
  PHASE=$1
  printf 'phase=%s\nstarted=%s\nfinished=%s\npackages=%s\nerror=%s\nwarning=%s\n' \
    "$PHASE" "$STARTED" "$FINISHED" "$PACKAGES" "$ERROR" "$WARNING" >"$STATE.tmp"
  chmod 644 "$STATE.tmp"
  sync "$STATE.tmp"
  mv -f "$STATE.tmp" "$STATE"
}

one_line() { tr '\n' ' ' | tr -cd '[:print:]' | cut -c1-600; }

# What the package manager complained about, or its last words.
error_from_log() {
  local lines
  lines=$(grep -aE '^(error|E|Error|Failed|dpkg: error|warning: .*fail)' "$LOG" | tail -n 4) || true
  [[ -n $lines ]] || lines=$(grep -av '^[[:space:]]*$' "$LOG" | tail -n 2) || true
  one_line <<<"${lines:-the update failed without a message}"
}

fail() { ERROR=$(one_line <<<"$*"); echo "error: $*"; exit 1; }

# ── download ────────────────────────────────────────────────────────────────

real_db() { local db; db=$(pacman-conf DBPath); echo "${db%/}"; }

# The databases are refreshed in a copy of our own: refreshing pacman's, then
# not upgrading for days, would turn the next `pacman -S foo` into a partial
# upgrade.
download_arch() {
  local db keyrings
  db=$(real_db)
  mkdir -p "$PACMAN_DB"
  ln -sfn "$db/local" "$PACMAN_DB/local"
  rm -f "$PACMAN_DB/db.lck"
  local pacman=(pacman --dbpath "$PACMAN_DB" --noconfirm)
  "${pacman[@]}" -Sy
  PACKAGES=$("${pacman[@]}" -Su --print --print-format '%n' | wc -l)
  (( PACKAGES )) || return 0
  # Packages signed with a key newer than the installed keyring would be
  # refused, so the keyrings go first (they depend on nothing that matters).
  # Our copy is for reading and downloading only: installing through it makes
  # pacman replace the `local` link with a directory, which splits the real
  # database. Hence -U with the downloaded (and verified) files.
  mapfile -t keyrings < <(pacman --dbpath "$PACMAN_DB" -Quq | grep -E '^[a-z0-9-]+-keyring$' || true)
  if (( ${#keyrings[@]} )); then
    "${pacman[@]}" -Sw "${keyrings[@]}"
    mapfile -t keyrings < <("${pacman[@]}" -S --print --print-format '%l' "${keyrings[@]}" | sed -n 's|^file://||p')
    (( ${#keyrings[@]} )) || fail "the downloaded keyring packages were not found"
    # A lock no pacman holds open is a leftover of a crash or power cut.
    if [[ -e $db/db.lck ]] && command -v fuser >/dev/null && ! fuser -s "$db/db.lck"; then
      rm -f "$db/db.lck"
    fi
    pacman -U --noconfirm --needed "${keyrings[@]}"
  fi
  "${pacman[@]}" -Suw
}

# Counted with `wc`: `grep -c` also fails when there is nothing to count, and
# ignoring that hides a package manager that can't reach its mirrors.
download_fedora() {
  PACKAGES=$(dnf -q repoquery --refresh --upgrades --queryformat '%{name}.%{arch}\n' | sort -u | sed '/^$/d' | wc -l)
  (( PACKAGES )) || return 0
  dnf -y upgrade --downloadonly
}

# `--with-new-pkgs`: a new kernel is a new package. Nothing is ever removed.
APT=(apt-get -y -o DPkg::Lock::Timeout=600 -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold)

# Finishes what a power cut interrupted: apt refuses to work before that.
configure_debian() { dpkg --configure -a --force-confdef --force-confold; }

download_debian() {
  # `check` waits for another package manager to finish, which dpkg doesn't.
  "${APT[@]}" check 2>/dev/null || configure_debian
  # By default, a mirror that can't be reached is only a warning.
  "${APT[@]}" -o APT::Update::Error-Mode=any update
  PACKAGES=$("${APT[@]}" -s upgrade --with-new-pkgs | sed -n '/^Inst /p' | wc -l)
  (( PACKAGES )) || return 0
  "${APT[@]}" --download-only upgrade --with-new-pkgs
}

download_done() {
  local code=$?
  trap - EXIT
  FINISHED=$(date +%s)
  if (( code )); then
    [[ -n $ERROR ]] || ERROR=$(error_from_log)
    save_state failed
  elif (( PACKAGES )); then
    save_state ready
  else
    save_state none
  fi
  exit "$code"
}

cmd_download() {
  STARTED=$(date +%s) PACKAGES=0
  save_state downloading
  exec >"$LOG" 2>&1 </dev/null
  chmod 644 "$LOG"
  trap download_done EXIT
  "download_$(family)"
}

# ── apply: reboot into the installation ─────────────────────────────────────

cmd_apply() {
  load_state
  [[ $PHASE == ready ]] || die "nothing is downloaded (phase: ${PHASE:-none})"
  if [[ -e $LINK || -L $LINK ]] && [[ $(readlink "$LINK") != "$STATE_DIR" ]]; then
    FINISHED=$(date +%s)
    ERROR="another offline update is pending ($LINK)"
    save_state failed
    die "$ERROR"
  fi
  save_state installing
  ln -sfn "$STATE_DIR" "$LINK"
  sync
  systemctl --no-block reboot
}

# ── offline: install, in system-update.target ───────────────────────────────

offline_arch() {
  local db
  db=$(real_db)
  # Nothing else runs here, so a lock is a leftover of a crash or power cut.
  rm -f "$db/db.lck"
  # The upgrade to what was downloaded. If it fails, pacman's own lists go back
  # to what they were: newer ones would make the next `pacman -S` a partial
  # upgrade.
  local old=$STATE_DIR/pacman-sync.old
  rm -rf "$old"
  mkdir -p "$db/sync"
  cp -a "$db/sync" "$old"
  cp --preserve=timestamps "$PACMAN_DB"/sync/* "$db/sync/"
  if ! pacman -Su --noconfirm; then
    rm -rf "$db/sync"
    mv "$old" "$db/sync"
    return 1
  fi
  # Unless somebody has refreshed them since the download.
  cp -a --update "$old/." "$db/sync/"
  rm -rf "$old"
  if command -v paccache >/dev/null; then paccache -rq || true; fi
}

offline_fedora() { dnf -y --cacheonly upgrade; }

offline_debian() {
  configure_debian
  "${APT[@]}" --no-download upgrade --with-new-pkgs
  apt-get -y autoclean || true
}

# A kernel update whose DKMS build failed (NVIDIA, xpadneo) is not an error to
# any package manager, but the next boot lacks the driver.
dkms_problems() {
  local dir kernel module missing=""
  command -v dkms >/dev/null || return 0
  for dir in /usr/lib/modules/*/; do
    kernel=$(basename "$dir")
    [[ $dir -nt $STATE_DIR/.offline-started && -e $dir/kernel ]] || continue
    while IFS= read -r module; do
      [[ $(dkms status "$module" -k "$kernel" 2>/dev/null) == *installed* ]] || missing+=" $module for $kernel;"
    done < <(dkms status 2>/dev/null | sed -E 's/[,:].*//' | sort -u)
  done
  [[ -z $missing ]] || echo "drivers not built:$missing"
}

offline_done() {
  local code=$?
  trap - EXIT
  FINISHED=$(date +%s)
  if (( code )); then
    [[ -n $ERROR ]] || ERROR=$(error_from_log)
    save_state failed
  else
    WARNING=$(dkms_problems | one_line) || true
    save_state "done"
  fi
  sync
  systemctl --no-block reboot
  exit "$code"
}

say() {
  echo "SideLauncher: $*" >/dev/console 2>/dev/null || true
  plymouth display-message --text="$*" 2>/dev/null || true
}

cmd_offline() {
  # Somebody else's offline update: leave it, and the reboot, to them.
  [[ $(readlink "$LINK" 2>/dev/null) == "$STATE_DIR" ]] || exit 0
  # First of all, so a crash from here on boots the normal system.
  rm -f "$LINK"
  load_state
  save_state installing
  touch "$STATE_DIR/.offline-started"
  exec >>"$LOG" 2>&1 </dev/null
  trap offline_done EXIT
  plymouth change-mode --updates || true
  say "Installing system updates. Do not turn the machine off."
  "offline_$(family)"
}

# ── install / uninstall ─────────────────────────────────────────────────────

cmd_install() {
  local user=${1:-}
  [[ -n $user ]] || die "name the kiosk user: $0 install <user>"
  id "$user" &>/dev/null || die "user '$user' does not exist"
  # It ends up in a polkit rule, so nothing that needs quoting there.
  [[ $user =~ ^[A-Za-z0-9._-]+$ ]] || die "unsupported user name '$user'"
  [[ $(family) != unsupported ]] || die "this distribution is not supported (Arch, Fedora and Debian families only)"
  [[ -d /etc/polkit-1 ]] || die "polkit is not installed"

  [[ $(realpath -- "$0") == "$HELPER" ]] || install -D -o root -g root -m 755 -- "$0" "$HELPER"
  install -d -o root -g root -m 755 "$STATE_DIR"

  cat >"$UNIT_DIR/sidelauncher-update-download.service" <<EOF
# Written by SideLauncher system-updates.sh.
[Unit]
Description=Download system updates for SideLauncher
Wants=network-online.target
After=network-online.target

[Service]
Type=oneshot
ExecStart=$HELPER download
Nice=19
IOSchedulingClass=idle
TimeoutStartSec=3h
EOF
  cat >"$UNIT_DIR/sidelauncher-update-apply.service" <<EOF
# Written by SideLauncher system-updates.sh.
[Unit]
Description=Reboot to install the system updates SideLauncher downloaded

[Service]
Type=oneshot
ExecStart=$HELPER apply
EOF
  cat >"$UNIT_DIR/sidelauncher-update-offline.service" <<EOF
# Written by SideLauncher system-updates.sh.
[Unit]
Description=Install the system updates SideLauncher downloaded
Documentation=man:systemd.offline-updates(7)
ConditionPathIsSymbolicLink=$LINK
DefaultDependencies=no
Requires=sysinit.target
Wants=dbus.socket
After=sysinit.target system-update-pre.target dbus.socket
Before=shutdown.target system-update.target
Conflicts=shutdown.target
FailureAction=reboot

[Service]
Type=oneshot
ExecStart=$HELPER offline
TimeoutStartSec=3h

[Install]
WantedBy=system-update.target
EOF

  install -d -m 755 "$(dirname "$RULE")"
  cat >"$RULE" <<EOF
// Written by SideLauncher system-updates.sh: the kiosk user may start the
// services that download the pending system updates and reboot to install them.
polkit.addRule(function (action, subject) {
  if (action.id == "org.freedesktop.systemd1.manage-units" &&
      subject.user == "$user" &&
      action.lookup("verb") == "start" &&
      (action.lookup("unit") == "sidelauncher-update-download.service" ||
       action.lookup("unit") == "sidelauncher-update-apply.service")) {
    return polkit.Result.YES;
  }
});
EOF
  chmod 644 "$RULE" "${UNITS[@]/#/$UNIT_DIR/}"
  if command -v restorecon >/dev/null; then restorecon -F "$HELPER" "$RULE" "${UNITS[@]/#/$UNIT_DIR/}" || true; fi
  systemctl daemon-reload
  systemctl enable sidelauncher-update-offline.service
  echo "System updates are set up: $user can start them from SideLauncher."
}

cmd_uninstall() {
  systemctl disable sidelauncher-update-offline.service 2>/dev/null || true
  [[ $(readlink "$LINK" 2>/dev/null) != "$STATE_DIR" ]] || rm -f "$LINK"
  rm -f "${UNITS[@]/#/$UNIT_DIR/}" "$RULE" "$HELPER"
  rm -rf "$STATE_DIR"
  systemctl daemon-reload
  echo "System updates are removed from this machine."
}

# ── main ──────────────────────────────────────────────────────────────────────

case "${1:-}" in
  install|uninstall|download|apply|offline)
    [[ $EUID -eq 0 ]] || die "run as root: sudo $0 $*"
    "cmd_$1" "${@:2}"
    ;;
  *)
    sed -n '2,/^$/p' "$0" | sed 's/^# \{0,1\}//'
    [[ ${1:-} == -h || ${1:-} == --help ]] || exit 1
    ;;
esac
