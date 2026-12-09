#!/usr/bin/env bash
# Quita Vitrina. Con --todo borra también la configuración y las notas (~/.config/vitrina).
set -u
"$HOME/.local/bin/vitrina" ctl quit >/dev/null 2>&1 || true
rm -f "$HOME/.local/bin/vitrina" "$HOME/.local/share/applications/vitrina.desktop" "$HOME/.config/autostart/vitrina.desktop" "$HOME/.local/share/icons/hicolor/scalable/apps/vitrina.svg"
[ "${1:-}" = "--todo" ] && rm -rf "$HOME/.config/vitrina"
echo "Vitrina desinstalada."
