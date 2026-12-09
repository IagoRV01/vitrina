#!/usr/bin/env bash
# Syncs ./source to the BC-250 and builds it there in the vitrina-builder podman image.
# Usage: scripts/build_bc250.sh [release|debug]   -> binary copied to ./target/vitrina
set -euo pipefail
cd "$(dirname "$0")/.."
MODE="${1:-release}"
HOST="${BC250_HOST:-pc2}"
tar -C source --exclude=target -cf - . | ssh "$HOST" 'mkdir -p ~/vitrina-build/src && cd ~/vitrina-build/src && rm -rf src && tar -xf -'
FLAG=""; [ "$MODE" = "release" ] && FLAG="--release"
ssh "$HOST" "cd ~/vitrina-build && podman run --rm --security-opt label=disable   -v \$PWD/src:/src -v \$PWD/target:/target -v \$PWD/registry:/opt/cargo/registry   -e CARGO_TARGET_DIR=/target -w /src vitrina-builder   bash -c 'cargo build $FLAG -j 14 --message-format short 2>&1 | grep -E \"error|warning: unused|Finished\" | grep -v \"^warning: .*generated\" | head -120; exit \${PIPESTATUS[0]}'"
mkdir -p target
scp -q "$HOST:vitrina-build/target/$MODE/vitrina" target/vitrina
ls -la target/vitrina
