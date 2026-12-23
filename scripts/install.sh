#!/bin/sh

# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# Installs gasho-senju on a desktop (macOS on Apple silicon, Linux on x86_64), registers it with a Gasho server, and
# keeps it running there:
#
#   curl -fsSL https://gasho.4rtofl.org/senju/install.sh | sh -s -- --server URL --code CODE [--name NAME]
#
# The code may be given in GASHO_SENJU_CODE instead of --code, and is then in no program's arguments:
#
#   curl -fsSL https://gasho.4rtofl.org/senju/install.sh | GASHO_SENJU_CODE=CODE sh -s -- --server URL [--name NAME]
#
# Without --server and a code, it updates a gasho-senju registered before (GASHO_SENJU_CONFIG, else
# ~/.config/gasho/senju.json), which keeps its registration.
#
# It downloads the release of this machine into a temporary folder, checks its SHA-256, unpacks it and registers with
# its gasho-senju: only then does it stop the gasho-senju running and put the new one in its place. When the new one
# cannot be put there, the one before goes on running.
#
#   macOS  Gasho Senju.app in /Applications, opened by LaunchServices (open -a): started from here instead, macOS would
#          give the screen recording's and the accessibility's permissions to this shell. A LaunchAgent
#          (~/Library/LaunchAgents/org.4rtofl.gasho-senju.login.plist) opens it the same way at each login.
#   Linux  gasho-senju in ~/.local/bin, started in this desktop session when there is one (DISPLAY, WAYLAND_DISPLAY),
#          and by the desktop at each login (the XDG autostart: ~/.config/autostart/local.gasho.senju.desktop).
#
# The release writes its version and the SHA-256 of each archive below (scripts/pack.ts). GASHO_SENJU_RELEASES changes
# where it downloads from (<GASHO_SENJU_RELEASES>/<version>/<file>), and GASHO_SENJU_APPLICATIONS the folder of the app
# on macOS: to try a release from elsewhere.
#
# Beside what POSIX sh has, it uses curl, uname, mktemp, pkill, pgrep and sha256sum (shasum -a 256 on macOS), with tar
# on Linux, and ditto and open on macOS.
set -eu

VERSION="@VERSION@"
SHA256_DARWIN_ARM64="@SHA256_DARWIN_ARM64@"
SHA256_LINUX_X64="@SHA256_LINUX_X64@"
RELEASES="${GASHO_SENJU_RELEASES:-https://gasho.4rtofl.org/senju}"
APPLICATIONS="${GASHO_SENJU_APPLICATIONS:-/Applications}"
APP="Gasho Senju.app"
AGENT="org.4rtofl.gasho-senju.login"
# gasho-senju's app ID on Linux (wayland/src/lib.rs): the portals know it by its .desktop file of that name.
APP_ID="local.gasho.senju"
USAGE="usage: curl -fsSL https://gasho.4rtofl.org/senju/install.sh | sh -s -- [--server <url> --code <code> [--name <name>]]
  GASHO_SENJU_CODE gives the code too: curl ... | GASHO_SENJU_CODE=<code> sh -s -- --server <url>"

say() {
  printf '%s\n' "$*"
}

fail() {
  printf 'gasho-senju install.sh: %s\n' "$*" >&2
  exit 1
}

usage() {
  printf 'gasho-senju install.sh: %s\n%s\n' "$1" "$USAGE" >&2
  exit 1
}

# This machine as a release names it.
platform() {
  os=$(uname -s)
  arch=$(uname -m)
  # A shell under Rosetta on Apple silicon says x86_64.
  if [ "$os" = Darwin ] && [ "$arch" = x86_64 ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then
    arch=arm64
  fi
  case "$os-$arch" in
    Darwin-arm64 | Darwin-aarch64) echo darwin-arm64 ;;
    Linux-x86_64 | Linux-amd64) echo linux-x64 ;;
    *) fail "gasho-senju has no release for this machine ($os $arch); it runs on macOS (Apple silicon) and Linux (x86_64). For Windows, see https://github.com/4rtofl/Gasho.Senju#windows" ;;
  esac
}

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d ' ' -f 1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d ' ' -f 1
  else
    fail "neither sha256sum nor shasum is installed, so the download cannot be checked"
  fi
}

# Stops the gasho-senju running (the one being replaced), and waits for it to end. Only this user's: another user's
# cannot be stopped from here, and pgrep would find it for as long as it runs.
stop_running() {
  uid=$(id -u)
  pkill -U "$uid" -x gasho-senju 2>/dev/null || true
  i=0
  while pgrep -U "$uid" -x gasho-senju >/dev/null 2>&1; do
    i=$((i + 1))
    [ "$i" -le 10 ] || fail "gasho-senju is still running after 10 seconds: end it, and run install.sh again"
    sleep 1
  done
}

# macOS: opens the app of before again, stopped to be replaced, when it could not be.
reopen() {
  if open -a "$APPLICATIONS/$APP" </dev/null; then
    say "opened the $APP of before again"
  else
    say "could not open the $APP of before again: open it yourself"
  fi
}

# macOS: the app in $APPLICATIONS, opened now and at each login by LaunchServices.
install_mac() {
  stop_running
  if [ -e "$APPLICATIONS/$APP" ] && ! mv "$APPLICATIONS/$APP" "$tmp/before.app"; then
    reopen
    fail "could not move $APPLICATIONS/$APP away to replace it"
  fi
  if ! mv "$tmp/release/$APP" "$APPLICATIONS/$APP"; then
    # A part of the new one may be there: the one before would be moved into it.
    rm -rf "${APPLICATIONS:?}/$APP"
    if [ -e "$tmp/before.app" ]; then
      mv "$tmp/before.app" "$APPLICATIONS/$APP"
      reopen
    fi
    fail "could not put $APP in $APPLICATIONS"
  fi
  say "put gasho-senju $VERSION in $APPLICATIONS/$APP"

  # Before its start at each login is written: if that fails, it runs all the same.
  if open -a "$APPLICATIONS/$APP" </dev/null; then
    say "opened $APP"
  else
    say "could not open $APP now (is anyone logged in to this Mac's desktop?): it opens the next time you log in"
  fi
  say "The first time it opens, macOS asks to allow its screen recording and accessibility. Allow both in System Settings > Privacy & Security, then end gasho-senju from its mark in the menu bar and open it again (open -a \"Gasho Senju\")."

  agents="$HOME/Library/LaunchAgents"
  mkdir -p "$agents" && cat >"$agents/$AGENT.plist" <<EOF || fail "could not write $agents/$AGENT.plist, so gasho-senju does not start at the next login"
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>$AGENT</string>
  <key>ProgramArguments</key>
  <array>
    <string>/usr/bin/open</string>
    <string>-a</string>
    <string>$APPLICATIONS/$APP</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
</dict>
</plist>
EOF
  say "it opens at each login ($agents/$AGENT.plist)"
}

# Linux: the program in ~/.local/bin, started now in this desktop session and by the desktop at each login.
install_linux() {
  bin="$HOME/.local/bin"
  # Written beside the one running, which is stopped only then: what is left to do is to rename it.
  new="$bin/gasho-senju.new"
  { mkdir -p "$bin" && cp "$program" "$new" && chmod 755 "$new"; } || fail "could not write $new, so the gasho-senju here was left as it was"
  stop_running
  mv -f "$new" "$bin/gasho-senju"
  say "put gasho-senju $VERSION in $bin/gasho-senju"

  # Before its start at each login is written: if that fails, it runs all the same.
  if [ -n "${WAYLAND_DISPLAY:-}" ] || [ -n "${DISPLAY:-}" ]; then
    # In a session of its own, so that it stays when this shell ends.
    if command -v setsid >/dev/null 2>&1; then
      setsid "$bin/gasho-senju" run </dev/null >/dev/null 2>&1 &
    else
      nohup "$bin/gasho-senju" run </dev/null >/dev/null 2>&1 &
    fi
    say "started gasho-senju in this desktop session. On Wayland, the desktop asks you once whether it may see and use the screen. If it does not connect, run $bin/gasho-senju run in a terminal of the desktop to see why"
  else
    say "no desktop session here (neither DISPLAY nor WAYLAND_DISPLAY is set): gasho-senju starts the next time you log in to the desktop"
  fi

  autostart="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"
  mkdir -p "$autostart" && cat >"$autostart/$APP_ID.desktop" <<EOF || fail "could not write $autostart/$APP_ID.desktop, so gasho-senju does not start at the next login"
[Desktop Entry]
Type=Application
Name=Gasho Senju
Comment=Shows this desktop's screens to Gasho's sessions and sends them their input
Exec="$bin/gasho-senju" run
Icon=preferences-desktop-remote-desktop
Terminal=false
NoDisplay=true
X-GNOME-Autostart-enabled=true
EOF
  say "the desktop starts it at each login ($autostart/$APP_ID.desktop)"
}

main() {
  case "$VERSION" in
    @*) fail "this is the template of install.sh; a release writes its version into it (scripts/pack.ts)" ;;
  esac
  server=""
  # Taken out of the environment: of the programs run here, only gasho-senju register is given it.
  code="${GASHO_SENJU_CODE:-}"
  unset GASHO_SENJU_CODE
  name=""
  named=0
  while [ $# -gt 0 ]; do
    case "$1" in
      --server | --code | --name)
        [ $# -ge 2 ] || usage "$1 needs a value"
        case "$1" in
          --server) server=$2 ;;
          --code) code=$2 ;;
          --name) name=$2 named=1 ;;
        esac
        shift 2
        ;;
      -h | --help)
        say "$USAGE"
        exit 0
        ;;
      *) usage "$1 is not an option of install.sh" ;;
    esac
  done
  if { [ -n "$server" ] && [ -z "$code" ]; } || { [ -z "$server" ] && [ -n "$code" ]; }; then
    usage "give both --server and a code (--code or GASHO_SENJU_CODE), or neither"
  fi
  [ -n "$server" ] || [ "$named" = 0 ] || usage "--name goes with --server and a code"

  p=$(platform)
  case "$p" in
    darwin-arm64) want=$SHA256_DARWIN_ARM64 file="gasho-senju-$p.zip" ;;
    linux-x64) want=$SHA256_LINUX_X64 file="gasho-senju-$p.tar.gz" ;;
  esac
  case "$want" in
    "" | @*) fail "gasho-senju $VERSION has no release for $p" ;;
  esac
  if [ -z "$server" ]; then
    config="${GASHO_SENJU_CONFIG:-$HOME/.config/gasho/senju.json}"
    [ -f "$config" ] || fail "gasho-senju is not registered on this machine ($config is not there): give --server and --code (a code from the devices screen of Gasho)"
  fi
  for tool in curl mktemp pkill pgrep; do
    command -v "$tool" >/dev/null 2>&1 || fail "$tool is not installed"
  done
  if [ "$p" = darwin-arm64 ]; then
    for tool in ditto open; do
      command -v "$tool" >/dev/null 2>&1 || fail "$tool is not installed"
    done
    [ -d "$APPLICATIONS" ] && [ -w "$APPLICATIONS" ] || fail "cannot write to $APPLICATIONS: run install.sh as a user who can (an administrator of this Mac)"
  else
    command -v tar >/dev/null 2>&1 || fail "tar is not installed"
  fi

  url="${RELEASES%/}/$VERSION/$file"
  tmp=$(mktemp -d "${TMPDIR:-/tmp}/gasho-senju.XXXXXX")
  # What install_linux writes beside the program goes too, unless it was put in its place.
  new=""
  trap 'rm -rf "$tmp" ${new:+"$new"}' EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM

  say "downloading gasho-senju $VERSION for $p from $url"
  curl -fsSL -o "$tmp/$file" "$url" || fail "could not download $url"
  got=$(sha256 "$tmp/$file")
  if [ "$got" != "$want" ]; then
    fail "$file has SHA-256 $got, not $want: it is not the release of gasho-senju $VERSION, so nothing was changed"
  fi
  say "checked its SHA-256 ($want)"
  mkdir "$tmp/release"
  if [ "$p" = darwin-arm64 ]; then
    # ditto keeps the app as it was signed.
    ditto -x -k "$tmp/$file" "$tmp/release" || fail "could not unpack $file"
    program="$tmp/release/$APP/Contents/MacOS/gasho-senju"
  else
    tar -xzf "$tmp/$file" -C "$tmp/release" || fail "could not unpack $file"
    program="$tmp/release/gasho-senju"
  fi
  [ -x "$program" ] || fail "$file has no gasho-senju"
  # Before anything changes: without PipeWire's library or a glibc as new as 2.35, it cannot start (the loader says why).
  if [ "$p" = linux-x64 ] && ! "$program" version >/dev/null </dev/null; then
    fail "gasho-senju $VERSION cannot start on this machine: it needs glibc 2.35 or later and PipeWire's library (libpipewire-0.3.so.0; https://github.com/4rtofl/Gasho.Senju#linux), so nothing was changed"
  fi

  # Not from this script's stdin (curl … | sh reads the script from it).
  if [ -n "$server" ]; then
    if [ "$named" = 1 ]; then
      GASHO_SENJU_CODE="$code" "$program" register --server "$server" --name "$name" </dev/null || fail "could not register gasho-senju with $server, so nothing was changed"
    else
      GASHO_SENJU_CODE="$code" "$program" register --server "$server" </dev/null || fail "could not register gasho-senju with $server, so nothing was changed"
    fi
    say "registered gasho-senju with $server"
  fi

  case "$p" in
    darwin-arm64) install_mac ;;
    linux-x64) install_linux ;;
  esac
}

# All of it is read before any of it runs: a download cut short runs nothing.
main "$@"
