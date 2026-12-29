#!/usr/bin/env bash
# Release build of the Linux binary on the BC-250 inside Ubuntu 22.04 (glibc 2.35).
# Output: target/release/vitrina-linux-x86_64 ("test" as argument also runs the unit tests there).
# The board overheats: few threads (JOBS) and the container is paused above 92 °C until 78 °C.
set -euo pipefail
cd "$(dirname "$0")/.."
HOST="${BC250_HOST:-pc2}"
JOBS="${JOBS:-5}"
CMD="cargo build --release -j $JOBS --message-format short 2>&1 | grep -E '^error|rs:[0-9]+|Finished'; exit \${PIPESTATUS[0]}"
[ "${1:-}" = test ] && CMD="cargo test -j $JOBS --message-format short 2>&1 | grep -E '^error|rs:[0-9]+|panicked|FAILED|test result'; exit \${PIPESTATUS[0]}"
tar -C source --exclude=target -cf - . | ssh "$HOST" 'mkdir -p ~/vitrina-build/src && cd ~/vitrina-build/src && rm -rf src && tar -xf -'
scp -q scripts/build/Containerfile.release "$HOST:vitrina-build/Containerfile.release"
ssh "$HOST" "CMD=$(printf %q "$CMD") bash -s" <<'R'
cd ~/vitrina-build
podman image exists vitrina-builder-rel || podman build -q -t vitrina-builder-rel -f Containerfile.release .
mkdir -p target-rel registry
podman run --rm --name vitrina-rel --security-opt label=disable -v $PWD/src:/src -v $PWD/target-rel:/target -v $PWD/registry:/opt/cargo/registry -e CARGO_TARGET_DIR=/target -w /src vitrina-builder-rel bash -c "$CMD" </dev/null &
P=$!
for h in /sys/class/hwmon/*; do [ "$(cat $h/name)" = k10temp ] && T=$h/temp1_input; done
MAX=0; PAUSED=0
while kill -0 $P 2>/dev/null; do
  C=$(($(cat $T) / 1000)); [ $C -gt $MAX ] && MAX=$C
  if [ $PAUSED = 0 ] && [ $C -ge 92 ]; then podman pause vitrina-rel >/dev/null 2>&1 && PAUSED=1; echo "pausa a $C C"; fi
  if [ $PAUSED = 1 ] && [ $C -le 78 ]; then podman unpause vitrina-rel >/dev/null 2>&1; PAUSED=0; fi
  sleep 1
done
wait $P; R=$?
echo "temperatura máxima: $MAX C"
exit $R
R
[ "${1:-}" = test ] && exit 0
ssh "$HOST" 'objdump -T ~/vitrina-build/target-rel/release/vitrina | grep -o "GLIBC_[0-9.]*" | sort -uV | tail -1'
mkdir -p target/release
scp -q "$HOST:vitrina-build/target-rel/release/vitrina" target/release/vitrina-linux-x86_64
ls -la target/release/vitrina-linux-x86_64
