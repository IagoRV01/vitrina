#!/usr/bin/env bash
# Windows test harness: runs target/windows/Vitrina.exe off-screen (windows at -32000, never
# focused) with its settings under debug/winhome, so nothing touches the real profile.
#   scripts/win_test.sh start | ctl ORDEN... | shot NOMBRE [over] | stop
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export VITRINA_HOME="$ROOT/debug/winhome" VITRINA_OFFSCREEN=1 VITRINA_PORTABLE=1
EXE="$ROOT/target/windows/Vitrina.exe"
case "${1:-}" in
  start) mkdir -p "$VITRINA_HOME"; "$EXE" --daemon >/dev/null 2>&1 & sleep 2; tail -5 "$VITRINA_HOME/run/vitrina.log" ;;
  ctl) shift; "$EXE" ctl "$@" ;;
  shot) mkdir -p "$ROOT/frames"; "$EXE" ctl shot "${3:-desk}" "$(cygpath -w "$ROOT/frames/$2.png")"; sleep 1; ls -la "$ROOT/frames/$2.png" ;;
  stop) "$EXE" ctl quit || true ;;
  log) tail -30 "$VITRINA_HOME/run/vitrina.log" ;;
  *) echo "uso: $0 start|ctl|shot|stop|log"; exit 1 ;;
esac
