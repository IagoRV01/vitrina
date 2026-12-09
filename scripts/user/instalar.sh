#!/usr/bin/env bash
# Instala Vitrina para el usuario actual (sin root): binario, lanzador "Widgets" e inicio automático.
# Uso: ./instalar.sh [ruta-al-binario]   (por defecto ./vitrina junto a este script)
set -euo pipefail
SRC="${1:-$(dirname "$0")/vitrina}"
BIN="$HOME/.local/bin/vitrina"
mkdir -p "$HOME/.local/bin" "$HOME/.local/share/applications" "$HOME/.config/autostart"
# parar la copia en marcha (si hay) antes de reemplazar el binario
"$BIN" ctl quit >/dev/null 2>&1 || true
sleep 0.5
install -m 755 "$SRC" "$BIN"
cat > "$HOME/.local/share/applications/vitrina.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=Widgets
GenericName=Widgets de escritorio
Comment=Añade y organiza widgets estilo macOS en el escritorio
Exec=$BIN
Icon=vitrina
Terminal=false
Categories=Utility;
Keywords=widgets;reloj;tiempo;calendario;vitrina;
DESK
cat > "$HOME/.config/autostart/vitrina.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=Vitrina (widgets)
Exec=$BIN --daemon
Icon=vitrina
Terminal=false
X-KDE-autostart-phase=2
X-GNOME-Autostart-enabled=true
DESK
mkdir -p "$HOME/.local/share/icons/hicolor/scalable/apps"
cat > "$HOME/.local/share/icons/hicolor/scalable/apps/vitrina.svg" <<'SVG'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128">
 <defs>
  <linearGradient id="bg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#3A3A3C"/><stop offset="1" stop-color="#1C1C1E"/></linearGradient>
  <linearGradient id="sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#2C7AD6"/><stop offset="1" stop-color="#6AAFEA"/></linearGradient>
 </defs>
 <rect x="4" y="4" width="120" height="120" rx="28" fill="url(#bg)"/>
 <rect x="16" y="16" width="44" height="44" rx="11" fill="#fff"/>
 <circle cx="38" cy="38" r="16" fill="none" stroke="#1C1C1E" stroke-width="2.5"/>
 <path d="M38 38V27M38 38l8 4" stroke="#1C1C1E" stroke-width="3" stroke-linecap="round"/>
 <circle cx="38" cy="38" r="2.5" fill="#FF9500"/>
 <rect x="68" y="16" width="44" height="44" rx="11" fill="#fff"/>
 <text x="90" y="31" font-family="sans-serif" font-size="9" font-weight="700" fill="#FF3B30" text-anchor="middle">DIC</text>
 <text x="90" y="54" font-family="sans-serif" font-size="22" font-weight="500" fill="#1C1C1E" text-anchor="middle">9</text>
 <rect x="16" y="68" width="96" height="44" rx="11" fill="url(#sky)"/>
 <circle cx="40" cy="88" r="8" fill="#FFD60A"/>
 <circle cx="48" cy="95" r="7" fill="#fff"/><circle cx="57" cy="91" r="9" fill="#fff"/><rect x="44" y="94" width="24" height="9" rx="4.5" fill="#fff"/>
 <text x="100" y="99" font-family="sans-serif" font-size="18" font-weight="300" fill="#fff" text-anchor="end">11°</text>
</svg>
SVG
command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" >/dev/null 2>&1 || true
# arrancar ya, fuera de esta terminal
if command -v systemd-run >/dev/null; then
  systemd-run --user --unit=vitrina-$(date +%s) --collect "$BIN" --daemon >/dev/null 2>&1 || (setsid "$BIN" --daemon >/dev/null 2>&1 &)
else
  setsid "$BIN" --daemon >/dev/null 2>&1 &
fi
echo "Vitrina instalada en $BIN"
echo "Abre «Widgets» desde el menú de aplicaciones (o ejecuta: vitrina) para añadir widgets."
