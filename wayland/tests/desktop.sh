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
# The first consent (the RemoteDesktop portal's question) is a person's on a real machine. The test gives it itself,
# in this desktop only (senju/tests/wayland.rs).
set -eu
desktop=$1
shift

export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-$(mktemp -d /tmp/gasho-senju-wayland.XXXXXX)}"
chmod 0700 "$XDG_RUNTIME_DIR"
export HOME="${GASHO_SENJU_TEST_HOME:-$XDG_RUNTIME_DIR/home}"
mkdir -p "$HOME"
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
    # kwin gives its restricted interfaces (the screencast's, the fake input's) to the programs whose .desktop file asks
    # for them (KDE's portal), found in the KService database: built before kwin starts.
    # The database lists the applications of the menu: one that has them all.
    mkdir -p "$XDG_CONFIG_HOME/menus"
    cat >"$XDG_CONFIG_HOME/menus/applications.menu" <<'MENU'
<!DOCTYPE Menu PUBLIC "-//freedesktop//DTD Menu 1.0//EN" "http://www.freedesktop.org/standards/menu-spec/1.0/menu.dtd">
<Menu><Name>Applications</Name><DefaultAppDirs/><Include><All/></Include></Menu>
MENU
    kbuildsycoca6 --noincremental >>"$log" 2>&1 || true
    # kwin's screencast renders with OpenGL, on a DRM device: none, and the portal finds no screencast.
    [ -n "$(ls /dev/dri 2>/dev/null)" ] ||
        { echo "desktop.sh: KDE's desktop needs a DRM device (/dev/dri), for kwin's screencast" >&2; exit 1; }
    # kwin_wayland carries a file capability (CAP_SYS_NICE) a container does not allow: a copy goes without it.
    cp "$(command -v kwin_wayland)" "$XDG_RUNTIME_DIR/kwin_wayland"
    env -u WAYLAND_DISPLAY QT_LOGGING_RULES="${GASHO_SENJU_KWIN_LOG:-}" "$XDG_RUNTIME_DIR/kwin_wayland" --virtual --width 1440 --height 900 --no-lockscreen --socket "$WAYLAND_DISPLAY" >>"$log" 2>&1 &
    started $!
    wait_for "$WAYLAND_DISPLAY"
    ;;
gnome)
    mutter --headless --virtual-monitor 1440x900 --wayland-display "$WAYLAND_DISPLAY" --no-x11 >>"$log" 2>&1 &
    started $!
    wait_for "$WAYLAND_DISPLAY"
    ;;
esac
# The session bus starts the portals when they are asked for (the compositor asks for them as it starts): until the
# RemoteDesktop portal is there.
i=0
until gdbus introspect --session --dest org.freedesktop.portal.Desktop --object-path /org/freedesktop/portal/desktop \
    2>/dev/null | grep -q "interface org.freedesktop.portal.RemoteDesktop"; do
    i=$((i + 1))
    [ $i -gt 100 ] && { echo "desktop.sh: the RemoteDesktop portal did not come; $log:" >&2; tail -50 "$log" >&2; exit 1; }
    sleep 0.2
done

export GASHO_SENJU_TEST_WAYLAND="$WAYLAND_DISPLAY" GASHO_SENJU_TEST_DESKTOP="$desktop"
# A failure shows what the desktop said.
"$@" || {
    status=$?
    echo "desktop.sh: the command failed ($status); the end of $log:" >&2
    tail -80 "$log" >&2
    echo "desktop.sh: what the desktop said of its rendering:" >&2
    grep -iE "egl|gbm|drm|opengl|composit|render|dri|mesa|libGL" "$log" | head -80 >&2 || true
    exit $status
}
