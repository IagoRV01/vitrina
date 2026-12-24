#!/usr/bin/env bash
# Comprueba en Windows que la versión de Linux compila (solo tipos: ni enlaza ni ejecuta).
# Baja a tools/linux-std la biblioteca estándar oficial de Rust para Linux; no instala nada.
set -euo pipefail
ROOT="$(cygpath -m "$(cd "$(dirname "$0")/.." && pwd)")"
TC=stable-x86_64-pc-windows-msvc T=x86_64-unknown-linux-gnu
V=$(rustc +$TC --version | cut -d' ' -f2)
STD="$ROOT/tools/linux-std/$V"
if [ ! -d "$STD/lib/rustlib/$T/lib" ]; then
  mkdir -p "$STD"
  F="rust-std-$V-$T.tar.gz"
  (cd "$STD" && curl -sSfLO "https://static.rust-lang.org/dist/$F" && curl -sSf "https://static.rust-lang.org/dist/$F.sha256" | sha256sum -c - && tar xzf "$F" --strip-components=2 && rm "$F")
fi
# las dependencias en C y pkg-config solo hacen falta para enlazar: sustitutos vacíos
mkdir -p "$ROOT/debug/linux-stubs"
printf '@exit /b 0\r\n' > "$ROOT/debug/linux-stubs/cc.bat"
printf '@echo off\r\necho %%* | findstr /C:"--modversion" >nul && (echo 1.23.0) || (echo -lstub)\r\n' > "$ROOT/debug/linux-stubs/pkg-config.bat"
export CC_x86_64_unknown_linux_gnu="$ROOT/debug/linux-stubs/cc.bat" AR_x86_64_unknown_linux_gnu="$ROOT/debug/linux-stubs/cc.bat"
export PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG="$ROOT/debug/linux-stubs/pkg-config.bat"
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-L $STD/lib/rustlib/$T/lib" CARGO_TARGET_DIR="$ROOT/debug/cargo-linux"
cargo +$TC check --manifest-path "$ROOT/source/Cargo.toml" -j 14 --target $T --message-format short
