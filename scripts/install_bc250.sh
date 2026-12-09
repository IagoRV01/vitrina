#!/usr/bin/env bash
# Copies ./target/vitrina + the user installer to the BC-250 and installs it there (no root).
set -euo pipefail
cd "$(dirname "$0")/.."
HOST="${BC250_HOST:-pc2}"
ssh "$HOST" 'XDG_RUNTIME_DIR=/run/user/$(id -u) ~/vitrina-build/target/release/vitrina ctl quit >/dev/null 2>&1; systemctl --user stop vitrina-test 2>/dev/null; mkdir -p /tmp/vitrina-inst'
scp -q target/vitrina scripts/user/instalar.sh scripts/user/desinstalar.sh "$HOST:/tmp/vitrina-inst/"
ssh "$HOST" 'export XDG_RUNTIME_DIR=/run/user/$(id -u) DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus; bash /tmp/vitrina-inst/instalar.sh /tmp/vitrina-inst/vitrina && rm -rf /tmp/vitrina-inst'
