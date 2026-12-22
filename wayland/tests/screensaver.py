#!/usr/bin/python3 -I
# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

"""GNOME says whether its screen is locked at org.gnome.ScreenSaver. gnome-shell locks the screen only when GDM started
it, which the Wayland test's desktop (desktop.sh) has not: this stands in for it there, and answers what the test set
(SetActive)."""

import dbus
import dbus.mainloop.glib
import dbus.service
from gi.repository import GLib

NAME = "org.gnome.ScreenSaver"
PATH = "/org/gnome/ScreenSaver"


class ScreenSaver(dbus.service.Object):
    locked = False

    @dbus.service.method(NAME, in_signature="", out_signature="b")
    def GetActive(self):
        return self.locked

    @dbus.service.method(NAME, in_signature="b", out_signature="")
    def SetActive(self, locked):
        self.locked = bool(locked)
        print(f"screensaver: {'locked' if self.locked else 'not locked'}", flush=True)


dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
name = dbus.service.BusName(NAME, bus)
ScreenSaver(bus, PATH)
GLib.MainLoop().run()
