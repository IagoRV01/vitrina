#!/usr/bin/env bash
# Packs target/windows/Vitrina.exe and target/release/vitrina-linux-x86_64 into release archives
# and publishes them as GitHub release v<version>.   scripts/package_release.sh [--publish]
set -euo pipefail
cd "$(dirname "$0")/.."
VER=$(grep -m1 '^version' source/Cargo.toml | cut -d'"' -f2)
OUT=target/release; mkdir -p "$OUT"
W=$(mktemp -d); L=$(mktemp -d)/vitrina
mkdir -p "$L"
cp target/windows/Vitrina.exe "$W/"
cat > "$W/LEEME.txt" <<TXT
Vitrina $VER — widgets de escritorio estilo macOS para Windows 10/11

Abre Vitrina.exe: se instala para tu usuario (sin administrador) en
%LOCALAPPDATA%\Programs\Vitrina, aparece en el menú Inicio y arranca con Windows.
Después se abre la galería: haz clic en un widget (o arrástralo) para ponerlo en el escritorio.

- Clic derecho en un widget: tamaño, ciudad, eliminar, fondo de vidrio, tema.
- Notas, recordatorios y eventos: %APPDATA%\Vitrina (notas.md, recordatorios.md, eventos.txt).
- Desinstalar: Configuración > Aplicaciones > Vitrina (o "Vitrina.exe --desinstalar").
TXT
cp target/release/vitrina-linux-x86_64 "$L/vitrina"
cp scripts/user/instalar.sh scripts/user/desinstalar.sh "$L/"
chmod +x "$L/vitrina" "$L"/*.sh
cat > "$L/LEEME.txt" <<TXT
Vitrina $VER — widgets de escritorio estilo macOS para Linux (Wayland con layer-shell:
KDE Plasma 6, Hyprland, Sway, niri…; GNOME no). Requiere glibc 2.35 o posterior.

Instalar (sin root):   ./instalar.sh
Desinstalar:           ./desinstalar.sh   (añade --todo para borrar también ajustes y notas)
Abre «Widgets» desde el menú de aplicaciones (o ejecuta: vitrina) para añadir widgets.
TXT
rm -f "$OUT/Vitrina-windows-x64.zip" "$OUT/vitrina-linux-x86_64.tar.gz"
python -c "import shutil,sys; shutil.make_archive(sys.argv[1], 'zip', sys.argv[2])" "$OUT/Vitrina-windows-x64" "$W"
tar -C "$(dirname "$L")" -czf "$OUT/vitrina-linux-x86_64.tar.gz" vitrina
ls -la "$OUT"
if [ "${1:-}" = "--publish" ]; then
  gh release create "v$VER" "$OUT/Vitrina-windows-x64.zip" "$OUT/vitrina-linux-x86_64.tar.gz" \
    --title "Vitrina $VER" --notes-file docs/RELEASE.md
fi
