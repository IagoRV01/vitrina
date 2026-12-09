#!/usr/bin/env bash
# Release build of the Linux binary on the BC-250 inside Ubuntu 22.04 (glibc 2.35).
# Output: target/release/vitrina-linux-x86_64
set -euo pipefail
cd "$(dirname "$0")/.."
HOST="${BC250_HOST:-pc2}"
tar -C source --exclude=target -cf - . | ssh "$HOST" 'mkdir -p ~/vitrina-build/src && cd ~/vitrina-build/src && rm -rf src && tar -xf -'
scp -q scripts/build/Containerfile.release "$HOST:vitrina-build/Containerfile.release"
ssh "$HOST" 'cd ~/vitrina-build && (podman image exists vitrina-builder-rel || podman build -q -t vitrina-builder-rel -f Containerfile.release .) && mkdir -p target-rel registry && podman run --rm --security-opt label=disable -v $PWD/src:/src -v $PWD/target-rel:/target -v $PWD/registry:/opt/cargo/registry -e CARGO_TARGET_DIR=/target -w /src vitrina-builder-rel bash -c "cargo build --release -j 14 --message-format short 2>&1 | grep -E \"^error|Finished\"; exit \${PIPESTATUS[0]}" && objdump -T target-rel/release/vitrina | grep -o "GLIBC_[0-9.]*" | sort -uV | tail -1'
mkdir -p target/release
scp -q "$HOST:vitrina-build/target-rel/release/vitrina" target/release/vitrina-linux-x86_64
ls -la target/release/vitrina-linux-x86_64
