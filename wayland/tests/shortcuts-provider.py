#!/usr/bin/python3 -I
# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

"""GNOME's GlobalShortcuts portal asks GNOME Settings (org.gnome.Settings.GlobalShortcutsProvider) to show the person
the shortcuts an app asks for, and takes those they choose. In the Wayland test's desktop only (desktop.sh), this
stands in for it, as a person who takes the shortcuts as asked. On a real machine, the person answers GNOME Settings'
dialog."""

import dbus
import dbus.mainloop.glib
import dbus.service
from gi.repository import GLib

NAME = "org.gnome.Settings.GlobalShortcutsProvider"
PATH = "/org/gnome/Settings/GlobalShortcutsProvider"


class Provider(dbus.service.Object):
    @dbus.service.method(NAME, in_signature="ssa(sa{sv})", out_signature="a(sa{sv})")
    def BindShortcuts(self, app_id, parent_window, shortcuts):
        results = []
        for shortcut_id, info in shortcuts:
            preferred = info.get("preferred_trigger", [])
            if isinstance(preferred, str):
                preferred = [preferred]
            results.append(
                (
                    shortcut_id,
                    {
                        "description": dbus.String(info.get("description", ""), variant_level=1),
                        "shortcuts": dbus.Array([str(p) for p in preferred], signature="s", variant_level=1),
                    },
                )
            )
        print(f"shortcuts-provider: {app_id or '(no app ID)'} takes {results}", flush=True)
        return dbus.Array(results, signature="(sa{sv})")


dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
name = dbus.service.BusName(NAME, bus)
Provider(bus, PATH)
GLib.MainLoop().run()
