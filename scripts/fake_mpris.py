#!/usr/bin/env python3
"""Fake MPRIS player for testing the Music widget without playing sound.
Usage: fake_mpris.py [seconds] [art-path]"""
import sys
from gi.repository import Gio, GLib

XML = """<node>
<interface name="org.mpris.MediaPlayer2"><property name="Identity" type="s" access="read"/></interface>
<interface name="org.mpris.MediaPlayer2.Player">
 <method name="PlayPause"/><method name="Next"/><method name="Previous"/>
 <property name="PlaybackStatus" type="s" access="read"/>
 <property name="Metadata" type="a{sv}" access="read"/>
 <property name="Position" type="x" access="read"/>
</interface></node>"""

secs = int(sys.argv[1]) if len(sys.argv) > 1 else 60
art = sys.argv[2] if len(sys.argv) > 2 else ""
tracks = [("Luces de neón", "Vitrina Band"), ("Atardecer en Wuhu", "Isla Sonora"), ("Bucle infinito", "Los Compiladores")]
state = {"i": 0, "playing": True, "pos": 42_000_000}

def meta():
    t, a = tracks[state["i"]]
    m = {"xesam:title": GLib.Variant("s", t), "xesam:artist": GLib.Variant("as", [a]),
         "mpris:length": GLib.Variant("x", 214_000_000), "mpris:trackid": GLib.Variant("o", "/vitrina/t%d" % state["i"])}
    if art:
        m["mpris:artUrl"] = GLib.Variant("s", "file://" + art)
    return m

def on_call(conn, sender, path, iface, method, params, inv):
    if method == "PlayPause":
        state["playing"] = not state["playing"]
    elif method == "Next":
        state["i"] = (state["i"] + 1) % len(tracks)
    elif method == "Previous":
        state["i"] = (state["i"] - 1) % len(tracks)
    print("call", method, flush=True)
    inv.return_value(None)

def on_get(conn, sender, path, iface, prop):
    if prop == "Identity":
        return GLib.Variant("s", "Vitrina Test")
    if prop == "PlaybackStatus":
        return GLib.Variant("s", "Playing" if state["playing"] else "Paused")
    if prop == "Metadata":
        return GLib.Variant("a{sv}", meta())
    if prop == "Position":
        return GLib.Variant("x", state["pos"])

node = Gio.DBusNodeInfo.new_for_xml(XML)
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
for itf in node.interfaces:
    bus.register_object("/org/mpris/MediaPlayer2", itf, on_call, on_get, None)
Gio.bus_own_name_on_connection(bus, "org.mpris.MediaPlayer2.vitrinatest", Gio.BusNameOwnerFlags.NONE, None, None)
loop = GLib.MainLoop()
GLib.timeout_add_seconds(secs, loop.quit)
loop.run()
