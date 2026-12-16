#!/bin/sh
# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# A Wayland desktop of its own for the Wayland test, in a container or CI only (never on a machine a person uses): a
# session bus, PipeWire, the compositor (KDE: kwin_wayland --virtual; GNOME: mutter --headless) and the portals. Then
# it runs the command given, with GASHO_SENJU_TEST_WAYLAND naming the desktop's Wayland display.
#
#   wayland/tests/desktop.sh kde|gnome <command>...
#
# The first consent (the RemoteDesktop portal's question) is a person's on a real machine. Here, for the test only, it
# is given beforehand: KDE reads it from the permission store (kde-authorized / remote-desktop, Plasma 6.1 and later).
set -eu
desktop=$1
shift
here=$(cd "$(dirname "$0")" && pwd)

export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-$(mktemp -d /tmp/gasho-senju-wayland.XXXXXX)}"
chmod 0700 "$XDG_RUNTIME_DIR"
export HOME="${GASHO_SENJU_TEST_HOME:-$XDG_RUNTIME_DIR/home}"
mkdir -p "$HOME/.local/share/applications"
export XDG_DATA_HOME="$HOME/.local/share" XDG_CONFIG_HOME="$HOME/.config" XDG_STATE_HOME="$HOME/.local/state"
export WAYLAND_DISPLAY=gasho-senju-test
export LIBGL_ALWAYS_SOFTWARE=1 LANG=C.UTF-8 XDG_SESSION_TYPE=wayland
# What the session bus starts (the portals) has the environment it was started with.
case $desktop in
kde) export XDG_CURRENT_DESKTOP=KDE ;;
gnome) export XDG_CURRENT_DESKTOP=GNOME ;;
*)
    echo "desktop.sh: kde or gnome, not $desktop" >&2
    exit 2
    ;;
esac
unset DISPLAY
log="$XDG_RUNTIME_DIR/desktop.log"
: >"$log"

# The app ID the portals know gasho-senju by.
cp "$here/../local.gasho.senju.desktop" "$XDG_DATA_HOME/applications/"

wait_for() {
    i=0
    until [ -e "$XDG_RUNTIME_DIR/$1" ]; do
        i=$((i + 1))
        [ $i -gt 400 ] && { echo "desktop.sh: $1 did not come; $log:" >&2; tail -50 "$log" >&2; exit 1; }
        sleep 0.1
    done
}

pids=""
started() { pids="$pids $1"; }
cleanup() { for p in $pids; do kill "$p" 2>/dev/null || true; done; }
trap cleanup EXIT INT TERM

dbus-daemon --session --nofork --nopidfile --address="unix:path=$XDG_RUNTIME_DIR/bus" >>"$log" 2>&1 &
started $!
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
wait_for bus
pipewire >>"$log" 2>&1 & started $!
sleep 0.5
wireplumber >>"$log" 2>&1 & started $!


case $desktop in
kde)
    # kwin_wayland carries a file capability (CAP_SYS_NICE) a container does not allow: a copy goes without it.
    cp "$(command -v kwin_wayland)" "$XDG_RUNTIME_DIR/kwin_wayland"
    env -u WAYLAND_DISPLAY "$XDG_RUNTIME_DIR/kwin_wayland" --virtual --width 1440 --height 900 --no-lockscreen --socket "$WAYLAND_DISPLAY" >>"$log" 2>&1 &
    started $!
    wait_for "$WAYLAND_DISPLAY"
    # The consent, given beforehand (for the test only).
    gdbus call --session --dest org.freedesktop.impl.portal.PermissionStore \
        --object-path /org/freedesktop/impl/portal/PermissionStore \
        --method org.freedesktop.impl.portal.PermissionStore.SetPermission \
        kde-authorized true remote-desktop local.gasho.senju "['yes']" >>"$log" 2>&1
    /usr/lib/x86_64-linux-gnu/libexec/xdg-desktop-portal-kde >>"$log" 2>&1 & started $!
    ;;
gnome)
    mutter --headless --virtual-monitor 1440x900 --wayland-display "$WAYLAND_DISPLAY" --no-x11 >>"$log" 2>&1 &
    started $!
    wait_for "$WAYLAND_DISPLAY"
    /usr/libexec/xdg-desktop-portal-gnome >>"$log" 2>&1 & started $!
    ;;
esac
/usr/libexec/xdg-desktop-portal >>"$log" 2>&1 & started $!
sleep 1

export GASHO_SENJU_TEST_WAYLAND="$WAYLAND_DISPLAY" GASHO_SENJU_TEST_DESKTOP="$desktop"
"$@"
