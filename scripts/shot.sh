#!/usr/bin/env bash
# Screenshot of the BC-250 desktop into ./frames/<name>.png
set -e
cd "$(dirname "$0")/.."
ssh pc2 'export XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-0 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus; rm -f /tmp/vshot.png; timeout 15 spectacle -b -n -f -o /tmp/vshot.png >/dev/null 2>&1'
scp -q pc2:/tmp/vshot.png "frames/$1.png"
echo "frames/$1.png"
