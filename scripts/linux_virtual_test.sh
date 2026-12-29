#!/usr/bin/env bash
# Tests the installed Vitrina on the BC-250 inside an invisible KWin (virtual framebuffer, its own
# D-Bus and settings): screen changes, menu and gallery. Nothing shows on the real monitor.
# Usage: scripts/linux_virtual_test.sh [config.toml]   -> frames/virt_*.png
set -euo pipefail
cd "$(dirname "$0")/.."
HOST="${BC250_HOST:-pc2}"
CFG="${1:-debug/config-0.3.3.toml}"
ssh "$HOST" 'rm -rf ~/vitrina-build/virt && mkdir -p ~/vitrina-build/virt/config ~/vitrina-build/virt/run'
scp -q "$CFG" "$HOST:vitrina-build/virt/config/config.toml"
ssh "$HOST" 'cat > ~/vitrina-build/virt/in.sh; chmod +x ~/vitrina-build/virt/in.sh; export XDG_RUNTIME_DIR=/run/user/$(id -u); cd ~/vitrina-build/virt; timeout -k 3 75 dbus-run-session -- bash ./in.sh' <<'R'
export VITRINA_HOME=$HOME/vitrina-build/virt QT_QPA_PLATFORM=wayland
unset DISPLAY
V=$HOME/.local/bin/vitrina
kwin_wayland --virtual --width 2560 --height 1440 --socket wayland-vitrina --no-lockscreen >kwin.log 2>&1 &
K=$!
sleep 3
export WAYLAND_DISPLAY=wayland-vitrina
$V --daemon >vitrina.log 2>&1 &
D=$!
sleep 5
pos() { echo "$1: $(python3 -c "
import tomllib;c=tomllib.load(open('config/config.toml','rb'));print([(w['id'],w['x'],w['y']) for w in c['widgets']],[(d['pantalla'],d['zoom']) for d in c.get('disposiciones',[])])")"; }
O=$(kscreen-doctor -o 2>/dev/null | sed "s/\x1b\[[0-9;]*m//g" | awk '/^Output/{print $3; exit}')
echo "salida: $O"
pos inicio; $V ctl shot desk $PWD/a1440.png
kscreen-doctor output.$O.scale.1.5 >/dev/null 2>&1; sleep 2; $V ctl shot desk $PWD/b150.png
kscreen-doctor output.$O.scale.2 >/dev/null 2>&1; sleep 2; $V ctl shot desk $PWD/c200.png
$V ctl menu 4; sleep 2; $V ctl shot over $PWD/d_menu.png; $V ctl close
kscreen-doctor output.$O.scale.1 >/dev/null 2>&1; sleep 2; $V ctl shot desk $PWD/e1440.png; pos vuelta
$V ctl edit; sleep 2; $V ctl shot over $PWD/f_galeria.png; $V ctl close
grep -a "pantalla\|equipo\|panic\|rror" vitrina.log run/*.log 2>/dev/null | sort -u | tail -20
$V ctl quit; sleep 1; kill $D $K 2>/dev/null; wait 2>/dev/null
R
mkdir -p frames
for f in a1440 b150 c200 d_menu e1440 f_galeria; do scp -q "$HOST:vitrina-build/virt/$f.png" "frames/virt_$f.png" || true; done
ssh "$HOST" 'pgrep -af "wayland-vitrina" | grep -v pgrep; pgrep -xa vitrina'
